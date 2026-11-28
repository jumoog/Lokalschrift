//! Shared audio constants and helpers.

/// All audio in Lokalschrift is 16 kHz mono, the rate the speech and speaker models expect.
pub const SAMPLE_RATE: usize = 16_000;

/// Split audio into chunks of at most `max_samples`, cutting at the quietest nearby point.
pub fn split_audio(audio: &[f32], max_samples: usize, search_samples: usize) -> Vec<&[f32]> {
    let frame = SAMPLE_RATE / 50; // 20 ms
    let mut chunks = Vec::new();
    let mut start = 0;
    while audio.len() - start > max_samples {
        let end = start + max_samples;
        let window_start = end.saturating_sub(search_samples).max(start);
        let cut = window_start + quietest_frame(&audio[window_start..end], frame) + frame / 2;
        chunks.push(&audio[start..cut]);
        start = cut;
    }
    chunks.push(&audio[start..]);
    chunks
}

fn quietest_frame(window: &[f32], frame: usize) -> usize {
    let mut energy: f64 = window.iter().take(frame).map(|s| f64::from(s * s)).sum();
    let (mut best, mut position) = (energy, 0);
    for i in frame..window.len() {
        energy +=
            f64::from(window[i] * window[i]) - f64::from(window[i - frame] * window[i - frame]);
        if energy < best - 1e-12 {
            best = energy;
            position = i + 1 - frame;
        }
    }
    position
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_every_sample_and_cuts_in_silence() {
        let loud = vec![1.0f32; 10 * SAMPLE_RATE];
        let silence = vec![0.0f32; SAMPLE_RATE];
        let audio = [loud.clone(), silence, loud].concat();
        let chunks = split_audio(&audio, 12 * SAMPLE_RATE, 3 * SAMPLE_RATE);
        assert_eq!(chunks.iter().map(|c| c.len()).sum::<usize>(), audio.len());
        assert!(chunks.iter().all(|c| c.len() <= 12 * SAMPLE_RATE));
        assert!((10 * SAMPLE_RATE..=11 * SAMPLE_RATE).contains(&chunks[0].len()));
    }

    #[test]
    fn short_clip_is_untouched() {
        let audio = vec![1.0f32; 100];
        assert_eq!(split_audio(&audio, 1000, 100).len(), 1);
    }
}
