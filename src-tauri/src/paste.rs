//! Types a dictation into the app that has the keyboard focus: the text goes on the clipboard,
//! Ctrl+V is sent, then the clipboard the user had before is put back.

/// What happened to a dictation's text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Typed into the focused app.
    Typed,
    /// The focused app runs as administrator, so Windows drops our keystrokes. The text was left
    /// on the clipboard instead. Holds the app's file name when known.
    Elevated(Option<String>),
    /// Something else failed; the text was left on the clipboard if possible.
    Failed(String),
}

/// Time the target app gets to read the clipboard before the old content is put back.
#[cfg(windows)]
/// The text appears as soon as Ctrl+V lands; this only delays putting the old clipboard back,
/// so it can be generous for apps that read the clipboard late (remote desktop, busy apps).
const PASTE_SETTLE_MS: u64 = 600;
/// Longest wait for the user to let go of Ctrl/Alt/Shift/Win before pasting.
#[cfg(windows)]
const MODIFIER_WAIT_MS: u64 = 1000;

#[cfg(windows)]
pub fn type_text(text: &str) -> Outcome {
    win::type_text(text)
}

#[cfg(not(windows))]
pub fn type_text(_text: &str) -> Outcome {
    Outcome::Failed("typing into other apps is only supported on Windows".into())
}

/// A picture on the clipboard.
pub enum Picture {
    Png(Vec<u8>),
    /// CF_DIB: a BITMAPINFOHEADER followed by the pixels.
    Dib(Vec<u8>),
}

/// Goes up with every change of the clipboard.
#[cfg(windows)]
pub fn clipboard_sequence() -> u32 {
    win::sequence()
}

/// The sequence number and the picture now on the clipboard. None if the clipboard is busy. Text
/// that also comes as a picture (cells copied in Excel) doesn't count, nor does anything its app
/// asks clipboard tools to leave alone, or what Mnemo itself put back after a dictation.
#[cfg(windows)]
pub fn read_picture() -> Option<(u32, Option<Picture>)> {
    win::read_picture()
}

#[cfg(test)]
pub use win::{png_format, test_put, test_restore};

#[cfg(windows)]
mod win {
    use super::*;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ACCESS_DENIED, HANDLE};
    use windows_sys::Win32::Security::{
        GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TokenIntegrityLevel, TOKEN_MANDATORY_LABEL,
        TOKEN_QUERY,
    };
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData, GetClipboardSequenceNumber,
        IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
    };
    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
    use windows_sys::Win32::System::Ole::{CF_DIB, CF_UNICODETEXT};
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VIRTUAL_KEY,
        VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

    const VK_V: VIRTUAL_KEY = 0x56;
    /// Clipboard formats whose handle is not a block of global memory (GDI objects, metafiles,
    /// owner-drawn): they can't be copied byte for byte, so they are not saved.
    fn is_memory_format(f: u32) -> bool {
        !matches!(f, 2 | 3 | 9 | 14 | 0x80 | 0x82 | 0x83 | 0x8E | 0x300..=0x3FF)
    }
    /// Don't hold more than this of the old clipboard in memory (a huge copied image, say).
    const SAVE_LIMIT: usize = 64 * 1024 * 1024;

    pub fn type_text(text: &str) -> Outcome {
        let target = unsafe { GetForegroundWindow() };
        if target.is_null() {
            return leave_on_clipboard(text, "No app has the keyboard focus.".into());
        }
        if is_elevated(target) {
            let app = crate::context::foreground().app_exe;
            if let Err(e) = put_text(text, false) {
                return Outcome::Failed(format!("could not use the clipboard: {e}"));
            }
            return Outcome::Elevated(app);
        }
        wait_for_modifiers();

        // None = we could not read the old clipboard; then it is never "restored" to empty.
        let saved = Clipboard::open().map(|c| c.save());
        if let Err(e) = put_text(text, true) {
            if let Some(saved) = &saved {
                put_back(saved);
            }
            return Outcome::Failed(format!("could not use the clipboard: {e}"));
        }
        let ours = unsafe { GetClipboardSequenceNumber() };
        if let Err(e) = send_ctrl_v() {
            return Outcome::Failed(format!("could not send Ctrl+V: {e}. The text is on the clipboard."));
        }
        std::thread::sleep(Duration::from_millis(PASTE_SETTLE_MS));
        // Put the old clipboard back, unless something else has copied meanwhile.
        if let Some(saved) = saved.filter(|_| unsafe { GetClipboardSequenceNumber() } == ours) {
            put_back(&saved);
        }
        Outcome::Typed
    }

    /// Marks the user's old content that Mnemo put back, so it isn't taken for a new copy.
    const PUT_BACK: &str = "Mnemo put back";
    /// Larger pictures are not read (8K in 32-bit colour is 127 MB).
    const PICTURE_LIMIT: usize = 256 * 1024 * 1024;

    fn put_back(saved: &[(u32, Vec<u8>)]) {
        if let Some(c) = Clipboard::open() {
            c.restore(saved);
            let mark = format(PUT_BACK);
            if mark != 0 && !saved.is_empty() {
                // SAFETY: the clipboard is open; the handle passes to the system or is freed.
                unsafe {
                    if let Some(h) = global_from(&[1]) {
                        if SetClipboardData(mark, h).is_null() {
                            GlobalFree(h);
                        }
                    }
                }
            }
        }
    }

    pub fn sequence() -> u32 {
        // SAFETY: a plain query.
        unsafe { GetClipboardSequenceNumber() }
    }

    fn format(name: &str) -> u32 {
        // SAFETY: a NUL-terminated string that outlives the call.
        unsafe { RegisterClipboardFormatW(wide(name).as_ptr()) }
    }

    pub fn png_format() -> u32 {
        format("PNG")
    }

    pub fn read_picture() -> Option<(u32, Option<Picture>)> {
        let c = Clipboard::open()?;
        let at = sequence();
        // SAFETY: a plain query.
        let has = |f: u32| f != 0 && unsafe { IsClipboardFormatAvailable(f) } != 0;
        let skip = has(format(PUT_BACK))
            || has(CF_UNICODETEXT as u32)
            || has(format("ExcludeClipboardContentFromMonitorProcessing"));
        if skip {
            return Some((at, None));
        }
        let png = c.bytes(png_format()).filter(|b| b.starts_with(b"\x89PNG\r\n\x1a\n")).map(Picture::Png);
        let picture = png.or_else(|| c.bytes(CF_DIB as u32).map(Picture::Dib));
        // Reading can make the other app deliver its picture only now, which counts as a change.
        Some((sequence(), picture))
    }

    #[cfg(test)]
    pub fn test_put(formats: &[(u32, Vec<u8>)]) {
        Clipboard::open().unwrap().restore(formats);
    }

    #[cfg(test)]
    pub fn test_restore(formats: &[(u32, Vec<u8>)]) {
        put_back(formats);
    }

    fn leave_on_clipboard(text: &str, why: String) -> Outcome {
        match put_text(text, false) {
            Ok(()) => Outcome::Failed(format!("{why} The text is on the clipboard.")),
            Err(_) => Outcome::Failed(why),
        }
    }

    fn wait_for_modifiers() {
        let held = || {
            [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN]
                .iter()
                // SAFETY: plain query of the async key state.
                .any(|&vk| (unsafe { GetAsyncKeyState(vk as i32) } as u16 & 0x8000) != 0)
        };
        let start = Instant::now();
        while held() && start.elapsed() < Duration::from_millis(MODIFIER_WAIT_MS) {
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn send_ctrl_v() -> std::io::Result<()> {
        let key = |vk: VIRTUAL_KEY, up: bool| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT { wVk: vk, wScan: 0, dwFlags: if up { KEYEVENTF_KEYUP } else { 0 }, time: 0, dwExtraInfo: 0 },
            },
        };
        let inputs = [key(VK_CONTROL, false), key(VK_V, false), key(VK_V, true), key(VK_CONTROL, true)];
        // SAFETY: a valid array of keyboard INPUTs with its correct length and element size.
        let sent = unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
        if sent as usize == inputs.len() { Ok(()) } else { Err(std::io::Error::last_os_error()) }
    }

    /// Integrity level (the RID of the mandatory label) of a process token.
    unsafe fn integrity(token: HANDLE) -> Option<u32> {
        let mut len = 0u32;
        GetTokenInformation(token, TokenIntegrityLevel, std::ptr::null_mut(), 0, &mut len);
        if len == 0 {
            return None;
        }
        let mut buf = vec![0u8; len as usize];
        if GetTokenInformation(token, TokenIntegrityLevel, buf.as_mut_ptr().cast(), len, &mut len) == 0 {
            return None;
        }
        if buf.len() < std::mem::size_of::<TOKEN_MANDATORY_LABEL>() {
            return None;
        }
        // The Vec<u8> is not guaranteed to be aligned for the struct, so read it unaligned.
        let label = std::ptr::read_unaligned(buf.as_ptr() as *const TOKEN_MANDATORY_LABEL);
        let sid = label.Label.Sid;
        let count = *GetSidSubAuthorityCount(sid);
        if count == 0 {
            return None;
        }
        Some(*GetSidSubAuthority(sid, count as u32 - 1))
    }

    /// True when the window's process runs above our integrity level (as administrator), where
    /// Windows silently drops synthesized keystrokes. Unknown counts as "not elevated", except a
    /// token we are refused access to, which is what an elevated process looks like from here.
    fn is_elevated(hwnd: windows_sys::Win32::Foundation::HWND) -> bool {
        // SAFETY: Win32 queries with handles we open and close here; buffers sized by the API.
        unsafe {
            let mut mine: HANDLE = std::ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut mine) == 0 {
                return false;
            }
            let own = integrity(mine);
            CloseHandle(mine);
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid == 0 {
                return false;
            }
            let proc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if proc.is_null() {
                return GetLastError() == ERROR_ACCESS_DENIED;
            }
            let mut token: HANDLE = std::ptr::null_mut();
            let opened = OpenProcessToken(proc, TOKEN_QUERY, &mut token) != 0;
            let denied = !opened && GetLastError() == ERROR_ACCESS_DENIED;
            CloseHandle(proc);
            if !opened {
                return denied;
            }
            let theirs = integrity(token);
            CloseHandle(token);
            matches!((own, theirs), (Some(a), Some(b)) if b > a)
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    /// Copies bytes into a new movable global memory block (owned by the clipboard once set).
    unsafe fn global_from(bytes: &[u8]) -> Option<HANDLE> {
        let h = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1));
        if h.is_null() {
            return None;
        }
        let p = GlobalLock(h) as *mut u8;
        if p.is_null() {
            GlobalFree(h);
            return None;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
        GlobalUnlock(h);
        Some(h)
    }

    /// Puts `text` on the clipboard. `private`: also ask Windows clipboard history and cloud
    /// clipboard to skip it (it is only there for a moment).
    fn put_text(text: &str, private: bool) -> Result<(), String> {
        let c = Clipboard::open().ok_or("the clipboard is busy")?;
        // SAFETY: clipboard is open on this thread; handles given to SetClipboardData are
        // owned by the system afterwards, the rest are freed on failure.
        unsafe {
            EmptyClipboard();
            let units = wide(text);
            let bytes = std::slice::from_raw_parts(units.as_ptr().cast::<u8>(), units.len() * 2);
            let h = global_from(bytes).ok_or("out of memory")?;
            if SetClipboardData(CF_UNICODETEXT as u32, h).is_null() {
                GlobalFree(h);
                return Err("SetClipboardData failed".into());
            }
            if private {
                for name in ["ExcludeClipboardContentFromMonitorProcessing", "CanIncludeInClipboardHistory", "CanUploadToCloudClipboard"] {
                    let f = RegisterClipboardFormatW(wide(name).as_ptr());
                    if f != 0 {
                        if let Some(h) = global_from(&0u32.to_le_bytes()) {
                            if SetClipboardData(f, h).is_null() {
                                GlobalFree(h);
                            }
                        }
                    }
                }
            }
        }
        drop(c);
        Ok(())
    }

    /// Open clipboard; closed on drop.
    struct Clipboard;

    impl Clipboard {
        fn open() -> Option<Self> {
            for _ in 0..20 {
                // SAFETY: opening the clipboard without an owner window.
                if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
                    return Some(Clipboard);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            None
        }

        /// One format's bytes, if it is there and not too large.
        fn bytes(&self, format: u32) -> Option<Vec<u8>> {
            // SAFETY: the clipboard is open; the handle is checked, locked, copied and unlocked.
            unsafe {
                if format == 0 || IsClipboardFormatAvailable(format) == 0 {
                    return None;
                }
                let h = GetClipboardData(format);
                if h.is_null() {
                    return None;
                }
                let size = GlobalSize(h);
                if size == 0 || size > PICTURE_LIMIT {
                    return None;
                }
                let p = GlobalLock(h) as *const u8;
                if p.is_null() {
                    return None;
                }
                let out = std::slice::from_raw_parts(p, size).to_vec();
                GlobalUnlock(h);
                Some(out)
            }
        }

        /// Copies every memory-backed format currently on the clipboard.
        fn save(&self) -> Vec<(u32, Vec<u8>)> {
            let mut out = Vec::new();
            let mut total = 0usize;
            // SAFETY: the clipboard is open; each handle is locked, copied and unlocked.
            unsafe {
                let mut f = EnumClipboardFormats(0);
                while f != 0 {
                    if is_memory_format(f) {
                        let h = GetClipboardData(f);
                        if !h.is_null() {
                            let size = GlobalSize(h);
                            if size > 0 && total + size <= SAVE_LIMIT {
                                let p = GlobalLock(h) as *const u8;
                                if !p.is_null() {
                                    out.push((f, std::slice::from_raw_parts(p, size).to_vec()));
                                    total += size;
                                    GlobalUnlock(h);
                                }
                            }
                        }
                    }
                    f = EnumClipboardFormats(f);
                }
            }
            out
        }

        /// Replaces the clipboard with saved formats (an empty list just clears our text).
        fn restore(&self, saved: &[(u32, Vec<u8>)]) {
            // SAFETY: the clipboard is open; ownership of each handle passes to the system.
            unsafe {
                EmptyClipboard();
                for (f, bytes) in saved {
                    if let Some(h) = global_from(bytes) {
                        if SetClipboardData(*f, h).is_null() {
                            GlobalFree(h);
                        }
                    }
                }
            }
        }
    }

    impl Drop for Clipboard {
        fn drop(&mut self) {
            // SAFETY: we opened it.
            unsafe { CloseClipboard() };
        }
    }
}
