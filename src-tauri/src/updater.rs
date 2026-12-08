//! Auto-update from GitHub Releases. The only network request besides the model download: it
//! fetches a small JSON manifest (no data about the user or their memos is sent). Updates are
//! signed with Mnemo's updater key and verified before installing.
//!
//! GPU and CPU builds read separate manifests, so each installed build updates to its own kind.

use crate::state::{lock, AppState};
use serde::Serialize;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::UpdaterExt;

const RELEASES: &str = "https://github.com/Erik-Fazlla/mnemo/releases/latest/download/";
const FIRST_CHECK: Duration = Duration::from_secs(60);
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

/// Background check: one minute after start, then every 12 hours, if enabled in Settings.
pub fn spawn_background(app: AppHandle) {
    let _ = std::thread::Builder::new().name("update-check".into()).spawn(move || {
        std::thread::sleep(FIRST_CHECK);
        loop {
            let enabled = lock(&app.state::<AppState>().settings).check_updates;
            if enabled {
                match tauri::async_runtime::block_on(check(&app)) {
                    Ok(Some(info)) => {
                        log::info!("update available: {}", info.version);
                        let _ = app.emit("update-available", info);
                    }
                    Ok(None) => {}
                    Err(e) => log::info!("update check skipped: {e:#}"), // offline is normal
                }
            }
            std::thread::sleep(CHECK_EVERY);
        }
    });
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
