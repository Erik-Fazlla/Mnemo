//! Unattended end-to-end check, enabled with MNEMO_SELFTEST=1.
//!
//! - default: records ~4 s from the real microphone via the same path as the tray toggle
//! - MNEMO_SELFTEST_WAV=<16 kHz mono PCM16 wav>: injects that file as a memo instead
//!
//! - MNEMO_SELFTEST_DICTATION=<16 kHz mono PCM16 wav>: instead, runs that file through the
//!   dictation path, which types the text into whatever window has the focus
//!
//! - MNEMO_SELFTEST_MEANING=1: instead, adds Greek/English typed notes, waits for the
//!   meaning-search index (the model files must already be in the models folder) and runs
//!   a few searches
//!
//! - MNEMO_SELFTEST_UPDATE=1: instead, checks GitHub for a newer version and downloads it,
//!   which verifies its signature (nothing is installed)
//!
//! - MNEMO_SELFTEST_ATTACH=1: instead, pastes a picture into a typed note in the real window,
//!   attaches a file, and checks that both are stored and that the thumbnails load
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
        } else if std::env::var_os("MNEMO_SELFTEST_ATTACH").is_some() {
            attach(&app)
        } else if std::env::var_os("MNEMO_SELFTEST_MEANING").is_some() {
            meaning(&app)
        } else if let Some(wav) = std::env::var_os("MNEMO_SELFTEST_DICTATION") {
            dictation(&app, std::path::Path::new(&wav))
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

/// Feeds a recorded clip through the dictation path as if the dictation key had just been
/// released, and waits until it has been typed.
fn dictation(app: &AppHandle, wav: &std::path::Path) -> anyhow::Result<serde_json::Value> {
    let st = app.state::<AppState>();
    std::thread::sleep(Duration::from_secs(2));
    // Time only the dictation: get the model in place first.
    let info = {
        let id = lock(&st.settings).model.clone();
        crate::model::find(&id).unwrap_or(&crate::model::MODELS[0])
    };
    if !crate::model::is_installed(&st.paths.models, info) {
        crate::commands::start_download(app, &st);
        while !crate::model::is_installed(&st.paths.models, info) {
            std::thread::sleep(Duration::from_millis(500));
        }
    }
    let id = ulid::Ulid::new().to_string();
    std::fs::create_dir_all(&st.paths.dictation)?;
    let abs = st.paths.dictation.join(format!("{id}.wav"));
    std::fs::copy(wav, &abs)?;
    let ms = mnemo_core::wav::repair(&abs)?;
    let t = Instant::now();
    lock(&st.dictations).push_back(crate::state::Dictation {
        id: id.clone(),
        abs_path: abs.clone(),
        started_at: now_ms(),
        duration_ms: ms,
        ctx: None,
        stopped: t,
    });
    st.wake_worker();
    while (abs.exists() || !lock(&st.dictations).is_empty()) && t.elapsed() < Duration::from_secs(45 * 60) {
        std::thread::sleep(Duration::from_millis(50));
    }
    let done_ms = t.elapsed().as_millis();
    // Let the clipboard restore finish before the process exits.
    std::thread::sleep(Duration::from_secs(1));
    let saved = lock(&st.store).get(&id)?.map(|m| m.transcript);
    Ok(json!({ "ok": !abs.exists(), "id": id, "audioMs": ms, "handledMs": done_ms, "savedAsMemo": saved }))
}

/// Runs in the library window: opens the memo, pastes a drawn picture, attaches a file, waits for
/// the thumbnails and reports by writing its findings into the memo's text.
const ATTACH_JS: &str = r#"(async () => {
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  const until = async (f) => { for (let i = 0; i < 100; i++) { const v = f(); if (v) return v; await wait(100); } return null; };
  const invoke = window.__TAURI_INTERNALS__.invoke;
  const out = {};
  const blocked = [];
  document.addEventListener("securitypolicyviolation", (e) => blocked.push(e.blockedURI + " " + e.effectiveDirective));
  try {
    (await until(() => document.getElementById("memo-" + ID))).click();
    await until(() => document.querySelector(".row.selected")?.id === "memo-" + ID && document.querySelector(".files"));
    await wait(500);
    const area = document.querySelector(".transcript textarea");
    out.open = [...document.querySelectorAll(".row.selected")].map((r) => r.id).join();
    out.dialog = document.querySelector(".modal, dialog[open]")?.textContent;
    const c = document.createElement("canvas");
    c.width = 320; c.height = 200;
    c.getContext("2d").fillRect(0, 0, 320, 200);
    const blob = await new Promise((r) => c.toBlob(r));
    const data = new DataTransfer();
    data.items.add(new File([blob], "image.png", { type: "image/png" }));
    const paste = new ClipboardEvent("paste", { clipboardData: data, bubbles: true, cancelable: true });
    area.dispatchEvent(paste);
    out.pasteHandled = paste.defaultPrevented;
    out.attach = await invoke("attach_files", { id: ID, paths: [FILE], allowLarge: false });
    const loaded = () => {
      const imgs = [...document.querySelectorAll(".thumb img")];
      imgs.forEach((i) => (i.loading = "eager"));
      return imgs.length === 2 && imgs.every((i) => i.naturalWidth === 320) && imgs.length;
    };
    out.thumbnails = await until(loaded);
  } catch (e) { out.error = String(e); }
  out.images = [...document.querySelectorAll(".thumb img")].map((i) => [i.src, i.complete, i.naturalWidth]);
  out.files = document.querySelector(".files")?.innerText;
  out.blocked = blocked;
  out.toasts = [...document.querySelectorAll(".toast")].map((t) => t.textContent);
  await invoke("update_transcript", { id: ID, text: "REPORT" + JSON.stringify(out) });
})()"#;

fn attach(app: &AppHandle) -> anyhow::Result<serde_json::Value> {
    use tauri::Emitter;
    let st = app.state::<AppState>();
    std::thread::sleep(Duration::from_secs(3));
    let id = ulid::Ulid::new().to_string();
    lock(&st.store).create_text_memo(&id, now_ms(), "attachment self-test")?;
    app.emit("memos-changed", ())?;
    let win = app.get_webview_window("main").ok_or_else(|| anyhow::anyhow!("no main window"))?;
    let t = Instant::now();
    // The pasted picture is stored first; its bytes then come back as the "file from disk".
    let file = st.paths.data.join("Δοκιμή [1] #2.svg");
    let js = |file: &std::path::Path| {
        ATTACH_JS.replace("ID", &json!(id).to_string()).replace("FILE", &json!(file.to_string_lossy()).to_string())
    };
    std::fs::write(&file, r#"<svg xmlns="http://www.w3.org/2000/svg" width="320" height="200"/>"#)?;
    win.eval(js(&file))?;
    let report = loop {
        let text = lock(&st.store).get(&id)?.and_then(|m| m.transcript).unwrap_or_default();
        if let Some(r) = text.strip_prefix("REPORT") {
            break serde_json::from_str::<serde_json::Value>(r)?;
        }
        anyhow::ensure!(t.elapsed() < Duration::from_secs(40), "the window did not report back");
        std::thread::sleep(Duration::from_millis(200));
    };
    let _ = std::fs::remove_file(&file);
    let stored = lock(&st.store).attachments(&id)?;
    let on_disk = stored.iter().filter(|a| st.paths.resolve(&a.path).is_file()).count();
    Ok(json!({
        "ok": report["thumbnails"] == 2 && on_disk == 2,
        "window": report,
        "stored": stored.iter().map(|a| format!("{} ({} bytes)", a.path, a.size)).collect::<Vec<_>>(),
        "onDisk": on_disk,
    }))
}

fn meaning(app: &AppHandle) -> anyhow::Result<serde_json::Value> {
    let st = app.state::<AppState>();
    anyhow::ensure!(crate::meaning::available(&st), "meaning model not installed or CPU unsupported");
    let notes = [
        "How much should I charge the new client for the website?",
        "Πόσα να χρεώσω τον πελάτη για το site;",
        "Remind me to call the dentist on Monday",
        "Να πάρω τηλέφωνο τον οδοντίατρο τη Δευτέρα",
        "Buy milk, eggs and coffee beans",
        "Να αγοράσω γάλα και αυγά",
        "I need to refactor the login code, the tests keep failing",
    ];
    let mut ids = Vec::new();
    for (i, text) in notes.iter().enumerate() {
        let id = ulid::Ulid::new().to_string();
        let store = lock(&st.store);
        store.create_text_memo(&id, now_ms() - i as i64 * 1000, text)?;
        ids.push((id, *text));
    }
    let t = Instant::now();
    loop {
        let (done, total) = lock(&st.store).vector_progress(crate::meaning::MODEL_ID)?;
        let ours = ids.iter().filter(|(id, _)| lock(&st.store).vectors(crate::meaning::MODEL_ID).map(|v| v.iter().any(|(x, _)| x == id)).unwrap_or(false)).count();
        if ours == ids.len() {
            log::info!("selftest: indexed {done}/{total} in {:.1}s", t.elapsed().as_secs_f32());
            break;
        }
        anyhow::ensure!(t.elapsed() < Duration::from_secs(600), "indexing timed out at {done}/{total}");
        std::thread::sleep(Duration::from_millis(200));
    }
    let index_s = t.elapsed().as_secs_f32();
    let mut results = serde_json::Map::new();
    for q in ["pricing", "γιατρός", "groceries", "ψώνια", "bug in authentication"] {
        let t = Instant::now();
        let hits = crate::meaning::search(&st, q, 5);
        let ms = t.elapsed().as_millis();
        let texts: Vec<String> = hits
            .iter()
            .filter_map(|(id, s)| ids.iter().find(|(i, _)| i == id).map(|(_, t)| format!("{s:.2} {t}")))
            .collect();
        results.insert(q.into(), json!({ "ms": ms, "hits": texts }));
    }
    Ok(json!({ "ok": true, "indexSeconds": index_s, "searches": results }))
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
        let before = lock(&st.store).list(1, 0, None, None)?.first().map(|m| m.id.clone());
        st.send(Input::Toggle);
        std::thread::sleep(Duration::from_secs(4));
        st.send(Input::Toggle);
        std::thread::sleep(Duration::from_secs(2));
        let after = lock(&st.store).list(1, 0, None, None)?.first().map(|m| m.id.clone());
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
