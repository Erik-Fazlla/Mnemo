//! Screenshots taken while a memo is being recorded are added to it.
//!
//! Every screenshot tool puts its picture on the clipboard, so this watches the clipboard from a
//! thread of its own. Nothing in the recording path waits for it: pictures are set aside on disk and
//! added only once the audio is saved.

use crate::paste::{self, Picture};
use crate::state::{lock, AppState, Kind};
use anyhow::{ensure, Context as _, Result};
use mnemo_core::store::Status;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

const TICK: Duration = Duration::from_millis(120);
/// A screenshot finished just before the recording ended can reach the clipboard a moment later.
const GRACE: Duration = Duration::from_millis(700);
/// Longest wait for the audio to be saved before leaving the pictures for the next start.
const SAVE_WAIT: Duration = Duration::from_secs(30);
const MAX_SHOTS: usize = 30;

/// Watch until the memo's recording ends. `before` is the clipboard's sequence number from when
/// recording started: what was copied earlier doesn't belong to the memo.
pub fn spawn(app: &AppHandle, memo_id: &str, before: u32) {
    let app = app.clone();
    let id = memo_id.to_string();
    let spawned = std::thread::Builder::new().name("screenshots".into()).spawn(move || {
        let st = app.state::<AppState>();
        // Dictations are not watched, so one that starts right away doesn't end this.
        let recording = || lock(&st.active).as_ref().filter(|a| a.kind == Kind::Memo).map(|a| a.id == id);
        let taken = collect(before, recording, |n, png| {
            set_aside(&st, &id, n, png)?;
            let _ = app.emit_to("overlay", "screenshot", n);
            Ok(())
        });
        if taken == 0 {
            return;
        }
        let added = attach(&st, &id, SAVE_WAIT);
        log::info!("{added} of {taken} screenshots added to {id}");
        if added > 0 {
            crate::commands::attachments_changed(&app, &id);
        }
    });
    if let Err(e) = spawned {
        log::warn!("screenshots are not watched: {e}");
    }
}

/// `recording`: Some(true) while our memo records, None when no memo does, Some(false) once
/// another memo has started (its own watcher takes over). Returns how many pictures `keep` took.
fn collect(before: u32, recording: impl Fn() -> Option<bool>, keep: impl Fn(usize, &[u8]) -> Result<()>) -> usize {
    let (mut seen, mut last) = (before, before);
    // Remember the picture that was already there: if its app delivers it again (when it is
    // pasted, or the app closes), Windows counts that as a change.
    let mut old = None;
    if paste::clipboard_sequence() == before {
        if let Some((at, picture)) = paste::read_picture() {
            (seen, last) = (at, at);
            old = picture.and_then(|p| to_png(p).ok());
        }
    }
    let mut previous: Option<Vec<u8>> = None;
    let mut taken = 0;
    let mut ended: Option<Instant> = None;
    loop {
        let now = paste::clipboard_sequence();
        // Apps write several formats in a row: read once it has been quiet for a tick.
        if now != seen && now == last && taken < MAX_SHOTS {
            if let Some((at, picture)) = paste::read_picture() {
                (seen, last) = (at, at);
                match picture.map(to_png).transpose() {
                    // Some tools copy the same picture twice.
                    Ok(Some(png)) if old.as_ref() != Some(&png) && previous.as_ref() != Some(&png) => {
                        match keep(taken + 1, &png) {
                            Ok(()) => taken += 1,
                            Err(e) => log::warn!("a screenshot could not be kept: {e:#}"),
                        }
                        previous = Some(png);
                    }
                    Ok(_) => {}
                    Err(e) => log::warn!("a copied picture was skipped: {e:#}"),
                }
            }
        } else {
            last = now;
        }
        match recording() {
            Some(true) => {}
            Some(false) => break,
            None if ended.get_or_insert_with(Instant::now).elapsed() > GRACE => break,
            None => {}
        }
        std::thread::sleep(TICK);
    }
    taken
}

/// Pictures wait here, in a folder per memo, until the audio is saved.
fn waiting(st: &AppState) -> PathBuf {
    st.paths.data.join("screenshots")
}

fn set_aside(st: &AppState, id: &str, n: usize, png: &[u8]) -> Result<()> {
    let dir = waiting(st).join(id);
    std::fs::create_dir_all(&dir)?;
    let name = format!("{n:02}_Screenshot {}.png", chrono::Local::now().format("%Y-%m-%d %H.%M.%S"));
    let part = dir.join("part");
    std::fs::write(&part, png)?;
    std::fs::rename(part, dir.join(name))?;
    Ok(())
}

/// Add the waiting pictures once the audio is saved. Returns how many were added; any that
/// can't be added yet are tried again at the next start.
fn attach(st: &AppState, id: &str, wait: Duration) -> usize {
    let dir = waiting(st).join(id);
    let t = Instant::now();
    loop {
        match lock(&st.store).get(id) {
            Ok(Some(m)) if m.deleted_at.is_none() && m.status != Status::Recording => break,
            // Dropped (too short), or cancelled and in Trash.
            Ok(m) if m.as_ref().is_none_or(|m| m.deleted_at.is_some()) => {
                let _ = std::fs::remove_dir_all(&dir); // holds only this memo's waiting pictures
                return 0;
            }
            _ => {}
        }
        if t.elapsed() >= wait {
            log::warn!("{id} is not saved yet; its screenshots wait for the next start");
            return 0;
        }
        std::thread::sleep(TICK);
    }
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    files.sort();
    let mut added = 0;
    for f in files.iter().filter(|f| f.extension().is_some_and(|x| x == "png")) {
        let result = std::fs::read(f).map_err(anyhow::Error::from).and_then(|png| {
            let name = f.file_name().unwrap_or_default().to_string_lossy();
            crate::attachments::add_bytes(st, id, name.split_once('_').map_or(&*name, |(_, n)| n), &png)
        });
        match result {
            Ok(_) => {
                added += 1;
                let _ = std::fs::remove_file(f);
            }
            Err(e) => log::warn!("screenshot: {e:#}"),
        }
    }
    let _ = std::fs::remove_file(dir.join("part"));
    let _ = std::fs::remove_dir(&dir); // only succeeds once it is empty
    added
}

/// Startup: add pictures left waiting because Mnemo was closed during or right after a recording.
pub fn recover(st: &AppState) {
    for id in std::fs::read_dir(waiting(st)).into_iter().flatten().flatten().filter_map(|e| e.file_name().into_string().ok()) {
        let added = attach(st, &id, Duration::ZERO);
        log::info!("recovered {added} screenshots for {id}");
    }
}

fn to_png(p: Picture) -> Result<Vec<u8>> {
    match p {
        Picture::Png(b) => Ok(b),
        Picture::Dib(b) => dib_to_png(&b),
    }
}

/// Encode a clipboard bitmap (CF_DIB: a BITMAPINFOHEADER, optional masks, then the pixels).
fn dib_to_png(d: &[u8]) -> Result<Vec<u8>> {
    let u32_at = |i: usize| -> Result<u32> {
        Ok(u32::from_le_bytes(d.get(i..i + 4).context("cut short")?.try_into().expect("4 bytes")))
    };
    let header = u32_at(0)? as usize;
    ensure!((40..=124).contains(&header), "unknown header");
    let (w, h) = (u32_at(4)? as i32, u32_at(8)? as i32);
    ensure!((1..=32_768).contains(&w) && (1..=32_768).contains(&h.unsigned_abs()), "unusual size {w}×{h}");
    let (width, height) = (w as usize, h.unsigned_abs() as usize);
    let bits = (u32_at(12)? >> 16) as usize;
    ensure!(bits == 24 || bits == 32, "{bits}-bit pictures are not supported");
    let compression = u32_at(16)?;
    // Which byte of a pixel holds red, green and blue.
    let (rgb, masks) = match compression {
        0 => ([2, 1, 0], 0),
        3 | 6 => {
            let mut at = [0usize; 3];
            for (i, a) in at.iter_mut().enumerate() {
                let mask = u32_at(40 + 4 * i)?;
                ensure!(bits == 32 && mask != 0, "unusual colours");
                let shift = mask.trailing_zeros();
                ensure!(mask >> shift == 0xFF && shift % 8 == 0, "unusual colours");
                *a = shift as usize / 8;
            }
            // The masks are part of the longer headers.
            (at, if header > 40 { 0 } else if compression == 3 { 12 } else { 16 })
        }
        c => anyhow::bail!("compressed bitmap ({c})"),
    };
    let start = header + masks + (u32_at(32)? as usize).min(256) * 4;
    let bytes = bits / 8;
    let stride = (width * bytes).next_multiple_of(4);
    let pixels = d.get(start..start + stride * height).context("cut short")?;
    let mut out = Vec::with_capacity(width * height * 3);
    for y in 0..height {
        // Positive height = the bottom row comes first.
        let row = if h > 0 { height - 1 - y } else { y };
        for px in pixels[row * stride..][..width * bytes].chunks_exact(bytes) {
            out.extend([px[rgb[0]], px[rgb[1]], px[rgb[2]]]);
        }
    }
    let mut png = Vec::new();
    let mut enc = png::Encoder::new(&mut png, width as u32, height as u32);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(&out)?;
    Ok(png)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;
    use crate::state::Paths;
    use mnemo_core::store::Store;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// 2×2: red, green / blue, white.
    const PIXELS: [[u8; 3]; 4] = [[255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 255]];

    fn dib(bits: u16, compression: u32, top_down: bool) -> Vec<u8> {
        let mut d = Vec::new();
        d.extend(40u32.to_le_bytes());
        d.extend(2i32.to_le_bytes());
        d.extend((if top_down { -2i32 } else { 2 }).to_le_bytes());
        d.extend(1u16.to_le_bytes());
        d.extend(bits.to_le_bytes());
        d.extend(compression.to_le_bytes());
        d.extend([0u8; 20]);
        if compression == 3 {
            // Red in the lowest byte, unlike the usual order.
            for m in [0xFFu32, 0xFF00, 0xFF_0000] {
                d.extend(m.to_le_bytes());
            }
        }
        for row in if top_down { [0, 1] } else { [1, 0] } {
            for [r, g, b] in &PIXELS[row * 2..][..2] {
                d.extend(if compression == 3 { [*r, *g, *b] } else { [*b, *g, *r] });
                d.extend(vec![0u8; bits as usize / 8 - 3]);
            }
            if bits == 24 {
                d.extend([0u8; 2]);
            }
        }
        d
    }

    fn decode(png: &[u8]) -> (u32, u32, Vec<u8>) {
        let mut r = png::Decoder::new(std::io::Cursor::new(png)).read_info().unwrap();
        let mut buf = vec![0; r.output_buffer_size().unwrap()];
        let i = r.next_frame(&mut buf).unwrap();
        (i.width, i.height, buf)
    }

    #[test]
    fn clipboard_bitmaps_become_the_same_picture() {
        for (bits, compression) in [(24, 0), (32, 0), (32, 3)] {
            for top_down in [false, true] {
                let png = dib_to_png(&dib(bits, compression, top_down)).unwrap();
                assert_eq!(decode(&png), (2, 2, PIXELS.concat()), "{bits} {compression} {top_down}");
            }
        }
    }

    #[test]
    fn damaged_bitmaps_are_refused() {
        let good = dib(32, 0, false);
        for n in 0..good.len() {
            assert!(dib_to_png(&good[..n]).is_err(), "{n} bytes");
        }
        let mut huge = good.clone();
        huge[4..12].fill(0x7F);
        assert!(dib_to_png(&huge).is_err());
        let mut min = good;
        min[8..12].copy_from_slice(&i32::MIN.to_le_bytes());
        assert!(dib_to_png(&min).is_err());
    }

    fn state(data: &std::path::Path) -> AppState {
        let st = AppState::new(Paths::new(data.to_path_buf()), Store::open_in_memory().unwrap(), Settings::default());
        lock(&st.store).create_memo("m", 1, "a.wav", None).unwrap();
        st
    }

    fn shot() -> Vec<u8> {
        dib_to_png(&dib(32, 0, false)).unwrap()
    }

    #[test]
    fn pictures_wait_until_the_audio_is_saved() {
        let dir = tempfile::tempdir().unwrap();
        let st = state(dir.path());
        set_aside(&st, "m", 1, &shot()).unwrap();
        set_aside(&st, "m", 2, &shot()).unwrap();
        std::thread::scope(|s| {
            let t = s.spawn(|| attach(&st, "m", SAVE_WAIT));
            std::thread::sleep(Duration::from_millis(400));
            assert!(lock(&st.store).attachments("m").unwrap().is_empty());
            lock(&st.store).mark_recorded("m", 5000).unwrap();
            assert_eq!(t.join().unwrap(), 2);
        });
        let files = lock(&st.store).attachments("m").unwrap();
        assert!(files.len() == 2 && files.iter().all(|f| st.paths.resolve(&f.path).is_file()));
        assert!(files.iter().all(|f| f.name.starts_with("Screenshot 2")), "{}", files[0].name);
        assert!(!waiting(&st).join("m").exists());
    }

    #[test]
    fn pictures_survive_closing_mnemo_while_recording() {
        let dir = tempfile::tempdir().unwrap();
        let st = state(dir.path());
        set_aside(&st, "m", 1, &shot()).unwrap();
        recover(&st); // the audio could not be repaired yet
        assert!(waiting(&st).join("m").exists());
        lock(&st.store).mark_recorded("m", 5000).unwrap();
        recover(&st);
        recover(&st);
        assert_eq!(lock(&st.store).attachments("m").unwrap().len(), 1);
    }

    #[test]
    fn a_cancelled_or_dropped_recording_keeps_no_pictures() {
        let dir = tempfile::tempdir().unwrap();
        let st = state(dir.path());
        lock(&st.store).mark_recorded("m", 5000).unwrap();
        lock(&st.store).cancel("m", 9).unwrap();
        for id in ["m", "gone"] {
            set_aside(&st, id, 1, &shot()).unwrap();
            assert_eq!(attach(&st, id, SAVE_WAIT), 0);
            assert!(!waiting(&st).join(id).exists());
        }
        assert!(!st.paths.attachments.exists());
    }

    /// Uses a real Windows clipboard, in a window station of its own, so the user's clipboard is
    /// never touched. Changes the whole process: run alone, with
    /// `cargo test -p mnemo --lib real_clipboard -- --ignored`.
    #[test]
    #[ignore]
    fn real_clipboard() {
        use windows_sys::Win32::System::StationsAndDesktops::{CreateWindowStationW, SetProcessWindowStation};
        // SAFETY: an unnamed window station that lives until the process ends.
        unsafe {
            let own = CreateWindowStationW(std::ptr::null(), 0, 0x37F, std::ptr::null());
            assert!(!own.is_null() && SetProcessWindowStation(own) != 0, "{}", std::io::Error::last_os_error());
        }
        const DIB: u32 = 8;
        const TEXT: u32 = 13;
        let png = paste::png_format();
        let small = shot();
        let text: Vec<u8> = "hi\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
        let wait = || std::thread::sleep(Duration::from_millis(500));

        let old = [small.clone(), vec![1]].concat();
        paste::test_put(&[(png, old.clone())]); // copied before recording
        let before = paste::clipboard_sequence();
        assert_ne!(before, 0);
        let phase = AtomicUsize::new(0);
        // The time limit lets a failed check below end the test instead of hanging it.
        let t = Instant::now();
        let recording = || (phase.load(Ordering::SeqCst) == 0 && t.elapsed() < Duration::from_secs(20)).then_some(true);
        let shots = std::sync::Mutex::new(Vec::new());
        let keep = |n: usize, p: &[u8]| {
            let mut all = lock(&shots);
            all.push(p.to_vec());
            assert_eq!(all.len(), n);
            Ok(())
        };
        std::thread::scope(|s| {
            let t = s.spawn(|| collect(before, recording, keep));
            let seen = |n: usize, what: &str| assert_eq!(lock(&shots).len(), n, "{what}");
            wait();
            seen(0, "copied before the recording");
            paste::test_put(&[(png, old.clone())]);
            wait();
            seen(0, "the old picture delivered again");
            paste::test_put(&[(DIB, dib(32, 0, false))]);
            wait();
            seen(1, "a bitmap");
            paste::test_put(&[(DIB, dib(32, 0, false))]);
            wait();
            seen(1, "the same picture again");
            paste::test_put(&[(TEXT, text.clone())]);
            wait();
            seen(1, "text");
            paste::test_put(&[(TEXT, text.clone()), (DIB, dib(24, 0, false))]);
            wait();
            seen(1, "a picture of copied text, as Excel does");
            let other = [small.clone(), vec![0]].concat();
            paste::test_put(&[(png, other.clone()), (DIB, dib(32, 0, false))]);
            wait();
            seen(2, "a PNG");
            paste::test_restore(&[(DIB, dib(32, 0, true))]);
            wait();
            seen(2, "the old clipboard put back after a dictation");
            phase.store(1, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(200));
            paste::test_put(&[(DIB, dib(32, 0, false))]);
            assert_eq!(t.join().unwrap(), 3);
        });
        let shots = lock(&shots);
        assert_eq!(shots.len(), 3, "one more arrived just after the end");
        assert!(shots[1].starts_with(&small) && shots[0] == small && shots[2] == small);
    }
}
