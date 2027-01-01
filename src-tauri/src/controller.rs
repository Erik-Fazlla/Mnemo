//! Recording control. All hotkey / tray / UI inputs go through one thread so they are
//! handled strictly in order (press, release, toggle, cancel).

use crate::recorder::Recorder;
use crate::state::{lock, now_ms, year_month, Active, AppState, Dictation, Input, Kind};
use crate::tray::{self, TrayState};
use mnemo_core::hotkey::{Action, Mode};
use mnemo_core::mouse::MouseBinding;
use serde::Serialize;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

/// Recordings shorter than this are accidental taps and are dropped entirely.
const MIN_RECORDING_MS: u64 = 500;
const ESC: &str = "Escape";
/// How long the overlay stays up after a recording ends, for its "Saved" / "Cancelled" fade.
const OVERLAY_CLOSE_MS: u64 = 260;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecorderEvent {
    pub recording: bool,
    /// "memo" or "dictation".
    pub kind: &'static str,
    /// "hold" while the key is down and undecided, "toggle" after a tap.
    pub mode: &'static str,
    pub started_at: Option<i64>,
    /// Set once, when a recording ends: "saved", "cancelled", or "writing" (a dictation being
    /// transcribed and typed), so the overlay can show it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outcome: Option<&'static str>,
}

pub fn spawn(app: AppHandle) {
    let (tx, rx) = std::sync::mpsc::channel::<Input>();
    *lock(&app.state::<AppState>().controller) = Some(tx);
    std::thread::Builder::new()
        .name("controller".into())
        .spawn(move || {
            for input in rx {
                handle(&app, input);
            }
        })
        .expect("spawn controller thread");
}

fn kind_str(kind: Kind) -> &'static str {
    match kind {
        Kind::Memo => "memo",
        Kind::Dictation => "dictation",
    }
}

fn machine(st: &AppState, kind: Kind) -> &std::sync::Mutex<mnemo_core::hotkey::HotkeyMachine> {
    match kind {
        Kind::Memo => &st.machine,
        Kind::Dictation => &st.dict_machine,
    }
}

fn handle(app: &AppHandle, input: Input) {
    let st = app.state::<AppState>();
    let running = lock(&st.active).as_ref().map(|a| a.kind);
    let (kind, action) = match input {
        // One microphone: while one kind records, the other hotkey does nothing.
        Input::HotkeyDown(k, _) | Input::HotkeyUp(k, _) if running.is_some_and(|r| r != k) => return,
        Input::HotkeyDown(k, t) => (k, lock(machine(&st, k)).key_down(t)),
        Input::HotkeyUp(k, t) => {
            let mut m = lock(machine(&st, k));
            let a = m.key_up(t);
            if a == Action::None && m.mode() == Mode::Toggled {
                emit_state(app, true, k, "toggle");
            }
            (k, a)
        }
        Input::Toggle => {
            // Tray / UI button: starts a memo, or stops whatever is recording.
            let k = running.unwrap_or(Kind::Memo);
            let mut m = lock(machine(&st, k));
            (k, if m.is_recording() { m.force_stop() } else { m.force_start() })
        }
        Input::Cancel | Input::RecorderFailed => {
            let Some(k) = running else { return };
            if lock(machine(&st, k)).force_stop() == Action::StopRecording {
                let cancel = matches!(input, Input::Cancel);
                if !cancel {
                    notice(app, "The microphone stopped working, so the recording was saved early.");
                }
                stop(app, cancel);
            }
            return;
        }
    };
    let toggled = matches!(input, Input::Toggle);
    match action {
        Action::StartRecording => {
            if let Err(e) = start(app, kind, if toggled { "toggle" } else { "hold" }) {
                log::error!("could not start recording: {e:#}");
                lock(machine(&st, kind)).force_stop();
                notice(app, &format!("Could not start recording: {e:#}"));
            }
        }
        Action::StopRecording => stop(app, false),
        Action::None => {}
    }
}

fn start(app: &AppHandle, kind: Kind, mode: &'static str) -> anyhow::Result<()> {
    let st = app.state::<AppState>();
    let clipboard = crate::paste::clipboard_sequence();
    let started_at = now_ms();
    let id = ulid::Ulid::new().to_string();
    let ctx = lock(&st.settings).capture_context.then(crate::context::foreground);
    let abs = match kind {
        Kind::Memo => {
            let (y, m) = year_month(started_at);
            let rel = format!("audio/{y:04}/{m:02}/{id}.wav");
            let abs = st.paths.resolve(&rel);
            std::fs::create_dir_all(abs.parent().expect("audio dir"))?;
            // The row exists before the first audio byte, so a crash can never lose the memo.
            lock(&st.store).create_memo(&id, started_at, &rel, ctx.as_ref())?;
            abs
        }
        Kind::Dictation => {
            // Load the speech model while the user talks, so the text comes back sooner.
            st.warm_up.store(true, Ordering::SeqCst);
            st.wake_worker();
            std::fs::create_dir_all(&st.paths.dictation)?;
            st.paths.dictation.join(format!("{id}.wav"))
        }
    };
    // Chime first, so the microphone hears as little of it as possible.
    if lock(&st.settings).chime {
        crate::sound::play_start();
    }
    st.recorder_failed.store(false, Ordering::SeqCst);
    // The Settings microphone test must not hold the device while a memo records.
    lock(&st.mic_test).take();
    let mic = {
        let s = lock(&st.settings);
        crate::recorder::Mic { device: s.mic_device.clone(), boost_db: s.mic_boost_db }
    };
    let recorder = match Recorder::start(Some(abs.clone()), mic, st.level.clone(), st.recorder_failed.clone()) {
        Ok(r) => r,
        Err(e) => {
            if kind == Kind::Memo {
                let _ = lock(&st.store).discard(&id);
            }
            // A timed-out recorder thread may still create the file a moment later.
            std::thread::spawn(move || {
                for _ in 0..10 {
                    let _ = std::fs::remove_file(&abs);
                    std::thread::sleep(Duration::from_secs(1));
                }
            });
            return Err(e);
        }
    };
    *lock(&st.active) = Some(Active { kind, id: id.clone(), started_at, ctx, abs_path: abs, recorder });
    st.recording.store(true, Ordering::SeqCst);
    if kind == Kind::Memo && lock(&st.settings).auto_screenshots {
        crate::shots::spawn(app, &id, clipboard);
    }
    st.overlay_gen.fetch_add(1, Ordering::SeqCst);

    if let Err(e) = app.global_shortcut().register(ESC) {
        log::warn!("could not register Esc for cancel: {e}");
    }
    show_overlay(app);
    tray::set(app, TrayState::Recording);
    emit_state_at(app, true, kind, mode, Some(started_at));
    spawn_level_pump(app.clone());
    log::info!("{} {id} started ({mode})", kind_str(kind));
    Ok(())
}

fn stop(app: &AppHandle, cancel: bool) {
    let st = app.state::<AppState>();
    let Some(active) = lock(&st.active).take() else { return };
    st.recording.store(false, Ordering::SeqCst);
    let _ = app.global_shortcut().unregister(ESC);
    if active.kind == Kind::Dictation {
        stop_dictation(app, active, cancel);
        return;
    }
    emit_outcome(app, Kind::Memo, if cancel { "cancelled" } else { "saved" });
    hide_overlay_after(app, OVERLAY_CLOSE_MS);

    let result = active.recorder.stop();
    if !cancel && lock(&st.settings).chime {
        crate::sound::play_stop();
    }
    let store = lock(&st.store);
    match result {
        Ok(ms) if ms < MIN_RECORDING_MS => {
            log::info!("recording {} discarded ({ms} ms)", active.id);
            let _ = store.discard(&active.id);
            let _ = std::fs::remove_file(&active.abs_path);
        }
        Ok(ms) if cancel => {
            log::info!("recording {} cancelled ({ms} ms), moved to Trash", active.id);
            let _ = store.mark_recorded(&active.id, ms as i64);
            let _ = store.cancel(&active.id, now_ms());
        }
        Ok(ms) => {
            log::info!("recording {} saved ({ms} ms)", active.id);
            if let Err(e) = store.mark_recorded(&active.id, ms as i64) {
                log::error!("mark_recorded failed: {e}");
            }
        }
        Err(e) => {
            // The file may still hold audio; the startup recovery pass repairs and queues it.
            log::error!("recorder failed for {}: {e:#}", active.id);
            match mnemo_core::wav::repair(&active.abs_path) {
                Ok(ms) if ms >= MIN_RECORDING_MS => {
                    let _ = store.mark_recorded(&active.id, ms as i64);
                }
                Ok(_) => {
                    let _ = store.discard(&active.id);
                    let _ = std::fs::remove_file(&active.abs_path);
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    let _ = store.discard(&active.id);
                }
                // Keep row and file; the next startup's recovery pass tries again.
                Err(e) => log::error!("could not repair {} now: {e}", active.id),
            }
            notice(app, &format!("Recording problem: {e:#}"));
        }
    }
    drop(store);
    tray::refresh(app);
    let _ = app.emit("memos-changed", ());
    st.wake_worker();
}

/// Ends a dictation recording: hands the clip to the worker, which types it and then closes
/// the overlay (see `dictation_done`).
fn stop_dictation(app: &AppHandle, active: Active, cancel: bool) {
    let st = app.state::<AppState>();
    let stopped = std::time::Instant::now();
    let result = active.recorder.stop();
    if !cancel && lock(&st.settings).chime {
        crate::sound::play_stop();
    }
    let ms = match result {
        Ok(ms) => Some(ms),
        Err(e) => {
            log::error!("dictation recorder failed: {e:#}");
            mnemo_core::wav::repair(&active.abs_path).ok()
        }
    };
    match ms {
        Some(ms) if !cancel && ms >= MIN_RECORDING_MS => {
            emit_outcome(app, Kind::Dictation, "writing");
            lock(&st.dictations).push_back(Dictation {
                id: active.id,
                abs_path: active.abs_path,
                started_at: active.started_at,
                duration_ms: ms,
                ctx: active.ctx,
                stopped,
            });
            // A memo being transcribed right now steps aside (it goes back in the queue).
            if lock(&st.transcribing).is_some() {
                st.abort_memo.store(true, Ordering::SeqCst);
            }
            st.wake_worker();
        }
        _ => {
            log::info!("dictation {} {}", active.id, if cancel { "cancelled" } else { "too short, dropped" });
            let _ = std::fs::remove_file(&active.abs_path);
            emit_outcome(app, Kind::Dictation, "cancelled");
            hide_overlay_after(app, OVERLAY_CLOSE_MS);
        }
    }
}

/// Worker: a dictation finished. `message` is shown on the pill for a moment (an error, or
/// "Didn't catch that"); without one the pill closes right away.
pub fn dictation_done(app: &AppHandle, message: Option<&str>) {
    #[derive(Clone, Serialize)]
    struct Done<'a> {
        message: Option<&'a str>,
    }
    // A new recording owns the overlay now: don't put an old result on its pill.
    if app.state::<AppState>().recording.load(Ordering::SeqCst) {
        return;
    }
    let _ = app.emit_to("overlay", "dictation", Done { message });
    hide_overlay_after(app, if message.is_some() { 3500 } else { 0 });
}

fn emit_outcome(app: &AppHandle, kind: Kind, outcome: &'static str) {
    let _ = app.emit(
        "recorder",
        RecorderEvent { recording: false, kind: kind_str(kind), mode: "hold", started_at: None, outcome: Some(outcome) },
    );
}

/// Hides the overlay after `ms`, unless a recording started or stopped meanwhile (that one owns
/// the overlay now).
fn hide_overlay_after(app: &AppHandle, ms: u64) {
    let st = app.state::<AppState>();
    let generation = st.overlay_gen.fetch_add(1, Ordering::SeqCst) + 1;
    let handle = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(ms));
        let st = handle.state::<AppState>();
        if st.overlay_gen.load(Ordering::SeqCst) == generation && !st.recording.load(Ordering::SeqCst) {
            hide_overlay(&handle);
        }
    });
}

fn emit_state(app: &AppHandle, recording: bool, kind: Kind, mode: &'static str) {
    emit_state_at(app, recording, kind, mode, None);
}

fn emit_state_at(app: &AppHandle, recording: bool, kind: Kind, mode: &'static str, started_at: Option<i64>) {
    let _ = app.emit("recorder", RecorderEvent { recording, kind: kind_str(kind), mode, started_at, outcome: None });
}

pub fn notice(app: &AppHandle, msg: &str) {
    let _ = app.emit("notice", msg.to_string());
}

/// ~15 level updates per second for the overlay meter while recording.
fn spawn_level_pump(app: AppHandle) {
    std::thread::spawn(move || {
        let st = app.state::<AppState>();
        while st.recording.load(Ordering::SeqCst) {
            if st.recorder_failed.swap(false, Ordering::SeqCst) {
                st.send(Input::RecorderFailed);
            }
            let v = f32::from_bits(st.level.load(Ordering::Relaxed));
            let _ = app.emit_to("overlay", "level", v);
            std::thread::sleep(Duration::from_millis(66));
        }
    });
}

fn show_overlay(app: &AppHandle) {
    let Some(w) = app.get_webview_window("overlay") else { return };
    let size = w.outer_size().unwrap_or(tauri::PhysicalSize::new(370, 88));
    let monitor = app
        .cursor_position()
        .ok()
        .and_then(|c| app.monitor_from_point(c.x, c.y).ok().flatten())
        .or_else(|| app.primary_monitor().ok().flatten());
    if let Some(m) = monitor {
        let area = m.work_area();
        let x = area.position.x + (area.size.width as i32 - size.width as i32) / 2;
        // The window has 18 px of transparent room around the pill for its glow.
        let y = area.position.y + area.size.height as i32 - size.height as i32 - 30;
        let _ = w.set_position(PhysicalPosition::new(x, y));
    }
    let _ = w.set_ignore_cursor_events(true);
    let _ = w.set_always_on_top(true);
    let _ = w.show();
}

fn hide_overlay(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("overlay") {
        let _ = w.hide();
    }
}

enum Binding {
    Key(Shortcut),
    Mouse(MouseBinding),
}

fn parse_binding(s: &str) -> anyhow::Result<Binding> {
    if let Some(m) = MouseBinding::parse(s) {
        return Ok(Binding::Mouse(m));
    }
    s.parse::<Shortcut>().map(Binding::Key).map_err(|e| anyhow::anyhow!("'{s}' is not a valid shortcut: {e}"))
}

fn activate(app: &AppHandle, kind: Kind, b: &Binding) -> anyhow::Result<()> {
    match b {
        Binding::Key(k) => app
            .global_shortcut()
            .register(*k)
            .map_err(|e| anyhow::anyhow!("could not register this shortcut (another app may be using it): {e}")),
        Binding::Mouse(m) => crate::mouse_hook::set(app, kind, Some(*m)),
    }
}

fn deactivate(app: &AppHandle, kind: Kind, b: &Binding) {
    match b {
        Binding::Key(k) => {
            let _ = app.global_shortcut().unregister(*k);
        }
        Binding::Mouse(_) => {
            let _ = crate::mouse_hook::set(app, kind, None);
        }
    }
}

/// (Re)register the memo or dictation hotkey: a keyboard shortcut or a mouse button. An empty
/// `new` turns it off. On failure the previous hotkey stays active.
pub fn register_hotkey(app: &AppHandle, kind: Kind, new: &str, old: Option<&str>) -> anyhow::Result<()> {
    let ob = old.and_then(|o| parse_binding(o).ok());
    if new.trim().is_empty() {
        if let Some(o) = &ob {
            deactivate(app, kind, o);
        }
        return Ok(());
    }
    let nb = parse_binding(new)?;
    let same = match (&nb, &ob) {
        (Binding::Key(a), Some(Binding::Key(b))) => a == b,
        (Binding::Mouse(a), Some(Binding::Mouse(b))) => a == b,
        _ => false,
    };
    if same {
        return Ok(());
    }
    if let Some(o) = &ob {
        deactivate(app, kind, o);
    }
    if let Err(e) = activate(app, kind, &nb) {
        if let Some(o) = &ob {
            let _ = activate(app, kind, o);
        }
        return Err(e.context(format!("could not use '{new}'")));
    }
    Ok(())
}

/// Single handler for every global shortcut: Esc cancels, the dictation key dictates, anything
/// else is the memo key.
pub fn on_shortcut(app: &AppHandle, shortcut: &Shortcut, state: ShortcutState) {
    let st = app.state::<AppState>();
    let is_esc = ESC.parse::<Shortcut>().map(|e| &e == shortcut).unwrap_or(false);
    let now = std::time::Instant::now();
    let dictation = lock(&st.settings).dictation_hotkey.parse::<Shortcut>().ok();
    let kind = if dictation.as_ref() == Some(shortcut) { Kind::Dictation } else { Kind::Memo };
    match (is_esc, state) {
        (true, ShortcutState::Pressed) => st.send(Input::Cancel),
        (true, ShortcutState::Released) => {}
        (false, ShortcutState::Pressed) => st.send(Input::HotkeyDown(kind, now)),
        (false, ShortcutState::Released) => st.send(Input::HotkeyUp(kind, now)),
    }
}

/// Startup pass: repair interrupted recordings, re-queue interrupted transcriptions, empty old Trash.
pub fn recover(st: &AppState) {
    let store = lock(&st.store);
    match store.recover() {
        Ok(r) => {
            for (id, rel) in r.unfinished_recordings {
                let abs = st.paths.resolve(&rel);
                match mnemo_core::wav::repair(&abs) {
                    Ok(ms) if ms >= MIN_RECORDING_MS => {
                        log::info!("recovered interrupted recording {id} ({ms} ms)");
                        let _ = store.mark_recorded(&id, ms as i64);
                    }
                    Ok(_) => {
                        log::info!("dropping empty interrupted recording {id}");
                        let _ = store.discard(&id);
                        let _ = std::fs::remove_file(&abs);
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        log::info!("interrupted recording {id} has no audio file; dropping row");
                        let _ = store.discard(&id);
                    }
                    // Locked by antivirus/backup or similar: keep everything, retry next startup.
                    Err(e) => log::warn!("could not repair {id} yet: {e}"),
                }
            }
            if r.requeued_transcriptions > 0 {
                log::info!("re-queued {} interrupted transcriptions", r.requeued_transcriptions);
            }
        }
        Err(e) => log::error!("recovery failed: {e}"),
    }
    // Dictations interrupted by a crash or shutdown become normal queued memos.
    if let Ok(entries) = std::fs::read_dir(&st.paths.dictation) {
        for path in entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "wav")) {
            let Some(id) = path.file_stem().and_then(|s| s.to_str()).map(str::to_string) else { continue };
            if store.get(&id).ok().flatten().is_some() {
                // Already saved as a memo; only the leftover copy remained.
                let _ = std::fs::remove_file(&path);
                continue;
            }
            let started_at = ulid::Ulid::from_string(&id).map(|u| u.timestamp_ms() as i64).unwrap_or_else(|_| now_ms());
            match mnemo_core::wav::repair(&path) {
                Ok(ms) if ms >= MIN_RECORDING_MS => {
                    let (y, m) = year_month(started_at);
                    let rel = format!("audio/{y:04}/{m:02}/{id}.wav");
                    let dest = st.paths.resolve(&rel);
                    let moved = dest.parent().map(std::fs::create_dir_all).unwrap_or(Ok(())).and_then(|_| std::fs::rename(&path, &dest));
                    if moved.is_ok() && store.create_memo(&id, started_at, &rel, None).is_ok() {
                        let _ = store.mark_recorded(&id, ms as i64);
                        log::info!("recovered interrupted dictation {id} as a memo");
                    }
                }
                Ok(_) => {
                    let _ = std::fs::remove_file(&path);
                }
                Err(e) => log::warn!("could not recover dictation {id} yet: {e}"),
            }
        }
    }
    let cutoff = now_ms() - 30 * 86_400_000;
    if let Ok(paths) = store.purge_trash(cutoff) {
        crate::attachments::delete_files(&st.paths, &paths);
    }
    // Attachments taken off a memo stay a day, so Undo always has a file to bring back.
    if let Ok(paths) = store.purge_removed_attachments(now_ms() - 86_400_000) {
        crate::attachments::delete_files(&st.paths, &paths);
    }
}
