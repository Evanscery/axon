//! Sound on the line: noticing that the other side speaks, and the speech service's
//! sound brought to the line's rate.

use earshot::Detector;

/// Samples of the line in one second.
pub const LINE_RATE: usize = 8000;
/// The speech service writes at this rate (what hotaru-call runs on); the line's is made
/// from it by taking every third sample of the filtered sound.
pub const VOICE_RATE: usize = 24000;

pub fn samples(pcm: &[u8]) -> impl Iterator<Item = i16> + '_ {
    pcm.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]))
}

/// What the voice detector noticed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Noticed {
    Started,
    Stopped,
}

/// When speech counts as started or stopped, from the detector's score of each 16 ms.
/// Silero's settings in Pipecat: a score of 0.7 for 0.2 s starts speech, and the same
/// time below it stops it; earshot scores lower, so it is trusted from 0.5.
pub struct Turns {
    pub threshold: f32,
    /// Windows in a row that start or stop speech.
    pub start: u32,
    pub stop: u32,
    speaking: bool,
    run: u32,
}

impl Default for Turns {
    fn default() -> Self {
        Turns { threshold: 0.5, start: 12, stop: 16, speaking: false, run: 0 }
    }
}

impl Turns {
    pub fn step(&mut self, score: f32) -> Option<Noticed> {
        let voiced = score >= self.threshold;
        if voiced == self.speaking {
            self.run = 0;
            return None;
        }
        self.run += 1;
        if self.run < if self.speaking { self.stop } else { self.start } {
            return None;
        }
        self.run = 0;
        self.speaking = voiced;
        Some(if voiced { Noticed::Started } else { Noticed::Stopped })
    }

    pub fn speaking(&self) -> bool {
        self.speaking
    }
}

/// The voice detector on the line's sound. earshot (pure Rust) wants 16 kHz in windows
/// of 256 samples: the line's samples are doubled by drawing a line between them.
pub struct Vad {
    detector: Box<Detector>,
    turns: Turns,
    last: f32,
    window: Vec<f32>,
}

impl Default for Vad {
    fn default() -> Self {
        Vad { detector: Detector::default_boxed(), turns: Turns::default(), last: 0.0, window: Vec::with_capacity(256) }
    }
}

impl Vad {
    /// Sound of the line; what changed, if anything did (the last change wins).
    pub fn feed(&mut self, pcm: &[u8]) -> Option<Noticed> {
        let mut noticed = None;
        for sample in samples(pcm) {
            let now = sample as f32 / 32768.0;
            for value in [(self.last + now) / 2.0, now] {
                self.window.push(value);
                if self.window.len() == 256 {
                    let score = self.detector.predict_f32(&self.window);
                    self.window.clear();
                    if let Some(change) = self.turns.step(score) {
                        noticed = Some(change);
                    }
                }
            }
            self.last = now;
        }
        noticed
    }

    /// The other side is speaking, as far as the detector can tell.
    pub fn speaking(&self) -> bool {
        self.turns.speaking()
    }
}

/// From the speech service's rate to the line's: a low-pass filter below 3.4 kHz (the
/// telephone band), then every third sample. Bytes and samples may arrive cut anywhere.
pub struct Down {
    odd: Option<u8>,
    history: Vec<f32>,
    phase: usize,
}

const TAPS: usize = 47;

fn taps() -> &'static [f32; TAPS] {
    static TAPS_OF: std::sync::OnceLock<[f32; TAPS]> = std::sync::OnceLock::new();
    TAPS_OF.get_or_init(|| {
        // Windowed sinc (Blackman), cut at 3.4 kHz of 24 kHz.
        let cut = 3400.0 / VOICE_RATE as f64;
        let middle = (TAPS - 1) as f64 / 2.0;
        let mut taps = [0f32; TAPS];
        let mut sum = 0.0;
        for (n, tap) in taps.iter_mut().enumerate() {
            let x = n as f64 - middle;
            let sinc = if x == 0.0 { 2.0 * cut } else { (2.0 * std::f64::consts::PI * cut * x).sin() / (std::f64::consts::PI * x) };
            let w = 2.0 * std::f64::consts::PI * n as f64 / (TAPS - 1) as f64;
            let blackman = 0.42 - 0.5 * w.cos() + 0.08 * (2.0 * w).cos();
            let value = sinc * blackman;
            *tap = value as f32;
            sum += value;
        }
        for tap in &mut taps {
            *tap /= sum as f32;
        }
        taps
    })
}

impl Default for Down {
    fn default() -> Self {
        Down { odd: None, history: vec![0.0; TAPS], phase: 0 }
    }
}

impl Down {
    pub fn push(&mut self, bytes: &[u8]) -> Vec<u8> {
        let mut all = Vec::with_capacity(bytes.len() + 1);
        all.extend(self.odd.take());
        all.extend_from_slice(bytes);
        if all.len() % 2 == 1 {
            self.odd = all.pop();
        }
        let taps = taps();
        let mut out = Vec::with_capacity(all.len() / 3 + 2);
        for sample in samples(&all) {
            self.history.rotate_left(1);
            self.history[TAPS - 1] = sample as f32;
            self.phase = (self.phase + 1) % 3;
            if self.phase == 0 {
                let value: f32 = self.history.iter().zip(taps).map(|(s, t)| s * t).sum();
                out.extend_from_slice(&(value.round().clamp(-32768.0, 32767.0) as i16).to_le_bytes());
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f64, rate: usize, seconds: f64) -> Vec<u8> {
        (0..(rate as f64 * seconds) as usize)
            .flat_map(|n| (((2.0 * std::f64::consts::PI * hz * n as f64 / rate as f64).sin() * 10000.0) as i16).to_le_bytes())
            .collect()
    }

    fn loudness(pcm: &[u8]) -> f64 {
        let s: Vec<f64> = samples(pcm).skip(100).map(|v| v as f64).collect();
        (s.iter().map(|v| v * v).sum::<f64>() / s.len() as f64).sqrt()
    }

    #[test]
    fn the_telephone_band_passes_and_what_is_above_it_does_not() {
        let mut down = Down::default();
        let low = down.push(&tone(1000.0, VOICE_RATE, 0.5));
        assert_eq!(low.len(), tone(1000.0, LINE_RATE, 0.5).len());
        assert!(loudness(&low) > 6500.0, "{}", loudness(&low));
        let mut down = Down::default();
        let high = down.push(&tone(6000.0, VOICE_RATE, 0.5));
        assert!(loudness(&high) < 300.0, "{}", loudness(&high));
    }

    #[test]
    fn sound_cut_anywhere_comes_out_the_same() {
        let sound = tone(700.0, VOICE_RATE, 0.2);
        let whole = Down::default().push(&sound);
        let mut down = Down::default();
        let mut pieces = Vec::new();
        for chunk in sound.chunks(333) {
            pieces.extend(down.push(chunk));
        }
        assert_eq!(whole, pieces);
    }

    #[test]
    fn speech_starts_and_stops_only_after_a_run_of_windows() {
        let mut turns = Turns::default();
        let mut seen = Vec::new();
        let scores = [0.9; 5].into_iter().chain([0.1; 3]).chain([0.9; 12]).chain([0.2; 15]).chain([0.9]).chain([0.2; 16]);
        for score in scores {
            if let Some(n) = turns.step(score) {
                seen.push(n);
            }
        }
        assert_eq!(seen, vec![Noticed::Started, Noticed::Stopped]);
    }

    #[test]
    fn silence_is_not_speech() {
        let mut vad = Vad::default();
        for _ in 0..100 {
            assert_eq!(vad.feed(&[0u8; 320]), None);
        }
    }
}
