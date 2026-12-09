//! Search by meaning: an optional small multilingual sentence model (see `model::MEANING_FILES`)
//! turns each transcript into a vector; a query matches memos whose vectors point the same way,
//! so "pricing" finds «πόσα να χρεώσω». Everything runs locally on the CPU.
//!
//! Never in the way of recording: the indexer only works while nothing is being recorded or
//! transcribed, a few memos at a time, and the model is unloaded when unused.

use crate::model::{self, MEANING_FILES};
use crate::state::{lock, AppState};
use anyhow::{anyhow, Result};
use ort::session::Session;
use ort::value::Tensor;
use std::sync::atomic::Ordering;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

/// Stored with each vector, so a different model later re-indexes everything.
pub const MODEL_ID: &str = "minilm-l12-int8";
/// The model was trained on pieces this long (in tokens, with the two special tokens).
const PIECE: usize = 128;
/// Cosine similarity a memo needs to count as "similar" (from the 2026-12-10 spike).
pub const MIN_SCORE: f32 = 0.32;
/// Unload the model after this long without use (~150 MB of RAM).
const IDLE_UNLOAD: Duration = Duration::from_secs(300);
/// XLM-R special tokens used by this tokenizer.
const BOS: u32 = 0;
const EOS: u32 = 2;

struct Embedder {
    session: Session,
    tokenizer: tokenizers::Tokenizer,
    last_used: Instant,
}

static EMBEDDER: Mutex<Option<Embedder>> = Mutex::new(None);
static ENV: std::sync::OnceLock<Option<ort::environment::Environment>> = std::sync::OnceLock::new();

/// Microsoft's onnxruntime.dll is 64-bit x86 and picks its CPU code paths at run time.
/// It is loaded only once meaning search is installed and used: mnemo.exe itself has no
/// ONNX Runtime code, so a problem there can never stop the app or recording.
pub fn cpu_supported() -> bool {
    cfg!(target_arch = "x86_64")
}

pub fn installed(st: &AppState) -> bool {
    MEANING_FILES.iter().all(|f| model::is_installed(&st.paths.models, f))
}

/// Installed and usable on this PC.
pub fn available(st: &AppState) -> bool {
    cpu_supported() && installed(st)
}

fn load(st: &AppState) -> Result<Embedder> {
    let env = ENV
        .get_or_init(|| {
            let dll = model::path(&st.paths.models, &MEANING_FILES[2]);
            match ort::init_from(&dll) {
                Ok(b) => b.with_name("mnemo").with_telemetry(false).build().map_err(|e| log::error!("onnxruntime: {e}")).ok(),
                Err(e) => {
                    log::error!("onnxruntime.dll: {e}");
                    None
                }
            }
        })
        .as_ref()
        .ok_or_else(|| anyhow!("ONNX Runtime could not start"))?;
    let t = Instant::now();
    let tokenizer = tokenizers::Tokenizer::from_file(model::path(&st.paths.models, &MEANING_FILES[1]))
        .map_err(|e| anyhow!("tokenizer: {e}"))?;
    let session = Session::builder(env)
        .map_err(|e| anyhow!("{e}"))?
        // Two threads: quick enough (a memo takes milliseconds) and leaves the CPU to the rest.
        .with_intra_threads(2)
        .map_err(|e| anyhow!("{e}"))?
        .commit_from_file(model::path(&st.paths.models, &MEANING_FILES[0]))
        .map_err(|e| anyhow!("model: {e}"))?;
    log::info!("meaning model loaded in {:.1}s", t.elapsed().as_secs_f32());
    Ok(Embedder { session, tokenizer, last_used: Instant::now() })
}

impl Embedder {
    /// Mean-pooled, normalised vector of one piece of token ids (already with BOS/EOS).
    fn piece(&mut self, ids: Vec<i64>) -> Result<Vec<f32>> {
        let n = ids.len();
        let out = self.session.run(ort::inputs![
            "input_ids" => Tensor::from_array(([1usize, n], ids))?,
            "attention_mask" => Tensor::from_array(([1usize, n], vec![1i64; n]))?,
            "token_type_ids" => Tensor::from_array(([1usize, n], vec![0i64; n]))?,
        ])?;
        let (shape, data) = out["last_hidden_state"].try_extract_tensor::<f32>()?;
        let dim = *shape.last().ok_or_else(|| anyhow!("bad output shape"))? as usize;
        let mut v = vec![0f32; dim];
        for t in 0..n {
            for (d, x) in v.iter_mut().enumerate() {
                *x += data[t * dim + d];
            }
        }
        Ok(normalised(v))
    }

    /// Vector of a whole text: long texts are cut into model-sized pieces and averaged.
    fn embed(&mut self, text: &str) -> Result<Vec<f32>> {
        self.last_used = Instant::now();
        let enc = self.tokenizer.encode(text, false).map_err(|e| anyhow!("{e}"))?;
        let ids = enc.get_ids();
        if ids.is_empty() {
            return Err(anyhow!("empty text"));
        }
        let mut sum: Vec<f32> = Vec::new();
        for chunk in ids.chunks(PIECE - 2).take(16) {
            let piece: Vec<i64> = std::iter::once(BOS).chain(chunk.iter().copied()).chain(Some(EOS)).map(i64::from).collect();
            let v = self.piece(piece)?;
            if sum.is_empty() {
                sum = v;
            } else {
                sum.iter_mut().zip(v).for_each(|(a, b)| *a += b);
            }
        }
        Ok(normalised(sum))
    }
}

fn normalised(mut v: Vec<f32>) -> Vec<f32> {
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 0.0 {
        v.iter_mut().for_each(|x| *x /= norm);
    }
    v
}

/// Embeds `text`, loading the model if needed.
fn embed(st: &AppState, text: &str) -> Result<Vec<f32>> {
    let mut guard = EMBEDDER.lock().unwrap_or_else(|p| p.into_inner());
    embed_locked(st, &mut guard, text)
}

fn embed_locked(st: &AppState, guard: &mut Option<Embedder>, text: &str) -> Result<Vec<f32>> {
    if guard.is_none() {
        *guard = Some(load(st)?);
    }
    let e = guard.as_mut().ok_or_else(|| anyhow!("model not loaded"))?;
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| e.embed(text))).map_err(|_| anyhow!("embedding crashed"))?
}

/// Memos whose meaning is close to `query`: (memo id, score), best first, at most `limit`.
/// Empty when the model isn't installed or anything goes wrong (search then stays plain).
pub fn search(st: &AppState, query: &str, limit: usize) -> Vec<(String, f32)> {
    if query.trim().chars().count() < 3 || !available(st) {
        return Vec::new();
    }
    // Never wait behind the indexer, and never load the model while speech is busy.
    let mut guard = match EMBEDDER.try_lock() {
        Ok(g) => g,
        Err(std::sync::TryLockError::Poisoned(p)) => p.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => return Vec::new(),
    };
    if guard.is_none() && speech_busy(st) {
        return Vec::new();
    }
    let q = embed_locked(st, &mut guard, query);
    drop(guard);
    let q = match q {
        Ok(q) => q,
        Err(e) => {
            log::warn!("meaning search: {e:#}");
            return Vec::new();
        }
    };
    let vectors = match lock(&st.store).vectors(MODEL_ID) {
        Ok(v) => v,
        Err(e) => {
            log::warn!("meaning search: {e:#}");
            return Vec::new();
        }
    };
    let mut scored: Vec<(String, f32)> = vectors
        .into_iter()
        .filter(|(_, v)| v.len() == q.len())
        .map(|(id, v)| {
            let score = v.iter().zip(&q).map(|(a, b)| a * b).sum::<f32>();
            (id, score)
        })
        .filter(|(_, s)| *s >= MIN_SCORE)
        .collect();
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
    scored.truncate(limit);
    scored
}

/// True while the speech side is busy: recording, transcribing or a dictation waiting.
fn speech_busy(st: &AppState) -> bool {
    st.recording.load(Ordering::SeqCst) || lock(&st.transcribing).is_some() || !lock(&st.dictations).is_empty()
}

/// Background indexer: gives every transcribed memo a vector, a few at a time, only while the
/// speech side is idle. Unloads the model when it hasn't been used for a while.
pub fn spawn(app: AppHandle) {
    let _ = std::thread::Builder::new().name("meaning".into()).spawn(move || {
        let mut announced = (-1i64, -1i64);
        loop {
            std::thread::sleep(Duration::from_secs(3));
            let st = app.state::<AppState>();
            {
                let mut guard = EMBEDDER.lock().unwrap_or_else(|p| p.into_inner());
                if guard.as_ref().is_some_and(|e| e.last_used.elapsed() > IDLE_UNLOAD) {
                    *guard = None;
                    log::info!("meaning model unloaded (idle)");
                }
            }
            if !available(&st) || speech_busy(&st) {
                continue;
            }
            let batch = match lock(&st.store).missing_vectors(MODEL_ID, 8) {
                Ok(b) => b,
                Err(e) => {
                    log::warn!("meaning index: {e:#}");
                    continue;
                }
            };
            for (id, text) in batch {
                if speech_busy(&st) {
                    break;
                }
                match embed(&st, &text) {
                    Ok(v) => {
                        // Only if the text is still what was read (it may have been edited meanwhile).
                        if let Err(e) = lock(&st.store).set_vector(&id, MODEL_ID, &v, &text) {
                            log::warn!("meaning index {id}: {e:#}");
                        }
                    }
                    Err(e) => {
                        log::warn!("meaning index {id}: {e:#}; trying again later");
                        std::thread::sleep(Duration::from_secs(60));
                        break;
                    }
                }
            }
            let progress = lock(&st.store).vector_progress(MODEL_ID);
            if let Ok(p) = progress {
                if p != announced {
                    announced = p;
                    let _ = app.emit("meaning-progress", p);
                }
            }
        }
    });
}

/// Downloads the files (model, tokenizer, runtime). Progress goes out as "model-progress" events
/// with the file's id.
pub async fn download(app: &AppHandle) -> Result<()> {
    let dir = app.state::<AppState>().paths.models.clone();
    for f in &MEANING_FILES {
        if !model::is_installed(&dir, f) {
            model::download(app, &dir, f).await?;
        }
    }
    Ok(())
}

/// Removes the model files and every stored vector.
pub fn remove(st: &AppState) -> Result<()> {
    // Held throughout, so neither the indexer nor a search can load the model again meanwhile.
    let mut guard = EMBEDDER.lock().unwrap_or_else(|p| p.into_inner());
    *guard = None;
    lock(&st.store).clear_vectors()?;
    for f in &MEANING_FILES {
        let p = model::path(&st.paths.models, f);
        match std::fs::remove_file(&p) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            // onnxruntime.dll stays locked once loaded; it goes with the next download or restart.
            Err(e) if f.id == "meaning-runtime" => log::info!("onnxruntime.dll kept until restart: {e}"),
            Err(e) => return Err(e.into()),
        }
    }
    drop(guard);
    Ok(())
}
