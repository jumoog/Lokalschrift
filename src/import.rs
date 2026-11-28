//! Importing recordings, decoded by a memory-safe Rust library that never opens other files or URLs.

use crate::capture::Resampler;
use crate::secure::AudioWriter;
use anyhow::{Context, Result};
use std::fs::{self, File};
use std::path::Path;
use symphonia::core::audio::sample::Sample;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

/// File types offered when importing. Opus and WMA audio aren't supported.
pub const EXTENSIONS: [&str; 11] = [
    "wav", "mp3", "m4a", "aac", "flac", "ogg", "aiff", "caf", "mp4", "mkv", "webm",
];

/// More damage than this and the transcript would mislead, so the import fails instead.
fn too_damaged(failed: u64, total: u64) -> bool {
    failed * 10 > total
}

fn decode(source: &Path, writer: &mut AudioWriter) -> Result<()> {
    let file = File::open(source).context("die Datei konnte nicht geöffnet werden")?;
    let stream = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(extension) = source.extension().and_then(|e| e.to_str()) {
        hint.with_extension(extension);
    }
    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            stream,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .context("dieser Dateityp wird nicht unterstützt")?;
    let track = format
        .default_track(TrackType::Audio)
        .context("die Datei enthält kein Audio")?;
    let parameters = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .context("das Audioformat der Datei wird nicht unterstützt")?;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(parameters, &AudioDecoderOptions::default())
        .context("das Audioformat der Datei wird nicht unterstützt, etwa Opus oder WMA")?;
    let track_id = track.id;

    let mut resampler: Option<Resampler> = None;
    let mut samples: Vec<f32> = Vec::new();
    let mut mono: Vec<f32> = Vec::new();
    let mut decoded_any = false;
    let (mut total, mut failed, mut failed_at_start) = (0u64, 0u64, 0usize);
    while let Some(packet) = format
        .next_packet()
        .context("die Datei konnte nicht gelesen werden")?
    {
        if packet.track_id != track_id {
            continue;
        }
        total += 1;
        match decoder.decode(&packet) {
            Ok(buffer) => {
                let channels = buffer.spec().channels().count().max(1);
                let rate = buffer.spec().rate();
                anyhow::ensure!(rate > 0, "das Audioformat der Datei wird nicht unterstützt");
                samples.resize(buffer.samples_interleaved(), f32::MID);
                buffer.copy_to_slice_interleaved(&mut samples);
                mono.clear();
                mono.extend(
                    samples
                        .chunks_exact(channels)
                        .map(|frame| frame.iter().sum::<f32>() / channels as f32),
                );
                let converter = resampler.get_or_insert_with(|| Resampler::new(rate));
                if failed_at_start > 0 {
                    let silence = vec![0.0; mono.len() * failed_at_start];
                    writer.write_samples(&converter.process(&silence))?;
                    failed_at_start = 0;
                }
                writer.write_samples(&converter.process(&mono))?;
                decoded_any = true;
            }
            // Silence as long as the packet before it, as codecs keep their packets one size. That
            // keeps everything after the damage at its right time in the recording. A damaged packet
            // can look like any error, even an unsupported feature, and a file that really can't be
            // decoded fails below, having decoded nothing.
            Err(error) if !matches!(error, Error::ResetRequired) => {
                failed += 1;
                match resampler.as_mut() {
                    Some(converter) => {
                        mono.fill(0.0);
                        writer.write_samples(&converter.process(&mono))?;
                    }
                    None => failed_at_start += 1,
                }
            }
            Err(error) => return Err(error).context("die Datei konnte nicht dekodiert werden"),
        }
    }
    anyhow::ensure!(
        decoded_any,
        "aus der Datei konnte kein Audio dekodiert werden"
    );
    anyhow::ensure!(
        !too_damaged(failed, total),
        "zu viel von der Datei ist beschädigt: {failed} von {total} Audiopaketen konnten nicht gelesen werden"
    );
    if failed > 0 {
        crate::log::warn(&format!(
            "an import had {failed} damaged audio packets out of {total}"
        ));
    }
    if let Some(converter) = resampler.as_mut() {
        writer.write_samples(&converter.finish())?;
    }
    Ok(())
}

/// Convert an audio or video file to an encrypted 16 kHz mono track.
pub fn decode_to_track(source: &Path, target: &Path, key: &[u8; 32]) -> Result<()> {
    let partial = target.with_extension("partial");
    let mut writer = AudioWriter::create(&partial, key)?;
    let result = decode(source, &mut writer);
    let closed = writer.close();
    match result.and(closed) {
        Ok(()) => {
            fs::rename(&partial, target)?;
            Ok(())
        }
        Err(error) => {
            let _ = fs::remove_file(&partial);
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secure::read_audio;
    use crate::test_support::temp_dir;

    const KEY: [u8; 32] = [5; 32];

    fn wav(path: &Path, rate: u32, seconds: f64) {
        let count = (f64::from(rate) * seconds) as usize;
        let data: Vec<u8> = (0..count)
            .flat_map(|i| (((i as f64 * 0.1).sin() * 8000.0) as i16).to_le_bytes())
            .collect();
        let mut out = b"RIFF".to_vec();
        out.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&[1, 0, 1, 0]);
        out.extend_from_slice(&rate.to_le_bytes());
        out.extend_from_slice(&(rate * 2).to_le_bytes());
        out.extend_from_slice(&[2, 0, 16, 0]);
        out.extend_from_slice(b"data");
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&data);
        fs::write(path, out).unwrap();
    }

    #[test]
    fn a_little_damage_is_tolerated_and_a_lot_isnt() {
        assert!(!too_damaged(0, 100));
        assert!(!too_damaged(10, 100));
        assert!(too_damaged(11, 100));
    }

    #[test]
    fn a_wav_imports_at_16_khz() {
        let dir = temp_dir();
        wav(&dir.join("a.wav"), 48_000, 1.0);
        let target = dir.join("t.enc");
        decode_to_track(&dir.join("a.wav"), &target, &KEY).unwrap();
        let samples = read_audio(&target, &KEY, true).unwrap();
        assert!(
            (samples.len() as i64 - 16_000).abs() < 200,
            "{}",
            samples.len()
        );
    }

    #[test]
    fn files_reaching_for_other_files_are_rejected() {
        for (name, content) in [
            (
                "disguised.mp3",
                "ffconcat version 1.0\nfile 'private.wav'\n",
            ),
            (
                "list.ffconcat",
                "ffconcat version 1.0\nfile 'private.wav'\n",
            ),
            (
                "local.m3u8",
                "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:2,\nprivate.wav\n#EXT-X-ENDLIST\n",
            ),
        ] {
            let dir = temp_dir();
            wav(&dir.join("private.wav"), 16_000, 1.0);
            fs::write(dir.join(name), content).unwrap();
            let target = dir.join("t.enc");
            assert!(
                decode_to_track(&dir.join(name), &target, &KEY).is_err(),
                "{name}"
            );
            assert!(
                !target.exists() && !target.with_extension("partial").exists(),
                "{name}"
            );
        }
    }

    #[test]
    fn garbage_is_rejected_and_leaves_nothing() {
        let dir = temp_dir();
        fs::write(dir.join("bad.mp3"), vec![7u8; 4000]).unwrap();
        let target = dir.join("t.enc");
        assert!(decode_to_track(&dir.join("bad.mp3"), &target, &KEY).is_err());
        assert!(!target.exists());
    }
}
