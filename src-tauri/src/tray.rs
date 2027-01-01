//! Tray icon and its menu.

use crate::state::{lock, AppState, Input};
use std::sync::atomic::Ordering;
use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager};

pub const TRAY_ID: &str = "mnemo";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayState {
    Idle,
    Recording,
    Transcribing,
}

/// The Mnemo mark, one colour per state (drawn by scripts/make-icons.py).
fn icon(state: TrayState) -> Image<'static> {
    match state {
        TrayState::Idle => tauri::include_image!("icons/tray-idle.png"),
        TrayState::Recording => tauri::include_image!("icons/tray-recording.png"),
        TrayState::Transcribing => tauri::include_image!("icons/tray-transcribing.png"),
    }
}

pub struct TrayMenu {
    pub record: MenuItem<tauri::Wry>,
}

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    let record = MenuItem::with_id(app, "record", "Start recording", true, None::<&str>)?;
    let open = MenuItem::with_id(app, "open", "Open Mnemo", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit Mnemo", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&record, &open, &PredefinedMenuItem::separator(app)?, &quit])?;
    app.manage(TrayMenu { record });

    TrayIconBuilder::with_id(TRAY_ID)
        .icon(icon(TrayState::Idle))
        .tooltip("Mnemo")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, ev| match ev.id().as_ref() {
            "record" => app.state::<AppState>().send(Input::Toggle),
            "open" => crate::show_main(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, ev| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev {
                crate::show_main(tray.app_handle());
            }
        })
        .build(app)?;
    Ok(())
}

pub fn set(app: &AppHandle, state: TrayState) {
    let Some(tray) = app.tray_by_id(TRAY_ID) else { return };
    let _ = tray.set_icon(Some(icon(state)));
    let today = today_count(app);
    let tip = match state {
        TrayState::Idle => format!("Mnemo · {today} today"),
        TrayState::Recording => "Mnemo: recording".to_string(),
        TrayState::Transcribing => format!("Mnemo: transcribing · {today} today"),
    };
    let _ = tray.set_tooltip(Some(tip));
    if let Some(m) = app.try_state::<TrayMenu>() {
        let _ = m.record.set_text(if state == TrayState::Recording { "Stop recording" } else { "Start recording" });
    }
}

fn today_count(app: &AppHandle) -> String {
    use chrono::{Local, TimeZone};
    let midnight = Local::now().date_naive().and_hms_opt(0, 0, 0).and_then(|d| Local.from_local_datetime(&d).single());
    let since = midnight.map(|m| m.timestamp_millis()).unwrap_or(0);
    let n = lock(&app.state::<AppState>().store).count_since(since).unwrap_or(0);
    if n == 1 { "1 memo".into() } else { format!("{n} memos") }
}

/// Pick the icon from current state: recording beats transcribing beats idle.
pub fn refresh(app: &AppHandle) {
    let st = app.state::<AppState>();
    let state = if st.recording.load(Ordering::SeqCst) {
        TrayState::Recording
    } else if lock(&st.transcribing).is_some() {
        TrayState::Transcribing
    } else {
        TrayState::Idle
    };
    set(app, state);
}
