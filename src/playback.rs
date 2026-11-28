//! Playing back a part of a meeting's kept audio.
//!
//! The audio is decrypted into memory only, on a thread of its own, and only for as long as it's being
//! listened to: `forget` drops it, which the window does as soon as it's hidden.

use crate::audio_math::SAMPLE_RATE;
use crate::meetings::{ME, MIC_FILE, SYSTEM_FILE, has_sound};
use crate::secure::read_audio;
use anyhow::{Context, Result, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

/// Which track holds what a speaker said. You are on the microphone. So is everyone else in a meeting
/// around a table, which shows as a system track with no sound on it.
fn track_for(speaker: &str, system_has_sound: bool) -> &'static str {
    if speaker == ME || !system_has_sound {
        MIC_FILE
    } else {
        SYSTEM_FILE
    }
}

/// The range of samples between two times, kept within the audio.
fn range_of(length: usize, start: f64, end: f64) -> (usize, usize) {
    let index = |seconds: f64| ((seconds.max(0.0) * SAMPLE_RATE as f64) as usize).min(length);
    let first = index(start);
    (first, index(end).max(first))
}

/// Steps through samples at the output device's rate, blending neighbours.
struct Output {
    samples: Arc<Vec<f32>>,
    position: f64,
    end: usize,
    step: f64,
}

impl Output {
    fn new(samples: Arc<Vec<f32>>, start: f64, end: f64, device_rate: u32) -> Self {
        let (first, last) = range_of(samples.len(), start, end);
        Output {
            samples,
            position: first as f64,
            end: last,
            step: SAMPLE_RATE as f64 / f64::from(device_rate.max(1)),
        }
    }

    fn next_sample(&mut self) -> Option<f32> {
        let index = self.position as usize;
        if index >= self.end {
            return None;
        }
        let share = (self.position - index as f64) as f32;
        let now = self.samples[index];
        let next = self.samples.get(index + 1).copied().unwrap_or(now);
        self.position += self.step;
        Some(now + (next - now) * share)
    }
}

fn build<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    mut output: Output,
    done: Arc<AtomicBool>,
) -> Result<cpal::Stream>
where
    T: SizedSample + FromSample<f32> + Send + 'static,
{
    let channels = usize::from(config.channels).max(1);
    Ok(device.build_output_stream::<T, _, _>(
        config,
        move |data: &mut [T], _| {
            for frame in data.chunks_mut(channels) {
                let sample = output.next_sample().unwrap_or_else(|| {
                    done.store(true, Ordering::Relaxed);
                    0.0
                });
                let value = <T as FromSample<f32>>::from_sample_(sample);
                frame.fill(value);
            }
        },
        |error| crate::log::warn(&format!("audio playback reported a problem: {error}")),
        None,
    )?)
}

fn open_stream(
    samples: Arc<Vec<f32>>,
    start: f64,
    end: f64,
    done: Arc<AtomicBool>,
) -> Result<cpal::Stream> {
    let device = cpal::default_host()
        .default_output_device()
        .context("es ist kein Audioausgabegerät verfügbar")?;
    let supported = device.default_output_config()?;
    let format = supported.sample_format();
    let config = supported.config();
    let output = Output::new(samples, start, end, config.sample_rate);
    let stream = match format {
        SampleFormat::F32 => build::<f32>(&device, config, output, done)?,
        SampleFormat::I16 => build::<i16>(&device, config, output, done)?,
        SampleFormat::U16 => build::<u16>(&device, config, output, done)?,
        SampleFormat::I32 => build::<i32>(&device, config, output, done)?,
        other => bail!("das Audiogerät nutzt ein nicht unterstütztes Format: {other}"),
    };
    stream.play()?;
    Ok(stream)
}

/// A meeting's audio held for playing, so that a second click doesn't decrypt it all again.
#[derive(Default)]
struct Loaded {
    directory: PathBuf,
    system_has_sound: Option<bool>,
    tracks: Vec<(&'static str, Arc<Vec<f32>>)>,
}

impl Loaded {
    fn track(
        &mut self,
        directory: &Path,
        file: &'static str,
        key: &[u8; 32],
    ) -> Result<Arc<Vec<f32>>> {
        if self.directory != directory {
            *self = Loaded {
                directory: directory.to_path_buf(),
                ..Loaded::default()
            };
        }
        if let Some((_, samples)) = self.tracks.iter().find(|(name, _)| *name == file) {
            return Ok(Arc::clone(samples));
        }
        // A recording that was cut short can still be listened to.
        let samples = Arc::new(read_audio(&directory.join(file), key, false)?);
        self.tracks.push((file, Arc::clone(&samples)));
        Ok(samples)
    }

    fn samples_for(
        &mut self,
        directory: &Path,
        speaker: &str,
        key: &[u8; 32],
    ) -> Result<Arc<Vec<f32>>> {
        // Your own parts are always on the microphone, so the system track can stay encrypted.
        let file = if speaker == ME {
            MIC_FILE
        } else {
            let system = self.track(directory, SYSTEM_FILE, key)?;
            let sound = *self
                .system_has_sound
                .get_or_insert_with(|| has_sound(&system, SAMPLE_RATE));
            track_for(speaker, sound)
        };
        let samples = self.track(directory, file, key)?;
        if !samples.is_empty() {
            return Ok(samples);
        }
        // A very quiet recording can have its speech on the track that seemed silent.
        let other = self.track(
            directory,
            if file == MIC_FILE {
                SYSTEM_FILE
            } else {
                MIC_FILE
            },
            key,
        )?;
        if other.is_empty() {
            bail!("für diese Stelle gibt es kein Audio");
        }
        Ok(other)
    }
}

struct Request {
    directory: PathBuf,
    key: [u8; 32],
    speaker: String,
    start: f64,
    end: f64,
}

enum Command {
    Play(Request),
    Stop,
    Forget,
}

fn run(commands: Receiver<Command>, playing: Arc<AtomicBool>) {
    let mut loaded = Loaded::default();
    let mut current: Option<(cpal::Stream, Arc<AtomicBool>)> = None;
    loop {
        match commands.recv_timeout(Duration::from_millis(100)) {
            Ok(Command::Play(request)) => {
                current = None;
                let done = Arc::new(AtomicBool::new(false));
                let started = loaded
                    .samples_for(&request.directory, &request.speaker, &request.key)
                    .and_then(|samples| {
                        open_stream(samples, request.start, request.end, Arc::clone(&done))
                    });
                match started {
                    Ok(stream) => current = Some((stream, done)),
                    Err(error) => {
                        crate::log::warn("couldn't play a part of a meeting");
                        playing.store(false, Ordering::SeqCst);
                        crate::shell::send(crate::shell::Command::Notify(format!(
                            "Das konnte nicht abgespielt werden: {error}"
                        )));
                    }
                }
            }
            Ok(Command::Stop) => {
                current = None;
                playing.store(false, Ordering::SeqCst);
            }
            Ok(Command::Forget) => {
                current = None;
                loaded = Loaded::default();
                playing.store(false, Ordering::SeqCst);
            }
            Err(RecvTimeoutError::Timeout) => {
                if current
                    .as_ref()
                    .is_some_and(|(_, done)| done.load(Ordering::Relaxed))
                {
                    current = None;
                    playing.store(false, Ordering::SeqCst);
                }
            }
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// Plays parts of a meeting. Streams can't move between threads, so everything happens on its own.
pub struct Player {
    commands: Sender<Command>,
    playing: Arc<AtomicBool>,
}

impl Player {
    pub fn new() -> Self {
        let (commands, incoming) = mpsc::channel();
        let playing = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&playing);
        let _ = std::thread::Builder::new()
            .name("playback".into())
            .spawn(move || run(incoming, flag));
        Player { commands, playing }
    }

    pub fn play(&self, directory: PathBuf, key: [u8; 32], speaker: &str, start: f64, end: f64) {
        self.playing.store(true, Ordering::SeqCst);
        let _ = self.commands.send(Command::Play(Request {
            directory,
            key,
            speaker: speaker.to_string(),
            start,
            end,
        }));
    }

    pub fn stop(&self) {
        let _ = self.commands.send(Command::Stop);
    }

    /// Stop, and drop the decrypted audio from memory.
    pub fn forget(&self) {
        let _ = self.commands.send(Command::Forget);
    }

    pub fn is_playing(&self) -> bool {
        self.playing.load(Ordering::SeqCst)
    }
}

impl Default for Player {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secure::AudioWriter;
    use crate::test_support::temp_dir;

    #[test]
    fn each_speaker_is_heard_on_the_right_track() {
        assert_eq!(track_for(ME, true), MIC_FILE);
        assert_eq!(track_for(ME, false), MIC_FILE);
        assert_eq!(track_for("1", true), SYSTEM_FILE);
        assert_eq!(track_for("1", false), MIC_FILE);
    }

    #[test]
    fn a_range_stays_within_the_audio() {
        assert_eq!(range_of(32_000, 0.5, 1.0), (8_000, 16_000));
        assert_eq!(range_of(32_000, 1.5, 9.0), (24_000, 32_000));
        assert_eq!(range_of(32_000, 9.0, 10.0), (32_000, 32_000));
        assert_eq!(range_of(32_000, -1.0, 0.5), (0, 8_000));
        assert_eq!(range_of(32_000, 1.0, 0.5), (16_000, 16_000));
    }

    #[test]
    fn output_covers_only_the_range_at_the_devices_rate() {
        let samples = Arc::new((0..32_000).map(|i| i as f32).collect::<Vec<f32>>());
        let mut same = Output::new(Arc::clone(&samples), 1.0, 1.5, 16_000);
        assert_eq!(same.next_sample(), Some(16_000.0));
        assert_eq!(std::iter::from_fn(|| same.next_sample()).count(), 7_999);

        let mut doubled = Output::new(samples, 1.0, 1.5, 32_000);
        let values: Vec<f32> = std::iter::from_fn(|| doubled.next_sample()).collect();
        assert_eq!(values.len(), 16_000);
        assert_eq!(values[..3], [16_000.0, 16_000.5, 16_001.0]);
    }

    #[test]
    fn an_empty_range_ends_at_once() {
        let mut output = Output::new(Arc::new(vec![0.5; 100]), 5.0, 6.0, 48_000);
        assert_eq!(output.next_sample(), None);
    }

    #[test]
    fn a_track_is_only_decrypted_once_and_a_new_meeting_starts_fresh() {
        let key = [4; 32];
        let dir = temp_dir();
        let write = |folder: &Path, file: &str, value: f32| {
            std::fs::create_dir_all(folder).unwrap();
            let mut writer = AudioWriter::create(&folder.join(file), &key).unwrap();
            writer.write_samples(&vec![value; 20_000]).unwrap();
            writer.close().unwrap();
        };
        let (one, two) = (dir.join("1"), dir.join("2"));
        write(&one, SYSTEM_FILE, 0.5);
        write(&one, MIC_FILE, 0.25);
        write(&two, MIC_FILE, 0.1);

        let mut loaded = Loaded::default();
        let first = loaded.samples_for(&one, "1", &key).unwrap();
        assert!((first[0] - 0.5).abs() < 0.01);
        let again = loaded.samples_for(&one, "1", &key).unwrap();
        assert!(Arc::ptr_eq(&first, &again));
        let mine = loaded.samples_for(&one, ME, &key).unwrap();
        assert!((mine[0] - 0.25).abs() < 0.01);

        // No system track means it was all on the microphone.
        let room = loaded.samples_for(&two, "1", &key).unwrap();
        assert!((room[0] - 0.1).abs() < 0.01);

        // Your own part needs only the microphone.
        let mut fresh = Loaded::default();
        fresh.samples_for(&one, ME, &key).unwrap();
        assert_eq!(fresh.tracks.len(), 1);

        // A quiet import has only a system track, which is then what plays.
        let three = dir.join("3");
        write(&three, SYSTEM_FILE, 0.00001);
        let quiet = loaded.samples_for(&three, "1", &key).unwrap();
        assert_eq!(quiet.len(), 20_000);

        // And with no audio at all, it says so.
        let error = loaded.samples_for(&dir.join("4"), "1", &key).unwrap_err();
        assert!(error.to_string().contains("kein Audio"));
    }
}
