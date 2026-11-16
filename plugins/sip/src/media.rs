//! The audio of one call: G.711 over RTP on one side, the kernel's stream of PCM frames
//! on the other.
//!
//! Outgoing audio leaves on a 20 ms clock. The voice's frames wait in the stream (a few
//! at most, so that when the voice stops talking the line is quiet within a moment);
//! when there is none, silence goes out, which keeps the path through a home router open
//! and the far side's jitter buffer fed.

use crate::sdp::{Codec, Remote};
use audio_codec::{create_decoder, create_encoder, CodecType};
use axon_contracts::call::{FRAME_BYTES, FRAME_MS};
use axon_kernel::End;
use rtp_rs::{RtpPacketBuilder, RtpReader, Seq};
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;
use tokio::net::UdpSocket;
use tokio::sync::mpsc::error::{TryRecvError, TrySendError};
use tokio::time::{interval, MissedTickBehavior};
use tokio_util::sync::CancellationToken;

/// Frames of the voice that may wait to be sent: 200 ms.
pub const WAITING_FRAMES: usize = 10;
const SAMPLES: usize = FRAME_BYTES / 2;

/// Why the audio stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stopped {
    /// The call was ended by someone else.
    Cancelled,
    /// The voice let go of the stream: it is done talking.
    VoiceGone,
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

/// Runs until the call is cancelled or the voice drops its end of the stream.
pub async fn run(socket: UdpSocket, remote: Remote, mut end: End, cancel: CancellationToken) -> Stopped {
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
            _ = clock.tick() => {
                let payload = match end.rx.try_recv() {
                    Ok(frame) => {
                        let samples: Vec<i16> = frame
                            .chunks_exact(2)
                            .map(|b| i16::from_le_bytes([b[0], b[1]]))
                            .collect();
                        encoder.encode(&samples)
                    }
                    Err(TryRecvError::Empty) => silence.clone(),
                    Err(TryRecvError::Disconnected) => return Stopped::VoiceGone,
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
                for sample in decoder.decode(rtp.payload()) {
                    heard.extend_from_slice(&sample.to_le_bytes());
                }
                while heard.len() >= FRAME_BYTES {
                    let frame: Vec<u8> = heard.drain(..FRAME_BYTES).collect();
                    match end.tx.try_send(frame) {
                        // The voice is behind: this frame is lost, like one on the network.
                        Ok(()) | Err(TrySendError::Full(_)) => {}
                        Err(TrySendError::Closed(_)) => return Stopped::VoiceGone,
                    }
                }
            }
        }
    }
}
