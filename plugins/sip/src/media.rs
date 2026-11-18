//! The audio of one call: G.711 over RTP on one side, the kernel's stream of PCM frames
//! on the other.
//!
//! Outgoing audio leaves on a 20 ms clock. The voice's frames wait in the stream (a few
//! at most, so that when the voice stops talking the line is quiet within a moment);
//! when there is none, silence goes out, which keeps the path through a home router open
//! and the far side's jitter buffer fed.
//!
//! The user listening in gets one frame per tick: what the other party said, mixed with
//! what went out. Once the user takes the call over, what goes out is their microphone,
//! and the voice may let go without ending the call.

use crate::sdp::{Codec, Remote};
use audio_codec::{create_decoder, create_encoder, CodecType};
use axon_contracts::call::{FRAME_BYTES, FRAME_MS};
use axon_kernel::End;
use rtp_rs::{RtpPacketBuilder, RtpReader, Seq};
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;
use tokio::net::UdpSocket;
use tokio::sync::mpsc::error::{TryRecvError, TrySendError};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use tokio::time::{interval, Instant, MissedTickBehavior};
use tokio_util::sync::CancellationToken;

/// Frames of the voice that may wait to be sent: 200 ms.
pub const WAITING_FRAMES: usize = 10;
const SAMPLES: usize = FRAME_BYTES / 2;

/// The other party's sound waiting for the listener, at most; beyond it the oldest goes,
/// so a burst after a network hiccup does not leave the user behind for good.
const LISTENER_BEHIND: usize = 6 * SAMPLES;

/// Why the audio stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stopped {
    /// The call was ended by someone else.
    Cancelled,
    /// The voice let go of the stream: it is done talking.
    VoiceGone,
    /// The user took the call over and then stopped listening: nobody is on our side.
    ListenerGone,
    /// The call reached its time limit while the voice had it.
    TimeUp,
}

/// From the line to a running call's audio.
pub enum Control {
    /// The user listens in through this end of `call.monitor`.
    Listen(End),
    /// The user stops listening.
    Unlisten,
    /// The user takes the call over.
    Take,
}

/// From a running call's audio to the line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Told {
    /// The listener let go of its end without having taken the call.
    ListenerLeft,
}

/// The parts of a call's audio besides the network.
pub struct Parties {
    pub voice: End,
    pub control: UnboundedReceiver<Control>,
    pub told: UnboundedSender<Told>,
    /// How long the voice may keep the call.
    pub limit: Duration,
}

fn samples(frame: &[u8]) -> Vec<i16> {
    frame.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect()
}

fn bytes(samples: &[i16]) -> Vec<u8> {
    samples.iter().flat_map(|s| s.to_le_bytes()).collect()
}

/// A socket for a call's audio. `ports` = `(first, last)` limits it to a range a firewall
/// lets through; `(0, 0)` takes any free port.
pub async fn bind(ip: IpAddr, ports: (u16, u16)) -> std::io::Result<UdpSocket> {
    if ports.0 == 0 || ports.1 < ports.0 {
        return UdpSocket::bind(SocketAddr::new(ip, 0)).await;
    }
    let mut last = None;
    for port in (ports.0..=ports.1).step_by(2) {
        match UdpSocket::bind(SocketAddr::new(ip, port)).await {
            Ok(socket) => return Ok(socket),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(|| std::io::Error::other("no audio port in the range")))
}

fn codec_type(codec: Codec) -> CodecType {
    match codec {
        Codec::Pcmu => CodecType::PCMU,
        Codec::Pcma => CodecType::PCMA,
    }
}

/// Runs until the call is cancelled, the voice drops its end of the stream while the call
/// is still its own, or the time limit comes.
pub async fn run(socket: UdpSocket, remote: Remote, parties: Parties, cancel: CancellationToken) -> Stopped {
    let Parties { voice, mut control, told, limit } = parties;
    let mut voice = Some(voice);
    let mut listener: Option<End> = None;
    let mut taken = false;
    // What the other party said, waiting for the listener's next frame.
    let mut for_listener: std::collections::VecDeque<i16> = std::collections::VecDeque::new();
    let deadline = tokio::time::sleep_until(Instant::now() + limit);
    tokio::pin!(deadline);

    let mut encoder = create_encoder(codec_type(remote.codec));
    let mut decoder = create_decoder(codec_type(remote.codec));
    let payload_type = remote.codec.payload_type();
    let silence = encoder.encode(&[0i16; SAMPLES]);

    // Audio goes to the address the description names until the first packet arrives;
    // then to where that packet came from. Behind a router the two differ, and only the
    // second one works.
    let mut to = remote.addr;
    let mut latched = false;

    let ssrc = (axon_kernel::envelope::now_ms() as u32) ^ (std::process::id().rotate_left(16));
    let mut seq: u16 = (ssrc >> 16) as u16;
    let mut timestamp: u32 = ssrc.rotate_left(8);
    let mut first = true;

    let mut heard: Vec<u8> = Vec::with_capacity(FRAME_BYTES * 2);
    let mut packet = [0u8; 1500];
    let mut clock = interval(Duration::from_millis(FRAME_MS as u64));
    clock.set_missed_tick_behavior(MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            _ = cancel.cancelled() => return Stopped::Cancelled,
            _ = &mut deadline, if !taken => return Stopped::TimeUp,
            change = control.recv() => match change {
                Some(Control::Listen(end)) => {
                    for_listener.clear();
                    listener = Some(end);
                }
                Some(Control::Unlisten) if taken => return Stopped::ListenerGone,
                Some(Control::Unlisten) => listener = None,
                Some(Control::Take) => taken = true,
                // The line is gone; the call is cancelled with it.
                None => return Stopped::Cancelled,
            },
            _ = clock.tick() => {
                // The voice's next frame: what goes out until the call is taken, and
                // nothing after (it may still be finishing).
                let from_voice = match voice.as_mut().map(|v| v.rx.try_recv()) {
                    Some(Ok(frame)) => Some(frame),
                    Some(Err(TryRecvError::Empty)) | None => None,
                    Some(Err(TryRecvError::Disconnected)) if !taken => return Stopped::VoiceGone,
                    Some(Err(TryRecvError::Disconnected)) => {
                        voice = None;
                        None
                    }
                };
                // The listener's microphone: what goes out once the call is taken.
                let mut from_user = None;
                let mut left = false;
                if let Some(end) = listener.as_mut() {
                    match end.rx.try_recv() {
                        Ok(frame) => from_user = Some(frame),
                        Err(TryRecvError::Empty) => {}
                        Err(TryRecvError::Disconnected) => left = true,
                    }
                }
                let out: Option<Vec<i16>> = match taken {
                    true => from_user.as_deref().map(samples),
                    false => from_voice.as_deref().map(samples),
                };
                // One frame for the listener: the other party, and what we sent unless
                // that is the user's own voice.
                if let Some(end) = listener.as_ref().filter(|_| !left) {
                    let mut mix: Vec<i16> = (0..SAMPLES).map(|_| for_listener.pop_front().unwrap_or(0)).collect();
                    if let (false, Some(out)) = (taken, out.as_ref()) {
                        for (m, o) in mix.iter_mut().zip(out) {
                            *m = m.saturating_add(*o);
                        }
                    }
                    if let Err(TrySendError::Closed(_)) = end.tx.try_send(bytes(&mix)) {
                        left = true;
                    }
                }
                if left {
                    listener = None;
                    if taken {
                        return Stopped::ListenerGone;
                    }
                    let _ = told.send(Told::ListenerLeft);
                }
                let payload = match out {
                    Some(out) => encoder.encode(&out),
                    None => silence.clone(),
                };
                let built = RtpPacketBuilder::new()
                    .payload_type(payload_type)
                    .ssrc(ssrc)
                    .sequence(Seq::from(seq))
                    .timestamp(timestamp)
                    .marked(first)
                    .payload(&payload)
                    .build();
                if let Ok(bytes) = built {
                    // A send that fails (no route yet, a full buffer) is one lost packet.
                    let _ = socket.send_to(&bytes, to).await;
                }
                first = false;
                seq = seq.wrapping_add(1);
                timestamp = timestamp.wrapping_add(SAMPLES as u32);
            }
            received = socket.recv_from(&mut packet) => {
                let Ok((len, from)) = received else { continue };
                let Ok(rtp) = RtpReader::new(&packet[..len]) else { continue };
                // Anything else (key presses, comfort noise) is not speech.
                if rtp.payload_type() != payload_type {
                    continue;
                }
                if !latched {
                    latched = true;
                    to = from;
                }
                let decoded = decoder.decode(rtp.payload());
                if listener.is_some() {
                    for_listener.extend(decoded.iter().copied());
                    while for_listener.len() > LISTENER_BEHIND {
                        for_listener.pop_front();
                    }
                }
                let Some(end) = voice.as_ref() else { continue };
                for sample in decoded {
                    heard.extend_from_slice(&sample.to_le_bytes());
                }
                while heard.len() >= FRAME_BYTES {
                    let frame: Vec<u8> = heard.drain(..FRAME_BYTES).collect();
                    match end.tx.try_send(frame) {
                        // The voice is behind: this frame is lost, like one on the network.
                        Ok(()) | Err(TrySendError::Full(_)) => {}
                        Err(TrySendError::Closed(_)) if !taken => return Stopped::VoiceGone,
                        Err(TrySendError::Closed(_)) => {
                            voice = None;
                            heard.clear();
                            break;
                        }
                    }
                }
            }
        }
    }
}
