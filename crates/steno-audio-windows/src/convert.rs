//! What WASAPI delivers, turned into what the pipelines take: 16 kHz mono `f32`.
//!
//! The sidecar asks WASAPI for exactly that format with automatic conversion
//! (`AUTOCONVERTPCM`): the conversion here is then a plain copy. When a client refuses it, the
//! stream is opened in the device's own mix format and converted here: integer or float samples,
//! channels averaged, then resampled with a streaming linear interpolation (a moving average
//! first when the rate goes down, against aliasing). The state carries over from one packet to
//! the next, so a stream cut into packets sounds the same as in one piece.

use std::collections::VecDeque;

/// Rate of everything the pipelines receive.
pub const TARGET_RATE: u32 = 16_000;

/// How one sample is stored in a packet (little-endian, as on every Windows machine).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleFormat {
    F32,
    I16,
    /// 32-bit integer containers, 24-bit samples included (left-justified).
    I32,
}

impl SampleFormat {
    pub fn bytes(self) -> usize {
        match self {
            SampleFormat::F32 | SampleFormat::I32 => 4,
            SampleFormat::I16 => 2,
        }
    }
}

/// Packets of one stream → 16 kHz mono.
#[derive(Debug)]
pub struct Converter {
    format: SampleFormat,
    channels: usize,
    resampler: Resampler,
}

impl Converter {
    /// `None` for a format this converter cannot read (no channel, zero rate).
    pub fn new(format: SampleFormat, channels: u16, rate: u32) -> Option<Converter> {
        (channels > 0 && rate > 0).then(|| Converter {
            format,
            channels: usize::from(channels),
            resampler: Resampler::new(rate, TARGET_RATE),
        })
    }

    /// Bytes per frame (all channels of one instant).
    pub fn frame_bytes(&self) -> usize {
        self.format.bytes() * self.channels
    }

    /// Converts whole frames; a trailing partial frame, which WASAPI never sends, is ignored.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<f32> {
        let frame = self.frame_bytes();
        let width = self.format.bytes();
        let mono: Vec<f32> = bytes
            .chunks_exact(frame)
            .map(|f| {
                let sum: f32 = f.chunks_exact(width).map(|s| sample(self.format, s)).sum();
                sum / self.channels as f32
            })
            .collect();
        self.resampler.push(&mono)
    }
}

fn sample(format: SampleFormat, b: &[u8]) -> f32 {
    match (format, b) {
        (SampleFormat::F32, [a, b, c, d]) => f32::from_le_bytes([*a, *b, *c, *d]),
        (SampleFormat::I16, [a, b]) => f32::from(i16::from_le_bytes([*a, *b])) / 32_768.0,
        (SampleFormat::I32, [a, b, c, d]) => i32::from_le_bytes([*a, *b, *c, *d]) as f32 / 2_147_483_648.0,
        _ => 0.0,
    }
}

/// Streaming sample rate conversion of a mono signal.
#[derive(Debug)]
pub struct Resampler {
    /// Input samples per output sample.
    step: f64,
    /// Moving average width, 1 when the rate does not go down.
    width: usize,
    /// The last `width` input samples (summed again for each sample: a running sum would drift
    /// over a meeting of several hours).
    window: VecDeque<f32>,
    /// Smoothed input not yet interpolated past.
    pending: Vec<f32>,
    /// Position of the next output sample in `pending`.
    pos: f64,
}

impl Resampler {
    pub fn new(from: u32, to: u32) -> Resampler {
        let step = f64::from(from) / f64::from(to.max(1));
        let width = if step > 1.0 { steno_audio_common::resample::samples(step.round()).max(1) } else { 1 };
        Resampler { step, width, window: VecDeque::new(), pending: Vec::new(), pos: 0.0 }
    }

    fn passthrough(&self) -> bool {
        (self.step - 1.0).abs() < 1e-9
    }

    pub fn push(&mut self, input: &[f32]) -> Vec<f32> {
        if self.passthrough() {
            return input.to_vec();
        }
        for &x in input {
            self.window.push_back(x);
            if self.window.len() > self.width {
                self.window.pop_front();
            }
            self.pending.push(self.window.iter().sum::<f32>() / self.window.len() as f32);
        }
        let mut out = Vec::with_capacity(steno_audio_common::resample::samples(self.pending.len() as f64 / self.step) + 1);
        // Interpolates between `pending[i]` and `pending[i + 1]`: the last sample waits for its
        // successor, in the next packet.
        while self.pos + 1.0 < self.pending.len() as f64 {
            let i = steno_audio_common::resample::samples(self.pos);
            #[expect(clippy::cast_possible_truncation, reason = "a fraction between 0 and 1, interpolated with f32 samples")]
            let frac = (self.pos - i as f64) as f32;
            let (a, b) = (self.pending[i], self.pending[i + 1]);
            out.push(a + (b - a) * frac);
            self.pos += self.step;
        }
        let consumed = steno_audio_common::resample::samples(self.pos).min(self.pending.len());
        self.pending.drain(..consumed);
        self.pos -= consumed as f64;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f32_bytes(samples: &[f32]) -> Vec<u8> {
        samples.iter().flat_map(|s| s.to_le_bytes()).collect()
    }

    #[test]
    fn sixteen_khz_mono_float_is_copied_as_is() {
        let mut c = Converter::new(SampleFormat::F32, 1, 16_000).unwrap();
        let input = [0.5, -0.25, 0.0, 1.0];
        assert_eq!(c.push(&f32_bytes(&input)), input);
    }

    #[test]
    fn channels_are_averaged_and_integers_scaled() {
        let mut c = Converter::new(SampleFormat::F32, 2, 16_000).unwrap();
        assert_eq!(c.push(&f32_bytes(&[0.5, 0.25, -1.0, 1.0])), [0.375, 0.0]);
        let mut c = Converter::new(SampleFormat::I16, 2, 16_000).unwrap();
        let bytes: Vec<u8> = [16_384i16, 16_384, -32_768, 0].iter().flat_map(|s| s.to_le_bytes()).collect();
        assert_eq!(c.push(&bytes), [0.5, -0.5]);
        let mut c = Converter::new(SampleFormat::I32, 1, 16_000).unwrap();
        assert_eq!(c.push(&i32::MIN.to_le_bytes()), [-1.0]);
        // A partial frame (never sent by WASAPI) is ignored rather than misread.
        let mut c = Converter::new(SampleFormat::F32, 2, 16_000).unwrap();
        assert_eq!(c.push(&f32_bytes(&[0.5, 0.5, 0.25])), [0.5]);
        assert!(Converter::new(SampleFormat::F32, 0, 16_000).is_none());
        assert!(Converter::new(SampleFormat::F32, 2, 0).is_none());
    }

    #[expect(clippy::cast_possible_truncation, reason = "a sample within ±0.5, as f32")]
    fn sine(rate: u32, freq: f64, seconds: f64) -> Vec<f32> {
        let n = steno_audio_common::resample::samples(f64::from(rate) * seconds);
        (0..n).map(|i| (0.5 * (2.0 * std::f64::consts::PI * freq * i as f64 / f64::from(rate)).sin()) as f32).collect()
    }

    #[test]
    fn forty_eight_khz_stereo_becomes_sixteen_khz_mono_whatever_the_packet_size() {
        let left = sine(48_000, 440.0, 1.0);
        let stereo: Vec<f32> = left.iter().flat_map(|s| [*s, *s]).collect();
        let bytes = f32_bytes(&stereo);

        let mut whole = Converter::new(SampleFormat::F32, 2, 48_000).unwrap();
        let one_piece = whole.push(&bytes);
        // One second in, one second out (the last input sample waits for the next packet).
        assert!((15_998..=16_000).contains(&one_piece.len()), "{}", one_piece.len());

        // WASAPI packets of 10 ms (480 frames of 8 bytes), then odd sizes.
        for packet in [480 * 8, 7 * 8, 1_001 * 8] {
            let mut c = Converter::new(SampleFormat::F32, 2, 48_000).unwrap();
            let pieces: Vec<f32> = bytes.chunks(packet).flat_map(|p| c.push(p)).collect();
            assert_eq!(pieces.len(), one_piece.len(), "packet {packet}");
            let worst = pieces.iter().zip(&one_piece).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
            assert!(worst < 1e-5, "packet {packet}: {worst}");
        }
        // A 440 Hz tone keeps its level through the anti-aliasing average.
        let peak = one_piece[1_000..].iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!((0.45..=0.5).contains(&peak), "{peak}");
    }

    #[test]
    fn a_lower_rate_is_brought_up_to_sixteen_khz() {
        let mut c = Converter::new(SampleFormat::F32, 1, 8_000).unwrap();
        let out = c.push(&f32_bytes(&sine(8_000, 200.0, 0.5)));
        assert!((7_996..=8_000).contains(&out.len()), "{}", out.len());
        let mut c = Converter::new(SampleFormat::F32, 1, 44_100).unwrap();
        let out = c.push(&f32_bytes(&sine(44_100, 200.0, 1.0)));
        assert!((15_998..=16_000).contains(&out.len()), "{}", out.len());
    }
}
