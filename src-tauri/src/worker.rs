//! Background transcription worker. Pulls jobs from the database (the queue), keeps the
//! model warm for 10 minutes after the last job, then unloads it to free GPU memory.
//! A panic or a model that won't load never stops the worker: it logs, backs off and continues.

use chrono::TimeZone;
use crate::model;
use crate::state::{lock, AppState};
use crate::transcriber::{Options, Transcriber, Whisper};
use crate::tray;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

const KEEP_WARM: Duration = Duration::from_secs(600);
const LOAD_RETRY: Duration = Duration::from_secs(30);
/// Waveform points stored per memo.
const PEAKS: usize = 64;
/// Reload the list after this many backfilled waveforms (and when the backfill finishes).
const BACKFILL_BATCH: u32 = 25;

pub fn spawn(app: AppHandle) {
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    *lock(&app.state::<AppState>().worker) = Some(tx);
    std::thread::Builder::new()
        .name("transcriber".into())
        .spawn(move || run(app, rx))
        .expect("spawn worker thread");
}

type Engine = Option<(String, Box<dyn Transcriber>)>;

/// Wait for a wake-up or the timeout. Returns false when the app is shutting down.
fn wait(wake: &Receiver<()>, d: Duration) -> bool {
    !matches!(wake.recv_timeout(d), Err(RecvTimeoutError::Disconnected))
}

fn run(app: AppHandle, wake: Receiver<()>) {
    let st = app.state::<AppState>();
    let mut engine: Engine = None;
    let mut last_used = Instant::now();
    // Older memos given a waveform since the list last reloaded.
    let mut backfilled = 0u32;
    let mut load_failed_notice = false;
    loop {
        let (model_id, language, vocabulary, dictionary) = {
            let s = lock(&st.settings);
            (s.model.clone(), s.language.clone(), s.prompt(), s.dictionary.clone())
        };
        let info = model::find(&model_id).unwrap_or(&model::MODELS[0]);
        let ready = model::is_installed(&st.paths.models, info);

        let job = if ready { lock(&st.store).claim_next_job() } else { Ok(None) };
        let job = match job {
            Ok(Some(j)) => j,
            Ok(None) => {
                if backfill_one(&st) {
                    backfilled += 1;
                    if backfilled >= BACKFILL_BATCH {
                        backfilled = 0;
                        let _ = app.emit("memos-changed", ());
                    }
                    continue; // more may be missing; check the queue again first
                }
                if backfilled > 0 {
                    backfilled = 0;
                    let _ = app.emit("memos-changed", ());
                }
                if engine.is_some() && last_used.elapsed() > KEEP_WARM {
                    log::info!("unloading idle model");
                    engine = None;
                }
                if !wait(&wake, Duration::from_secs(30)) {
                    return;
                }
                continue;
            }
            Err(e) => {
                log::error!("claim job: {e}");
                if !wait(&wake, Duration::from_secs(5)) {
                    return;
                }
                continue;
            }
        };

        *lock(&st.transcribing) = Some(job.id.clone());
        tray::refresh(&app);
        let _ = app.emit("memos-changed", ());

        if engine.as_ref().map(|(id, _)| id != info.id).unwrap_or(true) {
            engine = None;
            let t = Instant::now();
            let path = model::path(&st.paths.models, info);
            match catch_unwind(|| Whisper::load(&path, info.id)) {
                Ok(Ok(w)) => {
                    log::info!("loaded {} in {:.1}s", w.name(), t.elapsed().as_secs_f32());
                    engine = Some((info.id.to_string(), Box::new(w)));
                    load_failed_notice = false;
                }
                Ok(Err(e)) => log::error!("model load failed: {e:#}"),
                Err(_) => log::error!("model load panicked"),
            }
        }

        let Some((_, eng)) = engine.as_mut() else {
            // Not the memo's fault: put it back without using up an attempt, and wait.
            let _ = lock(&st.store).release_job(&job.id);
            *lock(&st.transcribing) = None;
            tray::refresh(&app);
            let _ = app.emit("memos-changed", ());
            if !load_failed_notice {
                crate::controller::notice(
                    &app,
                    "The speech model could not be loaded. Your recordings are safe; Mnemo will keep retrying.",
                );
                load_failed_notice = true;
            }
            if !wait(&wake, LOAD_RETRY) {
                return;
            }
            continue;
        };

        let path = st.paths.resolve(&job.audio_path);
        let t = Instant::now();
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            let audio = mnemo_core::opus_file::read_any(&path)?;
            let points = mnemo_core::peaks::peaks(&audio, PEAKS);
            let r = eng.transcribe(&audio, &Options { language: &language, vocabulary: &vocabulary, auto_level: true });
            log::info!(
                "transcribed {} ({:.1}s audio) in {:.1}s",
                job.id,
                audio.len() as f32 / 16_000.0,
                t.elapsed().as_secs_f32()
            );
            let corrections: Vec<mnemo_core::text::Correction> = dictionary
                .iter()
                .map(|d| mnemo_core::text::Correction { word: &d.word, heard: &d.heard })
                .collect();
            r.map(|mut tr| {
                tr.text = mnemo_core::text::apply_corrections(&tr.text, &corrections);
                (tr, eng.name(), points)
            })
        }));
        last_used = Instant::now();

        let outcome = match outcome {
            Ok(r) => r,
            Err(_) => {
                log::error!("transcriber panicked on {}; reloading the model next time", job.id);
                engine = None;
                Err(anyhow::anyhow!("the transcriber crashed on this recording"))
            }
        };

        {
            let store = lock(&st.store);
            match outcome {
                Ok((tr, name, points)) => match store.complete_job(&job.id, &tr.text, tr.language.as_deref(), &name) {
                    Ok(()) => {
                        if let Err(e) = store.set_peaks(&job.id, &points) {
                            log::warn!("save waveform for {}: {e}", job.id);
                        }
                        if let Some(due) = crate::reminders::sync_from_text(&store, &job.id, &tr.text) {
                            log::info!("reminder for {} set from the memo", job.id);
                            let when = chrono::Local
                                .timestamp_millis_opt(due)
                                .single()
                                .map(|d| d.format("%a %d %b, %H:%M").to_string())
                                .unwrap_or_default();
                            crate::controller::notice(&app, &format!("Reminder set for {when}"));
                        }
                        drop(store);
                        if lock(&st.settings).compress_audio {
                            match crate::compress::compress_one(&st, &job.id, &job.audio_path) {
                                Ok(Some(saved)) => log::info!("compressed {} (saved {} KB)", job.id, saved / 1000),
                                Ok(None) => {}
                                Err(e) => log::warn!("{e:#}"),
                            }
                        }
                        crate::exporter::sync_in_background(&app, &job.id);
                    }
                    Err(e) => log::error!("save transcript: {e}"),
                },
                Err(e) => {
                    log::error!("transcription failed for {}: {e:#}", job.id);
                    let _ = store.fail_job(&job.id, &format!("{e:#}"));
                }
            }
        }
        *lock(&st.transcribing) = None;
        tray::refresh(&app);
        let _ = app.emit("memos-changed", ());
    }
}

/// Computes waveform points for one older memo. Returns true when one was handled.
/// Skipped while recording, so it never competes with the microphone.
fn backfill_one(st: &AppState) -> bool {
    if st.recording.load(Ordering::SeqCst) {
        return false;
    }
    let next = lock(&st.store).next_missing_peaks();
    let Ok(Some((id, rel))) = next else { return false };
    let read = |rel: &str| mnemo_core::opus_file::read_any(&st.paths.resolve(rel)).map(|a| mnemo_core::peaks::peaks(&a, PEAKS));
    let points = match read(&rel) {
        Ok(p) => p,
        Err(first) => {
            // The recording may have just been compressed (new path, old file gone) or be briefly
            // locked by another program: look the memo up again and try once more.
            std::thread::sleep(Duration::from_secs(2));
            let again = lock(&st.store)
                .next_missing_peaks()
                .ok()
                .flatten()
                .filter(|(i, _)| *i == id)
                .map(|(_, r)| r)
                .unwrap_or(rel);
            match read(&again) {
                Ok(p) => p,
                Err(e) => {
                    log::warn!("waveform for {id}: {first}; retry: {e}");
                    Vec::new() // marks it as tried
                }
            }
        }
    };
    if let Err(e) = lock(&st.store).set_peaks(&id, &points) {
        log::warn!("save waveform for {id}: {e}");
        return false;
    }
    true
}
