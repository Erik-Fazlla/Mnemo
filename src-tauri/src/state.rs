use crate::recorder::Recorder;
use crate::settings::Settings;
use mnemo_core::hotkey::HotkeyMachine;
use mnemo_core::store::Store;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

#[derive(Debug, Clone)]
pub struct Paths {
    pub data: PathBuf,
    pub audio: PathBuf,
    /// Files and screenshots kept with memos.
    pub attachments: PathBuf,
    /// Dictation clips while they are being transcribed.
    pub dictation: PathBuf,
    pub models: PathBuf,
    pub db: PathBuf,
    pub settings: PathBuf,
    pub log: PathBuf,
}

impl Paths {
    pub fn new(data: PathBuf) -> Self {
        Self {
            audio: data.join("audio"),
            attachments: data.join("attachments"),
            dictation: data.join("dictation"),
            models: data.join("models"),
            db: data.join("mnemo.db"),
            settings: data.join("settings.json"),
            log: data.join("mnemo.log"),
            data,
        }
    }

    /// Stored audio paths are relative to the data folder so the library can be moved.
    pub fn resolve(&self, rel: &str) -> PathBuf {
        let p = Path::new(rel);
        if p.is_absolute() { p.to_path_buf() } else { self.data.join(p) }
    }
}

/// Which hotkey a recording belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Saved as a memo in the library.
    Memo,
    /// Typed into the app that has the cursor.
    Dictation,
}

/// Events the controller thread processes in order.
#[derive(Debug, Clone, Copy)]
pub enum Input {
    HotkeyDown(Kind, Instant),
    HotkeyUp(Kind, Instant),
    /// Tray / UI button.
    Toggle,
    /// Esc while recording.
    Cancel,
    /// The microphone or disk failed mid-recording: save what we have.
    RecorderFailed,
}

pub struct Active {
    pub kind: Kind,
    pub id: String,
    pub started_at: i64,
    /// App and window when recording started (dictations keep it for "also save to library").
    pub ctx: Option<mnemo_core::store::Context>,
    pub abs_path: PathBuf,
    pub recorder: Recorder,
}

pub struct AppState {
    pub paths: Paths,
    pub store: Mutex<Store>,
    pub settings: Mutex<Settings>,
    pub machine: Mutex<HotkeyMachine>,
    /// Hold/tap state of the dictation hotkey.
    pub dict_machine: Mutex<HotkeyMachine>,
    pub active: Mutex<Option<Active>>,
    pub level: Arc<AtomicU32>,
    pub recording: Arc<AtomicBool>,
    pub recorder_failed: Arc<AtomicBool>,
    pub transcribing: Mutex<Option<String>>,
    pub downloading: AtomicBool,
    pub controller: Mutex<Option<Sender<Input>>>,
    pub worker: Mutex<Option<Sender<()>>>,
    /// Microphone test running in Settings (level only, nothing saved).
    pub mic_test: Mutex<Option<Recorder>>,
    pub mic_test_level: Arc<AtomicU32>,
    /// Serializes Markdown export so two syncs never write the same note at once.
    pub export_lock: Mutex<()>,
    /// Bumped on every recording start and stop; a delayed overlay hide only runs if it is unchanged.
    pub overlay_gen: AtomicU64,
    /// Finished dictations waiting for the worker; served before the memo queue.
    pub dictations: Mutex<VecDeque<Dictation>>,
    /// Ask the worker to load the speech model now (a dictation has started).
    pub warm_up: AtomicBool,
    /// Set to abort the memo the worker is transcribing, so a dictation can go first.
    pub abort_memo: Arc<AtomicBool>,
}

/// A finished dictation recording.
#[derive(Debug, Clone)]
pub struct Dictation {
    pub id: String,
    pub abs_path: PathBuf,
    pub started_at: i64,
    pub duration_ms: u64,
    pub ctx: Option<mnemo_core::store::Context>,
    /// When the key was released, for the latency log.
    pub stopped: Instant,
}

/// Lock that survives a panic in another thread instead of poisoning the whole app.
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl AppState {
    /// Everything a fresh app state needs besides its paths, store and settings.
    pub fn new(paths: Paths, store: Store, settings: Settings) -> Self {
        Self {
            paths,
            store: Mutex::new(store),
            settings: Mutex::new(settings),
            machine: Mutex::new(HotkeyMachine::default()),
            dict_machine: Mutex::new(HotkeyMachine::default()),
            active: Mutex::new(None),
            level: Arc::new(AtomicU32::new(0)),
            recording: Arc::new(AtomicBool::new(false)),
            recorder_failed: Arc::new(AtomicBool::new(false)),
            transcribing: Mutex::new(None),
            downloading: AtomicBool::new(false),
            controller: Mutex::new(None),
            worker: Mutex::new(None),
            mic_test: Mutex::new(None),
            mic_test_level: Arc::new(AtomicU32::new(0)),
            export_lock: Mutex::new(()),
            overlay_gen: AtomicU64::new(0),
            dictations: Mutex::new(VecDeque::new()),
            warm_up: AtomicBool::new(false),
            abort_memo: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn send(&self, input: Input) {
        if let Some(tx) = lock(&self.controller).as_ref() {
            let _ = tx.send(input);
        }
    }

    pub fn wake_worker(&self) {
        if let Some(tx) = lock(&self.worker).as_ref() {
            let _ = tx.send(());
        }
    }
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// UTC (year, month) for a unix-ms timestamp (Howard Hinnant's civil-from-days).
pub fn year_month(ms: i64) -> (i64, u32) {
    let days = ms.div_euclid(86_400_000);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    (y, m)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn year_month_known_dates() {
        assert_eq!(year_month(0), (1970, 1));
        assert_eq!(year_month(1_764_892_800_000), (2025, 12)); // 2025-12-05
        assert_eq!(year_month(1_709_164_800_000), (2024, 2)); // 2024-02-29
        assert_eq!(year_month(1_798_761_599_000), (2026, 12)); // 2026-12-31 23:59:59
    }

    #[test]
    fn resolve_relative_and_absolute() {
        let p = Paths::new(PathBuf::from("C:/data"));
        assert_eq!(p.resolve("audio/a.wav"), PathBuf::from("C:/data/audio/a.wav"));
        assert_eq!(p.resolve("D:/x.wav"), PathBuf::from("D:/x.wav"));
    }
}
