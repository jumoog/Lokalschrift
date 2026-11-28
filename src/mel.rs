//! The speech model's input: normalised log-mel features, as NVIDIA NeMo computes them.

use realfft::RealFftPlanner;
use std::sync::OnceLock;

pub const MELS: usize = 128;
const FFT_SIZE: usize = 512;
const WINDOW_LENGTH: usize = 400;
const HOP_LENGTH: usize = 160;
const PREEMPHASIS: f32 = 0.97;
const BINS: usize = FFT_SIZE / 2 + 1;
const LOG_GUARD: f32 = 1.0 / (1u32 << 24) as f32;

/// The mel filter bank: `BINS` rows of `MELS` little-endian f32 values.
static FILTER_BANK: &[u8] = include_bytes!("../assets/nemo128_fbank.bin");

pub struct Features {
    /// Values in `[mel][frame]` order, the layout the encoder takes.
    pub data: Vec<f32>,
    /// Frames in `data`, including the last one, which is zero.
    pub frames: usize,
    /// Frames that hold real audio.
    pub length: usize,
}

fn filter_bank() -> &'static [f32] {
    static BANK: OnceLock<Vec<f32>> = OnceLock::new();
    BANK.get_or_init(|| {
        assert_eq!(FILTER_BANK.len(), BINS * MELS * 4);
        FILTER_BANK
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect()
    })
}

fn hann_window() -> [f64; FFT_SIZE] {
    // Symmetric, like numpy.hanning, and centred in the FFT frame.
    let mut window = [0.0; FFT_SIZE];
    let offset = (FFT_SIZE - WINDOW_LENGTH) / 2;
    for (i, value) in window[offset..offset + WINDOW_LENGTH]
        .iter_mut()
        .enumerate()
    {
        let phase = 2.0 * std::f64::consts::PI * i as f64 / (WINDOW_LENGTH - 1) as f64;
        *value = 0.5 - 0.5 * phase.cos();
    }
    window
}

/// Compute features for mono float audio at 16 kHz.
pub fn features(audio: &[f32]) -> Features {
    let mut padded = vec![0.0f32; audio.len() + FFT_SIZE];
    let body = &mut padded[FFT_SIZE / 2..FFT_SIZE / 2 + audio.len()];
    let mut previous = 0.0;
    for (out, &sample) in body.iter_mut().zip(audio) {
        *out = sample - PREEMPHASIS * previous;
        previous = sample;
    }

    let frames = (padded.len() - FFT_SIZE) / HOP_LENGTH + 1;
    let length = audio.len() / HOP_LENGTH;
    let window = hann_window();
    let bank = filter_bank();
    let fft = RealFftPlanner::<f64>::new().plan_fft_forward(FFT_SIZE);
    let mut input = fft.make_input_vec();
    let mut spectrum = fft.make_output_vec();
    let mut log_mel = vec![0.0f32; frames * MELS];

    for frame in 0..frames {
        let start = frame * HOP_LENGTH;
        for (i, slot) in input.iter_mut().enumerate() {
            *slot = f64::from(padded[start + i]) * window[i];
        }
        fft.process(&mut input, &mut spectrum)
            .expect("buffers match the FFT size");
        let mut mel_energy = [0.0f32; MELS];
        for (bin, value) in spectrum.iter().enumerate() {
            let magnitude = value.norm() as f32;
            let power = magnitude * magnitude;
            for (energy, weight) in mel_energy
                .iter_mut()
                .zip(&bank[bin * MELS..(bin + 1) * MELS])
            {
                *energy += power * weight;
            }
        }
        for (slot, energy) in log_mel[frame * MELS..(frame + 1) * MELS]
            .iter_mut()
            .zip(mel_energy)
        {
            *slot = (energy + LOG_GUARD).ln();
        }
    }

    let mut data = vec![0.0f32; frames * MELS];
    if length > 0 {
        for mel in 0..MELS {
            let values = (0..length).map(|f| f64::from(log_mel[f * MELS + mel]));
            let mean = values.clone().sum::<f64>() / length as f64;
            let squares: f64 = values.map(|v| (v - mean) * (v - mean)).sum();
            let deviation = (squares / length.saturating_sub(1).max(1) as f64).sqrt();
            for f in 0..length {
                let value = (f64::from(log_mel[f * MELS + mel]) - mean) / (deviation + 1e-5);
                data[mel * frames + f] = value as f32;
            }
        }
    }
    Features {
        data,
        frames,
        length,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_counts_match_nemo() {
        let features = features(&vec![0.1; 16_000]);
        assert_eq!(features.frames, 101);
        assert_eq!(features.length, 100);
        assert_eq!(features.data.len(), 101 * MELS);
    }

    #[test]
    fn padding_frame_stays_zero() {
        let audio: Vec<f32> = (0..16_000).map(|i| (i as f32 / 10.0).sin()).collect();
        let features = features(&audio);
        for mel in 0..MELS {
            assert_eq!(
                features.data[mel * features.frames + features.frames - 1],
                0.0
            );
        }
    }
}
