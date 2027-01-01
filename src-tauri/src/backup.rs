//! Backup and restore (Settings → Backup).
//!
//! A backup is one .zip: the database (a consistent snapshot, taken while Mnemo runs), the
//! settings, every recording and every attached file. Speech models are left out: they are large and download again.
//!
//! Restore never touches the open database. It unpacks and checks the backup into
//! `restore-pending/`, then Mnemo restarts and swaps it in before opening anything. The data it
//! replaces is moved to `before-restore/`, so a restore can be undone by hand.

use anyhow::{bail, Context as _, Result};
use mnemo_core::store::Store;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

pub const MANIFEST: &str = "mnemo-backup.json";
pub const PENDING: &str = "restore-pending";
pub const BEFORE_RESTORE: &str = "before-restore";
const DB: &str = "mnemo.db";
const SETTINGS: &str = "settings.json";
const AUDIO: &str = "audio";
const ATTACHMENTS: &str = "attachments";
/// Already compressed: deflating these again only costs time.
const PACKED: &[&str] = &[
    "ogg", "png", "jpg", "jpeg", "gif", "webp", "avif", "zip", "7z", "rar", "gz", "mp3", "mp4", "mov", "docx", "xlsx",
];
/// Marker written last when unpacking; a pending restore without it is incomplete and ignored.
const READY: &str = ".ready";

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub format: u32,
    pub app_version: String,
    pub created_at: i64,
    pub memos: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupSummary {
    pub path: String,
    pub memos: i64,
    pub recordings: usize,
    pub attachments: usize,
    pub bytes: u64,
}

fn files_under(dir: &Path, out: &mut Vec<PathBuf>) -> io::Result<()> {
    if !dir.exists() {
        return Ok(());
    }
    for e in std::fs::read_dir(dir)? {
        let p = e?.path();
        if p.is_dir() {
            files_under(&p, out)?;
        } else {
            out.push(p);
        }
    }
    Ok(())
}

/// Write a backup of `data` to `out`. `snapshot_db` writes a consistent copy of the open
/// database to the path it is given.
pub fn create(
    data: &Path,
    out: &Path,
    memos: i64,
    snapshot_db: impl FnOnce(&Path) -> Result<()>,
) -> Result<BackupSummary> {
    let snap = data.join("backup-snapshot.db");
    let _ = std::fs::remove_file(&snap);
    snapshot_db(&snap).context("copy the database")?;

    let part = out.with_extension("zip.part");
    let result = (|| -> Result<(usize, usize)> {
        let mut zip = ZipWriter::new(File::create(&part).with_context(|| format!("create {}", part.display()))?);
        let deflate = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated).large_file(true);
        let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored).large_file(true);

        let manifest = Manifest {
            format: 1,
            app_version: env!("CARGO_PKG_VERSION").into(),
            created_at: chrono::Utc::now().timestamp_millis(),
            memos,
        };
        zip.start_file(MANIFEST, deflate)?;
        zip.write_all(&serde_json::to_vec_pretty(&manifest)?)?;

        zip.start_file(DB, deflate)?;
        io::copy(&mut File::open(&snap)?, &mut zip)?;

        let settings = data.join(SETTINGS);
        if settings.exists() {
            zip.start_file(SETTINGS, deflate)?;
            io::copy(&mut File::open(&settings)?, &mut zip)?;
        }

        let mut files = Vec::new();
        files_under(&data.join(AUDIO), &mut files)?;
        let recordings = files.len();
        files_under(&data.join(ATTACHMENTS), &mut files)?;
        let mut n = (0, 0);
        for (i, f) in files.iter().enumerate() {
            let rel = f.strip_prefix(data).expect("under data").to_string_lossy().replace('\\', "/");
            // Half-made copies. An attached file may itself be called "something.part".
            let half_made = if i < recordings { ".part" } else { "/copy.part" };
            if rel.ends_with(half_made) {
                continue;
            }
            let ext = f.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
            let opts = if PACKED.contains(&ext.as_str()) { stored } else { deflate };
            zip.start_file(rel, opts)?;
            io::copy(&mut File::open(f)?, &mut zip)?;
            if i < recordings {
                n.0 += 1;
            } else {
                n.1 += 1;
            }
        }
        zip.finish()?.sync_all()?;
        Ok(n)
    })();
    let _ = std::fs::remove_file(&snap);
    let (recordings, attachments) = match result {
        Ok(n) => n,
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            return Err(e);
        }
    };
    std::fs::rename(&part, out).with_context(|| format!("save {}", out.display()))?;
    Ok(BackupSummary {
        path: out.to_string_lossy().into_owned(),
        memos,
        recordings,
        attachments,
        bytes: std::fs::metadata(out)?.len(),
    })
}

/// Unpack and check a backup into `data/restore-pending`. Nothing in use is changed.
/// Returns the backup's manifest.
pub fn stage(data: &Path, zip_path: &Path) -> Result<Manifest> {
    let mut zip = ZipArchive::new(File::open(zip_path).with_context(|| format!("open {}", zip_path.display()))?)
        .context("this file is not a Mnemo backup (not a zip file)")?;
    let manifest: Manifest = {
        let f = zip.by_name(MANIFEST).map_err(|_| anyhow::anyhow!("this file is not a Mnemo backup"))?;
        serde_json::from_reader(f).context("the backup's description is damaged")?
    };
    if manifest.format != 1 {
        bail!("this backup was made by a newer Mnemo; update Mnemo first");
    }

    let pending = data.join(PENDING);
    let _ = std::fs::remove_dir_all(&pending);
    std::fs::create_dir_all(&pending)?;
    let result = (|| -> Result<()> {
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i)?;
            if entry.is_dir() {
                continue;
            }
            if entry.is_symlink() {
                bail!("the backup contains a link, which Mnemo never writes");
            }
            // enclosed_name rejects absolute paths and "..": a backup can only write inside `pending`.
            let Some(rel) = entry.enclosed_name() else { bail!("the backup contains an unsafe file name") };
            let top = rel.components().next().map(|c| c.as_os_str().to_string_lossy().into_owned()).unwrap_or_default();
            if ![DB, SETTINGS, AUDIO, ATTACHMENTS, MANIFEST].contains(&top.as_str()) {
                continue; // ignore anything Mnemo did not put there
            }
            let dest = pending.join(&rel);
            std::fs::create_dir_all(dest.parent().expect("parent"))?;
            io::copy(&mut entry, &mut File::create(&dest)?)?;
        }
        // The database must open (this also brings an older backup's schema up to date).
        let store = Store::open(&pending.join(DB)).context("the backup's database is damaged")?;
        store.count().context("the backup's database is damaged")?;
        drop(store);
        for side in ["mnemo.db-wal", "mnemo.db-shm"] {
            let _ = std::fs::remove_file(pending.join(side));
        }
        File::create(pending.join(READY))?.sync_all()?;
        Ok(())
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_dir_all(&pending);
        return Err(e);
    }
    Ok(manifest)
}

/// In `before-restore` while a swap is under way; gone once it has finished or was undone.
const SWAPPING: &str = ".swapping";
/// Next to it once all current data has been moved aside.
const ASIDE: &str = ".aside";
/// Everything a restore replaces. Folders first: Windows refuses to move one while a file in it is
/// open in some app, and then nothing else has been touched yet.
const REPLACED: [&str; 6] = [ATTACHMENTS, AUDIO, SETTINGS, "mnemo.db-shm", "mnemo.db-wal", DB];

/// Move `from/name` to `to/name` if it exists. Retries briefly: antivirus may hold a new file.
fn move_item(name: &str, from: &Path, to: &Path) -> Result<()> {
    let (src, dest) = (from.join(name), to.join(name));
    if !src.exists() {
        return Ok(());
    }
    anyhow::ensure!(!dest.exists(), "{} already exists", dest.display());
    let mut tries = 0;
    loop {
        match std::fs::rename(&src, &dest) {
            Ok(()) => return Ok(()),
            Err(_) if tries < 5 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            Err(e) => return Err(e).with_context(|| format!("move {name}")),
        }
    }
}

fn clear_markers(before: &Path) {
    // `.swapping` last: while it exists, `before` is never wiped.
    let _ = std::fs::remove_file(before.join(ASIDE));
    let _ = std::fs::remove_file(before.join(SWAPPING));
}

/// At startup: swap a staged backup in. Returns true if a restore was applied.
///
/// If something can't be moved (a file is open in another app), everything is put back and the
/// restore is dropped. If Mnemo is interrupted half-way, the next start carries on where it
/// stopped. An error with no database in `data` means neither worked: Mnemo must not start then,
/// because it would create an empty library. Nothing may create files in `data` before this runs.
pub fn apply_pending_restore(data: &Path) -> Result<bool> {
    let pending = data.join(PENDING);
    let before = data.join(BEFORE_RESTORE);
    if !pending.join(READY).exists() {
        if pending.exists() {
            let _ = std::fs::remove_dir_all(&pending); // half-unpacked: never apply
        }
        clear_markers(&before); // interrupted after the swap had finished
        return Ok(false);
    }
    if !before.join(SWAPPING).exists() {
        if before.exists() {
            std::fs::remove_dir_all(&before).context("clear the previous before-restore folder")?;
        }
        std::fs::create_dir_all(&before)?;
        File::create(before.join(SWAPPING))?.sync_all()?;
    }

    let swap = (|| -> Result<()> {
        if !before.join(ASIDE).exists() {
            for name in REPLACED {
                move_item(name, data, &before)?;
            }
            File::create(before.join(ASIDE))?.sync_all()?;
        }
        for name in REPLACED {
            move_item(name, &pending, data)?;
        }
        Ok(())
    })();
    if let Err(e) = swap {
        // Put everything back. If that fails too, the markers stay and the next start goes on.
        if before.join(ASIDE).exists() {
            for name in REPLACED {
                // What is missing from `pending` by now has been moved into `data`.
                if !pending.join(name).exists() {
                    move_item(name, data, &pending)?;
                }
            }
            std::fs::remove_file(before.join(ASIDE))?;
        }
        for name in REPLACED {
            move_item(name, &before, data)?;
        }
        let _ = std::fs::remove_file(pending.join(READY));
        let _ = std::fs::remove_dir_all(&pending);
        clear_markers(&before);
        return Err(e);
    }
    std::fs::remove_file(pending.join(READY))?;
    clear_markers(&before);
    let _ = std::fs::remove_dir_all(&pending);
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data_with_memo(dir: &Path, text: &str) {
        std::fs::create_dir_all(dir.join("audio/2026/12")).unwrap();
        std::fs::write(dir.join("audio/2026/12/A.ogg"), b"OggS fake audio").unwrap();
        std::fs::write(dir.join("audio/2026/12/B.wav"), vec![7u8; 5000]).unwrap();
        std::fs::write(dir.join("settings.json"), r#"{"hotkey":"Mouse4"}"#).unwrap();
        std::fs::create_dir_all(dir.join("models")).unwrap();
        std::fs::write(dir.join("models/big.bin"), b"model").unwrap();
        let s = Store::open(&dir.join(DB)).unwrap();
        s.create_text_memo("A", 1, text).unwrap();
    }

    fn backup(data: &Path, out: &Path) -> BackupSummary {
        let s = Store::open(&data.join(DB)).unwrap();
        create(data, out, s.count().unwrap(), |p| Ok(s.snapshot(p)?)).unwrap()
    }

    #[test]
    fn backup_then_restore_brings_everything_back() {
        let data = tempfile::tempdir().unwrap();
        let d = data.path();
        data_with_memo(d, "original memo");
        let out = d.join("backup.zip");
        let sum = backup(d, &out);
        assert_eq!((sum.memos, sum.recordings), (1, 2));
        assert!(!d.join("backup-snapshot.db").exists() && !d.join("backup.zip.part").exists());

        // Things change after the backup...
        Store::open(&d.join(DB)).unwrap().create_text_memo("B", 2, "newer memo").unwrap();
        std::fs::write(d.join("settings.json"), "{}").unwrap();
        std::fs::remove_file(d.join("audio/2026/12/A.ogg")).unwrap();

        let m = stage(d, &out).unwrap();
        assert_eq!(m.memos, 1);
        assert_eq!(Store::open(&d.join(DB)).unwrap().count().unwrap(), 2, "staging changes nothing in use");

        assert!(apply_pending_restore(d).unwrap());
        let s = Store::open(&d.join(DB)).unwrap();
        assert_eq!(s.count().unwrap(), 1);
        assert_eq!(s.get("A").unwrap().unwrap().transcript.as_deref(), Some("original memo"));
        assert!(d.join("audio/2026/12/A.ogg").exists());
        assert_eq!(std::fs::read(d.join("audio/2026/12/B.wav")).unwrap(), vec![7u8; 5000]);
        assert!(std::fs::read_to_string(d.join("settings.json")).unwrap().contains("Mouse4"));
        assert!(d.join("models/big.bin").exists(), "models are untouched");
        // The replaced data is kept.
        let before = d.join(BEFORE_RESTORE);
        assert_eq!(Store::open(&before.join(DB)).unwrap().count().unwrap(), 2);
        assert!(!d.join(PENDING).exists());
        assert!(!apply_pending_restore(d).unwrap(), "applied once");
    }

    #[test]
    fn attachments_are_backed_up_and_restored() {
        let data = tempfile::tempdir().unwrap();
        let d = data.path();
        data_with_memo(d, "x");
        let old = d.join("old.zip");
        backup(d, &old); // like a backup from before attachments existed
        std::fs::create_dir_all(d.join("attachments/F1")).unwrap();
        std::fs::write(d.join("attachments/F1/Προσφορά 1.pdf"), b"pdf").unwrap();
        std::fs::write(d.join("attachments/F1/video.part"), b"v").unwrap();
        std::fs::create_dir_all(d.join("attachments/F2")).unwrap();
        std::fs::write(d.join("attachments/F2/copy.part"), b"half").unwrap();
        let out = d.join("b.zip");
        let sum = backup(d, &out);
        assert_eq!((sum.recordings, sum.attachments), (2, 2));
        std::fs::remove_file(d.join("attachments/F1/Προσφορά 1.pdf")).unwrap();
        stage(d, &out).unwrap();
        assert!(apply_pending_restore(d).unwrap());
        assert_eq!(std::fs::read(d.join("attachments/F1/Προσφορά 1.pdf")).unwrap(), b"pdf");
        // An older backup has no attachments: today's are set aside, not mixed in.
        stage(d, &old).unwrap();
        assert!(apply_pending_restore(d).unwrap());
        assert!(!d.join("attachments").exists());
        assert!(d.join(BEFORE_RESTORE).join("attachments/F1/Προσφορά 1.pdf").exists());
    }

    /// Data with a staged restore: today's memo and file say "now", the backup's say "then".
    fn staged(d: &Path) {
        data_with_memo(d, "then");
        std::fs::create_dir_all(d.join("attachments/F")).unwrap();
        std::fs::write(d.join("attachments/F/a.txt"), b"then").unwrap();
        backup(d, &d.join("b.zip"));
        Store::open(&d.join(DB)).unwrap().edit_transcript("A", "now", 2).unwrap();
        std::fs::write(d.join("attachments/F/a.txt"), b"now").unwrap();
        stage(d, &d.join("b.zip")).unwrap();
    }

    fn state_of(d: &Path) -> (String, String) {
        let text = Store::open(&d.join(DB)).unwrap().get("A").unwrap().unwrap().transcript.unwrap();
        (text, std::fs::read_to_string(d.join("attachments/F/a.txt")).unwrap())
    }

    #[test]
    fn a_file_open_in_another_app_cancels_the_restore_and_changes_nothing() {
        for open in ["attachments/F/a.txt", "audio/2026/12/A.ogg"] {
            let data = tempfile::tempdir().unwrap();
            let d = data.path();
            staged(d);
            let held = File::open(d.join(open)).unwrap();
            assert!(apply_pending_restore(d).is_err(), "{open}");
            assert_eq!(state_of(d), ("now".into(), "now".into()));
            drop(held);
            assert!(!apply_pending_restore(d).unwrap(), "not tried again behind the user's back");
            assert_eq!(state_of(d), ("now".into(), "now".into()));
            // Choosing the backup again works.
            stage(d, &d.join("b.zip")).unwrap();
            assert!(apply_pending_restore(d).unwrap());
            assert_eq!(state_of(d), ("then".into(), "then".into()));
            assert_eq!(state_of(&d.join(BEFORE_RESTORE)), ("now".into(), "now".into()));
        }
    }

    #[test]
    fn a_restore_interrupted_at_any_step_is_finished_at_the_next_start() {
        // Redo the swap by hand up to step `stop`, as if the PC had lost power there.
        for stop in 0..=REPLACED.len() * 2 {
            let data = tempfile::tempdir().unwrap();
            let d = data.path();
            staged(d);
            let (pending, before) = (d.join(PENDING), d.join(BEFORE_RESTORE));
            std::fs::create_dir_all(&before).unwrap();
            File::create(before.join(SWAPPING)).unwrap();
            for step in 0..stop {
                if step < REPLACED.len() {
                    move_item(REPLACED[step], d, &before).unwrap();
                } else {
                    File::create(before.join(ASIDE)).unwrap();
                    move_item(REPLACED[step - REPLACED.len()], &pending, d).unwrap();
                }
            }
            assert!(apply_pending_restore(d).unwrap(), "step {stop}");
            assert_eq!(state_of(d), ("then".into(), "then".into()), "step {stop}");
            assert_eq!(state_of(&before), ("now".into(), "now".into()), "step {stop}");
            assert!(!apply_pending_restore(d).unwrap());
        }
    }

    #[test]
    fn models_are_not_in_the_backup() {
        let data = tempfile::tempdir().unwrap();
        data_with_memo(data.path(), "x");
        let out = data.path().join("b.zip");
        backup(data.path(), &out);
        let zip = ZipArchive::new(File::open(&out).unwrap()).unwrap();
        let names: Vec<String> = zip.file_names().map(|n| n.unwrap().into_owned()).collect();
        assert!(names.iter().all(|n| !n.starts_with("models")), "{names:?}");
        assert!(names.iter().any(|n| n == MANIFEST) && names.iter().any(|n| n == DB));
    }

    #[test]
    fn rejects_files_that_are_not_backups() {
        let data = tempfile::tempdir().unwrap();
        let d = data.path();
        let junk = d.join("junk.zip");
        std::fs::write(&junk, b"hello").unwrap();
        assert!(stage(d, &junk).unwrap_err().to_string().contains("not a Mnemo backup"));

        let other = d.join("other.zip");
        let mut z = ZipWriter::new(File::create(&other).unwrap());
        z.start_file("readme.txt", SimpleFileOptions::default()).unwrap();
        z.write_all(b"hi").unwrap();
        z.finish().unwrap();
        assert!(stage(d, &other).is_err());
        assert!(!d.join(PENDING).exists());
        assert!(!apply_pending_restore(d).unwrap());
    }

    #[test]
    fn damaged_database_is_refused_before_anything_changes() {
        let data = tempfile::tempdir().unwrap();
        let d = data.path();
        let bad = d.join("bad.zip");
        let mut z = ZipWriter::new(File::create(&bad).unwrap());
        z.start_file(MANIFEST, SimpleFileOptions::default()).unwrap();
        z.write_all(br#"{"format":1,"appVersion":"0.4.0","createdAt":0,"memos":3}"#).unwrap();
        z.start_file(DB, SimpleFileOptions::default()).unwrap();
        z.write_all(b"definitely not sqlite").unwrap();
        z.finish().unwrap();
        assert!(stage(d, &bad).is_err());
        assert!(!d.join(PENDING).exists());
    }

    #[test]
    fn unsafe_paths_in_a_backup_are_refused() {
        let data = tempfile::tempdir().unwrap();
        let d = data.path().join("data");
        std::fs::create_dir_all(&d).unwrap();
        let evil = data.path().join("evil.zip");
        let mut z = ZipWriter::new(File::create(&evil).unwrap());
        z.start_file(MANIFEST, SimpleFileOptions::default()).unwrap();
        z.write_all(br#"{"format":1,"appVersion":"0.4.0","createdAt":0,"memos":0}"#).unwrap();
        z.start_file("../outside.txt", SimpleFileOptions::default()).unwrap();
        z.write_all(b"x").unwrap();
        z.finish().unwrap();
        assert!(stage(&d, &evil).is_err());
        assert!(!data.path().join("outside.txt").exists());
    }

    #[test]
    fn a_backup_made_by_0_9_0_still_restores() {
        // Written with zip 2.6.1 and the options Mnemo used until 0.9.0.
        let data = tempfile::tempdir().unwrap();
        let d = data.path();
        let old = d.join("old.zip");
        std::fs::write(&old, include_bytes!("../tests/fixtures/backup-0.9.0.zip")).unwrap();
        stage(d, &old).unwrap();
        assert!(apply_pending_restore(d).unwrap());
        assert_eq!(std::fs::read(d.join("audio/2026/12/A.ogg")).unwrap(), b"OggS fake audio");
        let text = std::fs::read_to_string(d.join("attachments/F1/Προσφορά 1.txt")).unwrap();
        assert_eq!(text, "Σκέψη ".repeat(500));
        assert!(std::fs::read_to_string(d.join("settings.json")).unwrap().contains("Mouse4"));
    }

    /// A valid backup plus whatever `add` puts in it.
    fn crafted(dir: &Path, add: impl FnOnce(&mut ZipWriter<File>)) -> PathBuf {
        let path = dir.join("crafted.zip");
        let mut z = ZipWriter::new(File::create(&path).unwrap());
        z.start_file(MANIFEST, SimpleFileOptions::default()).unwrap();
        z.write_all(br#"{"format":1,"appVersion":"0.9.0","createdAt":0,"memos":0}"#).unwrap();
        z.start_file(DB, SimpleFileOptions::default()).unwrap();
        add(&mut z);
        z.finish().unwrap();
        path
    }

    #[test]
    fn a_link_in_a_backup_is_refused() {
        let data = tempfile::tempdir().unwrap();
        let d = data.path().join("data");
        let outside = data.path().join("outside");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let evil = crafted(data.path(), |z| {
            z.add_symlink("audio/link", outside.to_string_lossy(), SimpleFileOptions::default()).unwrap();
            z.start_file("audio/link/evil.txt", SimpleFileOptions::default()).unwrap();
            z.write_all(b"x").unwrap();
        });
        assert!(stage(&d, &evil).unwrap_err().to_string().contains("link"));
        assert!(!d.join(PENDING).exists());
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
    }

    #[test]
    fn a_file_with_two_different_names_cannot_escape() {
        // "Zip cloaking": the name next to the data differs from the one in the index.
        let data = tempfile::tempdir().unwrap();
        let (good, bad): (&[u8], &[u8]) = (b"audio/aaaa.txt", b"../escaped.txt");
        for cloaked_index in [false, true] {
            let d = data.path().join(format!("data{cloaked_index}"));
            std::fs::create_dir_all(&d).unwrap();
            let evil = crafted(data.path(), |z| {
                z.start_file("audio/aaaa.txt", SimpleFileOptions::default()).unwrap();
                z.write_all(b"x").unwrap();
            });
            let mut bytes = std::fs::read(&evil).unwrap();
            let at: Vec<usize> = (0..bytes.len() - good.len()).filter(|&i| bytes[i..].starts_with(good)).collect();
            assert_eq!(at.len(), 2, "once by the data, once in the index");
            let i = at[cloaked_index as usize];
            bytes[i..i + bad.len()].copy_from_slice(bad);
            std::fs::write(&evil, &bytes).unwrap();
            let result = stage(&d, &evil);
            // Only the name in the index counts, and that is the one `stage` checks.
            assert_eq!(result.is_err(), cloaked_index);
            assert_eq!(d.join(PENDING).join("audio/aaaa.txt").exists(), !cloaked_index);
            assert!(!d.join("escaped.txt").exists() && !data.path().join("escaped.txt").exists());
        }
    }

    #[test]
    fn half_unpacked_restore_is_never_applied() {
        let data = tempfile::tempdir().unwrap();
        let d = data.path();
        data_with_memo(d, "keep me");
        std::fs::create_dir_all(d.join(PENDING)).unwrap();
        std::fs::write(d.join(PENDING).join(DB), b"partial").unwrap();
        assert!(!apply_pending_restore(d).unwrap());
        assert!(!d.join(PENDING).exists());
        assert_eq!(Store::open(&d.join(DB)).unwrap().count().unwrap(), 1);
    }
}
