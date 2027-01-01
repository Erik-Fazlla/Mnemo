//! Files and screenshots kept with a memo.
//!
//! Mnemo stores its own copy in `attachments/<id>/<file name>`. Copying happens without the
//! database lock, so a recording that starts meanwhile never waits for a large file.

use crate::state::{lock, now_ms, AppState, Paths};
use anyhow::{bail, ensure, Context as _, Result};
use mnemo_core::store::Attachment;
use serde::Serialize;
use std::io::Write;
use std::path::Path;

/// Above this Mnemo asks before copying.
pub const LARGE: u64 = 50 * 1024 * 1024;
/// Longest file name kept, in UTF-16 units: leaves room for the data folder within Windows' 260.
const MAX_NAME: usize = 100;

const IMAGES: [&str; 8] = ["png", "jpg", "jpeg", "gif", "webp", "bmp", "avif", "svg"];

/// Opening one of these would run it (or mount it).
const RUNS: &[&str] = &[
    "exe", "com", "bat", "cmd", "ps1", "psm1", "vbs", "vbe", "js", "jse", "wsf", "wsh", "hta", "msi", "msp", "msix",
    "appx", "scr", "pif", "lnk", "url", "reg", "cpl", "msc", "jar", "py", "pyw", "application", "appref-ms",
    "settingcontent-ms", "chm", "iso", "img", "vhd", "vhdx", "msixbundle", "appxbundle", "appinstaller", "pyz", "pyzw",
    "pyc", "jnlp", "ahk", "scf",
];

fn extension(name: &str) -> String {
    Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase()
}

pub fn is_image(name: &str) -> bool {
    IMAGES.contains(&extension(name).as_str())
}

/// What a file is called until its copy is complete. Left out of backups.
const PART: &str = "copy.part";

/// A name Windows accepts for a file, close to the one given.
fn safe_name(name: &str) -> String {
    let clean: String =
        name.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c }).collect();
    let clean = clean.trim().trim_end_matches(['.', ' ']);
    if clean.is_empty() {
        return "file".into();
    }
    let (stem, ext) = match clean.rfind('.') {
        Some(i) if i > 0 && clean[i..].encode_utf16().count() <= 20 => clean.split_at(i),
        _ => (clean, ""),
    };
    let mut room = MAX_NAME - ext.encode_utf16().count();
    let stem: String = stem
        .chars()
        .take_while(|c| {
            let fits = c.len_utf16() <= room;
            room = room.saturating_sub(c.len_utf16());
            fits
        })
        .collect();
    let base = stem.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    let numbered = |p: &str| base.strip_prefix(p).is_some_and(|n| n.chars().count() == 1 && n != "0");
    let reserved = ["CON", "PRN", "AUX", "NUL"].contains(&base.as_str()) || numbered("COM") || numbered("LPT")
        || clean.eq_ignore_ascii_case(PART);
    format!("{}{stem}{ext}", if reserved { "_" } else { "" }).trim_end_matches(['.', ' ']).to_string()
}

/// Undo JavaScript's `encodeURIComponent` (headers only carry ASCII).
pub fn decode_name(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = if b[i] == b'%' { b.get(i + 1..i + 3) } else { None };
        let byte = hex.and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(byte.unwrap_or(b[i]));
        i += if byte.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Place a file with `write`, then add it to the memo. Nothing is left behind if either fails.
fn add(st: &AppState, memo_id: &str, name: &str, write: impl FnOnce(&Path) -> Result<()>) -> Result<String> {
    let id = ulid::Ulid::new().to_string();
    let name = safe_name(name);
    let dir = st.paths.attachments.join(&id);
    let result = (|| -> Result<()> {
        std::fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
        let part = dir.join(PART);
        write(&part)?;
        let dest = dir.join(&name);
        std::fs::rename(&part, &dest).context("save the copy")?;
        let a = Attachment {
            id: id.clone(),
            memo_id: memo_id.into(),
            path: format!("attachments/{id}/{name}"),
            size: std::fs::metadata(&dest)?.len() as i64,
            name,
            added_at: now_ms(),
        };
        ensure!(lock(&st.store).add_attachment(&a)?, "this memo can't take files right now");
        Ok(())
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_dir_all(&dir); // created above, holds only this copy
        return Err(e);
    }
    Ok(id)
}

pub fn add_bytes(st: &AppState, memo_id: &str, name: &str, bytes: &[u8]) -> Result<String> {
    ensure!(!bytes.is_empty(), "nothing to attach");
    add(st, memo_id, name, |part| {
        let mut f = std::fs::File::create(part)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        Ok(())
    })
}

fn add_file(st: &AppState, memo_id: &str, src: &Path) -> Result<String> {
    let name = src.file_name().context("not a file")?.to_string_lossy().into_owned();
    add(st, memo_id, &name, |part| {
        std::fs::copy(src, part).context("copy the file")?;
        // A read-only original must not make Mnemo's copy impossible to delete later.
        let mut perm = std::fs::metadata(part)?.permissions();
        if perm.readonly() {
            #[allow(clippy::permissions_set_readonly_false)]
            perm.set_readonly(false);
            std::fs::set_permissions(part, perm)?;
        }
        std::fs::File::options().write(true).open(part)?.sync_all()?;
        Ok(())
    })
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Added {
    pub added: usize,
    /// Not copied yet: larger than `LARGE`, so the user decides.
    pub large: Vec<LargeFile>,
    /// "name: reason" for each file that could not be attached.
    pub failed: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LargeFile {
    pub path: String,
    pub name: String,
    pub size: u64,
}

pub fn add_files(st: &AppState, memo_id: &str, paths: &[String], allow_large: bool) -> Added {
    let mut out = Added::default();
    for p in paths {
        let src = Path::new(p);
        let name = src.file_name().unwrap_or(src.as_os_str()).to_string_lossy().into_owned();
        let result = (|| -> Result<()> {
            let meta = std::fs::metadata(src).context("can't be read")?;
            if !meta.is_file() {
                bail!("folders can't be attached; zip it first");
            }
            if meta.len() > LARGE && !allow_large {
                out.large.push(LargeFile { path: p.clone(), name: name.clone(), size: meta.len() });
                return Ok(());
            }
            add_file(st, memo_id, src)?;
            out.added += 1;
            Ok(())
        })();
        if let Err(e) = result {
            log::warn!("attach: {e:#}");
            out.failed.push(format!("{name}: {e:#}"));
        }
    }
    out
}

/// Delete stored files (audio or attachments) given by their paths in the database.
pub fn delete_files(paths: &Paths, rels: &[String]) {
    for rel in rels {
        let p = paths.resolve(rel);
        let _ = std::fs::remove_file(&p);
        // Each attachment has its own folder; this only succeeds once it is empty.
        if let Some(dir) = p.parent().filter(|d| d.parent() == Some(paths.attachments.as_path())) {
            let _ = std::fs::remove_dir(dir);
        }
    }
}

/// Open a file in its normal app. Programs and scripts, and files no app can open, are shown in
/// their folder instead (returns false).
pub fn open(path: &Path) -> Result<bool> {
    ensure!(path.is_file(), "The file is missing from Mnemo's folder.");
    let path = std::path::PathBuf::from(path.to_string_lossy().replace('/', "\\"));
    if !runs(&path) && shell_open(&path) {
        return Ok(true);
    }
    use std::os::windows::process::CommandExt;
    std::process::Command::new("explorer")
        .raw_arg(format!("/select,\"{}\"", path.display()))
        .spawn()
        .context("show the file in its folder")?;
    Ok(false)
}

fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    s.encode_wide().chain([0]).collect()
}

/// Would opening this file run something? Mnemo's own list plus the one Windows keeps.
fn runs(path: &Path) -> bool {
    use windows_sys::Win32::UI::Shell::AssocIsDangerous;
    let ext = extension(&path.to_string_lossy());
    let dotted = wide(format!(".{ext}").as_ref());
    // SAFETY: a NUL-terminated string that outlives the call.
    RUNS.contains(&ext.as_str()) || (!ext.is_empty() && unsafe { AssocIsDangerous(dotted.as_ptr()) } != 0)
}

/// On a thread of its own, because the shell expects COM to be set up on the calling thread.
fn shell_open(path: &Path) -> bool {
    let file = wide(path.as_os_str());
    std::thread::spawn(move || shell_open_here(&file)).join().unwrap_or(false)
}

fn shell_open_here(file: &[u16]) -> bool {
    use windows_sys::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    use windows_sys::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW};
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let verb = wide("open".as_ref());
    // SAFETY: both strings are NUL-terminated and outlive the call, all-zero is valid for the other
    // fields, and COM is released only if this call set it up. NOASYNC: this thread ends right after.
    unsafe {
        let com = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOASYNC;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.nShow = SW_SHOWNORMAL;
        let ok = ShellExecuteExW(&mut info) != 0;
        if com >= 0 {
            CoUninitialize();
        }
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;
    use mnemo_core::store::Store;

    fn state(data: &Path) -> AppState {
        let st = AppState::new(Paths::new(data.to_path_buf()), Store::open_in_memory().unwrap(), Settings::default());
        lock(&st.store).create_text_memo("m", 1, "x").unwrap();
        st
    }

    #[test]
    fn names_are_made_safe_for_windows() {
        assert_eq!(safe_name("Προσφορά 1.pdf"), "Προσφορά 1.pdf");
        assert_eq!(safe_name("../a:b?.png"), ".._a_b_.png");
        assert_eq!(safe_name("  . "), "file");
        assert_eq!(safe_name("con.txt"), "_con.txt");
        assert_eq!(safe_name("COM1"), "_COM1");
        assert_eq!(safe_name("common.txt"), "common.txt");
        assert_eq!(safe_name("Copy.part"), "_Copy.part");
        assert_eq!(safe_name("a. "), "a");
        let long = safe_name(&format!("{}.jpeg", "ώ".repeat(300)));
        assert!(long.ends_with(".jpeg") && long.encode_utf16().count() == MAX_NAME);
        assert!(safe_name(&"😀".repeat(300)).encode_utf16().count() <= MAX_NAME);
    }

    #[test]
    fn programs_are_recognised_and_documents_are_not() {
        for f in ["a.exe", "a.BAT", "a.lnk", "a.vhd", "a.pyz", "a.msi"] {
            assert!(runs(Path::new(f)), "{f}");
        }
        for f in ["a.pdf", "a.docx", "a.xlsx", "a.png", "a.txt", "a.zip", "a.mp4", "a"] {
            assert!(!runs(Path::new(f)), "{f}");
        }
    }

    #[test]
    fn header_names_are_decoded() {
        assert_eq!(decode_name("%CE%B1%20b%25.png"), "α b%.png");
        assert_eq!(decode_name("100%"), "100%");
        assert_eq!(decode_name("%zz%CE"), "%zz\u{fffd}");
    }

    #[test]
    fn a_file_is_copied_and_survives_losing_the_original() {
        let data = tempfile::tempdir().unwrap();
        let st = state(data.path());
        let src = data.path().join("plan.pdf");
        std::fs::write(&src, b"pdf").unwrap();
        let mut perm = std::fs::metadata(&src).unwrap().permissions();
        perm.set_readonly(true);
        std::fs::set_permissions(&src, perm.clone()).unwrap();
        let r = add_files(&st, "m", &[src.to_string_lossy().into_owned()], false);
        assert_eq!((r.added, r.failed.len()), (1, 0), "{r:?}");
        #[allow(clippy::permissions_set_readonly_false)]
        perm.set_readonly(false);
        std::fs::set_permissions(&src, perm).unwrap();
        std::fs::remove_file(&src).unwrap();

        let a = lock(&st.store).attachments("m").unwrap().remove(0);
        assert_eq!((a.name.as_str(), a.size), ("plan.pdf", 3));
        let copy = st.paths.resolve(&a.path);
        assert_eq!(std::fs::read(&copy).unwrap(), b"pdf");
        delete_files(&st.paths, &[a.path]);
        assert!(!copy.parent().unwrap().exists(), "its folder goes too, even for a read-only original");
        assert!(st.paths.attachments.exists());
    }

    #[test]
    fn large_files_wait_for_a_yes_and_folders_are_refused() {
        let data = tempfile::tempdir().unwrap();
        let st = state(data.path());
        let big = data.path().join("big.bin");
        std::fs::File::create(&big).unwrap().set_len(LARGE + 1).unwrap();
        let paths = [big.to_string_lossy().into_owned(), data.path().to_string_lossy().into_owned(), "Z:/no".into()];
        let r = add_files(&st, "m", &paths, false);
        assert_eq!((r.added, r.large.len(), r.failed.len()), (0, 1, 2), "{r:?}");
        let r = add_files(&st, "m", &paths[..1], true);
        assert_eq!((r.added, r.large.len()), (1, 0));
    }

    #[test]
    fn nothing_is_left_behind_when_the_memo_cannot_take_it() {
        let data = tempfile::tempdir().unwrap();
        let st = state(data.path());
        lock(&st.store).create_memo("rec", 1, "audio/r.wav", None).unwrap();
        assert!(add_bytes(&st, "rec", "a.png", b"1").is_err());
        assert!(add_bytes(&st, "gone", "a.png", b"1").is_err());
        assert!(add_bytes(&st, "m", "a.png", b"").is_err());
        assert_eq!(std::fs::read_dir(&st.paths.attachments).unwrap().count(), 0);
    }

    #[test]
    fn deleting_audio_never_removes_its_folder() {
        let data = tempfile::tempdir().unwrap();
        let st = state(data.path());
        std::fs::create_dir_all(&st.paths.audio).unwrap();
        std::fs::write(st.paths.audio.join("a.wav"), b"1").unwrap();
        delete_files(&st.paths, &["audio/a.wav".into()]);
        assert!(st.paths.audio.exists() && !st.paths.audio.join("a.wav").exists());
    }
}
