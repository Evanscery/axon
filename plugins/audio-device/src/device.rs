//! The sound system of desktops, through cpal. A cpal stream may not leave the thread
//! that made it, so each speaker and microphone lives on a thread of its own until the
//! plugin drops its handle.

use crate::sound::{Failure, In, Out, Sound};
use axon_contracts::call::Call;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Device, FromSample, Sample, SampleFormat, SizedSample, Stream, StreamConfig};
use std::collections::VecDeque;
use std::sync::{mpsc as std_mpsc, Arc, Mutex};
use tokio::sync::{mpsc, oneshot};

pub struct Cpal;

fn name_of(device: &Device) -> Option<String> {
    device.description().ok().map(|d| d.name().to_string())
}

/// The device of that name, or the default one.
fn pick(devices: Option<Vec<Device>>, default: Option<Device>, name: &str) -> Result<Device, String> {
    if !name.is_empty() {
        let named = devices.into_iter().flatten().find(|d| name_of(d).as_deref() == Some(name));
        if let Some(device) = named {
            return Ok(device);
        }
        tracing::warn!("no sound device named {name:?}; the default one is used");
    }
    default.ok_or_else(|| "no device".to_string())
}

/// Runs `make` on a thread of its own and keeps what it made alive there until the
/// returned stopper is dropped.
fn on_own_thread<T: Send + 'static>(
    what: &str,
    make: impl FnOnce() -> Result<(Stream, T), String> + Send + 'static,
) -> Result<(T, Box<dyn Send>), String> {
    let (ready_tx, ready_rx) = std_mpsc::channel();
    let (stop_tx, stop_rx) = std_mpsc::channel::<()>();
    std::thread::Builder::new()
        .name(format!("axon-{what}"))
        .spawn(move || match make() {
            Ok((stream, made)) => {
                let _ = ready_tx.send(Ok(made));
                // Until the handle is dropped.
                let _ = stop_rx.recv();
                drop(stream);
            }
            Err(e) => {
                let _ = ready_tx.send(Err(e));
            }
        })
        .map_err(|e| e.to_string())?;
    let made = ready_rx.recv().map_err(|_| format!("the {what} stopped"))??;
    Ok((made, Box::new(stop_tx)))
}

fn speaker<T>(
    device: &Device,
    config: StreamConfig,
    ring: Arc<Mutex<VecDeque<i16>>>,
    ended: oneshot::Sender<String>,
) -> Result<Stream, String>
where
    T: SizedSample + FromSample<i16>,
{
    let channels = usize::from(config.channels.max(1));
    let mut ended = Some(ended);
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _| {
                let mut ring = ring.lock().unwrap();
                for frame in data.chunks_mut(channels) {
                    let sample = T::from_sample(ring.pop_front().unwrap_or(0));
                    frame.fill(sample);
                }
            },
            move |e| {
                tracing::warn!("speaker: {e}");
                if let Some(ended) = ended.take() {
                    let _ = ended.send(e.to_string());
                }
            },
            None,
        )
        .map_err(|e| e.to_string())
}

fn microphone<T>(device: &Device, config: StreamConfig, tx: mpsc::Sender<Vec<i16>>) -> Result<Stream, String>
where
    T: SizedSample,
    i16: FromSample<T>,
{
    let channels = usize::from(config.channels.max(1));
    device
        .build_input_stream(
            config,
            move |data: &[T], _| {
                let mono: Vec<i16> = data.chunks(channels).map(|frame| i16::from_sample(frame[0])).collect();
                // The plugin is behind: this piece is lost.
                let _ = tx.try_send(mono);
            },
            |e| tracing::warn!("microphone: {e}"),
            None,
        )
        .map_err(|e| e.to_string())
}

impl Sound for Cpal {
    fn output(&self, name: &str, _: &Call) -> Result<Out, Failure> {
        let ring = Arc::new(Mutex::new(VecDeque::new()));
        let (ended_tx, ended) = oneshot::channel();
        let (r, name) = (ring.clone(), name.to_string());
        let (rate, keep) = on_own_thread("speaker", move || {
            let host = cpal::default_host();
            let all = host.output_devices().ok().map(|d| d.collect());
            let device = pick(all, host.default_output_device(), &name)?;
            let supported = device.default_output_config().map_err(|e| e.to_string())?;
            let config = supported.config();
            let stream = match supported.sample_format() {
                SampleFormat::F32 => speaker::<f32>(&device, config, r, ended_tx),
                SampleFormat::I16 => speaker::<i16>(&device, config, r, ended_tx),
                SampleFormat::I32 => speaker::<i32>(&device, config, r, ended_tx),
                SampleFormat::U16 => speaker::<u16>(&device, config, r, ended_tx),
                other => Err(format!("the speaker wants {other} samples")),
            }?;
            stream.play().map_err(|e| e.to_string())?;
            Ok((stream, supported.sample_rate()))
        })?;
        Ok(Out { rate, ring, ended, keep })
    }

    fn input(&self, name: &str) -> Result<In, Failure> {
        let (tx, rx) = mpsc::channel(64);
        let name = name.to_string();
        let (rate, keep) = on_own_thread("microphone", move || {
            let host = cpal::default_host();
            let all = host.input_devices().ok().map(|d| d.collect());
            let device = pick(all, host.default_input_device(), &name)?;
            let supported = device.default_input_config().map_err(|e| e.to_string())?;
            let config = supported.config();
            let stream = match supported.sample_format() {
                SampleFormat::F32 => microphone::<f32>(&device, config, tx),
                SampleFormat::I16 => microphone::<i16>(&device, config, tx),
                SampleFormat::I32 => microphone::<i32>(&device, config, tx),
                SampleFormat::U16 => microphone::<u16>(&device, config, tx),
                other => Err(format!("the microphone gives {other} samples")),
            }?;
            stream.play().map_err(|e| e.to_string())?;
            Ok((stream, supported.sample_rate()))
        })?;
        Ok(In { rate, rx, keep })
    }

    fn devices(&self) -> Result<(Vec<String>, Vec<String>), String> {
        let host = cpal::default_host();
        let names = |devices: Option<Vec<Device>>| devices.into_iter().flatten().filter_map(|d| name_of(&d)).collect();
        let outputs = names(host.output_devices().ok().map(|d| d.collect()));
        let inputs = names(host.input_devices().ok().map(|d| d.collect()));
        Ok((outputs, inputs))
    }
}
