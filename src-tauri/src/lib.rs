mod attachments;
mod backup;
mod commands;
mod compress;
mod context;
pub mod cuda_dll;
mod controller;
mod exporter;
mod model;
mod mouse_hook;
mod paste;
mod meaning;
mod resurface;
mod recorder;
mod reminders;
mod selftest;
mod settings;
mod shots;
mod sound;
mod state;
#[doc(hidden)]
pub mod transcriber; // public only for examples/accuracy.rs
mod tray;
mod updater;
mod worker;

use mnemo_core::store::Store;
use settings::Settings;
use state::{AppState, Kind, Paths};
use tauri::{AppHandle, Manager, WindowEvent};
use tauri_plugin_autostart::MacosLauncher;

pub fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

fn init_logging(paths: &Paths) {
    use simplelog::{ConfigBuilder, LevelFilter, WriteLogger};
    // Keep the log small: start fresh once it passes 5 MB.
    if std::fs::metadata(&paths.log).map(|m| m.len() > 5_000_000).unwrap_or(false) {
        let _ = std::fs::rename(&paths.log, paths.log.with_extension("old.log"));
    }
    if let Ok(f) = std::fs::OpenOptions::new().create(true).append(true).open(&paths.log) {
        let mut b = ConfigBuilder::new();
        b.add_filter_allow_str("mnemo");
        let _ = b.set_time_offset_to_local();
        let _ = WriteLogger::init(LevelFilter::Info, b.build(), f);
    }
}

/// Hotkeys tried, in order, while the user is still on the default and it is taken by another app.
const FALLBACK_HOTKEYS: [&str; 4] = ["Ctrl+Shift+Space", "Ctrl+Alt+M", "Ctrl+Alt+N", "Ctrl+Shift+F12"];

fn register_startup_hotkeys(app: &AppHandle) {
    let (hotkey, dictation) = {
        let st = app.state::<AppState>();
        let s = state::lock(&st.settings);
        (s.hotkey.clone(), s.dictation_hotkey.clone())
    };
    register_startup_hotkey(app, &hotkey, &dictation);
    if dictation.is_empty() {
        return;
    }
    // The memo hotkey may have just fallen back to the dictation key.
    let memo_now = state::lock(&app.state::<AppState>().settings).hotkey.clone();
    if settings::same_hotkey(&dictation, &memo_now) {
        return;
    }
    if let Err(e) = controller::register_hotkey(app, Kind::Dictation, &dictation, None) {
        log::warn!("dictation hotkey: {e:#}");
        controller::notice(app, &format!("{dictation} is used by another app, so dictation is off. Pick another dictation hotkey in Settings."));
    }
}

fn register_startup_hotkey(app: &AppHandle, hotkey: &str, dictation: &str) {
    let Err(e) = controller::register_hotkey(app, Kind::Memo, hotkey, None) else { return };
    log::warn!("{e:#}");
    if hotkey == Settings::default().hotkey {
        for alt in FALLBACK_HOTKEYS.into_iter().filter(|a| !settings::same_hotkey(a, dictation)) {
            if controller::register_hotkey(app, Kind::Memo, alt, None).is_ok() {
                let st = app.state::<AppState>();
                let mut s = state::lock(&st.settings);
                s.hotkey = alt.to_string();
                let _ = s.save(&st.paths.settings);
                log::info!("default hotkey taken; using {alt}");
                controller::notice(
                    app,
                    &format!("{hotkey} is used by another app, so Mnemo's hotkey is {alt}. Change it in Settings."),
                );
                return;
            }
        }
    }
    controller::notice(app, &format!("{e:#}. Pick another hotkey in Settings."));
}

/// A message box for when Mnemo can't start at all.
fn fatal(text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (text, title) = (wide(text), wide("Mnemo"));
    // SAFETY: both strings are NUL-terminated and outlive the call; no owner window.
    unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_ICONERROR) };
}

fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let data = app.path().app_data_dir()?;
    std::fs::create_dir_all(&data)?;
    let paths = Paths::new(data);
    std::fs::create_dir_all(&paths.models)?;
    init_logging(&paths);
    log::info!("Mnemo {} starting, data in {}", env!("CARGO_PKG_VERSION"), paths.data.display());

    // A restore chosen in Settings is applied here, before anything opens the database.
    let mut restore_problem = None;
    match backup::apply_pending_restore(&paths.data) {
        Ok(true) => log::info!("restored a backup; previous data kept in {}", paths.data.join(backup::BEFORE_RESTORE).display()),
        Ok(false) => {}
        Err(e) => {
            log::error!("restore failed: {e:#}");
            // Half-swapped and impossible to undo right now: starting would create an empty
            // library. The data is in before-restore, and the next start carries on.
            if !paths.db.exists() && paths.data.join(backup::BEFORE_RESTORE).join("mnemo.db").exists() {
                fatal(&format!(
                    "Mnemo could not finish restoring a backup ({e:#}).\n\nYour memos are safe. Close any files you opened from Mnemo, then start it again."
                ));
                return Err(e.into());
            }
            restore_problem = Some(format!(
                "The backup was not restored and nothing was changed ({e:#}).\n\nClose any files you opened from Mnemo, then restore again."
            ));
        }
    }
    std::fs::create_dir_all(&paths.audio)?;
    let updated = updater::just_updated(&paths.data, paths.db.exists());
    let store = Store::open(&paths.db)?;
    let settings = Settings::load(&paths.settings);
    let _ = settings.save(&paths.settings);

    app.manage(AppState::new(paths, store, settings));

    let handle = app.handle().clone();
    // Only now that the library is open (`create: false` in the config): a window made earlier
    // could ask for memos too soon, get an error and stay empty.
    for window in &app.config().app.windows {
        tauri::WebviewWindowBuilder::from_config(&handle, window)?.build()?;
    }
    controller::recover(&handle.state::<AppState>());
    shots::recover(&handle.state::<AppState>());
    tray::create(&handle)?;
    controller::spawn(handle.clone());
    worker::spawn(handle.clone());

    register_startup_hotkeys(&handle);

    if let Some(text) = restore_problem {
        use tauri_plugin_dialog::{DialogExt, MessageDialogKind};
        handle.dialog().message(text).title("Mnemo").kind(MessageDialogKind::Warning).show(|_| {});
    }

    let st = handle.state::<AppState>();
    let model_ready = {
        let id = state::lock(&st.settings).model.clone();
        model::find(&id).map(|m| model::is_installed(&st.paths.models, m)).unwrap_or(false)
    };
    let hidden = std::env::args().any(|a| a == "--hidden");
    if updated {
        log::info!("first start of this version");
    }
    if !hidden || !model_ready || updated {
        show_main(&handle);
    }
    // Catch up on notes missed while the app was closed mid-export (unchanged notes are skipped).
    let auto_export = {
        let s = state::lock(&st.settings);
        s.export_auto && !s.export_folder.trim().is_empty()
    };
    if auto_export {
        let h = handle.clone();
        std::thread::spawn(move || {
            if let Err(e) = exporter::sync_all(&h.state::<AppState>()) {
                log::warn!("startup export: {e:#}");
            }
        });
    }
    selftest::maybe_spawn(&handle);
    updater::spawn_background(handle.clone());
    reminders::spawn(handle.clone());
    resurface::spawn(handle.clone());
    meaning::spawn(handle.clone());
    compress::spawn_backlog(&handle);
    Ok(())
}

pub fn run() {
    let mut builder = tauri::Builder::default();
    // Self-test runs (MNEMO_SELFTEST=1) may run beside a normal Mnemo, e.g. to check a new
    // build on a PC where Mnemo is already open.
    if std::env::var_os("MNEMO_SELFTEST").is_none() {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_main(app)));
    }
    builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_notification::init())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, shortcut, event| controller::on_shortcut(app, shortcut, event.state))
                .build(),
        )
        .plugin(tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, Some(vec!["--hidden"])))
        .setup(setup)
        .on_window_event(|window, event| {
            if window.label() == "main" {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    // Closing hides to the tray; Quit lives in the tray menu.
                    api.prevent_close();
                    let _ = window.hide();
                }
                if let WindowEvent::Focused(true) = event {
                    updater::window_opened();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_memos,
            commands::set_done,
            commands::attach_files,
            commands::attach_pasted,
            commands::remove_attachment,
            commands::open_attachment,
            resurface::get_digest,
            resurface::get_remember,
            commands::meaning_status,
            commands::download_meaning,
            commands::remove_meaning,
            commands::search_memos,
            commands::list_apps,
            commands::backup_now,
            commands::restore_backup,
            commands::confirm_restore,
            commands::cancel_restore,
            commands::list_mics,
            commands::retranscribe_memo,
            commands::mic_test_start,
            commands::mic_test_stop,
            commands::get_memo,
            commands::update_transcript,
            commands::revert_transcript,
            commands::delete_memo,
            commands::restore_memo,
            commands::list_trash,
            commands::export_all,
            commands::create_note,
            commands::discard_empty_note,
            commands::retry_memo,
            commands::toggle_recording,
            commands::get_status,
            commands::get_settings,
            commands::save_settings,
            commands::download_model,
            commands::open_data_folder,
            commands::set_reminder,
            commands::check_update,
            commands::install_update,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Mnemo");
}
