//! Replace a transcribed memo's WAV with a ~10x smaller Ogg Opus file (Settings → "Compress
//! recordings"). Runs after each transcription, and once at startup for older memos.
//! The WAV is deleted only after the Opus file is written, checked and recorded in the database.

use crate::state::{lock, AppState};
use anyhow::{Context as _, Result};
use tauri::{AppHandle, Emitter, Manager};

fn ogg_rel(rel: &str) -> Option<String> {
    let lower = rel.to_ascii_lowercase();
    lower.ends_with(".wav").then(|| format!("{}.ogg", &rel[..rel.len() - 4]))
}

/// Compress one memo's audio. Returns the bytes saved, or None if there was nothing to do.
pub fn compress_one(st: &AppState, id: &str, rel: &str) -> Result<Option<u64>> {
    let Some(new_rel) = ogg_rel(rel) else { return Ok(None) };
    let wav = st.paths.resolve(rel);
    let ogg = st.paths.resolve(&new_rel);
    let wav_len = match std::fs::metadata(&wav) {
        Ok(m) => m.len(),
        Err(_) => return Ok(None), // recording missing: leave the memo as it is
    };
    let ogg_len = mnemo_core::opus_file::compress_wav(&wav, &ogg).with_context(|| format!("compress {}", wav.display()))?;
    if !lock(&st.store).set_audio_path(id, rel, &new_rel)? {
        // The memo was deleted or changed meanwhile: keep its WAV.
        let _ = std::fs::remove_file(&ogg);
        return Ok(None);
    }
    if let Err(e) = std::fs::remove_file(&wav) {
        log::info!("compress {id}: WAV kept for now ({e}); removed at next start");
    }
    Ok(Some(wav_len.saturating_sub(ogg_len)))
}

/// Remove WAVs left next to an already-compressed memo (e.g. the file was open in the player).
fn clean_leftovers(st: &AppState) {
    let paths = lock(&st.store).compressed_paths().unwrap_or_default();
    for rel in paths {
        let wav = st.paths.resolve(&rel).with_extension("wav");
        if wav.exists() && st.paths.resolve(&rel).exists() {
            let _ = std::fs::remove_file(&wav);
        }
    }
}

/// Compress every older memo still stored as WAV. Safe to run any time; skips what is done.
pub fn backlog(app: &AppHandle) -> Result<(usize, u64)> {
    let st = app.state::<AppState>();
    clean_leftovers(&st);
    let todo = lock(&st.store).uncompressed()?;
    let (mut n, mut saved) = (0usize, 0u64);
    for (id, rel) in todo {
        if !lock(&st.settings).compress_audio {
            break; // turned off meanwhile
        }
        match compress_one(&st, &id, &rel) {
            Ok(Some(b)) => {
                n += 1;
                saved += b;
                crate::exporter::sync_in_background(app, &id);
            }
            Ok(None) => {}
            Err(e) => log::warn!("{e:#}"),
        }
    }
    if n > 0 {
        log::info!("compressed {n} older recordings, saved {} MB", saved / 1_000_000);
        let _ = app.emit("memos-changed", ());
    }
    Ok((n, saved))
}

pub fn spawn_backlog(app: &AppHandle) {
    let app = app.clone();
    let _ = std::thread::Builder::new().name("compress".into()).spawn(move || {
        if lock(&app.state::<AppState>().settings).compress_audio {
            if let Err(e) = backlog(&app) {
                log::warn!("compress backlog: {e:#}");
            }
        }
    });
}


#[cfg(test)]
mod tests {
    use super::ogg_rel;

    #[test]
    fn only_wav_gets_a_new_name() {
        assert_eq!(ogg_rel("audio/2026/12/A.wav").as_deref(), Some("audio/2026/12/A.ogg"));
        assert_eq!(ogg_rel("audio/A.WAV").as_deref(), Some("audio/A.ogg"));
        assert_eq!(ogg_rel("audio/A.ogg"), None);
        assert_eq!(ogg_rel(""), None);
    }
}
