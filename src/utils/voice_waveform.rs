//! Voice-note waveform, bit-compatible with the official clients.
//!
//! [`pack_waveform`] is a port of `MediaController.getWaveform2` (Android,
//! `TMessagesProj/jni/audio.c`): 100 peaks, 5 bits each, packed LSB-first into
//! 63 bytes (`100 * 5 / 8 + 1`). [`RecordSamples`] is the 1024-slot running decimation Android's
//! recorder keeps while PCM arrives (`MediaController.recordSamples`), so the
//! whole recording never has to stay in memory.

/// Number of peaks in a packed waveform.
pub(crate) const WAVEFORM_SAMPLES: usize = 100;
/// The reference clients never normalize against a peak quieter than this.
const MIN_PEAK: u16 = 2500;

/// The 100 normalized 5-bit values (0..=31) for `samples`.
pub(crate) fn waveform_values(samples: &[i16]) -> [u8; WAVEFORM_SAMPLES] {
    let mut peaks = [0u16; WAVEFORM_SAMPLES];
    let sample_rate = (samples.len() / WAVEFORM_SAMPLES).max(1);
    let mut peak_sample = 0u16;
    let mut index = 0;

    for (sample_index, sample) in samples.iter().enumerate() {
        let sample = sample.unsigned_abs();
        if sample > peak_sample {
            peak_sample = sample;
        }
        if sample_index % sample_rate == 0 {
            if index < WAVEFORM_SAMPLES {
                peaks[index] = peak_sample;
                index += 1;
            }
            peak_sample = 0;
        }
    }

    let sum: i64 = peaks.iter().map(|peak| i64::from(*peak)).sum();
    // Single-precision on purpose: the reference computes `sum * 1.8f / 100`.
    let peak = ((sum as f32 * 1.8f32 / WAVEFORM_SAMPLES as f32) as u16).max(MIN_PEAK);

    let mut values = [0u8; WAVEFORM_SAMPLES];
    for (value, sample) in values.iter_mut().zip(peaks) {
        let sample = sample.min(peak);
        *value = (i32::from(sample) * 31 / i32::from(peak)).min(31) as u8;
    }
    values
}

/// Packs 5-bit values LSB-first, as `set_bits` in `audio.c` does.
pub(crate) fn pack_5bit(values: &[u8]) -> Vec<u8> {
    let length = values.len() * 5 / 8 + 1;
    // One spare byte: a value may straddle the last byte boundary.
    let mut bytes = vec![0u8; length + 1];
    for (index, value) in values.iter().enumerate() {
        let bit_offset = index * 5;
        let bits = u16::from(value & 31) << (bit_offset % 8);
        bytes[bit_offset / 8] |= bits as u8;
        bytes[bit_offset / 8 + 1] |= (bits >> 8) as u8;
    }
    bytes.truncate(length);
    bytes
}

/// The waveform to put into `inputVoiceNote.waveform` (before base64).
pub(crate) fn pack_waveform(samples: &[i16]) -> Vec<u8> {
    pack_5bit(&waveform_values(samples))
}

/// `inputVoiceNote.waveform` is a TL `bytes` field, which TDLib's JSON
/// interface carries as base64.
pub(crate) fn waveform_base64(samples: &[i16]) -> String {
    gtk::glib::base64_encode(&pack_waveform(samples)).into()
}

/// Running 1024-slot decimation of a recording of unknown length.
///
/// Each chunk first squeezes what is already stored into the share of the
/// buffer the old samples deserve, then fills the rest from the new chunk.
#[derive(Debug, Clone)]
pub(crate) struct RecordSamples {
    samples: [i16; Self::LEN],
    count: u64,
}

impl Default for RecordSamples {
    fn default() -> Self {
        Self {
            samples: [0; Self::LEN],
            count: 0,
        }
    }
}

impl RecordSamples {
    pub(crate) const LEN: usize = 1024;

    pub(crate) fn push(&mut self, chunk: &[i16]) {
        if chunk.is_empty() {
            return;
        }
        let new_count = self.count + chunk.len() as u64;
        let current_part = ((self.count as f64 / new_count as f64) * Self::LEN as f64) as usize;
        let new_part = Self::LEN - current_part;

        if current_part != 0 {
            let step = Self::LEN as f32 / current_part as f32;
            let mut current = 0f32;
            for slot in 0..current_part {
                self.samples[slot] = self.samples[current as usize];
                current += step;
            }
        }

        let mut slot = current_part;
        let mut next = 0f32;
        let step = chunk.len() as f32 / new_part as f32;
        for (index, sample) in chunk.iter().enumerate() {
            if index == next as usize && slot < Self::LEN {
                self.samples[slot] = *sample;
                next += step;
                slot += 1;
            }
        }
        self.count = new_count;
    }

    /// Total number of PCM samples fed so far.
    pub(crate) fn count(&self) -> u64 {
        self.count
    }

    pub(crate) fn samples(&self) -> &[i16] {
        &self.samples
    }
}

/// Peak of `chunk` as 0.0..=1.0, for the live level meter.
pub(crate) fn chunk_level(chunk: &[i16]) -> f32 {
    let peak = chunk.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
    f32::from(peak) / 32768.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_packs_to_zero_bytes() {
        assert_eq!(pack_waveform(&[]), vec![0u8; 63]);
        assert_eq!(pack_waveform(&[0; 4800]), vec![0u8; 63]);
    }

    #[test]
    fn constant_signal_hand_computed() {
        // 100 samples of 2500: every peak is 2500, sum = 250000,
        // normalization peak = 250000 * 1.8 / 100 = 4500,
        // value = 2500 * 31 / 4500 = 17 = 0b10001 for all 100 slots.
        let values = waveform_values(&[2500; 100]);
        assert!(values.iter().all(|v| *v == 17));

        // 0b10001 repeated LSB-first has a period of 8 values = 5 bytes:
        // 0x31 0xC6 0x18 0x63 0x8C. 100 values = 12 periods + 4 values, the
        // last byte holding only the top four bits of value 99.
        let mut expected = Vec::new();
        for _ in 0..12 {
            expected.extend_from_slice(&[0x31, 0xC6, 0x18, 0x63, 0x8C]);
        }
        expected.extend_from_slice(&[0x31, 0xC6, 0x08]);
        assert_eq!(pack_waveform(&[2500; 100]), expected);
    }

    #[test]
    fn quiet_signal_uses_the_peak_floor() {
        // 200 samples → one peak per 2 samples, taken at even indices:
        // peaks[0] = |s0|, peaks[k] = max(|s[2k-1]|, |s[2k]|).
        let mut samples = [0i16; 200];
        samples[0] = i16::MIN; // |−32768| = 32768 must not overflow
        samples[3] = 1250; // lands in peaks[2]
        // sum = 34018 → 34018 * 1.8 / 100 = 612 < 2500, so peak = 2500.
        // peaks[0] clamps to 2500 → 31; peaks[2] = 1250 * 31 / 2500 = 15.
        let values = waveform_values(&samples);
        assert_eq!(values[0], 31);
        assert_eq!(values[1], 0);
        assert_eq!(values[2], 15);
        assert!(values[3..].iter().all(|v| *v == 0));

        // 31 in bits 0..5 → 0x1F; 15 in bits 10..15 → byte 1, shifted by 2.
        let packed = pack_waveform(&samples);
        assert_eq!(packed[0], 0x1F);
        assert_eq!(packed[1], 0x3C);
        assert!(packed[2..].iter().all(|b| *b == 0));
        assert_eq!(packed.len(), 63);
    }

    #[test]
    fn loud_slots_saturate_at_31() {
        // One loud sample among quiet ones: sum = 30000 + 99 * 1000 = 129000,
        // peak = 2322 → floor 2500. Loud clamps to 31, quiet = 1000*31/2500 = 12.
        let mut samples = [1000i16; 100];
        samples[50] = 30000;
        let values = waveform_values(&samples);
        assert_eq!(values[50], 31);
        assert_eq!(values[0], 12);
        assert_eq!(values[99], 12);
    }

    #[test]
    fn pack_5bit_straddles_byte_boundaries() {
        // 31, 0, 31 → bits 0..5 and 10..15 set: 0b0001_1111, 0b0111_1100.
        assert_eq!(pack_5bit(&[31, 0, 31]), vec![0x1F, 0x7C]);
        // A second value of 31 occupies bits 5..10.
        assert_eq!(pack_5bit(&[0, 31]), vec![0xE0, 0x03]);
    }

    #[test]
    fn record_samples_first_chunk_is_evenly_decimated() {
        let chunk: Vec<i16> = (0..2048).collect();
        let mut record = RecordSamples::default();
        record.push(&chunk);
        assert_eq!(record.count(), 2048);
        // step = 2048 / 1024 = 2 → slot k holds sample 2k.
        assert_eq!(record.samples()[0], 0);
        assert_eq!(record.samples()[1], 2);
        assert_eq!(record.samples()[1023], 2046);
    }

    #[test]
    fn record_samples_second_chunk_halves_the_first() {
        let chunk: Vec<i16> = (0..2048).collect();
        let mut record = RecordSamples::default();
        record.push(&chunk);
        let second: Vec<i16> = (10000..12048).collect();
        record.push(&second);
        assert_eq!(record.count(), 4096);
        // Old half: slot a takes old slot 2a = sample 4a.
        assert_eq!(record.samples()[0], 0);
        assert_eq!(record.samples()[1], 4);
        assert_eq!(record.samples()[511], 2044);
        // New half: step = 2048 / 512 = 4 → slot 512 + j holds second[4j].
        assert_eq!(record.samples()[512], 10000);
        assert_eq!(record.samples()[513], 10004);
        assert_eq!(record.samples()[1023], 10000 + 4 * 511);
    }

    #[test]
    fn chunk_level_is_normalized_peak() {
        assert_eq!(chunk_level(&[]), 0.0);
        assert_eq!(chunk_level(&[0, -16384, 100]), 0.5);
        assert_eq!(chunk_level(&[i16::MIN]), 1.0);
    }
}
