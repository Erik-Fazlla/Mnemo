//! Commands the UI calls. Errors are returned as plain strings for display.

use crate::model::{self, ModelInfo};
use crate::settings::Settings;
use crate::state::{lock, now_ms, AppState, Input};
use mnemo_core::store::{Context, Memo, Reminder};
use std::collections::HashMap;
use serde::Serialize;
use std::sync::atomic::Ordering;
use tauri::{AppHandle, Emitter, Manager, State};

type CmdResult<T> = Result<T, String>;

fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoDto {
    pub id: String,
    pub started_at: i64,
    pub duration_ms: Option<i64>,
    pub status: &'static str,
    pub transcript: Option<String>,
    pub language: Option<String>,
    pub engine: Option<String>,
    pub error: Option<String>,
    pub edited: bool,
    pub audio_path: String,
    pub reminder: Option<ReminderDto>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReminderDto {
    pub due_at: i64,
    pub source: String,
    pub fired: bool,
}

impl From<Reminder> for ReminderDto {
    fn from(r: Reminder) -> Self {
        Self { due_at: r.due_at, source: r.source, fired: r.fired_at.is_some() }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoDetail {
    #[serde(flatten)]
    pub memo: MemoDto,
    pub transcript_raw: Option<String>,
    pub context: Option<ContextDto>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextDto {
    pub app_exe: Option<String>,
    pub window_title: Option<String>,
}

impl From<Context> for ContextDto {
    fn from(c: Context) -> Self {
        Self { app_exe: c.app_exe, window_title: c.window_title }
    }
}

fn dto(st: &AppState, m: Memo, reminder: Option<Reminder>) -> MemoDto {
    MemoDto {
        reminder: reminder.map(ReminderDto::from),
        // Typed notes have no audio.
        audio_path: if m.audio_path.is_empty() {
            String::new()
        } else {
            st.paths.resolve(&m.audio_path).to_string_lossy().into_owned()
        },
        id: m.id,
        started_at: m.started_at,
        duration_ms: m.duration_ms,
        status: m.status.as_str(),
        transcript: m.transcript,
        language: m.language,
        engine: m.engine,
        error: m.error,
        edited: m.edited_at.is_some(),
    }
}

fn reminder_map(store: &mnemo_core::store::Store) -> CmdResult<HashMap<String, Reminder>> {
    Ok(store.reminders().map_err(err)?.into_iter().map(|r| (r.memo_id.clone(), r)).collect())
}

#[tauri::command]
pub fn list_memos(st: State<AppState>, limit: Option<i64>, offset: Option<i64>) -> CmdResult<Vec<MemoDto>> {
    let (rows, mut rem) = {
        let store = lock(&st.store);
        (store.list(limit.unwrap_or(500), offset.unwrap_or(0)).map_err(err)?, reminder_map(&store)?)
    };
    Ok(rows.into_iter().map(|m| { let r = rem.remove(&m.id); dto(&st, m, r) }).collect())
}

#[tauri::command]
pub fn search_memos(st: State<AppState>, query: String) -> CmdResult<Vec<MemoDto>> {
    let (rows, mut rem) = {
        let store = lock(&st.store);
        (store.search(&query, 500).map_err(err)?, reminder_map(&store)?)
    };
    Ok(rows.into_iter().map(|m| { let r = rem.remove(&m.id); dto(&st, m, r) }).collect())
}

#[tauri::command]
pub fn get_memo(st: State<AppState>, id: String) -> CmdResult<Option<MemoDetail>> {
    let store = lock(&st.store);
    let Some(m) = store.get(&id).map_err(err)? else { return Ok(None) };
    let context = store.context(&id).map_err(err)?.map(ContextDto::from);
    let transcript_raw = m.transcript_raw.clone();
    let reminder = store.reminder(&id).map_err(err)?;
    drop(store);
    Ok(Some(MemoDetail { memo: dto(&st, m, reminder), transcript_raw, context }))
}

#[tauri::command]
pub fn update_transcript(app: AppHandle, st: State<AppState>, id: String, text: String) -> CmdResult<()> {
    {
        let store = lock(&st.store);
        store.edit_transcript(&id, &text, now_ms()).map_err(err)?;
        crate::reminders::sync_from_text(&store, &id, &text);
    }
    crate::exporter::sync_in_background(&app, &id);
    let _ = app.emit("memos-changed", ());
    Ok(())
}

#[tauri::command]
pub fn revert_transcript(app: AppHandle, st: State<AppState>, id: String) -> CmdResult<()> {
    {
        let store = lock(&st.store);
        store.revert_transcript(&id).map_err(err)?;
        if let Some(t) = store.get(&id).map_err(err)?.and_then(|m| m.transcript) {
            crate::reminders::sync_from_text(&store, &id, &t);
        }
    }
    crate::exporter::sync_in_background(&app, &id);
    let _ = app.emit("memos-changed", ());
    Ok(())
}

#[tauri::command]
pub fn delete_memo(app: AppHandle, st: State<AppState>, id: String) -> CmdResult<()> {
    lock(&st.store).soft_delete(&id, now_ms()).map_err(err)?;
    crate::exporter::sync_in_background(&app, &id);
    let _ = app.emit("memos-changed", ());
    Ok(())
}

#[tauri::command]
pub fn list_trash(st: State<AppState>) -> CmdResult<Vec<MemoDto>> {
    let rows = lock(&st.store).list_trash(500).map_err(err)?;
    Ok(rows.into_iter().map(|m| dto(&st, m, None)).collect())
}

#[tauri::command]
pub fn restore_memo(app: AppHandle, st: State<AppState>, id: String) -> CmdResult<()> {
    lock(&st.store).restore(&id).map_err(err)?;
    st.wake_worker();
    crate::exporter::sync_in_background(&app, &id);
    let _ = app.emit("memos-changed", ());
    Ok(())
}

#[tauri::command]
pub fn retry_memo(app: AppHandle, st: State<AppState>, id: String) -> CmdResult<()> {
    lock(&st.store).retry(&id).map_err(err)?;
    st.wake_worker();
    let _ = app.emit("memos-changed", ());
    Ok(())
}

/// Write every finished memo to the export folder now.
#[tauri::command]
pub async fn export_all(app: AppHandle) -> CmdResult<crate::exporter::Summary> {
    tauri::async_runtime::spawn_blocking(move || crate::exporter::sync_all(&app.state::<AppState>()))
        .await
        .map_err(err)?
        .map_err(|e| format!("{e:#}"))
}

/// A typed note (no recording). Returns its id so the UI can open it for writing.
#[tauri::command]
pub fn create_note(app: AppHandle, st: State<AppState>) -> CmdResult<String> {
    let id = ulid::Ulid::new().to_string();
    lock(&st.store).create_text_memo(&id, now_ms(), "").map_err(err)?;
    let _ = app.emit("memos-changed", ());
    Ok(id)
}

/// Drop a typed note that was opened but never written in.
#[tauri::command]
pub fn discard_empty_note(app: AppHandle, st: State<AppState>, id: String) -> CmdResult<()> {
    let empty_typed = lock(&st.store)
        .get(&id)
        .map_err(err)?
        .map(|m| m.engine.as_deref() == Some("typed") && m.transcript.as_deref().unwrap_or("").trim().is_empty())
        .unwrap_or(false);
    if empty_typed {
        // Remove any note an earlier export wrote for it, before the row (and its record) goes.
        if let Err(e) = crate::exporter::sync_memo(&st, &id) {
            log::warn!("export cleanup for {id}: {e:#}");
        }
        lock(&st.store).discard(&id).map_err(err)?;
        let _ = app.emit("memos-changed", ());
    }
    Ok(())
}

#[tauri::command]
pub fn toggle_recording(st: State<AppState>) {
    st.send(Input::Toggle);
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelStatus {
    pub selected: &'static ModelInfo,
    pub installed: bool,
    pub downloading: bool,
    pub options: &'static [ModelInfo],
    pub gpu: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status_ {
    pub recording: bool,
    pub transcribing: Option<String>,
    pub queue: i64,
    pub model: ModelStatus,
    pub hotkey: String,
    pub data_dir: String,
}

#[tauri::command]
pub fn get_status(st: State<AppState>) -> CmdResult<Status_> {
    let settings = lock(&st.settings).clone();
    let selected = model::find(&settings.model).unwrap_or(&model::MODELS[0]);
    Ok(Status_ {
        recording: st.recording.load(Ordering::SeqCst),
        transcribing: lock(&st.transcribing).clone(),
        queue: lock(&st.store).queue_len().map_err(err)?,
        model: ModelStatus {
            selected,
            installed: model::is_installed(&st.paths.models, selected),
            downloading: st.downloading.load(Ordering::SeqCst),
            options: model::MODELS,
            gpu: cfg!(feature = "cuda"),
        },
        hotkey: settings.hotkey,
        data_dir: st.paths.data.to_string_lossy().into_owned(),
    })
}

#[tauri::command]
pub fn get_settings(st: State<AppState>) -> Settings {
    lock(&st.settings).clone()
}

#[tauri::command]
pub fn save_settings(app: AppHandle, st: State<AppState>, settings: Settings) -> CmdResult<Settings> {
    let new = settings.sanitized();
    let old = lock(&st.settings).clone();
    if new.hotkey != old.hotkey {
        crate::controller::register_hotkey(&app, &new.hotkey, Some(&old.hotkey)).map_err(|e| format!("{e:#}"))?;
    }
    new.save(&st.paths.settings).map_err(err)?;
    *lock(&st.settings) = new.clone();
    // A new export folder (or turning on audio copies) catches up on every existing memo.
    let export_changed = new.export_folder != old.export_folder
        || new.export_audio != old.export_audio
        || (new.export_auto && !old.export_auto);
    if export_changed && new.export_auto && !new.export_folder.trim().is_empty() {
        let app2 = app.clone();
        std::thread::spawn(move || match crate::exporter::sync_all(&app2.state::<AppState>()) {
            Ok(s) => crate::controller::notice(&app2, &format!("Exported {} notes to {}", s.written + s.unchanged, s.folder)),
            Err(e) => crate::controller::notice(&app2, &format!("Export failed: {e:#}")),
        });
    }
    st.wake_worker();
    let _ = app.emit("settings-changed", new.clone());
    Ok(new)
}

/// Start downloading the selected model in the background. Progress arrives as `model-progress` events.
#[tauri::command]
pub fn download_model(app: AppHandle, st: State<AppState>) -> CmdResult<()> {
    start_download(&app, &st);
    Ok(())
}

pub fn start_download(app: &AppHandle, st: &AppState) {
    if st.downloading.swap(true, Ordering::SeqCst) {
        return;
    }
    let id = lock(&st.settings).model.clone();
    let info = model::find(&id).unwrap_or(&model::MODELS[0]);
    let dir = st.paths.models.clone();
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let result = model::download(&app, &dir, info).await;
        let st = app.state::<AppState>();
        st.downloading.store(false, Ordering::SeqCst);
        match result {
            Ok(()) => st.wake_worker(),
            Err(e) => log::error!("model download failed: {e:#}"),
        }
    });
}

#[tauri::command]
pub fn open_data_folder(st: State<AppState>) -> CmdResult<()> {
    std::process::Command::new("explorer").arg(&st.paths.data).spawn().map_err(err)?;
    Ok(())
}

/// Ask GitHub whether a newer Mnemo exists. None = up to date.
#[tauri::command]
pub async fn check_update(app: AppHandle) -> CmdResult<Option<crate::updater::UpdateInfo>> {
    crate::updater::check(&app).await.map_err(|e| format!("Could not check for updates: {e:#}"))
}

/// Download, verify and install the update, then restart Mnemo.
#[tauri::command]
pub async fn install_update(app: AppHandle) -> CmdResult<()> {
    crate::updater::install(&app).await.map_err(|e| format!("{e:#}"))
}

/// Set a reminder by hand (it then wins over what the memo says), or remove it (dueAt = null).
#[tauri::command]
pub fn set_reminder(app: AppHandle, st: State<AppState>, id: String, due_at: Option<i64>) -> CmdResult<()> {
    let store = lock(&st.store);
    match due_at {
        Some(t) if t <= now_ms() => return Err("Pick a time in the future.".into()),
        Some(t) => store.set_reminder(&id, t, "manual").map_err(err)?,
        None => store.clear_reminder(&id).map_err(err)?,
    }
    drop(store);
    let _ = app.emit("memos-changed", ());
    Ok(())
}
