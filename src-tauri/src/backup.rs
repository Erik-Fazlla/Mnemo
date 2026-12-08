//! Backup and restore (Settings → Backup).
//!
//! A backup is one .zip: the database (a consistent snapshot, taken while Mnemo runs), the
//! settings and every recording. Speech models are left out: they are large and download again.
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
    let result = (|| -> Result<usize> {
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

        let mut audio = Vec::new();
        files_under(&data.join(AUDIO), &mut audio)?;
        let mut n = 0;
        for f in &audio {
            let rel = f.strip_prefix(data).expect("under data").to_string_lossy().replace('\\', "/");
            if rel.ends_with(".part") {
                continue;
            }
            // Opus is already compressed; deflating it again only costs time.
            let opts = if rel.ends_with(".ogg") { stored } else { deflate };
            zip.start_file(rel, opts)?;
            io::copy(&mut File::open(f)?, &mut zip)?;
            n += 1;
        }
        zip.finish()?.sync_all()?;
        Ok(n)
    })();
    let _ = std::fs::remove_file(&snap);
    let recordings = match result {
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
            // enclosed_name rejects absolute paths and "..": a backup can only write inside `pending`.
            let Some(rel) = entry.enclosed_name() else { bail!("the backup contains an unsafe file name") };
            let top = rel.components().next().map(|c| c.as_os_str().to_string_lossy().into_owned()).unwrap_or_default();
            if ![DB, SETTINGS, AUDIO, MANIFEST].contains(&top.as_str()) {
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

fn move_aside(src: &Path, dest: &Path) -> io::Result<()> {
    if src.exists() {
        std::fs::rename(src, dest)?;
    }
    Ok(())
}

/// At startup: swap a staged backup in. Returns true if a restore was applied.
pub fn apply_pending_restore(data: &Path) -> Result<bool> {
    let pending = data.join(PENDING);
    if !pending.join(READY).exists() {
        if pending.exists() {
            let _ = std::fs::remove_dir_all(&pending); // half-unpacked: never apply
        }
        return Ok(false);
    }
    let before = data.join(BEFORE_RESTORE);
    let _ = std::fs::remove_dir_all(&before);
    std::fs::create_dir_all(&before)?;
    for name in [DB, "mnemo.db-wal", "mnemo.db-shm", SETTINGS, AUDIO] {
        move_aside(&data.join(name), &before.join(name)).with_context(|| format!("move {name} aside"))?;
    }
    for name in [DB, SETTINGS, AUDIO] {
        move_aside(&pending.join(name), &data.join(name)).with_context(|| format!("restore {name}"))?;
    }
    std::fs::remove_dir_all(&pending)?;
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
    fn models_are_not_in_the_backup() {
        let data = tempfile::tempdir().unwrap();
        data_with_memo(data.path(), "x");
        let out = data.path().join("b.zip");
        backup(data.path(), &out);
        let zip = ZipArchive::new(File::open(&out).unwrap()).unwrap();
        let names: Vec<_> = zip.file_names().collect();
        assert!(names.iter().all(|n| !n.starts_with("models")), "{names:?}");
        assert!(names.contains(&MANIFEST) && names.contains(&DB));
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
