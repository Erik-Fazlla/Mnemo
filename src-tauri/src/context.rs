//! Which app/window the user was in when recording started (Windows only).

use mnemo_core::store::Context;

#[cfg(windows)]
pub fn foreground() -> Context {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
    };

    // SAFETY: plain Win32 queries on the current foreground window; every buffer is sized
    // from the API's own length report and handles are closed.
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return Context::default();
        }
        let len = GetWindowTextLengthW(hwnd);
        let window_title = if len > 0 {
            let mut buf = vec![0u16; len as usize + 1];
            let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            Some(String::from_utf16_lossy(&buf[..n.max(0) as usize]))
        } else {
            None
        };
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        let mut app_exe = None;
        if pid != 0 {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if !h.is_null() {
                let mut buf = [0u16; 1024];
                let mut size = buf.len() as u32;
                if QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut size) != 0 {
                    let full = String::from_utf16_lossy(&buf[..size as usize]);
                    app_exe = full.rsplit(['\\', '/']).next().map(str::to_string);
                }
                CloseHandle(h);
            }
        }
        Context { app_exe, window_title: window_title.filter(|t| !t.trim().is_empty()) }
    }
}

#[cfg(not(windows))]
pub fn foreground() -> Context {
    Context::default()
}
