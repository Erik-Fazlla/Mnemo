//! Streaming conversion of microphone audio (any rate, any channel count) to 16 kHz mono,
//! the format Whisper expects. Speech-grade quality: two cascaded biquad low-pass filters
//! (anti-aliasing) followed by linear interpolation.

pub const TARGET_HZ: u32 = 16_000;

#[derive(Debug, Clone, Copy, Default)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl Biquad {
    /// RBJ cookbook low-pass.
    fn low_pass(sample_hz: f32, cutoff_hz: f32) -> Self {
        let w0 = 2.0 * std::f32::consts::PI * cutoff_hz / sample_hz;
        let alpha = w0.sin() / (2.0 * std::f32::consts::FRAC_1_SQRT_2);
        let cos = w0.cos();
        let a0 = 1.0 + alpha;
        Self {
            b0: (1.0 - cos) / 2.0 / a0,
            b1: (1.0 - cos) / a0,
            b2: (1.0 - cos) / 2.0 / a0,
            a1: -2.0 * cos / a0,
            a2: (1.0 - alpha) / a0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    fn process(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
}

pub struct Resampler {
    channels: usize,
    step: f64,
    filters: Option<[Biquad; 2]>,
    pending: Vec<f32>,
    pos: f64,
}

impl Resampler {
    pub fn new(input_hz: u32, channels: u16) -> Self {
        assert!(input_hz > 0 && channels > 0);
        let filters = (input_hz > TARGET_HZ).then(|| {
            let cutoff = 0.45 * TARGET_HZ as f32; // 7.2 kHz, below the 8 kHz Nyquist limit
            [Biquad::low_pass(input_hz as f32, cutoff), Biquad::low_pass(input_hz as f32, cutoff)]
        });
        Self {
            channels: channels as usize,
            step: input_hz as f64 / TARGET_HZ as f64,
            filters,
            pending: Vec::new(),
            pos: 0.0,
        }
    }

    /// Feed interleaved samples in -1.0..=1.0; returns 16 kHz mono samples ready so far.
    pub fn process(&mut self, interleaved: &[f32]) -> Vec<f32> {
        for frame in interleaved.chunks(self.channels) {
            let mut m = frame.iter().sum::<f32>() / frame.len() as f32;
            if let Some(f) = self.filters.as_mut() {
                let first = f[0].process(m);
                m = f[1].process(first);
            }
            self.pending.push(m);
        }
        let mut out = Vec::with_capacity((self.pending.len() as f64 / self.step) as usize + 1);
        while self.pos + 1.0 < self.pending.len() as f64 {
            let i = self.pos as usize;
            let frac = (self.pos - i as f64) as f32;
            out.push(self.pending[i] * (1.0 - frac) + self.pending[i + 1] * frac);
            self.pos += self.step;
        }
        let consumed = (self.pos as usize).min(self.pending.len());
        self.pending.drain(..consumed);
        self.pos -= consumed as f64;
        out
    }
}

pub fn to_i16(samples: &[f32]) -> Vec<i16> {
    samples.iter().map(|s| (s.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16).collect()
}

/// Root-mean-square level of a block, 0.0..=1.0, for the recording overlay's meter.
pub fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
}

/// Loudest RMS over consecutive windows of `window` samples. A long clip with a few seconds
/// of quiet speech still scores as speech, unlike a whole-clip average.
pub fn max_window_rms(samples: &[f32], window: usize) -> f32 {
    samples.chunks(window.max(1)).map(rms).fold(0.0, f32::max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windowed_rms_finds_short_quiet_speech_in_long_silence() {
        let mut clip = vec![0.0f32; 16_000 * 60];
        for (i, s) in clip[16_000..16_000 * 3].iter_mut().enumerate() {
            *s = 0.02 * (i as f32 * 0.05).sin();
        }
        assert!(rms(&clip) < 0.004, "whole-clip average looks silent");
        assert!(max_window_rms(&clip, 1600) > 0.01, "windowed view sees the speech");
        assert_eq!(max_window_rms(&[], 1600), 0.0);
    }

    fn sine(hz: f32, rate: u32, secs: f32, channels: usize) -> Vec<f32> {
        let n = (rate as f32 * secs) as usize;
        (0..n)
            .flat_map(|i| {
                let v = (2.0 * std::f32::consts::PI * hz * i as f32 / rate as f32).sin() * 0.5;
                std::iter::repeat(v).take(channels)
            })
            .collect()
    }

    fn zero_crossings(s: &[f32]) -> usize {
        s.windows(2).filter(|w| (w[0] < 0.0) != (w[1] < 0.0)).count()
    }

    fn run_chunked(r: &mut Resampler, input: &[f32], chunk: usize) -> Vec<f32> {
        input.chunks(chunk).flat_map(|c| r.process(c)).collect()
    }

    #[test]
    fn downsamples_48k_stereo_keeping_pitch_and_length() {
        let input = sine(440.0, 48_000, 1.0, 2);
        let mut r = Resampler::new(48_000, 2);
        let out = run_chunked(&mut r, &input, 960);
        assert!((out.len() as i64 - 16_000).abs() <= 2, "len {}", out.len());
        let zc = zero_crossings(&out[1000..]);
        let expected = 2.0 * 440.0 * (out.len() - 1000) as f32 / 16_000.0;
        assert!((zc as f32 - expected).abs() < 6.0, "zc {zc} vs {expected}");
    }

    #[test]
    fn handles_non_integer_ratio_44100() {
        let input = sine(300.0, 44_100, 2.0, 1);
        let mut r = Resampler::new(44_100, 1);
        let out = run_chunked(&mut r, &input, 441);
        assert!((out.len() as i64 - 32_000).abs() <= 2, "len {}", out.len());
    }

    #[test]
    fn chunk_size_does_not_change_output() {
        let input = sine(500.0, 48_000, 0.5, 1);
        let a = run_chunked(&mut Resampler::new(48_000, 1), &input, 7);
        let b = run_chunked(&mut Resampler::new(48_000, 1), &input, 4800);
        assert_eq!(a.len(), b.len());
        assert!(a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-5));
    }

    #[test]
    fn removes_frequencies_above_nyquist() {
        let input = sine(12_000.0, 48_000, 1.0, 1); // would alias to 4 kHz
        let out = run_chunked(&mut Resampler::new(48_000, 1), &input, 480);
        assert!(rms(&out[2000..]) < 0.05, "rms {}", rms(&out[2000..]));
    }

    #[test]
    fn passes_16k_mono_through() {
        let input = sine(200.0, 16_000, 0.25, 1);
        let out = run_chunked(&mut Resampler::new(16_000, 1), &input, 100);
        assert!((out.len() as i64 - input.len() as i64).abs() <= 1);
        assert!(out.iter().zip(&input).all(|(a, b)| (a - b).abs() < 1e-6));
    }

    #[test]
    fn converts_and_clamps_to_i16() {
        assert_eq!(to_i16(&[0.0, 1.0, -1.0, 2.0]), vec![0, 32767, -32767, 32767]);
    }
}
