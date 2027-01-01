//! Commands the UI calls. Errors are returned as plain strings for display.

use crate::model::{self, ModelInfo};
use crate::settings::Settings;
use crate::state::{lock, now_ms, AppState, Input};
use mnemo_core::store::{Attachment, Context, Memo, Reminder};
use std::collections::HashMap;
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager, State};

pub type CmdResult<T> = Result<T, String>;

pub fn err<E: std::fmt::Display>(e: E) -> String {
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
    /// App and window the memo was recorded in (None for typed notes or when capture is off).
    pub context: Option<ContextDto>,
    /// Waveform points 0–255; None while not computed (or not computable).
    pub peaks: Option<Vec<u8>>,
    /// Set on search results found by meaning rather than by the words typed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub similar: Option<f32>,
    /// When the user marked it as done (None = still open).
    pub completed_at: Option<i64>,
    /// How many files are attached.
    pub attachments: i64,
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
    pub files: Vec<AttachmentDto>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentDto {
    pub id: String,
    pub name: String,
    pub path: String,
    pub size: u64,
    /// Shown as a picture.
    pub image: bool,
    /// The file is no longer in Mnemo's folder.
    pub missing: bool,
}

fn attachment_dto(st: &AppState, a: Attachment) -> AttachmentDto {
    let path = st.paths.resolve(&a.path);
    let on_disk = std::fs::metadata(&path).ok();
    AttachmentDto {
        image: crate::attachments::is_image(&a.name),
        size: on_disk.as_ref().map_or(a.size.max(0) as u64, |m| m.len()),
        missing: on_disk.is_none(),
        path: path.to_string_lossy().into_owned(),
        id: a.id,
        name: a.name,
    }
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

fn dto(st: &AppState, m: Memo, reminder: Option<Reminder>, context: Option<Context>, attachments: i64) -> MemoDto {
    MemoDto {
        peaks: m.peaks.filter(|p| !p.is_empty()),
        reminder: reminder.map(ReminderDto::from),
        context: context.filter(|c| c.app_exe.is_some() || c.window_title.is_some()).map(ContextDto::from),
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
        similar: None,
        completed_at: m.completed_at,
        attachments,
    }
}

/// What the list shows besides the memo row itself, by memo id.
type RowMaps = (HashMap<String, Reminder>, HashMap<String, Context>, HashMap<String, i64>);

fn row_maps(store: &mnemo_core::store::Store) -> CmdResult<RowMaps> {
    let files = store.attachment_counts().map_err(err)?.into_iter().collect();
    Ok((reminder_map(store)?, context_map(store)?, files))
}

fn reminder_map(store: &mnemo_core::store::Store) -> CmdResult<HashMap<String, Reminder>> {
    Ok(store.reminders().map_err(err)?.into_iter().map(|r| (r.memo_id.clone(), r)).collect())
}

fn context_map(store: &mnemo_core::store::Store) -> CmdResult<HashMap<String, Context>> {
    Ok(store.contexts().map_err(err)?.into_iter().collect())
}

fn dtos(st: &AppState, rows: Vec<Memo>, maps: RowMaps) -> Vec<MemoDto> {
    let (mut rem, mut ctx, files) = maps;
    rows.into_iter()
        .map(|m| {
            let (r, c) = (rem.remove(&m.id), ctx.remove(&m.id));
            let n = files.get(&m.id).copied().unwrap_or(0);
            dto(st, m, r, c, n)
        })
        .collect()
}

/// DTOs (with reminders and context) for memos already loaded.
pub fn memo_dtos(st: &AppState, rows: Vec<Memo>) -> CmdResult<Vec<MemoDto>> {
    let maps = {
        let store = lock(&st.store);
        row_maps(&store)?
    };
    Ok(dtos(st, rows, maps))
}

fn app_filter(app: Option<String>) -> Option<String> {
    app.map(|a| a.trim().to_string()).filter(|a| !a.is_empty())
}

#[tauri::command]
pub fn list_memos(
    st: State<AppState>,
    limit: Option<i64>,
    offset: Option<i64>,
    app: Option<String>,
    done: Option<bool>,
) -> CmdResult<Vec<MemoDto>> {
    let app = app_filter(app);
    let (rows, maps) = {
        let store = lock(&st.store);
        let rows = store.list(limit.unwrap_or(500), offset.unwrap_or(0), app.as_deref(), done).map_err(err)?;
        (rows, row_maps(&store)?)
    };
    Ok(dtos(&st, rows, maps))
}

/// Async, off the UI thread: the meaning part may load a model or embed the query.
#[tauri::command]
pub async fn search_memos(handle: AppHandle, query: String, app: Option<String>) -> CmdResult<Vec<MemoDto>> {
    tauri::async_runtime::spawn_blocking(move || search_blocking(&handle.state::<AppState>(), &query, app))
        .await
        .map_err(err)?
}

fn search_blocking(st: &AppState, query: &str, app: Option<String>) -> CmdResult<Vec<MemoDto>> {
    let app = app_filter(app);
    let (rows, maps) = {
        let store = lock(&st.store);
        let rows = store.search(query, 500, app.as_deref()).map_err(err)?;
        (rows, row_maps(&store)?)
    };
    let mut out = dtos(st, rows, maps);
    // Then memos close in meaning that the words didn't find (only with the optional model).
    let similar = crate::meaning::search(st, query, MAX_SIMILAR + out.len());
    if !similar.is_empty() {
        let have: std::collections::HashSet<String> = out.iter().map(|m| m.id.clone()).collect();
        let picked: Vec<(String, f32)> = similar.into_iter().filter(|(id, _)| !have.contains(id)).take(MAX_SIMILAR).collect();
        let mut rows = Vec::new();
        {
            let store = lock(&st.store);
            for (id, score) in &picked {
                if let Ok(Some(m)) = store.get(id) {
                    let in_app = app.as_deref().is_none_or(|a| {
                        store.context(id).ok().flatten().and_then(|c| c.app_exe).is_some_and(|e| e.eq_ignore_ascii_case(a))
                    });
                    if in_app {
                        rows.push((m, *score));
                    }
                }
            }
        }
        let scores: Vec<f32> = rows.iter().map(|r| r.1).collect();
        let found = memo_dtos(st, rows.into_iter().map(|r| r.0).collect())?;
        out.extend(found.into_iter().zip(scores).map(|(mut m, s)| {
            m.similar = Some(s);
            m
        }));
    }
    Ok(out)
}

/// At most this many "similar" results after the word matches.
const MAX_SIMILAR: usize = 20;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeaningStatus {
    /// This PC can run the model (64-bit x86).
    supported: bool,
    installed: bool,
    downloading: bool,
    /// Memos indexed / memos that can be indexed.
    indexed: i64,
    total: i64,
    /// Download size of both files.
    size: u64,
}

#[tauri::command]
pub fn meaning_status(st: State<AppState>) -> CmdResult<MeaningStatus> {
    let (indexed, total) = lock(&st.store).vector_progress(crate::meaning::MODEL_ID).map_err(err)?;
    Ok(MeaningStatus {
        supported: crate::meaning::cpu_supported(),
        installed: crate::meaning::installed(&st),
        downloading: MEANING_DOWNLOADING.load(Ordering::SeqCst),
        indexed,
        total,
        size: crate::model::MEANING_FILES.iter().map(|f| f.size).sum(),
    })
}

static MEANING_DOWNLOADING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[tauri::command]
pub fn download_meaning(app: AppHandle) -> CmdResult<()> {
    if !crate::meaning::cpu_supported() {
        return Err("Search by meaning needs a 64-bit Intel or AMD processor.".into());
    }
    if MEANING_DOWNLOADING.swap(true, Ordering::SeqCst) {
        return Ok(());
    }
    tauri::async_runtime::spawn(async move {
        if let Err(e) = crate::meaning::download(&app).await {
            log::error!("meaning model download failed: {e:#}");
        }
        MEANING_DOWNLOADING.store(false, Ordering::SeqCst);
        let _ = app.emit("meaning-progress", ());
    });
    Ok(())
}

#[tauri::command]
pub fn remove_meaning(app: AppHandle, st: State<AppState>) -> CmdResult<()> {
    if MEANING_DOWNLOADING.load(Ordering::SeqCst) {
        return Err("Wait for the download to finish, then remove it.".into());
    }
    crate::meaning::remove(&st).map_err(err)?;
    let _ = app.emit("meaning-progress", ());
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppCount {
    pub app_exe: String,
    pub count: i64,
}

/// Apps memos were recorded in, most used first (for the library's app filter).
/// `done`: count only open (false) or done (true) memos.
#[tauri::command]
pub fn list_apps(st: State<AppState>, done: Option<bool>) -> CmdResult<Vec<AppCount>> {
    let apps = lock(&st.store).apps(done).map_err(err)?;
    Ok(apps.into_iter().map(|(app_exe, count)| AppCount { app_exe, count }).collect())
}

#[tauri::command]
pub fn get_memo(st: State<AppState>, id: String) -> CmdResult<Option<MemoDetail>> {
    let store = lock(&st.store);
    let Some(m) = store.get(&id).map_err(err)? else { return Ok(None) };
    let context = store.context(&id).map_err(err)?;
    let transcript_raw = m.transcript_raw.clone();
    let reminder = store.reminder(&id).map_err(err)?;
    let attached = store.attachments(&id).map_err(err)?;
    drop(store);
    let files: Vec<AttachmentDto> = attached.into_iter().map(|a| attachment_dto(&st, a)).collect();
    Ok(Some(MemoDetail { memo: dto(&st, m, reminder, context, files.len() as i64), transcript_raw, files }))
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

/// Mark a memo as done, or open again. `at` restores an earlier done date (Undo).
#[tauri::command]
pub fn set_done(app: AppHandle, st: State<AppState>, id: String, done: bool, at: Option<i64>) -> CmdResult<()> {
    lock(&st.store).set_completed(&id, done, at.unwrap_or_else(now_ms)).map_err(err)?;
    crate::exporter::sync_in_background(&app, &id);
    let _ = app.emit("memos-changed", ());
    Ok(())
}

pub(crate) fn attachments_changed(app: &AppHandle, id: &str) {
    crate::exporter::sync_in_background(app, id);
    let _ = app.emit("memos-changed", ());
}

/// Copy files (picked or dropped) into Mnemo and attach them to a memo.
#[tauri::command]
pub async fn attach_files(
    app: AppHandle,
    id: String,
    paths: Vec<String>,
    allow_large: bool,
) -> CmdResult<crate::attachments::Added> {
    let handle = app.clone();
    let memo = id.clone();
    let added = tauri::async_runtime::spawn_blocking(move || {
        crate::attachments::add_files(&handle.state::<AppState>(), &memo, &paths, allow_large)
    })
    .await
    .map_err(err)?;
    if added.added > 0 {
        attachments_changed(&app, &id);
    }
    Ok(added)
}

/// Attach pasted content. The bytes are the request body; the memo id and the (URI-encoded)
/// file name come as headers.
#[tauri::command]
pub async fn attach_pasted(app: AppHandle, request: tauri::ipc::Request<'_>) -> CmdResult<()> {
    let header = |k: &str| request.headers().get(k).and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
    let id = header("memo-id");
    let name = crate::attachments::decode_name(&header("file-name"));
    let bytes = match request.body() {
        tauri::ipc::InvokeBody::Raw(b) => b.clone(),
        // Tauri's fallback channel sends the bytes as a JSON array.
        tauri::ipc::InvokeBody::Json(v) => serde_json::from_value::<Vec<u8>>(v.clone()).map_err(err)?,
    };
    let handle = app.clone();
    let memo = id.clone();
    tauri::async_runtime::spawn_blocking(move || {
        crate::attachments::add_bytes(&handle.state::<AppState>(), &memo, &name, &bytes)
    })
    .await
    .map_err(err)?
    .map_err(|e| format!("{e:#}"))?;
    attachments_changed(&app, &id);
    Ok(())
}

/// Take a file off its memo, or put it back (Undo).
#[tauri::command]
pub fn remove_attachment(app: AppHandle, st: State<AppState>, id: String, undo: bool) -> CmdResult<()> {
    let memo = {
        let store = lock(&st.store);
        let a = store.attachment(&id).map_err(err)?.ok_or("This file is no longer in Mnemo.")?;
        store.set_attachment_removed(&id, (!undo).then(now_ms)).map_err(err)?;
        a.memo_id
    };
    attachments_changed(&app, &memo);
    Ok(())
}

/// Open a file in its normal app. False = shown in its folder instead (programs and scripts are
/// never started, and some files have no app).
#[tauri::command]
pub async fn open_attachment(app: AppHandle, id: String) -> CmdResult<bool> {
    let path = {
        let st = app.state::<AppState>();
        let a = lock(&st.store).attachment(&id).map_err(err)?.ok_or("This file is no longer in Mnemo.")?;
        st.paths.resolve(&a.path)
    };
    tauri::async_runtime::spawn_blocking(move || crate::attachments::open(&path))
        .await
        .map_err(err)?
        .map_err(|e| format!("{e:#}"))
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
    let (rows, files) = {
        let store = lock(&st.store);
        let files: HashMap<String, i64> = store.attachment_counts().map_err(err)?.into_iter().collect();
        (store.list_trash(500).map_err(err)?, files)
    };
    Ok(rows
        .into_iter()
        .map(|m| {
            let n = files.get(&m.id).copied().unwrap_or(0);
            dto(&st, m, None, None, n)
        })
        .collect())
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

/// Transcribe a finished voice memo again with the current settings (replaces the transcript).
#[tauri::command]
pub fn retranscribe_memo(app: AppHandle, st: State<AppState>, id: String) -> CmdResult<()> {
    if !lock(&st.store).retranscribe(&id).map_err(err)? {
        return Err("Only finished voice memos can be transcribed again.".into());
    }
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

/// Drop a typed note that was opened but never written in and holds no files. Off the UI thread:
/// it may wait for an export that is copying images.
#[tauri::command]
pub async fn discard_empty_note(app: AppHandle, id: String) -> CmdResult<()> {
    let handle = app.clone();
    let dropped = tauri::async_runtime::spawn_blocking(move || -> CmdResult<bool> {
        let st = handle.state::<AppState>();
        let empty_typed = lock(&st.store).get(&id).map_err(err)?.is_some_and(|m| {
            m.engine.as_deref() == Some("typed") && m.transcript.as_deref().unwrap_or("").trim().is_empty()
        });
        if !empty_typed {
            return Ok(false);
        }
        // Remove any note an earlier export wrote for it, before the row (and its record) goes.
        if let Err(e) = crate::exporter::sync_memo(&st, &id) {
            log::warn!("export cleanup for {id}: {e:#}");
        }
        // Checked again in one step: text or a file may have arrived meanwhile.
        let dropped = lock(&st.store).discard_if_empty(&id).map_err(err)?;
        Ok(dropped)
    })
    .await
    .map_err(err)??;
    if dropped {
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
    pub dictation_hotkey: String,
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
        dictation_hotkey: settings.dictation_hotkey,
        data_dir: st.paths.data.to_string_lossy().into_owned(),
    })
}

#[tauri::command]
pub fn get_settings(st: State<AppState>) -> Settings {
    lock(&st.settings).clone()
}

#[tauri::command]
pub fn save_settings(app: AppHandle, st: State<AppState>, settings: Settings) -> CmdResult<Settings> {
    if crate::settings::same_hotkey(&settings.dictation_hotkey, &settings.hotkey) {
        return Err("The dictation hotkey must be different from the record hotkey.".into());
    }
    let new = settings.sanitized();
    let old = lock(&st.settings).clone();
    if new.hotkey != old.hotkey || new.dictation_hotkey != old.dictation_hotkey {
        use crate::controller::register_hotkey;
        use crate::state::Kind;
        // Dictation off first, so the two keys can also be swapped.
        let _ = register_hotkey(&app, Kind::Dictation, "", Some(&old.dictation_hotkey));
        if let Err(e) = register_hotkey(&app, Kind::Memo, &new.hotkey, Some(&old.hotkey)) {
            let _ = register_hotkey(&app, Kind::Dictation, &old.dictation_hotkey, None);
            return Err(format!("{e:#}"));
        }
        if let Err(e) = register_hotkey(&app, Kind::Dictation, &new.dictation_hotkey, None) {
            let _ = register_hotkey(&app, Kind::Memo, &old.hotkey, Some(&new.hotkey));
            let _ = register_hotkey(&app, Kind::Dictation, &old.dictation_hotkey, None);
            return Err(format!("Dictation hotkey: {e:#}"));
        }
    }
    new.save(&st.paths.settings).map_err(err)?;
    *lock(&st.settings) = new.clone();
    // A new export folder (or turning on audio copies) catches up on every existing memo.
    let export_changed = new.export_folder != old.export_folder
        || new.export_audio != old.export_audio
        || (new.export_auto && !old.export_auto);
    if new.compress_audio && !old.compress_audio {
        crate::compress::spawn_backlog(&app);
    }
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

/// Microphones Windows knows about, the default one first.
#[tauri::command]
pub fn list_mics() -> Vec<String> {
    crate::recorder::input_devices()
}

/// Start the microphone test: nothing is saved; the level arrives as `mic-level` events
/// (RMS, 0..1, after the boost) about 15 times a second until `mic_test_stop`.
#[tauri::command]
pub fn mic_test_start(app: AppHandle, st: State<AppState>, device: String, boost_db: i32) -> CmdResult<()> {
    if st.recording.load(Ordering::SeqCst) {
        return Err("Recording a memo right now".into());
    }
    lock(&st.mic_test).take(); // restart with the new device / boost
    let mic = crate::recorder::Mic {
        device,
        boost_db: boost_db.clamp(crate::settings::MIC_BOOST_DB.0, crate::settings::MIC_BOOST_DB.1),
    };
    let failed = Arc::new(AtomicBool::new(false));
    let rec = crate::recorder::Recorder::start(None, mic, st.mic_test_level.clone(), failed).map_err(|e| format!("{e:#}"))?;
    *lock(&st.mic_test) = Some(rec);
    let app2 = app.clone();
    std::thread::spawn(move || {
        let st = app2.state::<AppState>();
        while lock(&st.mic_test).is_some() {
            let v = f32::from_bits(st.mic_test_level.load(Ordering::Relaxed));
            let _ = app2.emit("mic-level", v);
            std::thread::sleep(std::time::Duration::from_millis(66));
        }
        let _ = app2.emit("mic-level", 0f32);
    });
    Ok(())
}

#[tauri::command]
pub fn mic_test_stop(st: State<AppState>) {
    if let Some(r) = lock(&st.mic_test).take() {
        let _ = r.stop();
    }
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

/// Save a backup (.zip) of all memos, recordings and settings to `path`.
#[tauri::command]
pub async fn backup_now(app: AppHandle, path: String) -> CmdResult<crate::backup::BackupSummary> {
    tauri::async_runtime::spawn_blocking(move || {
        let st = app.state::<AppState>();
        let memos = lock(&st.store).count()?;
        crate::backup::create(&st.paths.data, std::path::Path::new(&path), memos, |p| {
            Ok(lock(&st.store).snapshot(p)?)
        })
    })
    .await
    .map_err(err)?
    .map_err(|e| format!("Backup failed: {e:#}"))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RestorePreview {
    pub backup: crate::backup::Manifest,
    pub current_memos: i64,
}

/// Unpack and check a backup without changing anything; `confirm_restore` then applies it.
#[tauri::command]
pub async fn restore_backup(app: AppHandle, path: String) -> CmdResult<RestorePreview> {
    tauri::async_runtime::spawn_blocking(move || {
        let st = app.state::<AppState>();
        let backup = crate::backup::stage(&st.paths.data, std::path::Path::new(&path))?;
        let current_memos = lock(&st.store).count()?;
        Ok::<_, anyhow::Error>(RestorePreview { backup, current_memos })
    })
    .await
    .map_err(err)?
    .map_err(|e| format!("Can't restore: {e:#}"))
}

/// Restart Mnemo; the checked backup replaces the current data before anything opens it.
#[tauri::command]
pub fn confirm_restore(app: AppHandle, st: State<AppState>) -> CmdResult<()> {
    if lock(&st.active).is_some() {
        return Err("Finish the recording first.".into());
    }
    log::info!("restoring a backup: restarting");
    app.restart();
}

#[tauri::command]
pub fn cancel_restore(st: State<AppState>) {
    let _ = std::fs::remove_dir_all(st.paths.data.join(crate::backup::PENDING));
}
