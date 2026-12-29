//! Pure helpers for voice-note waveforms.

/// Unpacks TDLib's waveform (5-bit samples, packed LSB first) into `0..=31`
/// amplitudes.
pub(crate) fn decode_waveform(data: &[u8]) -> Vec<u8> {
    let sample_count = data.len() * 8 / 5;

    (0..sample_count)
        .map(|i| {
            let bit = i * 5;
            let byte = bit / 8;
            let shift = bit % 8;
            let mut value = u16::from(data[byte]) >> shift;
            if shift > 3 && byte + 1 < data.len() {
                value |= u16::from(data[byte + 1]) << (8 - shift);
            }
            (value & 0x1f) as u8
        })
        .collect()
}

/// Resamples `samples` to exactly `bars` values, taking the peak of each
/// bucket when shrinking and repeating samples when stretching (the same
/// nearest-bucket walk as Android's `SeekBarWaveform`). Empty input or zero
/// bars give an empty result.
pub(crate) fn resample_waveform(samples: &[u8], bars: usize) -> Vec<u8> {
    if samples.is_empty() || bars == 0 {
        return Vec::new();
    }
    let n = samples.len();
    (0..bars)
        .map(|bar| {
            let start = bar * n / bars;
            let end = ((bar + 1) * n / bars).clamp(start + 1, n);
            samples[start..end].iter().copied().max().unwrap_or(0)
        })
        .collect()
}

/// How many bars of `bar_width` separated by `gap` fit into `width` pixels.
pub(crate) fn bar_count(width: f64, bar_width: f64, gap: f64) -> usize {
    if !width.is_finite() || width <= 0.0 || bar_width <= 0.0 {
        return 0;
    }
    ((width + gap) / (bar_width + gap)).floor().max(0.0) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_five_bit_samples() {
        // Samples 1, 2, 3 packed LSB first: 00001 00010 00011 -> bits
        // 1000 0|010 00|11 000 ...
        let packed = [0b0100_0001, 0b0000_1100];
        assert_eq!(decode_waveform(&packed), vec![1, 2, 3]);
        assert!(decode_waveform(&[]).is_empty());
        // All bits set: every sample is the maximum.
        assert_eq!(decode_waveform(&[0xff; 5]), vec![31; 8]);
    }

    #[test]
    fn resampling_keeps_peaks_when_shrinking() {
        let samples = [1, 9, 2, 3, 31, 0];
        assert_eq!(resample_waveform(&samples, 3), vec![9, 3, 31]);
        assert_eq!(resample_waveform(&samples, 6), samples.to_vec());
        assert_eq!(resample_waveform(&samples, 1), vec![31]);
    }

    #[test]
    fn resampling_repeats_samples_when_stretching() {
        assert_eq!(resample_waveform(&[4, 8], 4), vec![4, 4, 8, 8]);
        assert_eq!(resample_waveform(&[7], 3), vec![7, 7, 7]);
    }

    #[test]
    fn resampling_degenerate_inputs() {
        assert!(resample_waveform(&[], 10).is_empty());
        assert!(resample_waveform(&[1, 2], 0).is_empty());
    }

    #[test]
    fn bar_counts() {
        assert_eq!(bar_count(0.0, 2.0, 1.0), 0);
        assert_eq!(bar_count(2.0, 2.0, 1.0), 1);
        assert_eq!(bar_count(5.0, 2.0, 1.0), 2);
        assert_eq!(bar_count(120.0, 2.0, 1.0), 40);
        assert_eq!(bar_count(-4.0, 2.0, 1.0), 0);
    }
}
