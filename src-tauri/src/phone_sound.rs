//! The phone's speaker and microphone, for a call the user listens in on or takes over:
//! the sound system the `audio-device` plugin uses on Android.
//!
//!   Rust → Kotlin   Axon.speakerOn(title, number, incoming) → rate, or -1
//!                   Axon.play(samples, count) → written; -1 once the call ended on the
//!                   system's call screen
//!                   Axon.speakerOff()
//!                   Axon.micOn() → rate; -2 without the user's permission (asked), -1
//!                   Axon.record(samples) → read, -1 when stopped
//!                   Axon.micOff()
//!
//! The Java side plays and records in voice-call mode (echo cancelling, the call's
//! routing to a headset or Bluetooth) and shows the call to Android as the app's own
//! (core-telecom). Each direction runs on a thread of ours that blocks in Java: the
//! speaker's write and the microphone's read keep the time.

use super::android::with_axon;
use axon_audio_device::sound::{Failure, In, Out, Sound};
use axon_contracts::call::{Call, Direction};
use jni::{jni_sig, jni_str, JValue};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, oneshot};

const NO_PERMISSION: i32 = -2;

pub struct PhoneSound;

/// Stops a thread of ours when the plugin drops the device.
struct Stop(Arc<AtomicBool>);

impl Drop for Stop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

fn off(method: &'static str) {
    let name = match method {
        "speakerOff" => jni_str!("speakerOff"),
        _ => jni_str!("micOff"),
    };
    with_axon(|env, axon| {
        env.call_method(axon, name, jni_sig!("()V"), &[])?;
        Ok(())
    });
}

impl Sound for PhoneSound {
    fn output(&self, _: &str, call: &Call) -> Result<Out, Failure> {
        let title = match &call.peer_name {
            Some(name) => format!("{name} ({})", call.peer),
            None => call.peer.clone(),
        };
        let incoming = i32::from(call.direction == Direction::In);
        let rate = with_axon(|env, axon| {
            let title = env.new_string(&title)?;
            let number = env.new_string(&call.peer)?;
            env.call_method(
                axon,
                jni_str!("speakerOn"),
                jni_sig!("(Ljava/lang/String;Ljava/lang/String;I)I"),
                &[(&title).into(), (&number).into(), JValue::Int(incoming)],
            )?
            .i()
        })
        .unwrap_or(-1);
        if rate <= 0 {
            return Err(Failure::Other("the phone's speaker did not open".into()));
        }
        let ring = Arc::new(Mutex::new(VecDeque::new()));
        let (ended_tx, ended) = oneshot::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (r, s) = (ring.clone(), stop.clone());
        let chunk = rate as usize / 50;
        std::thread::Builder::new()
            .name("axon-speaker".into())
            .spawn(move || {
                let why = with_axon(|env, axon| {
                    let array = env.new_short_array(chunk)?;
                    let mut buf = vec![0i16; chunk];
                    while !s.load(Ordering::SeqCst) {
                        {
                            let mut ring = r.lock().unwrap();
                            for b in buf.iter_mut() {
                                *b = ring.pop_front().unwrap_or(0);
                            }
                        }
                        array.set_region(env, 0, &buf)?;
                        let written = env
                            .call_method(axon, jni_str!("play"), jni_sig!("([SI)I"), &[(&array).into(), JValue::Int(chunk as i32)])?
                            .i()?;
                        if written < 0 {
                            return Ok(Some("the call was ended on the phone's call screen".to_string()));
                        }
                    }
                    Ok(None)
                })
                .flatten();
                off("speakerOff");
                if let Some(why) = why {
                    let _ = ended_tx.send(why);
                }
            })
            .map_err(|e| Failure::Other(e.to_string()))?;
        Ok(Out { rate: rate as u32, ring, ended, keep: Box::new(Stop(stop)) })
    }

    fn input(&self, _: &str) -> Result<In, Failure> {
        let rate = with_axon(|env, axon| env.call_method(axon, jni_str!("micOn"), jni_sig!("()I"), &[])?.i()).unwrap_or(-1);
        if rate == NO_PERMISSION {
            return Err(Failure::Permission);
        }
        if rate <= 0 {
            return Err(Failure::Other("the phone's microphone did not open".into()));
        }
        let (tx, rx) = mpsc::channel(64);
        let stop = Arc::new(AtomicBool::new(false));
        let s = stop.clone();
        let chunk = rate as usize / 50;
        std::thread::Builder::new()
            .name("axon-microphone".into())
            .spawn(move || {
                with_axon(|env, axon| {
                    let array = env.new_short_array(chunk)?;
                    let mut buf = vec![0i16; chunk];
                    while !s.load(Ordering::SeqCst) {
                        let read = env.call_method(axon, jni_str!("record"), jni_sig!("([S)I"), &[(&array).into()])?.i()?;
                        if read < 0 {
                            break;
                        }
                        let read = (read as usize).min(chunk);
                        array.get_region(env, 0, &mut buf[..read])?;
                        // The plugin is behind: this piece is lost.
                        let _ = tx.try_send(buf[..read].to_vec());
                    }
                    Ok(())
                });
                off("micOff");
            })
            .map_err(|e| Failure::Other(e.to_string()))?;
        Ok(In { rate: rate as u32, rx, keep: Box::new(Stop(stop)) })
    }

    fn devices(&self) -> Result<(Vec<String>, Vec<String>), String> {
        Ok((vec!["phone".into()], vec!["phone".into()]))
    }
}
