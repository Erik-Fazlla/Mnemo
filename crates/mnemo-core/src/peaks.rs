//! Loudness points for drawing a memo's waveform: `n` values 0–255, one per equal slice of the audio.

use crate::resample::auto_gain_factor;

/// `n` loudness points (0–255) for `samples` (16 kHz mono f32). Quiet recordings are levelled
/// with the same auto-gain used before transcription, and a square-root curve keeps soft
/// speech visible. Always returns exactly `n` values.
pub fn peaks(samples: &[f32], n: usize) -> Vec<u8> {
    if samples.is_empty() || n == 0 {
        return vec![0; n];
    }
    let gain = auto_gain_factor(samples);
    let len = samples.len();
    (0..n)
        .map(|i| {
            let start = i * len / n;
            if start >= len {
                return 0;
            }
            let end = (((i + 1) * len) / n).max(start + 1).min(len);
            let peak = samples[start..end].iter().fold(0f32, |m, x| m.max(x.abs()));
            ((peak * gain).min(1.0).sqrt() * 255.0).round() as u8
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_is_all_zero() {
        assert_eq!(peaks(&vec![0.0; 16_000], 64), vec![0u8; 64]);
    }

    #[test]
    fn empty_audio_gives_n_zeros() {
        assert_eq!(peaks(&[], 8), vec![0u8; 8]);
    }

    #[test]
    fn loud_slice_is_high_and_quiet_slice_low() {
        let mut s = vec![0.001f32; 16_000];
        for x in &mut s[8_000..] {
            *x = 0.5;
        }
        let p = peaks(&s, 2);
        assert!(p[1] > 170, "loud half {}", p[1]);
        assert!(p[0] < 60, "quiet half {}", p[0]);
    }

    #[test]
    fn shorter_than_n_still_returns_n() {
        let p = peaks(&[0.5, -0.5, 0.25], 64);
        assert_eq!(p.len(), 64);
        assert!(p.iter().any(|&v| v > 0));
    }

    #[test]
    fn quiet_recording_is_levelled_up() {
        // -40 dBFS speech-like level must still draw visible bars.
        let s: Vec<f32> = (0..16_000).map(|i| 0.01 * ((i as f32) * 0.05).sin()).collect();
        let p = peaks(&s, 16);
        assert!(p.iter().all(|&v| v > 80), "{p:?}");
    }
}
