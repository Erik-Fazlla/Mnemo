//! Auto-update from GitHub Releases. The only network request besides the model download: it
//! fetches a small JSON manifest (no data about the user or their memos is sent). Updates are
//! signed with Mnemo's updater key and verified before installing.
//!
//! GPU and CPU builds read separate manifests, so each installed build updates to its own kind.

use crate::state::{lock, AppState};
use serde::Serialize;
use std::path::Path;
use std::sync::mpsc::{channel, Sender};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::UpdaterExt;

const RELEASES: &str = "https://github.com/Erik-Fazlla/mnemo/releases/latest/download/";
const FIRST_CHECK: Duration = Duration::from_secs(10);
/// Opening the window checks again once the last check is this old.
const REOPENED: Duration = Duration::from_secs(30 * 60);
/// The same after a failed check (offline).
const RETRY: Duration = Duration::from_secs(60);
const CHECK_EVERY: Duration = Duration::from_secs(12 * 60 * 60);

fn manifest_url() -> String {
    let file = if cfg!(feature = "cuda") { "latest.json" } else { "latest-cpu.json" };
    format!("{RELEASES}{file}")
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub version: String,
    pub current: String,
    pub notes: Option<String>,
}

async fn find(app: &AppHandle) -> anyhow::Result<Option<tauri_plugin_updater::Update>> {
    let url = manifest_url().parse()?;
    let up = app.updater_builder().endpoints(vec![url])?.timeout(Duration::from_secs(30)).build()?;
    Ok(up.check().await?)
}

/// Ask GitHub whether a newer version exists.
pub async fn check(app: &AppHandle) -> anyhow::Result<Option<UpdateInfo>> {
    Ok(find(app).await?.map(|u| UpdateInfo { version: u.version.clone(), current: u.current_version.clone(), notes: u.body.clone() }))
}

/// Download, verify and install the update, then restart. Refuses while recording, so a
/// memo is never cut off; a transcription in progress resumes after the restart.
pub async fn install(app: &AppHandle) -> anyhow::Result<()> {
    if lock(&app.state::<AppState>().active).is_some() {
        anyhow::bail!("Finish the recording first, then install the update.");
    }
    let Some(update) = find(app).await? else { anyhow::bail!("Mnemo is already up to date.") };
    log::info!("installing update {} -> {}", update.current_version, update.version);
    update.download_and_install(|_, _| {}, || {}).await?;
    app.restart();
}

/// Wakes the background check when the user opens Mnemo's window.
static OPENED: OnceLock<Sender<()>> = OnceLock::new();

/// The user opened or returned to the window: a good moment to look for a new version.
pub fn window_opened() {
    if let Some(tx) = OPENED.get() {
        let _ = tx.send(());
    }
}

/// How long the next check still has to wait, given the time since the last one.
fn wait_left(since_last: Option<Duration>, last_failed: bool, window_opened: bool) -> Duration {
    let Some(since) = since_last else { return Duration::ZERO };
    let gap = match (last_failed, window_opened) {
        (true, true) => RETRY,
        (false, true) => REOPENED,
        _ => CHECK_EVERY,
    };
    gap.saturating_sub(since)
}

/// Background check, if enabled in Settings: shortly after start, when the window is opened
/// (at most every 30 minutes), and every 12 hours. The window shows what it finds.
pub fn spawn_background(app: AppHandle) {
    let (tx, rx) = channel();
    let _ = OPENED.set(tx);
    let _ = std::thread::Builder::new().name("update-check".into()).spawn(move || {
        std::thread::sleep(FIRST_CHECK);
        let mut last: Option<Instant> = None;
        let mut failed = false;
        let mut opened = false;
        loop {
            let enabled = lock(&app.state::<AppState>().settings).check_updates;
            if enabled && wait_left(last.map(|t| t.elapsed()), failed, opened).is_zero() {
                let result = tauri::async_runtime::block_on(check(&app));
                failed = result.is_err();
                last = Some(Instant::now());
                match result {
                    Ok(Some(info)) => {
                        log::info!("update available: {}", info.version);
                        let _ = app.emit("update-available", info);
                    }
                    Ok(None) => {}
                    Err(e) => log::info!("update check skipped: {e:#}"), // offline is normal
                }
            }
            let wait = wait_left(last.map(|t| t.elapsed()), failed, false).max(RETRY);
            opened = rx.recv_timeout(wait).is_ok();
            while rx.try_recv().is_ok() {}
        }
    });
}

/// True the first time a new version runs. The installer restarts Mnemo the way it was started,
/// which after a Windows start means hidden in the tray; after an update the window should open.
pub fn just_updated(data: &Path, library_existed: bool) -> bool {
    let file = data.join("last-version");
    let before = std::fs::read_to_string(&file).ok();
    let now = env!("CARGO_PKG_VERSION");
    if before.as_deref() == Some(now) {
        return false;
    }
    if let Err(e) = std::fs::write(&file, now) {
        log::warn!("could not note the version: {e}");
        return false; // or the window would open at every Windows start
    }
    // Versions before 0.9.4 left no note.
    library_existed
}

/// Self-test (MNEMO_SELFTEST_UPDATE=1): find the update and download it. `download` checks the
/// signature against the public key built into this version, so a pass proves the whole chain
/// up to running the installer.
pub async fn selftest(app: &AppHandle) -> anyhow::Result<serde_json::Value> {
    let current = app.package_info().version.to_string();
    let Some(update) = find(app).await? else {
        return Ok(serde_json::json!({ "ok": true, "current": current, "update": null }));
    };
    let bytes = update.download(|_, _| {}, || {}).await?;
    Ok(serde_json::json!({
        "ok": true,
        "current": current,
        "update": update.version,
        "url": update.download_url.to_string(),
        "downloadedBytes": bytes.len(),
        "signatureVerified": true,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_the_window_checks_again_but_not_every_time() {
        let min = |m: u64| Some(Duration::from_secs(m * 60));
        assert!(wait_left(None, false, false).is_zero());
        assert!(!wait_left(min(29), false, true).is_zero());
        assert!(wait_left(min(30), false, true).is_zero());
        assert!(!wait_left(min(30), false, false).is_zero());
        assert!(wait_left(min(12 * 60), false, false).is_zero());
        assert!(wait_left(min(1), true, true).is_zero(), "back online");
    }

    #[test]
    fn a_new_version_opens_the_window_once() {
        let dir = tempfile::tempdir().unwrap();
        assert!(just_updated(dir.path(), true), "from a version that left no note");
        assert!(!just_updated(dir.path(), true));
        std::fs::write(dir.path().join("last-version"), "0.1.0").unwrap();
        assert!(just_updated(dir.path(), true));
        assert!(!just_updated(dir.path(), true));
        assert!(!just_updated(&dir.path().join("missing"), true), "can't write: stay quiet");
    }
}
