//! Keeps one Markdown note per memo in a user-chosen folder (e.g. an Obsidian vault).
//!
//! Safety rule: Mnemo records the hash of every note it writes. If the note on disk no longer
//! matches (the user edited it in Obsidian), Mnemo never overwrites or deletes it.

use crate::state::{lock, AppState};
use anyhow::{Context as _, Result};
use chrono::{Local, TimeZone};
use mnemo_core::export::{self, AudioLink, LocalStamp};
use mnemo_core::store::{ExportRecord, Status};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Written,
    Unchanged,
    /// The note was edited outside Mnemo; left alone.
    KeptUserEdit,
    Removed,
    /// Export is off, or the memo is not finished.
    Skipped,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub written: usize,
    pub unchanged: usize,
    pub kept_user_edits: usize,
    pub failed: usize,
    pub folder: String,
}

fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn file_hash(p: &Path) -> Option<String> {
    std::fs::read(p).ok().map(|b| sha256(&b))
}

fn write_atomic(path: &Path, content: &[u8]) -> Result<()> {
    let tmp = path.with_extension("md.tmp");
    std::fs::write(&tmp, content).with_context(|| format!("write {}", tmp.display()))?;
    std::fs::rename(&tmp, path).with_context(|| format!("rename to {}", path.display()))
}

fn local_stamp(ms: i64) -> (String, String) {
    let dt = Local.timestamp_millis_opt(ms).single().unwrap_or_else(Local::now);
    (dt.format("%Y-%m-%d").to_string(), dt.format("%H:%M:%S").to_string())
}

/// Bring one memo's note in line with the database: write/update it, or remove it when the
/// memo is in Trash / gone.
pub fn sync_memo(st: &AppState, id: &str) -> Result<Outcome> {
    let _serial = lock(&st.export_lock);
    let (folder, copy_audio) = {
        let s = lock(&st.settings);
        (s.export_folder.trim().to_string(), s.export_audio)
    };
    let (memo, ctx, prev) = {
        let store = lock(&st.store);
        (store.get(id)?, store.context(id)?, store.export_record(id)?)
    };
    if memo.as_ref().is_some_and(|m| m.deleted_at.is_none() && m.status != Status::Done) {
        // Being transcribed again (or that failed): keep the note already written.
        return Ok(Outcome::Skipped);
    }
    let live = memo.as_ref().filter(|m| {
        let empty_typed = m.engine.as_deref() == Some("typed") && m.transcript.as_deref().unwrap_or("").trim().is_empty();
        m.deleted_at.is_none() && m.status == Status::Done && !empty_typed
    });
    let Some(memo) = live else {
        return remove(st, id, prev);
    };
    if folder.is_empty() {
        return Ok(Outcome::Skipped);
    }
    let folder = PathBuf::from(folder);
    std::fs::create_dir_all(&folder).with_context(|| format!("create {}", folder.display()))?;

    let (date, time) = local_stamp(memo.started_at);
    let stamp = LocalStamp { date: &date, time: &time };

    // Audio: embed a copy inside the folder, or link to Mnemo's own file.
    let mut audio_copy = None;
    let ext = Path::new(&memo.audio_path).extension().and_then(|e| e.to_str()).unwrap_or("wav").to_ascii_lowercase();
    let rel = format!("audio/{}.{ext}", memo.id);
    let src_audio = st.paths.resolve(&memo.audio_path);
    let abs_audio = src_audio.to_string_lossy().into_owned();
    let link = if memo.audio_path.is_empty() {
        AudioLink::None
    } else if copy_audio {
        match copy_audio_file(&src_audio, &folder.join(&rel)) {
            Ok(dest) => {
                audio_copy = Some(dest.to_string_lossy().into_owned());
                AudioLink::Embedded(&rel)
            }
            Err(e) => {
                // A missing or unreadable recording must not block the transcript.
                log::warn!("export {}: audio not copied: {e:#}", memo.id);
                AudioLink::External(&abs_audio)
            }
        }
    } else {
        AudioLink::External(&abs_audio)
    };

    let content = export::render(memo, ctx.as_ref(), &stamp, link);
    let hash = sha256(content.as_bytes());

    // Keep a note's file name stable once written (only if it is still in this folder).
    let mut target = prev
        .as_ref()
        .map(|r| PathBuf::from(&r.path))
        .filter(|p| p.parent() == Some(folder.as_path()))
        .unwrap_or_else(|| folder.join(export::file_name(&stamp)));

    let ours = prev.as_ref().map(|r| r.path == target.to_string_lossy()).unwrap_or(false);
    if ours && !target.exists() {
        // The user deleted, renamed or moved the note in their vault: respect that.
        return Ok(Outcome::KeptUserEdit);
    }
    match file_hash(&target) {
        Some(on_disk) if on_disk == hash => {
            store_record(st, id, &target, &hash, audio_copy)?;
            return Ok(Outcome::Unchanged);
        }
        Some(on_disk) if ours => {
            if on_disk != prev.as_ref().map(|r| r.hash.as_str()).unwrap_or_default() {
                log::info!("export: {} was edited outside Mnemo; leaving it", target.display());
                return Ok(Outcome::KeptUserEdit);
            }
        }
        Some(_) => {
            // Name taken by a note that isn't ours: add part of the id.
            let name = format!("{} {} {}.md", date, time.replace(':', "."), &memo.id[memo.id.len().saturating_sub(6)..]);
            target = folder.join(name);
            if file_hash(&target).is_some() {
                anyhow::bail!("{} already exists", target.display());
            }
        }
        None => {}
    }

    write_atomic(&target, content.as_bytes())?;
    // The note now embeds the new copy (e.g. .ogg after compression): drop the old one.
    if let Some(old) = prev.as_ref().and_then(|r| r.audio_copy.as_ref()) {
        if audio_copy.as_ref() != Some(old) {
            let _ = std::fs::remove_file(old);
        }
    }
    store_record(st, id, &target, &hash, audio_copy)?;
    Ok(Outcome::Written)
}

/// Copy via a temp file so an interrupted copy never leaves a truncated audio file behind.
fn copy_audio_file(src: &Path, dest: &Path) -> Result<PathBuf> {
    let src_len = std::fs::metadata(src).with_context(|| format!("read {}", src.display()))?.len();
    if std::fs::metadata(dest).map(|m| m.len() == src_len).unwrap_or(false) {
        return Ok(dest.to_path_buf());
    }
    std::fs::create_dir_all(dest.parent().expect("audio dir"))?;
    let tmp = dest.with_extension("part");
    std::fs::copy(src, &tmp).context("copy audio")?;
    std::fs::rename(&tmp, dest).context("place audio")?;
    Ok(dest.to_path_buf())
}

fn store_record(st: &AppState, id: &str, path: &Path, hash: &str, audio_copy: Option<String>) -> Result<()> {
    let rec = ExportRecord { path: path.to_string_lossy().into_owned(), hash: hash.into(), audio_copy };
    lock(&st.store).set_export(id, &rec)?;
    Ok(())
}

fn remove(st: &AppState, id: &str, prev: Option<ExportRecord>) -> Result<Outcome> {
    let Some(r) = prev else { return Ok(Outcome::Skipped) };
    let path = PathBuf::from(&r.path);
    match file_hash(&path) {
        Some(h) if h == r.hash => std::fs::remove_file(&path)?,
        // Edited by the user: keep the note, the audio it embeds, and our record of it.
        Some(_) => return Ok(Outcome::KeptUserEdit),
        None => {}
    }
    if let Some(a) = &r.audio_copy {
        let _ = std::fs::remove_file(a);
    }
    lock(&st.store).remove_export(id)?;
    Ok(Outcome::Removed)
}

/// Export every finished memo now. Used by the "Export all" button and when the folder changes.
pub fn sync_all(st: &AppState) -> Result<Summary> {
    let folder = lock(&st.settings).export_folder.trim().to_string();
    anyhow::ensure!(!folder.is_empty(), "choose an export folder first");
    let ids: Vec<String> = lock(&st.store).list_done()?.into_iter().map(|m| m.id).collect();
    let mut sum = Summary { folder, ..Default::default() };
    for id in ids {
        match sync_memo(st, &id) {
            Ok(Outcome::Written) => sum.written += 1,
            Ok(Outcome::Unchanged) => sum.unchanged += 1,
            Ok(Outcome::KeptUserEdit) => sum.kept_user_edits += 1,
            Ok(_) => {}
            Err(e) => {
                log::warn!("export {id}: {e:#}");
                sum.failed += 1;
            }
        }
    }
    log::info!("export all: {sum:?}");
    Ok(sum)
}

/// Fire-and-forget sync after a change, when automatic export is on.
pub fn sync_in_background(app: &AppHandle, id: &str) {
    let st = app.state::<AppState>();
    let s = lock(&st.settings);
    if !s.export_auto || s.export_folder.trim().is_empty() {
        // Removal still matters if a previously exported memo was deleted.
        drop(s);
        if lock(&st.store).export_record(id).ok().flatten().is_none() {
            return;
        }
    } else {
        drop(s);
    }
    let app = app.clone();
    let id = id.to_string();
    std::thread::spawn(move || {
        if let Err(e) = sync_memo(&app.state::<AppState>(), &id) {
            log::warn!("export {id}: {e:#}");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;
    use crate::state::Paths;
    use mnemo_core::store::Store;

    fn state(data: &Path, folder: &Path, copy_audio: bool) -> AppState {
        let settings = Settings {
            export_folder: folder.to_string_lossy().into_owned(),
            export_audio: copy_audio,
            ..Default::default()
        };
        AppState::new(Paths::new(data.to_path_buf()), Store::open_in_memory().unwrap(), settings)
    }

    fn done(st: &AppState, id: &str, text: &str) {
        let s = lock(&st.store);
        s.create_memo(id, 1_765_000_000_000, &format!("audio/{id}.wav"), None).unwrap();
        s.mark_recorded(id, 2000).unwrap();
        s.claim_next_job().unwrap();
        s.complete_job(id, text, Some("el"), "test").unwrap();
    }

    fn md_files(dir: &Path) -> Vec<PathBuf> {
        std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().map(|x| x == "md").unwrap_or(false))
            .collect()
    }

    #[test]
    fn writes_updates_and_removes_notes() {
        let data = tempfile::tempdir().unwrap();
        let vault = tempfile::tempdir().unwrap();
        let st = state(data.path(), vault.path(), false);
        done(&st, "a", "πρώτη ιδέα");
        assert_eq!(sync_memo(&st, "a").unwrap(), Outcome::Written);
        let files = md_files(vault.path());
        assert_eq!(files.len(), 1);
        assert!(std::fs::read_to_string(&files[0]).unwrap().contains("πρώτη ιδέα"));
        assert_eq!(sync_memo(&st, "a").unwrap(), Outcome::Unchanged);

        lock(&st.store).edit_transcript("a", "δεύτερη εκδοχή", 5).unwrap();
        assert_eq!(sync_memo(&st, "a").unwrap(), Outcome::Written);
        assert_eq!(md_files(vault.path()), files, "same file name after an update");
        assert!(std::fs::read_to_string(&files[0]).unwrap().contains("δεύτερη εκδοχή"));

        lock(&st.store).soft_delete("a", 9).unwrap();
        assert_eq!(sync_memo(&st, "a").unwrap(), Outcome::Removed);
        assert!(md_files(vault.path()).is_empty());
    }

    #[test]
    fn never_overwrites_or_deletes_a_note_edited_in_obsidian() {
        let data = tempfile::tempdir().unwrap();
        let vault = tempfile::tempdir().unwrap();
        let st = state(data.path(), vault.path(), false);
        done(&st, "a", "original");
        sync_memo(&st, "a").unwrap();
        let f = md_files(vault.path()).remove(0);
        std::fs::write(&f, "my own notes").unwrap();

        lock(&st.store).edit_transcript("a", "changed in Mnemo", 5).unwrap();
        assert_eq!(sync_memo(&st, "a").unwrap(), Outcome::KeptUserEdit);
        lock(&st.store).soft_delete("a", 9).unwrap();
        assert_eq!(sync_memo(&st, "a").unwrap(), Outcome::KeptUserEdit);
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "my own notes");
    }

    #[test]
    fn name_collision_with_a_foreign_note_gets_a_suffix() {
        let data = tempfile::tempdir().unwrap();
        let vault = tempfile::tempdir().unwrap();
        let st = state(data.path(), vault.path(), false);
        done(&st, "01HXYZABCDEF", "x");
        let (d, t) = local_stamp(1_765_000_000_000);
        let foreign = vault.path().join(export::file_name(&LocalStamp { date: &d, time: &t }));
        std::fs::write(&foreign, "someone else's note").unwrap();
        assert_eq!(sync_memo(&st, "01HXYZABCDEF").unwrap(), Outcome::Written);
        assert_eq!(std::fs::read_to_string(&foreign).unwrap(), "someone else's note");
        assert_eq!(md_files(vault.path()).len(), 2);
    }

    #[test]
    fn copies_audio_and_embeds_it() {
        let data = tempfile::tempdir().unwrap();
        let vault = tempfile::tempdir().unwrap();
        let st = state(data.path(), vault.path(), true);
        std::fs::create_dir_all(data.path().join("audio")).unwrap();
        std::fs::write(data.path().join("audio/a.wav"), b"RIFF....").unwrap();
        done(&st, "a", "with audio");
        sync_memo(&st, "a").unwrap();
        assert!(vault.path().join("audio/a.wav").exists());
        let md = std::fs::read_to_string(md_files(vault.path()).remove(0)).unwrap();
        assert!(md.contains("![[audio/a.wav]]"));
        lock(&st.store).soft_delete("a", 9).unwrap();
        sync_memo(&st, "a").unwrap();
        assert!(!vault.path().join("audio/a.wav").exists());
    }

    #[test]
    fn trashing_keeps_the_audio_of_a_user_edited_note_and_undo_makes_no_duplicate() {
        let data = tempfile::tempdir().unwrap();
        let vault = tempfile::tempdir().unwrap();
        let st = state(data.path(), vault.path(), true);
        std::fs::create_dir_all(data.path().join("audio")).unwrap();
        std::fs::write(data.path().join("audio/a.wav"), b"RIFF....").unwrap();
        done(&st, "a", "x");
        sync_memo(&st, "a").unwrap();
        let f = md_files(vault.path()).remove(0);
        std::fs::write(&f, "edited ![[audio/a.wav]]").unwrap();
        lock(&st.store).soft_delete("a", 9).unwrap();
        assert_eq!(sync_memo(&st, "a").unwrap(), Outcome::KeptUserEdit);
        assert!(vault.path().join("audio/a.wav").exists());
        lock(&st.store).restore("a").unwrap();
        assert_eq!(sync_memo(&st, "a").unwrap(), Outcome::KeptUserEdit);
        assert_eq!(md_files(vault.path()).len(), 1);
    }

    #[test]
    fn done_mark_reaches_the_note_but_never_removes_it_while_transcribing_again() {
        let data = tempfile::tempdir().unwrap();
        let vault = tempfile::tempdir().unwrap();
        let st = state(data.path(), vault.path(), false);
        done(&st, "a", "x");
        sync_memo(&st, "a").unwrap();
        lock(&st.store).retranscribe("a").unwrap();
        lock(&st.store).set_completed("a", true, 5).unwrap();
        assert_eq!(sync_memo(&st, "a").unwrap(), Outcome::Skipped);
        assert_eq!(md_files(vault.path()).len(), 1);
        lock(&st.store).claim_next_job().unwrap();
        lock(&st.store).complete_job("a", "x", None, "test").unwrap();
        assert_eq!(sync_memo(&st, "a").unwrap(), Outcome::Written);
        assert!(std::fs::read_to_string(md_files(vault.path()).remove(0)).unwrap().contains("done: true"));
    }

    #[test]
    fn a_note_the_user_deleted_is_not_resurrected() {
        let data = tempfile::tempdir().unwrap();
        let vault = tempfile::tempdir().unwrap();
        let st = state(data.path(), vault.path(), false);
        done(&st, "a", "x");
        sync_memo(&st, "a").unwrap();
        std::fs::remove_file(md_files(vault.path()).remove(0)).unwrap();
        assert_eq!(sync_memo(&st, "a").unwrap(), Outcome::KeptUserEdit);
        assert!(md_files(vault.path()).is_empty());
    }

    #[test]
    fn missing_audio_still_exports_the_transcript() {
        let data = tempfile::tempdir().unwrap();
        let vault = tempfile::tempdir().unwrap();
        let st = state(data.path(), vault.path(), true);
        done(&st, "a", "transcript survives");
        assert_eq!(sync_memo(&st, "a").unwrap(), Outcome::Written);
        let md = std::fs::read_to_string(md_files(vault.path()).remove(0)).unwrap();
        assert!(md.contains("transcript survives") && md.contains("[Audio](file:///"));
    }

    #[test]
    fn empty_typed_notes_are_not_exported() {
        let data = tempfile::tempdir().unwrap();
        let vault = tempfile::tempdir().unwrap();
        let st = state(data.path(), vault.path(), false);
        lock(&st.store).create_text_memo("t", 5, "").unwrap();
        assert_eq!(sync_memo(&st, "t").unwrap(), Outcome::Skipped);
        assert!(md_files(vault.path()).is_empty());
    }

    #[test]
    fn export_all_counts_and_requires_folder() {
        let data = tempfile::tempdir().unwrap();
        let vault = tempfile::tempdir().unwrap();
        let st = state(data.path(), vault.path(), false);
        done(&st, "a", "one");
        done(&st, "b", "two");
        let s = sync_all(&st).unwrap();
        assert_eq!((s.written, s.unchanged, s.failed), (2, 0, 0));
        assert_eq!(sync_all(&st).unwrap().unchanged, 2);
        lock(&st.settings).export_folder.clear();
        assert!(sync_all(&st).is_err());
    }
}
