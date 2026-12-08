//! Unattended end-to-end check, enabled with MNEMO_SELFTEST=1.
//!
//! - default: records ~4 s from the real microphone via the same path as the tray toggle
//! - MNEMO_SELFTEST_WAV=<16 kHz mono PCM16 wav>: injects that file as a memo instead
//!
//! - MNEMO_SELFTEST_UPDATE=1: instead, checks GitHub for a newer version and downloads it,
//!   which verifies its signature (nothing is installed)
//!
//! Waits for transcription (downloading the model first if needed), writes
//! `<data>/selftest.json` and exits.

use crate::state::{lock, now_ms, year_month, AppState, Input};
use serde_json::json;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};

pub fn maybe_spawn(app: &AppHandle) {
    if std::env::var_os("MNEMO_SELFTEST").is_none() {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let result = if std::env::var_os("MNEMO_SELFTEST_UPDATE").is_some() {
            tauri::async_runtime::block_on(crate::updater::selftest(&app))
        } else {
            run(&app)
        };
        let report = result.unwrap_or_else(|e| json!({ "ok": false, "error": format!("{e:#}") }));
        let st = app.state::<AppState>();
        let out = st.paths.data.join("selftest.json");
        let _ = std::fs::write(&out, serde_json::to_vec_pretty(&report).unwrap_or_default());
        log::info!("selftest finished: {report}");
        app.exit(0);
    });
}

fn run(app: &AppHandle) -> anyhow::Result<serde_json::Value> {
    let st = app.state::<AppState>();
    std::thread::sleep(Duration::from_secs(2));
    crate::commands::start_download(app, &st);

    let id = if let Some(wav) = std::env::var_os("MNEMO_SELFTEST_WAV") {
        let started = now_ms();
        let id = ulid::Ulid::new().to_string();
        let (y, m) = year_month(started);
        let rel = format!("audio/{y:04}/{m:02}/{id}.wav");
        let abs = st.paths.resolve(&rel);
        std::fs::create_dir_all(abs.parent().unwrap())?;
        std::fs::copy(&wav, &abs)?;
        let ms = mnemo_core::wav::repair(&abs)?;
        let store = lock(&st.store);
        store.create_memo(&id, started, &rel, None)?;
        store.mark_recorded(&id, ms as i64)?;
        drop(store);
        st.wake_worker();
        id
    } else {
        let before = lock(&st.store).list(1, 0, None)?.first().map(|m| m.id.clone());
        st.send(Input::Toggle);
        std::thread::sleep(Duration::from_secs(4));
        st.send(Input::Toggle);
        std::thread::sleep(Duration::from_secs(2));
        let after = lock(&st.store).list(1, 0, None)?.first().map(|m| m.id.clone());
        match after {
            Some(a) if Some(&a) != before.as_ref() => a,
            _ => anyhow::bail!("no memo was created by the microphone recording"),
        }
    };

    let t = Instant::now();
    loop {
        let m = lock(&st.store).get(&id)?.ok_or_else(|| anyhow::anyhow!("memo vanished"))?;
        let done = matches!(m.status.as_str(), "done" | "failed");
        if done || t.elapsed() > Duration::from_secs(45 * 60) {
            // Compression runs right after the transcript is saved: give it a moment.
            let mut m = m;
            let compress = lock(&st.settings).compress_audio;
            let wait = Instant::now();
            while compress && m.status.as_str() == "done" && !m.audio_path.ends_with(".ogg") && wait.elapsed() < Duration::from_secs(20) {
                std::thread::sleep(Duration::from_millis(250));
                m = lock(&st.store).get(&id)?.ok_or_else(|| anyhow::anyhow!("memo vanished"))?;
            }
            let audio = st.paths.resolve(&m.audio_path);
            let audio_bytes = std::fs::metadata(&audio).map(|x| x.len()).ok();
            let wav_left = audio.with_extension("wav").exists() && m.audio_path.ends_with(".ogg");
            let decoded_ms = mnemo_core::opus_file::read_any(&audio).ok().map(|s| s.len() as i64 / 16);
            return Ok(json!({
                "ok": m.status.as_str() == "done",
                "id": m.id,
                "status": m.status.as_str(),
                "durationMs": m.duration_ms,
                "transcript": m.transcript,
                "language": m.language,
                "engine": m.engine,
                "error": m.error,
                "waitedSecs": t.elapsed().as_secs(),
                "audioPath": m.audio_path,
                "audioBytes": audio_bytes,
                "audioDecodedMs": decoded_ms,
                "wavLeftBehind": wav_left,
            }));
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}
