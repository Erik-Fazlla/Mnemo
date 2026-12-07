//! Tray icon (drawn at runtime, no image assets) and its menu.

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

/// Anti-aliased filled circle with a light ring, 32×32 RGBA.
fn dot(rgb: [u8; 3]) -> Image<'static> {
    const S: usize = 32;
    let mut px = vec![0u8; S * S * 4];
    let c = (S as f32 - 1.0) / 2.0;
    for y in 0..S {
        for x in 0..S {
            let d = ((x as f32 - c).powi(2) + (y as f32 - c).powi(2)).sqrt();
            let outer = (14.5 - d).clamp(0.0, 1.0);
            let inner = (11.5 - d).clamp(0.0, 1.0);
            let i = (y * S + x) * 4;
            // ring: white at 80% alpha, fill: state colour
            let (r, g, b) = (
                rgb[0] as f32 * inner + 255.0 * (1.0 - inner),
                rgb[1] as f32 * inner + 255.0 * (1.0 - inner),
                rgb[2] as f32 * inner + 255.0 * (1.0 - inner),
            );
            px[i] = r as u8;
            px[i + 1] = g as u8;
            px[i + 2] = b as u8;
            px[i + 3] = (outer * (inner + (1.0 - inner) * 0.8) * 255.0) as u8;
        }
    }
    Image::new_owned(px, S as u32, S as u32)
}

fn icon(state: TrayState) -> Image<'static> {
    match state {
        TrayState::Idle => dot([108, 92, 231]),
        TrayState::Recording => dot([229, 57, 53]),
        TrayState::Transcribing => dot([245, 166, 35]),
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
