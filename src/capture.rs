//! Audio capture: the microphone for dictation, and microphone plus system audio for meetings.
//!
//! Recordings are written as they arrive, on their own thread, so audio callbacks never block.
//! A meeting's tracks share one timeline: system capture delivers nothing while the computer plays
//! nothing, so gaps are filled with silence to keep the tracks in sync.

use crate::audio_math::SAMPLE_RATE;
use crate::meetings::{MIC_FILE, SYSTEM_FILE};
use crate::secure::AudioWriter;
use anyhow::{Context, Result, anyhow, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::Instant;

/// Timeline gaps longer than this are filled with silence.
const GAP_TOLERANCE_SECONDS: f64 = 0.2;

/// How many samples of silence bring a track back in line with the clock.
pub fn missing_samples(elapsed_seconds: f64, written_samples: usize) -> usize {
    let behind = (elapsed_seconds * SAMPLE_RATE as f64) as i64 - written_samples as i64;
    if behind as f64 > GAP_TOLERANCE_SECONDS * SAMPLE_RATE as f64 {
        behind as usize
    } else {
        0
    }
}

/// How finely the filter table divides the gap between two input samples.
const FILTER_PHASES: usize = 1024;

fn kernel(distance: f64, half_width: usize, cutoff: f64) -> f64 {
    let x = distance * cutoff;
    let sinc = if x.abs() < 1e-9 {
        1.0
    } else {
        (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x)
    };
    let phase = distance / half_width as f64;
    let window = if phase.abs() >= 1.0 {
        0.0
    } else {
        0.5 + 0.5 * (std::f64::consts::PI * phase).cos()
    };
    sinc * window * cutoff
}

/// The filter's weights for each phase, one row per phase, shared between resamplers of a rate.
/// A recording starts with each key press, so this mustn't be worked out every time.
fn filter_table(rate: u32, half_width: usize, cutoff: f64) -> Arc<Vec<f32>> {
    static TABLES: OnceLock<Mutex<HashMap<u32, Arc<Vec<f32>>>>> = OnceLock::new();
    let tables = TABLES.get_or_init(Default::default);
    let mut tables = tables.lock().unwrap_or_else(|e| e.into_inner());
    Arc::clone(tables.entry(rate).or_insert_with(|| {
        let taps = half_width * 2;
        let mut table = Vec::with_capacity((FILTER_PHASES + 1) * taps);
        for row in 0..=FILTER_PHASES {
            let fraction = row as f64 / FILTER_PHASES as f64;
            for tap in 0..taps {
                let distance = tap as f64 + 1.0 - half_width as f64 - fraction;
                table.push(kernel(distance, half_width, cutoff) as f32);
            }
        }
        Arc::new(table)
    }))
}

/// A streaming windowed-sinc resampler to 16 kHz.
pub struct Resampler {
    step: f64,
    half_width: usize,
    table: Arc<Vec<f32>>,
    history: Vec<f32>,
    position: f64,
}

impl Resampler {
    pub fn new(rate: u32) -> Self {
        let step = f64::from(rate) / SAMPLE_RATE as f64;
        let cutoff = (1.0 / step).min(1.0) * 0.95;
        // 16 lobes on each side of the filter centre.
        let half_width = (16.0 / cutoff).ceil() as usize;
        let table = if step == 1.0 {
            Arc::default()
        } else {
            filter_table(rate, half_width, cutoff)
        };
        Resampler {
            step,
            half_width,
            table,
            history: vec![0.0; half_width],
            position: half_width as f64,
        }
    }

    pub fn process(&mut self, input: &[f32]) -> Vec<f32> {
        if self.step == 1.0 {
            return input.to_vec();
        }
        self.history.extend_from_slice(input);
        let mut output = Vec::with_capacity((input.len() as f64 / self.step) as usize + 1);
        let taps = self.half_width * 2;
        while self.position.ceil() as usize + self.half_width < self.history.len() {
            let center = self.position.floor() as usize;
            let scaled = (self.position - center as f64) * FILTER_PHASES as f64;
            let row = (scaled as usize).min(FILTER_PHASES - 1);
            let blend = (scaled - row as f64) as f32;
            let weights = &self.table[row * taps..(row + 2) * taps];
            let (now, next) = weights.split_at(taps);
            let samples = &self.history[center + 1 - self.half_width..=center + self.half_width];
            let sum: f32 = samples
                .iter()
                .zip(now.iter().zip(next))
                .map(|(sample, (a, b))| sample * (a + blend * (b - a)))
                .sum();
            output.push(sum);
            self.position += self.step;
        }
        // Keep only what later output still needs.
        let keep_from = (self.position.floor() as usize).saturating_sub(self.half_width);
        if keep_from > 0 {
            self.history.drain(..keep_from);
            self.position -= keep_from as f64;
        }
        output
    }

    /// Flush the filter's tail at the end of a stream.
    pub fn finish(&mut self) -> Vec<f32> {
        if self.step == 1.0 {
            return Vec::new();
        }
        self.process(&vec![0.0; self.half_width * 2])
    }
}

fn mono(samples: &[f32], channels: usize) -> Vec<f32> {
    if channels <= 1 {
        return samples.to_vec();
    }
    samples
        .chunks_exact(channels)
        .map(|frame| frame.iter().sum::<f32>() / channels as f32)
        .collect()
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Source {
    Microphone,
    SystemAudio,
}

fn device(source: Source) -> Result<cpal::Device> {
    let host = cpal::default_host();
    match source {
        Source::Microphone => host
            .default_input_device()
            .context("es ist kein Mikrofon verfügbar"),
        Source::SystemAudio => host
            .default_output_device()
            .context("es ist kein Audioausgabegerät verfügbar"),
    }
}

fn config_of(source: Source, device: &cpal::Device) -> Result<cpal::SupportedStreamConfig> {
    Ok(match source {
        Source::Microphone => device.default_input_config()?,
        Source::SystemAudio => device.default_output_config()?,
    })
}

/// The rate and channel count capture will deliver, and whether a device exists at all.
fn stream_format(source: Source) -> Result<(u32, usize)> {
    let device = device(source)?;
    let config = config_of(source, &device)?;
    Ok((config.sample_rate(), config.channels() as usize))
}

type Sink = Box<dyn FnMut(&[f32]) + Send>;

fn build<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    mut sink: Sink,
) -> Result<cpal::Stream>
where
    T: SizedSample + Send + 'static,
    f32: FromSample<T>,
{
    let mut converted: Vec<f32> = Vec::new();
    Ok(device.build_input_stream::<T, _, _>(
        config,
        move |data: &[T], _| {
            converted.clear();
            converted.extend(
                data.iter()
                    .map(|&s| <f32 as FromSample<T>>::from_sample_(s)),
            );
            sink(&converted);
        },
        |error| crate::log::warn(&format!("audio capture reported a problem: {error}")),
        None,
    )?)
}

/// A running audio stream. Streams can't move between threads, so each lives on its own.
pub struct Capture {
    stop: Sender<()>,
    thread: Option<JoinHandle<()>>,
}

impl Capture {
    pub fn start(source: Source, sink: Sink) -> Result<Self> {
        let (ready_tx, ready_rx) = mpsc::channel::<Result<()>>();
        let (stop_tx, stop_rx): (Sender<()>, Receiver<()>) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("audio".into())
            .spawn(move || {
                let run = || -> Result<cpal::Stream> {
                    let device = device(source)?;
                    let supported = config_of(source, &device)?;
                    let format = supported.sample_format();
                    let config = supported.config();
                    let stream = match format {
                        SampleFormat::F32 => build::<f32>(&device, config, sink)?,
                        SampleFormat::I16 => build::<i16>(&device, config, sink)?,
                        SampleFormat::U16 => build::<u16>(&device, config, sink)?,
                        SampleFormat::I32 => build::<i32>(&device, config, sink)?,
                        SampleFormat::U8 => build::<u8>(&device, config, sink)?,
                        other => {
                            bail!("das Audiogerät nutzt ein nicht unterstütztes Format: {other}")
                        }
                    };
                    stream.play()?;
                    Ok(stream)
                };
                match run() {
                    Ok(stream) => {
                        let _ = ready_tx.send(Ok(()));
                        let _ = stop_rx.recv();
                        drop(stream);
                    }
                    Err(error) => {
                        let _ = ready_tx.send(Err(error));
                    }
                }
            })?;
        ready_rx
            .recv()
            .map_err(|_| anyhow!("die Audioverarbeitung wurde unerwartet beendet"))??;
        Ok(Capture {
            stop: stop_tx,
            thread: Some(thread),
        })
    }

    pub fn stop(mut self) {
        let _ = self.stop.send(());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Dictation capture. The microphone is open only while the user is dictating.
pub struct Recorder {
    capture: Option<Capture>,
    state: Arc<Mutex<DictationBuffer>>,
    /// Latest loudness, 0 to 1 as bits of an f32, read by the overlay.
    pub level: Arc<AtomicU32>,
}

struct DictationBuffer {
    samples: Vec<f32>,
    resampler: Resampler,
}

impl Default for Recorder {
    fn default() -> Self {
        Self::new()
    }
}

impl Recorder {
    pub fn new() -> Self {
        Recorder {
            capture: None,
            state: Arc::new(Mutex::new(DictationBuffer {
                samples: Vec::new(),
                resampler: Resampler::new(SAMPLE_RATE as u32),
            })),
            level: Arc::new(AtomicU32::new(0)),
        }
    }

    pub fn start(&mut self) -> Result<()> {
        let (rate, channels) = stream_format(Source::Microphone)?;
        *self.state.lock().unwrap_or_else(|e| e.into_inner()) = DictationBuffer {
            samples: Vec::new(),
            resampler: Resampler::new(rate),
        };
        let state = Arc::clone(&self.state);
        let level = Arc::clone(&self.level);
        let sink: Sink = Box::new(move |data| {
            let single = mono(data, channels);
            let energy: f64 = single.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
            let rms = (energy / single.len().max(1) as f64).sqrt();
            level.store(((rms * 8.0).min(1.0) as f32).to_bits(), Ordering::Relaxed);
            let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
            let resampled = state.resampler.process(&single);
            state.samples.extend_from_slice(&resampled);
        });
        self.capture = Some(Capture::start(Source::Microphone, sink)?);
        Ok(())
    }

    /// Close the microphone and return everything recorded as 16 kHz mono.
    pub fn stop(&mut self) -> Vec<f32> {
        if let Some(capture) = self.capture.take() {
            capture.stop();
        }
        self.level.store(0f32.to_bits(), Ordering::Relaxed);
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let tail = state.resampler.finish();
        state.samples.extend_from_slice(&tail);
        std::mem::take(&mut state.samples)
    }
}

/// Writes one encrypted track on its own thread.
struct TrackWriter {
    path: PathBuf,
    queue: Sender<Option<(Vec<f32>, Instant)>>,
    thread: Option<JoinHandle<()>>,
    failed: Arc<AtomicBool>,
}

impl TrackWriter {
    fn new(
        path: PathBuf,
        rate: u32,
        channels: usize,
        started_at: Instant,
        key: &[u8; 32],
    ) -> Result<Self> {
        let mut writer = AudioWriter::create(&path, key)?;
        let mut resampler = Resampler::new(rate);
        let (queue, incoming) = mpsc::channel::<Option<(Vec<f32>, Instant)>>();
        let failed = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&failed);
        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let thread = std::thread::Builder::new()
            .name(format!("track-{name}"))
            .spawn(move || {
                let mut written = 0usize;
                let report = |flag: &AtomicBool, error: anyhow::Error| {
                    crate::log::error(&format!("writing the {name} track failed: {error}"));
                    flag.store(true, Ordering::Relaxed);
                };
                // After a failure, such as a full disk, keep emptying the queue so memory can't grow.
                while let Ok(Some((samples, arrived_at))) = incoming.recv() {
                    if flag.load(Ordering::Relaxed) {
                        continue;
                    }
                    let single = resampler.process(&mono(&samples, channels));
                    let elapsed = arrived_at.duration_since(started_at).as_secs_f64();
                    let gap = missing_samples(elapsed, written + single.len());
                    let result = (|| -> Result<()> {
                        if gap > 0 {
                            writer.write_samples(&vec![0.0; gap])?;
                            written += gap;
                        }
                        writer.write_samples(&single)?;
                        written += single.len();
                        Ok(())
                    })();
                    if let Err(error) = result {
                        report(&flag, error);
                    }
                }
                if !flag.load(Ordering::Relaxed) {
                    let tail = resampler.finish();
                    if let Err(error) = writer.write_samples(&tail).and_then(|()| writer.close()) {
                        report(&flag, error);
                    }
                }
            })?;
        Ok(TrackWriter {
            path,
            queue,
            thread: Some(thread),
            failed,
        })
    }

    /// What capture hands its audio to. While `muted` is set, the track records silence of the same
    /// length, so it stays on the shared timeline.
    fn sink(&self, muted: Option<Arc<AtomicBool>>) -> Sink {
        let queue = self.queue.clone();
        Box::new(move |data| {
            let samples = if muted.as_ref().is_some_and(|m| m.load(Ordering::Relaxed)) {
                vec![0.0; data.len()]
            } else {
                data.to_vec()
            };
            let _ = queue.send(Some((samples, Instant::now())));
        })
    }

    fn close(mut self) -> bool {
        let _ = self.queue.send(None);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        self.failed.load(Ordering::Relaxed)
    }

    /// Close a track that never received audio and remove its file.
    fn discard(self) {
        let path = self.path.clone();
        self.close();
        let _ = std::fs::remove_file(path);
    }

    fn track(&self) -> String {
        self.path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
}

/// Records the default microphone and whatever the default output device plays.
pub struct MeetingRecorder {
    tracks: Vec<(Capture, TrackWriter)>,
    pub warnings: Vec<String>,
    /// While set, the microphone track records silence. System audio is never muted.
    muted: Arc<AtomicBool>,
}

impl MeetingRecorder {
    /// Start both tracks. Carries on with one if the other fails; fails if neither works.
    pub fn start(directory: &Path, key: &[u8; 32]) -> Result<Self> {
        std::fs::create_dir_all(directory)?;
        let started_at = Instant::now();
        let mut recorder = MeetingRecorder {
            tracks: Vec::new(),
            warnings: Vec::new(),
            muted: Arc::new(AtomicBool::new(false)),
        };
        for (label, source, file) in [
            ("Mikrofon", Source::Microphone, MIC_FILE),
            ("Systemton", Source::SystemAudio, SYSTEM_FILE),
        ] {
            let result = (|| -> Result<(Capture, TrackWriter)> {
                let (rate, channels) = stream_format(source)?;
                let writer =
                    TrackWriter::new(directory.join(file), rate, channels, started_at, key)?;
                let muted = (source == Source::Microphone).then(|| Arc::clone(&recorder.muted));
                match Capture::start(source, writer.sink(muted)) {
                    Ok(capture) => Ok((capture, writer)),
                    Err(error) => {
                        writer.discard();
                        Err(error)
                    }
                }
            })();
            match result {
                Ok(track) => recorder.tracks.push(track),
                Err(error) => {
                    crate::log::warn(&format!("could not capture {label}"));
                    recorder
                        .warnings
                        .push(format!("{label} konnte nicht aufgenommen werden: {error}"));
                }
            }
        }
        if recorder.tracks.is_empty() {
            bail!("{}", recorder.warnings.join("; "));
        }
        Ok(recorder)
    }

    /// Mute or unmute the microphone track, from the next block of audio on.
    pub fn set_muted(&self, muted: bool) {
        self.muted.store(muted, Ordering::Relaxed);
    }

    /// Stop recording. Returns warnings about tracks that couldn't be saved completely.
    pub fn stop(self) -> Vec<String> {
        let mut problems = Vec::new();
        for (capture, writer) in self.tracks {
            capture.stop();
            let track = writer.track();
            if writer.close() {
                problems.push(format!(
                    "Ein Teil der Aufnahme ({track}) konnte nicht gespeichert werden."
                ));
            }
        }
        problems
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(rate: u32, frequency: f64, seconds: f64) -> Vec<f32> {
        (0..(f64::from(rate) * seconds) as usize)
            .map(|i| {
                (2.0 * std::f64::consts::PI * frequency * i as f64 / f64::from(rate)).sin() as f32
            })
            .collect()
    }

    fn rms(samples: &[f32]) -> f64 {
        (samples
            .iter()
            .map(|&s| f64::from(s) * f64::from(s))
            .sum::<f64>()
            / samples.len() as f64)
            .sqrt()
    }

    #[test]
    fn missing_samples_ignores_jitter_and_fills_gaps() {
        assert_eq!(missing_samples(1.0, SAMPLE_RATE), 0);
        assert_eq!(missing_samples(1.1, SAMPLE_RATE), 0);
        assert_eq!(missing_samples(3.0, SAMPLE_RATE), 2 * SAMPLE_RATE);
    }

    #[test]
    fn resampling_keeps_length_and_speech_band_tones() {
        for rate in [44_100, 48_000, 96_000, 8_000] {
            let mut resampler = Resampler::new(rate);
            let frequency = if rate == 8_000 { 1000.0 } else { 3000.0 };
            let input = sine(rate, frequency, 2.0);
            let mut output = Vec::new();
            for chunk in input.chunks(517) {
                output.extend(resampler.process(chunk));
            }
            output.extend(resampler.finish());
            assert!(
                (output.len() as i64 - 2 * SAMPLE_RATE as i64).abs() < 200,
                "{rate}: {}",
                output.len()
            );
            let middle = &output[SAMPLE_RATE / 2..SAMPLE_RATE * 3 / 2];
            assert!(
                (rms(middle) - std::f64::consts::FRAC_1_SQRT_2).abs() < 0.02,
                "{rate}: {}",
                rms(middle)
            );
        }
    }

    /// What the filter computes exactly, without the table.
    fn exact(input: &[f32], rate: u32) -> Vec<f32> {
        let step = f64::from(rate) / SAMPLE_RATE as f64;
        let cutoff = (1.0 / step).min(1.0) * 0.95;
        let half = (16.0 / cutoff).ceil() as usize;
        let history = [vec![0.0; half], input.to_vec()].concat();
        let mut position = half as f64;
        let mut output = Vec::new();
        while position.ceil() as usize + half < history.len() {
            let center = position.floor() as usize;
            let sum: f64 = (center + 1 - half..=center + half)
                .map(|i| f64::from(history[i]) * kernel(i as f64 - position, half, cutoff))
                .sum();
            output.push(sum as f32);
            position += step;
        }
        output
    }

    #[test]
    fn the_filter_table_matches_the_exact_filter() {
        for rate in [44_100, 48_000, 22_050, 8_000] {
            let input = sine(rate, 997.0, 0.5);
            let mut resampler = Resampler::new(rate);
            let output = resampler.process(&input);
            let expected = exact(&input, rate);
            assert_eq!(output.len(), expected.len(), "{rate}");
            let worst = output
                .iter()
                .zip(&expected)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0, f32::max);
            assert!(worst < 1e-4, "{rate}: {worst}");
        }
    }

    #[test]
    fn resampling_removes_tones_too_high_for_16_khz() {
        let mut resampler = Resampler::new(48_000);
        let mut output = resampler.process(&sine(48_000, 12_000.0, 1.0));
        output.extend(resampler.finish());
        assert!(
            rms(&output[2000..10_000]) < 0.01,
            "{}",
            rms(&output[2000..10_000])
        );
    }

    #[test]
    fn same_rate_passes_through() {
        let mut resampler = Resampler::new(16_000);
        assert_eq!(resampler.process(&[0.1, 0.2]), vec![0.1, 0.2]);
        assert!(resampler.finish().is_empty());
    }

    #[test]
    fn stereo_becomes_mono() {
        assert_eq!(mono(&[1.0, 0.0, 0.5, 0.5], 2), vec![0.5, 0.5]);
        assert_eq!(mono(&[1.0, 2.0], 1), vec![1.0, 2.0]);
    }

    #[test]
    fn a_track_that_cant_write_keeps_draining_and_reports_it() {
        let dir = crate::test_support::temp_dir();
        let writer =
            TrackWriter::new(dir.join("mic.enc"), 16_000, 1, Instant::now(), &[1; 32]).unwrap();
        writer.failed.store(true, Ordering::Relaxed);
        let mut sink = writer.sink(None);
        for _ in 0..3 {
            sink(&[0.0; 160]);
        }
        assert!(writer.close());
    }

    #[test]
    fn a_closed_track_reads_back_with_its_timeline() {
        let dir = crate::test_support::temp_dir();
        let path = dir.join("mic.enc");
        let started = Instant::now() - std::time::Duration::from_secs(2);
        let writer = TrackWriter::new(path.clone(), 16_000, 1, started, &[1; 32]).unwrap();
        writer.sink(None)(&vec![0.5; 16_000]);
        assert!(!writer.close());
        let samples = crate::secure::read_audio(&path, &[1; 32], true).unwrap();
        // Two seconds passed before the first block arrived, so silence fills the gap.
        assert!(samples.len() >= 2 * SAMPLE_RATE, "{}", samples.len());
        assert_eq!(samples[0], 0.0);
    }

    #[test]
    fn a_muted_track_records_silence_of_the_same_length() {
        let dir = crate::test_support::temp_dir();
        let path = dir.join("mic.enc");
        let muted = Arc::new(AtomicBool::new(false));
        let writer = TrackWriter::new(path.clone(), 16_000, 1, Instant::now(), &[1; 32]).unwrap();
        let mut sink = writer.sink(Some(Arc::clone(&muted)));
        sink(&[0.5; 1600]);
        muted.store(true, Ordering::Relaxed);
        sink(&[0.5; 1600]);
        muted.store(false, Ordering::Relaxed);
        sink(&[0.5; 1600]);
        assert!(!writer.close());
        let samples = crate::secure::read_audio(&path, &[1; 32], true).unwrap();
        assert_eq!(samples.len(), 4800);
        // The track is stored at reduced precision, so the loud parts only come back close to 0.5.
        let loud = |part: &[f32]| part.iter().all(|&s| (s - 0.5).abs() < 0.01);
        assert!(loud(&samples[..1600]));
        assert!(samples[1600..3200].iter().all(|&s| s == 0.0));
        assert!(loud(&samples[3200..]));
    }
}
