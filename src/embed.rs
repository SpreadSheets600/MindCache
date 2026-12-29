use std::{
    path::{Path, PathBuf},
    sync::{
        Mutex, MutexGuard,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::Duration,
};

use anyhow::{Context, Result};
use ort::{environment::Environment, session::Session, value::Tensor};
use serde_json::{Value, json};
use tokenizers::{EncodeOptions, Tokenizer};

use crate::{media, model, worker::Worker};

pub const DIMENSIONS: usize = 768;
const FEATURE_SIZE: usize = 512;
const MAX_TOKENS: usize = 1024;
const CALL_TIMEOUT: Duration = Duration::from_secs(120);
const IDLE: Duration = Duration::from_secs(60);

pub struct Model {
    environment: Environment,
    directory: PathBuf,
    tokenizer: Tokenizer,
    text: Session,
    vision: Option<Session>,
}

impl Model {
    pub fn load(data: &Path) -> Result<Self> {
        let directory = model::directory(data);
        let environment = ort::init().with_telemetry(false).build()?;
        let tokenizer = tokenizers::from_file(directory.join("tokenizer.json"))
            .map_err(|error| anyhow::anyhow!("could not read the tokenizer: {error}"))?;
        let text = session(&environment, &directory.join("model_q4.onnx"))?;
        Ok(Self {
            environment,
            directory,
            tokenizer,
            text,
            vision: None,
        })
    }

    pub fn query(&mut self, text: &str) -> Result<Vec<u8>> {
        self.text(&format!("task: search result | query: {text}"))
    }

    pub fn document(&mut self, title: &str, text: &str) -> Result<Vec<u8>> {
        let title = if title.is_empty() { "none" } else { title };
        self.text(&format!("title: {title} | text: {text}"))
    }

    pub fn image(&mut self, jpeg: &[u8]) -> Result<Vec<u8>> {
        let patches = media::patches(jpeg)?;
        if self.vision.is_none() {
            let path = self.directory.join("vision_encoder_q4.onnx");
            self.vision = Some(session(&self.environment, &path)?);
        }
        let vision = self.vision.as_mut().context("vision model is not loaded")?;
        let outputs = vision.run(ort::inputs![
            "pixel_values" => Tensor::from_array(([1, patches.count, media::PATCH_VALUES], patches.values))?,
            "pixel_position_ids" => Tensor::from_array(([1, patches.count, 2], patches.positions))?,
        ])?;
        let features = outputs[0].try_extract_tensor::<f32>()?.1.to_vec();
        drop(outputs);

        let mut ids = vec![self.token("<bos>")?, self.token("<|image>")?];
        ids.resize(
            ids.len() + features.len() / FEATURE_SIZE,
            self.token("<|image|>")?,
        );
        ids.extend([self.token("<image|>")?, self.token("<eos>")?]);
        self.run(ids, features)
    }

    fn text(&mut self, prompt: &str) -> Result<Vec<u8>> {
        let encodings = self
            .tokenizer
            .encode(prompt, &EncodeOptions::default())
            .wait()
            .map_err(|error| anyhow::anyhow!("could not read the text: {error}"))?;
        let all = encodings.first().context("the text is empty")?.ids();
        let mut ids: Vec<i64> = all.iter().take(MAX_TOKENS).map(|&id| id.into()).collect();
        if all.len() > MAX_TOKENS {
            ids[MAX_TOKENS - 1] = self.token("<eos>")?;
        }
        self.run(ids, Vec::new())
    }

    fn token(&self, name: &str) -> Result<i64> {
        self.tokenizer
            .token_to_id(name)
            .map(i64::from)
            .with_context(|| format!("the tokenizer has no {name} token"))
    }

    fn run(&mut self, ids: Vec<i64>, image: Vec<f32>) -> Result<Vec<u8>> {
        let length = ids.len();
        let empty = || Tensor::from_array(([0, FEATURE_SIZE], Vec::<f32>::new()));
        let outputs = self.text.run(ort::inputs![
            "input_ids" => Tensor::from_array(([1, length], ids))?,
            "attention_mask" => Tensor::from_array(([1, length], vec![1_i64; length]))?,
            "image_features" => Tensor::from_array(([image.len() / FEATURE_SIZE, FEATURE_SIZE], image))?,
            "video_features" => empty()?,
            "audio_features" => empty()?,
        ])?;
        let (_, vector) = outputs["sentence_embedding"].try_extract_tensor::<f32>()?;
        Ok(quantize(&vector[..DIMENSIONS]))
    }
}

fn session(environment: &Environment, path: &Path) -> ort::Result<Session> {
    let threads = thread::available_parallelism().map_or(2, |count| count.get() / 2);
    let mut builder = Session::builder(environment)?
        .with_intra_threads(threads.clamp(1, 4))?
        .with_intra_op_spinning(false)?;
    builder.commit_from_file(path)
}

pub fn quantize(vector: &[f32]) -> Vec<u8> {
    let largest = vector
        .iter()
        .fold(f32::MIN_POSITIVE, |top, value| top.max(value.abs()));
    vector
        .iter()
        .map(|value| ((value / largest * 127.0).round() as i8).cast_unsigned())
        .collect()
}

pub fn similarity(left: &[u8], right: &[u8]) -> f32 {
    let (mut dot, mut left_square, mut right_square) = (0_i32, 0_i32, 0_i32);
    for (&a, &b) in left.iter().zip(right) {
        let (a, b) = (i32::from(a.cast_signed()), i32::from(b.cast_signed()));
        dot += a * b;
        left_square += a * a;
        right_square += b * b;
    }
    dot as f32 / ((left_square as f32).sqrt() * (right_square as f32).sqrt()).max(1.0)
}

pub struct Embedder {
    worker: Mutex<Worker>,
    waiting: AtomicUsize,
    last_query: Mutex<Option<(String, Vec<u8>)>>,
}

impl Embedder {
    pub fn new(data: &Path) -> Self {
        Self {
            worker: Mutex::new(Worker::new(data)),
            waiting: AtomicUsize::new(0),
            last_query: Mutex::new(None),
        }
    }

    pub fn query(&self, text: &str) -> Result<Vec<u8>> {
        if let Some((known, vector)) = &*lock(&self.last_query)
            && known == text
        {
            return Ok(vector.clone());
        }
        self.waiting.fetch_add(1, Ordering::SeqCst);
        let mut worker = lock(&self.worker);
        self.waiting.fetch_sub(1, Ordering::SeqCst);
        let vector = call(&mut worker, json!({"op": "query", "text": text}), &[])?;
        *lock(&self.last_query) = Some((text.to_owned(), vector.clone()));
        Ok(vector)
    }

    pub fn document(&self, title: &str, text: &str) -> Result<Vec<u8>> {
        let header = json!({"op": "document", "title": title, "text": text});
        call(&mut self.background_turn(), header, &[])
    }

    pub fn image(&self, jpeg: &[u8]) -> Result<Vec<u8>> {
        call(&mut self.background_turn(), json!({"op": "image"}), jpeg)
    }

    pub fn loaded(&self) -> bool {
        self.worker
            .try_lock()
            .map_or(true, |worker| worker.running())
    }

    pub fn unload_if_idle(&self) {
        if let Ok(mut worker) = self.worker.try_lock() {
            worker.stop_if_idle(IDLE);
        }
    }

    fn background_turn(&self) -> MutexGuard<'_, Worker> {
        while self.waiting.load(Ordering::SeqCst) > 0 {
            thread::sleep(Duration::from_millis(5));
        }
        lock(&self.worker)
    }
}

fn call(worker: &mut Worker, header: Value, body: &[u8]) -> Result<Vec<u8>> {
    let reply = worker.call(header, body, CALL_TIMEOUT)?;
    anyhow::ensure!(
        reply.body.len() == DIMENSIONS,
        "the model returned no vector"
    );
    Ok(reply.body)
}

pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantized_vectors_keep_their_angle() {
        let left: Vec<f32> = (0..DIMENSIONS)
            .map(|i| (i as f32 * 0.7).sin() * 0.03)
            .collect();
        let right: Vec<f32> = (0..DIMENSIONS)
            .map(|i| (i as f32 * 0.7 + 0.8).sin() * 0.03)
            .collect();
        let exact = {
            let dot: f32 = left.iter().zip(&right).map(|(a, b)| a * b).sum();
            let norm = |v: &[f32]| v.iter().map(|x| x * x).sum::<f32>().sqrt();
            dot / (norm(&left) * norm(&right))
        };
        let found = similarity(&quantize(&left), &quantize(&right));
        assert!(
            (found - exact).abs() < 0.005,
            "{found} differs from {exact}"
        );
        assert!((similarity(&quantize(&left), &quantize(&left)) - 1.0).abs() < 1e-4);
    }
}
