//! Whisper model catalogue and a resumable, checksum-verified downloader.

use anyhow::{bail, Context, Result};
use futures_util::StreamExt;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tauri::{AppHandle, Emitter};

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelInfo {
    pub id: &'static str,
    pub label: &'static str,
    pub file: &'static str,
    pub size: u64,
    #[serde(skip)]
    pub sha256: &'static str,
    #[serde(skip)]
    pub url: &'static str,
}

pub const DEFAULT_MODEL: &str = "large-v3-turbo-q8_0";

pub const MODELS: &[ModelInfo] = &[
    ModelInfo {
        id: "large-v3-turbo-q8_0",
        label: "Whisper large-v3-turbo (recommended, 874 MB)",
        file: "ggml-large-v3-turbo-q8_0.bin",
        size: 874_188_075,
        sha256: "317eb69c11673c9de1e1f0d459b253999804ec71ac4c23c17ecf5fbe24e259a1",
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q8_0.bin",
    },
    ModelInfo {
        id: "large-v3-turbo-q5_0",
        label: "Whisper large-v3-turbo, compact (574 MB)",
        file: "ggml-large-v3-turbo-q5_0.bin",
        size: 574_041_195,
        sha256: "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q5_0.bin",
    },
    ModelInfo {
        id: "large-v3-turbo",
        label: "Whisper large-v3-turbo, full precision (1.6 GB)",
        file: "ggml-large-v3-turbo.bin",
        size: 1_624_555_275,
        sha256: "1fc70f774d38eb169993ac391eea357ef47c88757ef72ee5943879b7e8e2bc69",
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo.bin",
    },
];

pub fn find(id: &str) -> Option<&'static ModelInfo> {
    MODELS.iter().find(|m| m.id == id)
}

pub fn path(models_dir: &Path, m: &ModelInfo) -> PathBuf {
    models_dir.join(m.file)
}

/// A model counts as installed when the final file exists with the right size.
/// (The hash is checked once, at download time, before the file gets its final name.)
pub fn is_installed(models_dir: &Path, m: &ModelInfo) -> bool {
    std::fs::metadata(path(models_dir, m)).map(|md| md.len() == m.size).unwrap_or(false)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub id: String,
    pub state: &'static str, // downloading | verifying | ready | error
    pub downloaded: u64,
    pub total: u64,
    pub error: Option<String>,
}

fn emit(app: &AppHandle, m: &ModelInfo, state: &'static str, downloaded: u64, error: Option<String>) {
    let _ = app.emit(
        "model-progress",
        Progress { id: m.id.into(), state, downloaded, total: m.size, error },
    );
}

fn url(m: &ModelInfo) -> String {
    m.url.to_string()
}

/// The optional meaning-search model (paraphrase-multilingual-MiniLM-L12-v2, int8 ONNX) and its
/// tokenizer. Both must be installed for meaning search.
pub static MEANING_FILES: [ModelInfo; 3] = [
    ModelInfo {
        id: "meaning-model",
        label: "Search by meaning: model",
        file: "meaning-minilm-l12-int8.onnx",
        size: 118_054_609,
        sha256: "d6ea442ff6a891daefed7c83b2f596fc5dc66bf697e4d006236f64f34bbcf4c8",
        url: "https://huggingface.co/Xenova/paraphrase-multilingual-MiniLM-L12-v2/resolve/main/onnx/model_int8.onnx",
    },
    ModelInfo {
        id: "meaning-tokenizer",
        label: "Search by meaning: tokenizer",
        file: "meaning-minilm-l12-tokenizer.json",
        size: 17_082_913,
        sha256: "b60b6b43406a48bf3638526314f3d232d97058bc93472ff2de930d43686fa441",
        url: "https://huggingface.co/Xenova/paraphrase-multilingual-MiniLM-L12-v2/resolve/main/tokenizer.json",
    },
    // Microsoft's ONNX Runtime 1.30.1 (signed; from onnxruntime-win-x64-1.30.1.zip), mirrored
    // on Mnemo's release page because Microsoft only ships it inside an 83 MB zip.
    ModelInfo {
        id: "meaning-runtime",
        label: "Search by meaning: ONNX Runtime",
        file: "onnxruntime-1.30.1.dll",
        size: 16_474_976,
        sha256: "cc183733e19c2728d347f0b1e3361716e95a24010bd16b56d5355150529eb3d7",
        url: "https://github.com/Erik-Fazlla/mnemo/releases/download/v0.7.0/onnxruntime-1.30.1.dll",
    },
];

/// Download with resume and retries (the network here drops DNS lookups now and then).
pub async fn download(app: &AppHandle, models_dir: &Path, m: &'static ModelInfo) -> Result<()> {
    std::fs::create_dir_all(models_dir)?;
    let part = models_dir.join(format!("{}.part", m.file));
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(60))
        .user_agent("Mnemo/0.1")
        .build()?;

    let mut attempt = 0u32;
    loop {
        attempt += 1;
        match download_once(app, &client, &part, m).await {
            Ok(()) => break,
            Err(e) if attempt < 12 => {
                log::warn!("model download attempt {attempt} failed: {e:#}");
                tokio_sleep(Duration::from_secs((2u64 << attempt.min(5)).min(60))).await;
            }
            Err(e) => {
                emit(app, m, "error", 0, Some(format!("{e:#}")));
                return Err(e);
            }
        }
    }

    emit(app, m, "verifying", m.size, None);
    let part2 = part.clone();
    let digest = tauri::async_runtime::spawn_blocking(move || sha256_file(&part2)).await??;
    if digest != m.sha256 {
        let _ = std::fs::remove_file(&part);
        let msg = "downloaded file failed its checksum; please retry".to_string();
        emit(app, m, "error", 0, Some(msg.clone()));
        bail!(msg);
    }
    std::fs::rename(&part, path(models_dir, m))?;
    emit(app, m, "ready", m.size, None);
    log::info!("model {} installed", m.id);
    Ok(())
}

async fn tokio_sleep(d: Duration) {
    let _ = tauri::async_runtime::spawn_blocking(move || std::thread::sleep(d)).await;
}

async fn download_once(app: &AppHandle, client: &reqwest::Client, part: &Path, m: &ModelInfo) -> Result<()> {
    let have = std::fs::metadata(part).map(|md| md.len()).unwrap_or(0);
    if have == m.size {
        return Ok(());
    }
    if have > m.size {
        std::fs::remove_file(part)?;
    }
    let have = std::fs::metadata(part).map(|md| md.len()).unwrap_or(0);
    let mut req = client.get(url(m));
    if have > 0 {
        req = req.header(reqwest::header::RANGE, format!("bytes={have}-"));
    }
    let resp = req.send().await.context("request failed")?;
    let status = resp.status();
    let resumed = status == reqwest::StatusCode::PARTIAL_CONTENT;
    if !status.is_success() {
        bail!("server answered {status}");
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(resumed)
        .truncate(!resumed)
        .open(part)?;
    let mut done = if resumed { have } else { 0 };
    let mut last_emit = std::time::Instant::now();
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.context("connection dropped")?;
        file.write_all(&chunk)?;
        done += chunk.len() as u64;
        if last_emit.elapsed() > Duration::from_millis(250) {
            emit(app, m, "downloading", done, None);
            last_emit = std::time::Instant::now();
        }
    }
    file.flush()?;
    if done != m.size {
        bail!("incomplete download ({done} of {} bytes)", m.size);
    }
    Ok(())
}

pub fn sha256_file(p: &Path) -> Result<String> {
    let mut f = std::fs::File::open(p)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_model_exists_and_ids_unique() {
        assert!(find(DEFAULT_MODEL).is_some());
        let mut ids: Vec<_> = MODELS.iter().map(|m| m.id).collect();
        ids.dedup();
        assert_eq!(ids.len(), MODELS.len());
    }

    #[test]
    fn installed_requires_exact_size() {
        let dir = tempfile::tempdir().unwrap();
        let m = &MODELS[0];
        assert!(!is_installed(dir.path(), m));
        std::fs::write(path(dir.path(), m), b"short").unwrap();
        assert!(!is_installed(dir.path(), m));
    }

    #[test]
    fn sha256_matches_known_vector() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("abc");
        std::fs::write(&p, b"abc").unwrap();
        assert_eq!(
            sha256_file(&p).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
