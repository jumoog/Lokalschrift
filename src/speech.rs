//! Speech to text: primeline-parakeet (German) on the Intel NPU, or the CPU as a fallback.
//!
//! The NPU only accepts static input shapes, so the encoder is compiled once per "bucket", a fixed
//! audio length. Each request is zero-padded to the smallest bucket that fits, and the real length
//! is passed alongside so the encoder ignores the padding. The transducer decoder runs once per
//! token, which is cheap on the CPU and would be mostly round-trips on the NPU.

use crate::audio_math::{SAMPLE_RATE, split_audio};
use crate::mel::{self, Features, MELS};
use anyhow::{Context, Result, anyhow};
use openvino::{
    CompiledModel, Core, DeviceType, ElementType, InferRequest, Model, PartialShape, Shape, Tensor,
};
use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant};

const FRAMES_PER_SECOND: usize = 100;
/// Fixed encoder lengths compiled for the NPU, in seconds of audio.
const BUCKET_SECONDS: [usize; 2] = [5, 20];
/// Longest clip for one encoder pass. Under the largest bucket, since the last frame is padding.
const MAX_CHUNK_SECONDS: f64 = 19.5;
const SEARCH_SECONDS: usize = 3;
const MAX_TOKENS_PER_STEP: usize = 10;
const ENCODER_SIZE: usize = 1024;
const STATE_LAYERS: usize = 2;
const STATE_SIZE: usize = 640;

/// The NPU if there is one, otherwise the CPU.
pub fn best_device() -> String {
    let npu = Core::new().is_ok_and(|core| {
        core.available_devices()
            .is_ok_and(|devices| devices.iter().any(|device| device.as_ref() == "NPU"))
    });
    if npu {
        "NPU".to_string()
    } else {
        "CPU".to_string()
    }
}

/// The smallest bucket holding `frames`. `buckets` must be sorted ascending.
pub fn choose_bucket(frames: usize, buckets: &[usize]) -> Option<usize> {
    buckets.iter().copied().find(|&bucket| frames <= bucket)
}

/// Turn token pieces into text, keeping a space only where a word follows.
pub fn detokenize(pieces: &[&str]) -> String {
    let joined: String = pieces.concat();
    let chars: Vec<char> = joined.chars().collect();
    let mut text = String::with_capacity(joined.len());
    for (i, &c) in chars.iter().enumerate() {
        if c.is_whitespace() {
            let word_follows = chars
                .get(i + 1)
                .is_some_and(|n| n.is_alphanumeric() || *n == '_');
            if i > 0 && word_follows {
                text.push(' ');
            }
        } else {
            text.push(c);
        }
    }
    text
}

fn shape(dimensions: &[usize]) -> Result<Shape> {
    let dimensions: Vec<i64> = dimensions.iter().map(|&d| d as i64).collect();
    Ok(Shape::new(&dimensions)?)
}

fn tensor<T: Copy>(element: ElementType, dimensions: &[usize], values: &[T]) -> Result<Tensor> {
    let mut tensor = Tensor::new(element, &shape(dimensions)?)?;
    tensor.get_data_mut::<T>()?.copy_from_slice(values);
    Ok(tensor)
}

fn read(core: &mut Core, path: &Path) -> Result<Model> {
    let text = path
        .to_str()
        .context("der Modellpfad ist kein gültiger Text")?;
    core.read_model_from_file(text, "")
        .map_err(|e| anyhow!("{} konnte nicht gelesen werden: {e}", path.display()))
}

/// The encoder, on the NPU with fixed-size buckets or on the CPU with any size.
enum Encoder {
    Buckets(Vec<(usize, InferRequest)>),
    Dynamic(InferRequest),
}

struct Encoded {
    /// `[dimension][frame]` values for `frames` frames.
    data: Vec<f32>,
    frames: usize,
    length: usize,
}

impl Encoder {
    fn run(&mut self, features: &Features) -> Result<Encoded> {
        let bucket_size;
        let request = match self {
            Encoder::Dynamic(request) => {
                bucket_size = features.frames;
                request
            }
            Encoder::Buckets(buckets) => {
                let sizes: Vec<usize> = buckets.iter().map(|b| b.0).collect();
                bucket_size = choose_bucket(features.frames, &sizes).with_context(|| {
                    format!(
                        "{} Frames sind zu viele für die größte Eingabegröße",
                        features.frames
                    )
                })?;
                let index = sizes
                    .iter()
                    .position(|&s| s == bucket_size)
                    .expect("chosen from sizes");
                &mut buckets[index].1
            }
        };
        let padded = pad_time(&features.data, features.frames, bucket_size);
        let signal = tensor(ElementType::F32, &[1, MELS, bucket_size], &padded)?;
        let length = tensor(ElementType::I64, &[1], &[features.length as i64])?;
        request.set_tensor("audio_signal", &signal)?;
        request.set_tensor("length", &length)?;
        request.infer()?;
        let outputs = request.get_tensor("outputs")?;
        let frames = outputs.get_size()? / ENCODER_SIZE;
        let encoded = request.get_tensor("encoded_lengths")?;
        Ok(Encoded {
            data: outputs.get_data::<f32>()?.to_vec(),
            frames,
            length: encoded.get_data::<i64>()?[0] as usize,
        })
    }
}

/// Zero-pad `[mel][frame]` features along time to `target` frames.
pub fn pad_time(data: &[f32], frames: usize, target: usize) -> Vec<f32> {
    if frames == target {
        return data.to_vec();
    }
    let mut padded = vec![0.0; MELS * target];
    for mel in 0..MELS {
        padded[mel * target..mel * target + frames]
            .copy_from_slice(&data[mel * frames..mel * frames + frames]);
    }
    padded
}

pub struct Transcript {
    pub text: String,
    pub duration: Duration,
}

pub struct Speech {
    encoder: Encoder,
    decoder: InferRequest,
    _decoder_model: CompiledModel,
    vocab: Vec<String>,
    blank: usize,
    pub device: String,
    _core: Core,
}

impl Speech {
    /// Load the model from `dir` on `device` ("NPU" or "CPU"), caching compiled models in `cache`.
    pub fn load(dir: &Path, device: &str, cache: &Path) -> Result<Self> {
        let (vocab, blank) = read_vocab(&dir.join("vocab.txt"))?;
        std::fs::create_dir_all(cache)?;
        let cache_text = cache
            .to_str()
            .context("der Cache-Pfad ist kein gültiger Text")?;
        let mut core =
            Core::new().map_err(|e| anyhow!("OpenVINO konnte nicht gestartet werden: {e}"))?;

        let decoder_model = read(&mut core, &dir.join("decoder_joint-model.int8.onnx"))?;
        let mut compiled_decoder = core.compile_model(&decoder_model, DeviceType::CPU)?;
        let decoder = compiled_decoder.create_infer_request()?;

        let encoder = if device == "NPU" {
            let target = DeviceType::NPU;
            core.set_property(&target, &openvino::RwPropertyKey::CacheDir, cache_text)?;
            let mut buckets = Vec::new();
            for seconds in BUCKET_SECONDS {
                let frames = seconds * FRAMES_PER_SECOND;
                let mut model = read(&mut core, &dir.join("encoder-model.onnx"))?;
                let signal = PartialShape::new_static(3, &[1, MELS as i64, frames as i64])?;
                let length = PartialShape::new_static(1, &[1])?;
                model.reshape(&[("audio_signal", &signal), ("length", &length)])?;
                let mut compiled = core.compile_model(&model, DeviceType::NPU)?;
                let request = compiled.create_infer_request()?;
                buckets.push((frames, request));
            }
            Encoder::Buckets(buckets)
        } else {
            let model = read(&mut core, &dir.join("encoder-model.int8.onnx"))?;
            let mut compiled = core.compile_model(&model, DeviceType::CPU)?;
            let request = compiled.create_infer_request()?;
            Encoder::Dynamic(request)
        };
        Ok(Speech {
            encoder,
            decoder,
            _decoder_model: compiled_decoder,
            vocab,
            blank,
            device: device.to_string(),
            _core: core,
        })
    }

    /// Transcribe mono float audio at 16 kHz.
    pub fn transcribe(&mut self, audio: &[f32]) -> Result<Transcript> {
        let started = Instant::now();
        let mut parts = Vec::new();
        let max = (MAX_CHUNK_SECONDS * SAMPLE_RATE as f64) as usize;
        for chunk in split_audio(audio, max, SEARCH_SECONDS * SAMPLE_RATE) {
            if chunk.len() >= SAMPLE_RATE / 10 {
                let text = self.recognize(chunk)?;
                if !text.is_empty() {
                    parts.push(text);
                }
            }
        }
        Ok(Transcript {
            text: parts.join(" "),
            duration: started.elapsed(),
        })
    }

    fn recognize(&mut self, chunk: &[f32]) -> Result<String> {
        let features = mel::features(chunk);
        let encoded = self.encoder.run(&features)?;
        let tokens = self.decode(&encoded)?;
        let pieces: Vec<&str> = tokens
            .iter()
            .map(|&t| self.vocab[t as usize].as_str())
            .collect();
        Ok(detokenize(&pieces))
    }

    /// Greedy Token-and-Duration Transducer decoding.
    fn decode(&mut self, encoded: &Encoded) -> Result<Vec<i32>> {
        let mut tokens: Vec<i32> = Vec::new();
        let vocab_size = self.vocab.len();
        let dims = [STATE_LAYERS, 1, STATE_SIZE];
        let zeros = vec![0.0f32; STATE_LAYERS * STATE_SIZE];
        let mut frame = tensor(
            ElementType::F32,
            &[1, ENCODER_SIZE, 1],
            &vec![0.0f32; ENCODER_SIZE],
        )?;
        let mut targets = tensor(ElementType::I32, &[1, 1], &[self.blank as i32])?;
        let target_length = tensor(ElementType::I32, &[1], &[1i32])?;
        let mut state1 = tensor(ElementType::F32, &dims, &zeros)?;
        let mut state2 = tensor(ElementType::F32, &dims, &zeros)?;
        let request = &mut self.decoder;
        request.set_tensor("target_length", &target_length)?;
        let (mut t, mut emitted) = (0usize, 0usize);
        anyhow::ensure!(
            encoded.length <= encoded.frames,
            "der Encoder hat mehr Frames gemeldet, als er geliefert hat"
        );

        while t < encoded.length {
            for (d, value) in frame.get_data_mut::<f32>()?.iter_mut().enumerate() {
                *value = encoded.data[d * encoded.frames + t];
            }
            targets.get_data_mut::<i32>()?[0] = tokens.last().copied().unwrap_or(self.blank as i32);
            request.set_tensor("encoder_outputs", &frame)?;
            request.set_tensor("targets", &targets)?;
            request.set_tensor("input_states_1", &state1)?;
            request.set_tensor("input_states_2", &state2)?;
            request.infer()?;

            let outputs = request.get_tensor("outputs")?;
            let values = outputs.get_data::<f32>()?;
            let token = argmax(&values[..vocab_size]);
            let step = argmax(&values[vocab_size..]);
            if token != self.blank {
                state1
                    .get_data_mut::<f32>()?
                    .copy_from_slice(request.get_tensor("output_states_1")?.get_data::<f32>()?);
                state2
                    .get_data_mut::<f32>()?
                    .copy_from_slice(request.get_tensor("output_states_2")?.get_data::<f32>()?);
                tokens.push(token as i32);
                emitted += 1;
            }
            if step > 0 {
                t += step;
                emitted = 0;
            } else if token == self.blank || emitted == MAX_TOKENS_PER_STEP {
                t += 1;
                emitted = 0;
            }
        }
        Ok(tokens)
    }
}

fn argmax(values: &[f32]) -> usize {
    let mut best = 0;
    for (i, &value) in values.iter().enumerate() {
        if value > values[best] {
            best = i;
        }
    }
    best
}

/// Read `piece id` lines. Returns pieces by id, with word markers as spaces, and the blank's id.
fn read_vocab(path: &Path) -> Result<(Vec<String>, usize)> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("{} konnte nicht gelesen werden", path.display()))?;
    let mut entries: HashMap<usize, String> = HashMap::new();
    for line in text.lines() {
        let (piece, id) = line
            .rsplit_once(' ')
            .with_context(|| format!("ungültige Zeile im Vokabular: {line}"))?;
        entries.insert(id.parse()?, piece.replace('\u{2581}', " "));
    }
    let mut vocab = vec![String::new(); entries.len()];
    let mut blank = None;
    for (id, piece) in entries {
        if piece == "<blk>" {
            blank = Some(id);
        }
        *vocab.get_mut(id).context("das Vokabular hat Lücken")? = piece;
    }
    Ok((
        vocab,
        blank.context("dem Vokabular fehlt das Leerzeichen-Token")?,
    ))
}

/// Whichever speech model was chosen.
pub enum Recognizer {
    Parakeet(Speech),
    Whisper(crate::whisper::Whisper),
}

impl Recognizer {
    pub fn transcribe(&mut self, audio: &[f32]) -> Result<Transcript> {
        match self {
            Recognizer::Parakeet(model) => model.transcribe(audio),
            Recognizer::Whisper(model) => model.transcribe(audio),
        }
    }

    pub fn device(&self) -> &str {
        match self {
            Recognizer::Parakeet(model) => &model.device,
            Recognizer::Whisper(model) => &model.device,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bucket_is_smallest_that_fits() {
        assert_eq!(choose_bucket(1, &[500, 2000]), Some(500));
        assert_eq!(choose_bucket(500, &[500, 2000]), Some(500));
        assert_eq!(choose_bucket(501, &[500, 2000]), Some(2000));
        assert_eq!(choose_bucket(2001, &[500, 2000]), None);
    }

    #[test]
    fn padding_only_extends_time() {
        let data: Vec<f32> = (0..MELS * 3).map(|i| i as f32).collect();
        let padded = pad_time(&data, 3, 5);
        assert_eq!(padded.len(), MELS * 5);
        assert_eq!(&padded[0..5], &[0.0, 1.0, 2.0, 0.0, 0.0]);
        assert_eq!(&padded[5..8], &[3.0, 4.0, 5.0]);
    }

    #[test]
    fn detokenize_matches_onnx_asr() {
        assert_eq!(
            detokenize(&[" Gu", "ten", " Mor", "gen", ",", " ich", "."]),
            "Guten Morgen, ich."
        );
        assert_eq!(detokenize(&[" a", " ", " b", " "]), "a b");
        assert_eq!(detokenize(&[" über", " 14", " %"]), "über 14%");
    }
}
