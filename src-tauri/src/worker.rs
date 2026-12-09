//! Background transcription worker. Pulls jobs from the database (the queue), keeps the
//! model warm for 10 minutes after the last job, then unloads it to free GPU memory.
//! A panic or a model that won't load never stops the worker: it logs, backs off and continues.

use chrono::TimeZone;
use crate::model;
use crate::state::{lock, AppState, Dictation};
use crate::transcriber::{Aborted, Options, Transcriber, Whisper};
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

        // Dictations come first: someone is waiting for the text to appear.
        let next = lock(&st.dictations).pop_front();
        if let Some(d) = next {
            let opts = Options { language: &language, vocabulary: &vocabulary, auto_level: true, abort: None };
            dictate(&app, &mut engine, ready.then_some(info), &opts, &dictionary, d);
            last_used = Instant::now();
            continue;
        }
        // A dictation started: load the model while the user is still talking.
        if st.warm_up.swap(false, Ordering::SeqCst) && ready {
            load_engine(&st, &mut engine, info);
            last_used = Instant::now();
        }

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

        if load_engine(&st, &mut engine, info) {
            load_failed_notice = false;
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

        // A dictation that arrived meanwhile goes first; this memo waits its turn again.
        st.abort_memo.store(false, Ordering::SeqCst);
        if !lock(&st.dictations).is_empty() {
            let _ = lock(&st.store).release_job(&job.id);
            *lock(&st.transcribing) = None;
            continue;
        }
        let path = st.paths.resolve(&job.audio_path);
        let t = Instant::now();
        let abort = st.abort_memo.clone();
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            let audio = mnemo_core::opus_file::read_any(&path)?;
            let points = mnemo_core::peaks::peaks(&audio, PEAKS);
            let opts = Options { language: &language, vocabulary: &vocabulary, auto_level: true, abort: Some(&abort) };
            let r = eng.transcribe(&audio, &opts);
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

        if let Ok(Err(e)) = &outcome {
            if e.is::<Aborted>() {
                log::info!("paused {} for a dictation; it goes back in the queue", job.id);
                let _ = lock(&st.store).release_job(&job.id);
                *lock(&st.transcribing) = None;
                continue;
            }
        }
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

/// Makes sure the selected model is loaded. Returns true when it is.
fn load_engine(st: &AppState, engine: &mut Engine, info: &model::ModelInfo) -> bool {
    if engine.as_ref().is_some_and(|(id, _)| id == info.id) {
        return true;
    }
    *engine = None;
    let t = Instant::now();
    let path = model::path(&st.paths.models, info);
    match catch_unwind(|| Whisper::load(&path, info.id)) {
        Ok(Ok(w)) => {
            log::info!("loaded {} in {:.1}s", w.name(), t.elapsed().as_secs_f32());
            *engine = Some((info.id.to_string(), Box::new(w)));
            true
        }
        Ok(Err(e)) => {
            log::error!("model load failed: {e:#}");
            false
        }
        Err(_) => {
            log::error!("model load panicked");
            false
        }
    }
}

/// Transcribes a dictation and types it into the focused app. Whatever goes wrong, the clip is
/// kept as a memo instead (with its transcript when there is one), so nothing said is lost.
fn dictate(
    app: &AppHandle,
    engine: &mut Engine,
    model: Option<&model::ModelInfo>,
    opts: &Options,
    dictionary: &[crate::settings::DictWord],
    d: Dictation,
) {
    let st = app.state::<AppState>();
    let fallback = |why: &str| {
        log::warn!("dictation {}: {why}; keeping it as a memo", d.id);
        let message = if keep_as_memo(app, &d, None) {
            format!("{why} Saved it as a memo instead.")
        } else {
            format!("{why} The recording is kept and shows up as a memo after a restart.")
        };
        crate::controller::dictation_done(app, Some(&message));
    };
    let Some(info) = model else {
        return fallback("The speech model isn't installed yet.");
    };
    if !load_engine(&st, engine, info) {
        return fallback("The speech model could not be loaded.");
    }
    let Some((_, eng)) = engine.as_mut() else {
        return fallback("The speech model could not be loaded.");
    };
    let t = Instant::now();
    let result = catch_unwind(AssertUnwindSafe(|| {
        let audio = mnemo_core::opus_file::read_any(&d.abs_path)?;
        let tr = eng.transcribe(&audio, opts)?;
        Ok::<_, anyhow::Error>((tr, audio))
    }));
    let (tr, audio) = match result {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => return fallback(&format!("Couldn't transcribe it ({e:#}).")),
        Err(_) => {
            *engine = None;
            return fallback("The transcriber crashed.");
        }
    };
    let engine_name = eng.name();
    let corrections: Vec<mnemo_core::text::Correction> =
        dictionary.iter().map(|w| mnemo_core::text::Correction { word: &w.word, heard: &w.heard }).collect();
    let text = mnemo_core::text::apply_corrections(&tr.text, &corrections);
    let transcribed_ms = t.elapsed().as_millis();
    let points = mnemo_core::peaks::peaks(&audio, PEAKS);

    let Some(typed) = mnemo_core::text::dictation_text(&text) else {
        // Nothing usable heard. A longer clip may still be worth keeping: never lose real speech.
        if d.duration_ms >= KEEP_UNHEARD_MS {
            log::info!("dictation {}: nothing recognised in {} ms of audio; keeping it", d.id, d.duration_ms);
            let saved = keep_as_memo(app, &d, Some((text.trim(), tr.language.as_deref(), &engine_name, points.clone())));
            crate::controller::dictation_done(
                app,
                Some(if saved { "Didn't catch that. The recording is saved as a memo." } else { "Didn't catch that" }),
            );
            if saved {
                after_save(app, &d.id);
            }
        } else {
            log::info!("dictation {}: nothing heard", d.id);
            let _ = std::fs::remove_file(&d.abs_path);
            crate::controller::dictation_done(app, Some("Didn't catch that"));
        }
        return;
    };
    let outcome = catch_unwind(|| crate::paste::type_text(&typed))
        .unwrap_or_else(|_| crate::paste::Outcome::Failed("Typing it failed.".into()));
    log::info!(
        "dictation {} ({:.1}s audio) typed in {} ms after key up (transcribe {transcribed_ms} ms): {outcome:?}",
        d.id,
        d.duration_ms as f32 / 1000.0,
        d.stopped.elapsed().as_millis()
    );
    let typed_ok = outcome == crate::paste::Outcome::Typed;
    // Not typed: the words would only live on the clipboard, so always keep them as a memo too.
    let keep = !typed_ok || lock(&st.settings).dictation_save;
    let saved = keep && keep_as_memo(app, &d, Some((text.trim(), tr.language.as_deref(), &engine_name, points)));
    if !keep {
        let _ = std::fs::remove_file(&d.abs_path);
    }
    let kept_note = if saved { " It's also saved as a memo." } else { "" };
    let message = match outcome {
        crate::paste::Outcome::Typed => None,
        crate::paste::Outcome::Elevated(app_name) => Some(format!(
            "{} runs as administrator, so Mnemo can't type there. Press Ctrl+V to paste.{kept_note}",
            app_name.as_deref().map(|a| a.trim_end_matches(".exe")).unwrap_or("This app")
        )),
        crate::paste::Outcome::Failed(why) => Some(format!("{why}{kept_note}")),
    };
    crate::controller::dictation_done(app, message.as_deref());
    // Slow follow-up work (compression, export) only after the pill is done.
    if saved {
        after_save(app, &d.id);
    }
}

/// A dictation shorter than this that produced no text is dropped; a longer one is kept.
const KEEP_UNHEARD_MS: u64 = 2000;

/// Moves a dictation clip into the library as a memo: done with its transcript when given, or
/// queued for the normal worker when not. Returns false if it could not be saved; the clip then
/// stays where it is (in the dictation folder, picked up at the next start).
fn keep_as_memo(app: &AppHandle, d: &Dictation, transcript: Option<(&str, Option<&str>, &str, Vec<u8>)>) -> bool {
    let st = app.state::<AppState>();
    let (y, m) = crate::state::year_month(d.started_at);
    let rel = format!("audio/{y:04}/{m:02}/{}.wav", d.id);
    let dest = st.paths.resolve(&rel);
    // Copy first and delete the original only once the memo row exists: a failure in between
    // leaves the clip in the dictation folder, which startup recovery turns into a memo.
    let copied = dest.parent().map(std::fs::create_dir_all).unwrap_or(Ok(())).and_then(|_| std::fs::copy(&d.abs_path, &dest));
    if let Err(e) = copied {
        log::error!("could not copy dictation {} into the library: {e}", d.id);
        return false;
    }
    let ok = {
        let store = lock(&st.store);
        let saved = store
            .create_memo(&d.id, d.started_at, &rel, d.ctx.as_ref())
            .and_then(|_| store.mark_recorded(&d.id, d.duration_ms as i64));
        match saved {
            Ok(()) => {
                if let Some((text, language, engine, points)) = &transcript {
                    if let Err(e) = store.complete_job(&d.id, text, *language, engine) {
                        log::error!("save dictation transcript: {e}");
                    }
                    let _ = store.set_peaks(&d.id, points);
                }
                true
            }
            Err(e) => {
                log::error!("could not save dictation {} as a memo: {e}", d.id);
                false
            }
        }
    };
    if !ok {
        let _ = std::fs::remove_file(&dest);
        return false;
    }
    let _ = std::fs::remove_file(&d.abs_path);
    if transcript.is_none() {
        st.wake_worker();
    }
    tray::refresh(app);
    let _ = app.emit("memos-changed", ());
    true
}

/// Compression and export for a dictation that was saved with its transcript.
fn after_save(app: &AppHandle, id: &str) {
    let st = app.state::<AppState>();
    let rel = match lock(&st.store).get(id) {
        Ok(Some(m)) if m.transcript.is_some() => m.audio_path,
        _ => return,
    };
    if lock(&st.settings).compress_audio {
        if let Err(e) = crate::compress::compress_one(&st, id, &rel) {
            log::warn!("{e:#}");
        }
    }
    crate::exporter::sync_in_background(app, id);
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
