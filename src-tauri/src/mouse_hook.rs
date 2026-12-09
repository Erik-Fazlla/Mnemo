//! Mouse-button hotkey via a low-level mouse hook (WH_MOUSE_LL). The hook is installed the
//! first time a mouse binding is set and stays for the life of the process; with no binding it
//! passes every event straight through. The bound button's press and release are swallowed so
//! the click does not also reach the app under the cursor (e.g. "back" in a browser).

use crate::state::{AppState, Input, Kind};
use mnemo_core::mouse::{MouseBinding, MouseButton};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::OnceLock;
use tauri::{AppHandle, Manager};

/// Encoded bindings: [memo, dictation]; 0 = none.
static BINDING: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];
/// The bound button is down and its press was swallowed, so swallow its release too.
static HELD: [AtomicBool; 2] = [AtomicBool::new(false), AtomicBool::new(false)];
const KINDS: [Kind; 2] = [Kind::Memo, Kind::Dictation];

fn slot(kind: Kind) -> usize {
    match kind {
        Kind::Memo => 0,
        Kind::Dictation => 1,
    }
}
static APP: OnceLock<AppHandle> = OnceLock::new();
static INSTALLED: OnceLock<Result<(), String>> = OnceLock::new();

/// Set or clear the mouse binding of the memo or dictation hotkey. Installs the hook on first use.
pub fn set(app: &AppHandle, kind: Kind, binding: Option<MouseBinding>) -> anyhow::Result<()> {
    match binding {
        None => {
            BINDING[slot(kind)].store(0, Ordering::SeqCst);
            Ok(())
        }
        Some(b) => {
            let _ = APP.set(app.clone());
            INSTALLED.get_or_init(install).clone().map_err(|e| anyhow::anyhow!(e))?;
            BINDING[slot(kind)].store(b.encode(), Ordering::SeqCst);
            Ok(())
        }
    }
}

#[cfg(windows)]
fn install() -> Result<(), String> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("mouse-hook".into())
        .spawn(move || win::run(tx))
        .map_err(|e| e.to_string())?;
    rx.recv().map_err(|e| e.to_string())?
}

#[cfg(not(windows))]
fn install() -> Result<(), String> {
    Err("mouse buttons are only supported on Windows".into())
}

fn send(input: Input) {
    if let Some(app) = APP.get() {
        app.state::<AppState>().send(input);
    }
}

/// Decide what a button event means. Returns true when it is ours (swallow it).
fn on_button(button: MouseButton, down: bool, mods: (bool, bool, bool, bool)) -> bool {
    let now = std::time::Instant::now();
    for (i, kind) in KINDS.iter().enumerate() {
        let Some(b) = MouseBinding::decode(BINDING[i].load(Ordering::Relaxed)) else { continue };
        if b.button != button {
            continue;
        }
        if down {
            if !b.modifiers_match(mods.0, mods.1, mods.2, mods.3) {
                continue;
            }
            HELD[i].store(true, Ordering::SeqCst);
            send(Input::HotkeyDown(*kind, now));
            return true;
        } else if HELD[i].swap(false, Ordering::SeqCst) {
            send(Input::HotkeyUp(*kind, now));
            return true;
        }
    }
    false
}

#[cfg(windows)]
mod win {
    use super::*;
    use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, DispatchMessageW, GetMessageW, SetWindowsHookExW, TranslateMessage, MSG, MSLLHOOKSTRUCT,
        WH_MOUSE_LL, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_XBUTTONDOWN, WM_XBUTTONUP,
    };

    const XBUTTON1: u32 = 1;
    const XBUTTON2: u32 = 2;

    fn key_down(vk: u16) -> bool {
        // SAFETY: plain query of the async key state.
        (unsafe { GetAsyncKeyState(vk as i32) } as u16 & 0x8000) != 0
    }

    unsafe extern "system" fn proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code >= 0 {
            let msg = wparam as u32;
            let button = match msg {
                WM_MBUTTONDOWN | WM_MBUTTONUP => Some(MouseButton::Middle),
                WM_XBUTTONDOWN | WM_XBUTTONUP => {
                    // SAFETY: for WH_MOUSE_LL, lparam points to an MSLLHOOKSTRUCT.
                    let data = unsafe { (*(lparam as *const MSLLHOOKSTRUCT)).mouseData };
                    match data >> 16 {
                        XBUTTON1 => Some(MouseButton::X1),
                        XBUTTON2 => Some(MouseButton::X2),
                        _ => None,
                    }
                }
                _ => None,
            };
            if let Some(b) = button {
                let down = matches!(msg, WM_MBUTTONDOWN | WM_XBUTTONDOWN);
                let mods = (
                    key_down(VK_CONTROL),
                    key_down(VK_MENU),
                    key_down(VK_SHIFT),
                    key_down(VK_LWIN) || key_down(VK_RWIN),
                );
                if on_button(b, down, mods) {
                    return 1;
                }
            }
        }
        // SAFETY: forwarding to the next hook with the arguments we received.
        unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
    }

    pub fn run(ready: std::sync::mpsc::Sender<Result<(), String>>) {
        // SAFETY: installing a global low-level hook owned by this thread, which pumps messages
        // for as long as the process lives (required for WH_MOUSE_LL callbacks to run).
        let hook = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(proc), GetModuleHandleW(std::ptr::null()), 0) };
        if hook.is_null() {
            let _ = ready.send(Err(format!("could not install the mouse hook: {}", std::io::Error::last_os_error())));
            return;
        }
        let _ = ready.send(Ok(()));
        log::info!("mouse hook installed");
        let mut msg: MSG = unsafe { std::mem::zeroed() };
        // SAFETY: standard message loop on this thread.
        while unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) } > 0 {
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}
