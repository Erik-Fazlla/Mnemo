//! SQLite storage. The database is also the transcription queue, so no job lives only in memory.
//!
//! Status flow: recording -> recorded -> transcribing -> done | failed;  any -> cancelled (Trash).

use rusqlite::{params, Connection, OptionalExtension, Row};
use std::path::Path;

use crate::search;

pub type Result<T> = rusqlite::Result<T>;

const SCHEMA_VERSION: i64 = 8;
pub const MAX_AUTO_ATTEMPTS: i64 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Recording,
    Recorded,
    Transcribing,
    Done,
    Failed,
    Cancelled,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Recording => "recording",
            Status::Recorded => "recorded",
            Status::Transcribing => "transcribing",
            Status::Done => "done",
            Status::Failed => "failed",
            Status::Cancelled => "cancelled",
        }
    }
    fn parse(s: &str) -> Status {
        match s {
            "recording" => Status::Recording,
            "recorded" => Status::Recorded,
            "transcribing" => Status::Transcribing,
            "done" => Status::Done,
            "failed" => Status::Failed,
            _ => Status::Cancelled,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Context {
    pub app_exe: Option<String>,
    pub window_title: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Memo {
    pub id: String,
    pub started_at: i64,
    pub duration_ms: Option<i64>,
    pub audio_path: String,
    pub status: Status,
    pub transcript: Option<String>,
    pub transcript_raw: Option<String>,
    pub language: Option<String>,
    pub engine: Option<String>,
    pub error: Option<String>,
    pub attempts: i64,
    pub edited_at: Option<i64>,
    pub deleted_at: Option<i64>,
    /// Waveform points (0–255). None = not computed yet; empty = could not be computed.
    pub peaks: Option<Vec<u8>>,
    /// When the user marked the thought as done. Unrelated to `Status::Done` (= transcribed).
    pub completed_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportRecord {
    /// Absolute path of the .md file Mnemo wrote.
    pub path: String,
    /// SHA-256 of the content Mnemo wrote (to detect edits made outside Mnemo).
    pub hash: String,
    /// Absolute path of the copied audio, if audio is copied into the notes folder.
    pub audio_copy: Option<String>,
    /// Attached images copied into the notes folder: (absolute path, SHA-256 when copied).
    pub files: Vec<(String, String)>,
}

/// A file or screenshot kept with a memo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attachment {
    pub id: String,
    pub memo_id: String,
    /// File name shown to the user.
    pub name: String,
    /// Mnemo's own copy, relative to the data folder.
    pub path: String,
    pub size: i64,
    pub added_at: i64,
}

fn attachment_from_row(r: &Row) -> Result<Attachment> {
    Ok(Attachment {
        id: r.get(0)?,
        memo_id: r.get(1)?,
        name: r.get(2)?,
        path: r.get(3)?,
        size: r.get(4)?,
        added_at: r.get(5)?,
    })
}

/// A memo's reminder. `source` is "auto" (read from the transcript) or "manual" (set in the app);
/// a manual one is never replaced by what the transcript says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reminder {
    pub memo_id: String,
    pub due_at: i64,
    pub source: String,
    pub fired_at: Option<i64>,
}

fn reminder_from_row(r: &Row) -> Result<Reminder> {
    Ok(Reminder { memo_id: r.get(0)?, due_at: r.get(1)?, source: r.get(2)?, fired_at: r.get(3)? })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub id: String,
    pub audio_path: String,
    pub attempts: i64,
}

/// What the startup recovery pass found. Caller repairs the WAV files of `unfinished_recordings`
/// and then calls `mark_recorded` for each.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Recovery {
    pub unfinished_recordings: Vec<(String, String)>, // (id, audio_path)
    pub requeued_transcriptions: usize,
}

const MEMO_COLS: &str = "id, started_at, duration_ms, audio_path, status, transcript, transcript_raw, \
    language, engine, error, attempts, edited_at, deleted_at, peaks, completed_at";

fn memo_from_row(r: &Row) -> Result<Memo> {
    Ok(Memo {
        id: r.get(0)?,
        started_at: r.get(1)?,
        duration_ms: r.get(2)?,
        audio_path: r.get(3)?,
        status: Status::parse(&r.get::<_, String>(4)?),
        transcript: r.get(5)?,
        transcript_raw: r.get(6)?,
        language: r.get(7)?,
        engine: r.get(8)?,
        error: r.get(9)?,
        attempts: r.get(10)?,
        edited_at: r.get(11)?,
        deleted_at: r.get(12)?,
        peaks: r.get(13)?,
        completed_at: r.get(14)?,
    })
}

/// Searchable form of a memo's context: app name without ".exe", then the window title.
fn context_search(c: &Context) -> String {
    let app = c.app_exe.as_deref().unwrap_or("");
    let app = app.len().checked_sub(4).filter(|&i| app[i..].eq_ignore_ascii_case(".exe")).map_or(app, |i| &app[..i]);
    search::normalize(&format!("{app} {}", c.window_title.as_deref().unwrap_or("")))
}

pub struct Store {
    conn: Connection,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "FULL")?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self> {
        conn.pragma_update(None, "foreign_keys", "ON")?;
        let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version < 1 {
            conn.execute_batch(
                r#"
                CREATE TABLE memos(
                    id TEXT PRIMARY KEY,
                    started_at INTEGER NOT NULL,
                    duration_ms INTEGER,
                    audio_path TEXT NOT NULL,
                    status TEXT NOT NULL,
                    transcript TEXT,
                    transcript_raw TEXT,
                    transcript_search TEXT NOT NULL DEFAULT '',
                    language TEXT,
                    engine TEXT,
                    error TEXT,
                    attempts INTEGER NOT NULL DEFAULT 0,
                    edited_at INTEGER,
                    deleted_at INTEGER,
                    peaks BLOB,
                    completed_at INTEGER
                );
                CREATE INDEX memos_started ON memos(started_at DESC);
                CREATE INDEX memos_status ON memos(status, started_at);
                CREATE TABLE memo_context(
                    memo_id TEXT PRIMARY KEY REFERENCES memos(id) ON DELETE CASCADE,
                    app_exe TEXT, window_title TEXT, captured_at INTEGER NOT NULL
                );
                CREATE TABLE tags(id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE, kind TEXT);
                CREATE TABLE memo_tags(
                    memo_id TEXT NOT NULL REFERENCES memos(id) ON DELETE CASCADE,
                    tag_id INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
                    source TEXT NOT NULL, PRIMARY KEY(memo_id, tag_id)
                );
                CREATE TABLE reminders(
                    id INTEGER PRIMARY KEY,
                    memo_id TEXT NOT NULL REFERENCES memos(id) ON DELETE CASCADE,
                    due_at INTEGER NOT NULL, text TEXT NOT NULL, done_at INTEGER
                );
                CREATE TABLE memo_links(
                    a_id TEXT NOT NULL REFERENCES memos(id) ON DELETE CASCADE,
                    b_id TEXT NOT NULL REFERENCES memos(id) ON DELETE CASCADE,
                    score REAL, source TEXT NOT NULL, PRIMARY KEY(a_id, b_id)
                );
                CREATE VIRTUAL TABLE memos_fts USING fts5(
                    transcript_search, content='memos', content_rowid='rowid', tokenize='unicode61'
                );
                CREATE TRIGGER memos_ai AFTER INSERT ON memos BEGIN
                    INSERT INTO memos_fts(rowid, transcript_search) VALUES (new.rowid, new.transcript_search);
                END;
                CREATE TRIGGER memos_ad AFTER DELETE ON memos BEGIN
                    INSERT INTO memos_fts(memos_fts, rowid, transcript_search)
                        VALUES ('delete', old.rowid, old.transcript_search);
                END;
                CREATE TRIGGER memos_au AFTER UPDATE OF transcript_search ON memos BEGIN
                    INSERT INTO memos_fts(memos_fts, rowid, transcript_search)
                        VALUES ('delete', old.rowid, old.transcript_search);
                    INSERT INTO memos_fts(rowid, transcript_search) VALUES (new.rowid, new.transcript_search);
                END;
                "#,
            )?;
            conn.pragma_update(None, "user_version", 1)?;
        }
        if version < 2 {
            // v2: remember what Mnemo last wrote for each exported note, so a note edited by
            // the user in Obsidian is never overwritten.
            conn.execute_batch(
                r#"
                CREATE TABLE IF NOT EXISTS exports(
                    memo_id TEXT PRIMARY KEY REFERENCES memos(id) ON DELETE CASCADE,
                    path TEXT NOT NULL,
                    hash TEXT NOT NULL,
                    audio_copy TEXT
                );
                "#,
            )?;
        }
        if version < 3 {
            // v3: one reminder per memo, set from the transcript ("auto") or by hand ("manual").
            // Each step is safe to repeat if a previous start stopped half-way.
            let has_source: bool = conn
                .prepare("SELECT 1 FROM pragma_table_info('reminders') WHERE name='source'")?
                .exists([])?;
            if !has_source {
                conn.execute_batch("ALTER TABLE reminders ADD COLUMN source TEXT NOT NULL DEFAULT 'auto';")?;
            }
            conn.execute_batch(
                "DELETE FROM reminders WHERE id NOT IN (SELECT MAX(id) FROM reminders GROUP BY memo_id);
                 CREATE UNIQUE INDEX IF NOT EXISTS reminders_memo ON reminders(memo_id);
                 CREATE INDEX IF NOT EXISTS reminders_due ON reminders(done_at, due_at);",
            )?;
        }
        if version < 4 {
            // v4: app + window title made searchable (accents and case folded like transcripts).
            let has_col: bool = conn
                .prepare("SELECT 1 FROM pragma_table_info('memo_context') WHERE name='context_search'")?
                .exists([])?;
            if !has_col {
                conn.execute_batch("ALTER TABLE memo_context ADD COLUMN context_search TEXT NOT NULL DEFAULT '';")?;
            }
            let rows: Vec<(String, Option<String>, Option<String>)> = conn
                .prepare("SELECT memo_id, app_exe, window_title FROM memo_context")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<Result<_>>()?;
            for (id, app, title) in rows {
                let ctx = Context { app_exe: app, window_title: title };
                conn.execute(
                    "UPDATE memo_context SET context_search=?2 WHERE memo_id=?1",
                    params![id, context_search(&ctx)],
                )?;
            }
        }
        if version < 5 {
            // v5: waveform points per memo, filled after transcription and backfilled by the worker.
            let has_col: bool = conn
                .prepare("SELECT 1 FROM pragma_table_info('memos') WHERE name='peaks'")?
                .exists([])?;
            if !has_col {
                conn.execute_batch("ALTER TABLE memos ADD COLUMN peaks BLOB;")?;
            }
        }
        if version < 6 {
            // v6: meaning-search vectors (optional model). Dropped whenever the text changes.
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS memo_vectors(
                     memo_id TEXT PRIMARY KEY REFERENCES memos(id) ON DELETE CASCADE,
                     model TEXT NOT NULL,
                     vec BLOB NOT NULL
                 );",
            )?;
        }
        if version < 7 {
            // v7: when the user marked the memo as done (NULL = still open).
            let has_col: bool = conn
                .prepare("SELECT 1 FROM pragma_table_info('memos') WHERE name='completed_at'")?
                .exists([])?;
            if !has_col {
                conn.execute_batch("ALTER TABLE memos ADD COLUMN completed_at INTEGER;")?;
            }
        }
        if version < 8 {
            // v8: files and screenshots kept with a memo, and their copies in the notes folder.
            // `removed_at` = taken off the memo; the file itself is deleted at a later start.
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS attachments(
                     id TEXT PRIMARY KEY,
                     memo_id TEXT NOT NULL REFERENCES memos(id) ON DELETE CASCADE,
                     name TEXT NOT NULL,
                     path TEXT NOT NULL,
                     size INTEGER NOT NULL,
                     added_at INTEGER NOT NULL,
                     removed_at INTEGER
                 );
                 CREATE INDEX IF NOT EXISTS attachments_memo ON attachments(memo_id, added_at);",
            )?;
            let has_col: bool = conn
                .prepare("SELECT 1 FROM pragma_table_info('exports') WHERE name='files'")?
                .exists([])?;
            if !has_col {
                conn.execute_batch("ALTER TABLE exports ADD COLUMN files TEXT NOT NULL DEFAULT '';")?;
            }
        }
        conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        Ok(Self { conn })
    }

    /// Called on hotkey down, *before* the first audio byte is written.
    pub fn create_memo(&self, id: &str, started_at: i64, audio_path: &str, ctx: Option<&Context>) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO memos(id, started_at, audio_path, status) VALUES (?1, ?2, ?3, 'recording')",
            params![id, started_at, audio_path],
        )?;
        if let Some(c) = ctx {
            tx.execute(
                "INSERT INTO memo_context(memo_id, app_exe, window_title, captured_at, context_search)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![id, c.app_exe, c.window_title, started_at, context_search(c)],
            )?;
        }
        tx.commit()
    }

    /// A note typed in the app (no audio). Goes straight to `done`.
    pub fn create_text_memo(&self, id: &str, started_at: i64, text: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO memos(id, started_at, audio_path, status, transcript, transcript_raw, transcript_search, engine)
             VALUES (?1, ?2, '', 'done', ?3, ?3, ?4, 'typed')",
            params![id, started_at, text, search::normalize(text)],
        )?;
        Ok(())
    }

    /// Memos started at or after `since` (unix ms), excluding Trash.
    pub fn count_since(&self, since: i64) -> Result<i64> {
        self.conn.query_row(
            "SELECT COUNT(*) FROM memos WHERE started_at >= ?1 AND deleted_at IS NULL",
            params![since],
            |r| r.get(0),
        )
    }

    pub fn export_record(&self, memo_id: &str) -> Result<Option<ExportRecord>> {
        self.conn
            .query_row(
                "SELECT path, hash, audio_copy, files FROM exports WHERE memo_id=?1",
                params![memo_id],
                |r| {
                    // One "<sha256> <path>" per line; neither can contain a line break.
                    let files: String = r.get(3)?;
                    let files = files
                        .lines()
                        .filter_map(|l| l.split_once(' ').map(|(h, p)| (p.to_string(), h.to_string())))
                        .collect();
                    Ok(ExportRecord { path: r.get(0)?, hash: r.get(1)?, audio_copy: r.get(2)?, files })
                },
            )
            .optional()
    }

    pub fn set_export(&self, memo_id: &str, rec: &ExportRecord) -> Result<()> {
        let files = rec.files.iter().map(|(p, h)| format!("{h} {p}")).collect::<Vec<_>>().join("\n");
        self.conn.execute(
            "INSERT INTO exports(memo_id, path, hash, audio_copy, files) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(memo_id) DO UPDATE SET path=excluded.path, hash=excluded.hash,
                 audio_copy=excluded.audio_copy, files=excluded.files",
            params![memo_id, rec.path, rec.hash, rec.audio_copy, files],
        )?;
        Ok(())
    }

    pub fn remove_export(&self, memo_id: &str) -> Result<()> {
        self.conn.execute("DELETE FROM exports WHERE memo_id=?1", params![memo_id])?;
        Ok(())
    }

    /// Every finished memo outside Trash, oldest first (for "export all").
    pub fn list_done(&self) -> Result<Vec<Memo>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {MEMO_COLS} FROM memos WHERE status='done' AND deleted_at IS NULL
               AND NOT (engine='typed' AND TRIM(COALESCE(transcript,''))=''
                        AND NOT EXISTS(SELECT 1 FROM attachments a
                                       WHERE a.memo_id = memos.id AND a.removed_at IS NULL))
             ORDER BY started_at"
        ))?;
        let rows = stmt.query_map([], memo_from_row)?.collect();
        rows
    }

    pub fn mark_recorded(&self, id: &str, duration_ms: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE memos SET status='recorded', duration_ms=?2 WHERE id=?1 AND status='recording'",
            params![id, duration_ms],
        )?;
        Ok(())
    }

    /// Too-short or Esc-cancelled recording: goes to Trash, never transcribed.
    pub fn cancel(&self, id: &str, now: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE memos SET status='cancelled', deleted_at=?2 WHERE id=?1",
            params![id, now],
        )?;
        Ok(())
    }

    /// Atomically claim the oldest waiting memo for transcription.
    pub fn claim_next_job(&self) -> Result<Option<Job>> {
        self.conn
            .query_row(
                "UPDATE memos SET status='transcribing', attempts=attempts+1
                 WHERE id = (SELECT id FROM memos WHERE status='recorded' AND deleted_at IS NULL
                             ORDER BY started_at LIMIT 1)
                 RETURNING id, audio_path, attempts",
                [],
                |r| Ok(Job { id: r.get(0)?, audio_path: r.get(1)?, attempts: r.get(2)? }),
            )
            .optional()
    }

    pub fn complete_job(&self, id: &str, text: &str, language: Option<&str>, engine: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE memos SET status='done', transcript=?2, transcript_raw=?2, transcript_search=?3,
                 language=?4, engine=?5, error=NULL
             WHERE id=?1",
            params![id, text, search::normalize(text), language, engine],
        )?;
        self.drop_vector(id)?;
        Ok(())
    }

    pub fn set_peaks(&self, id: &str, peaks: &[u8]) -> Result<()> {
        self.conn.execute("UPDATE memos SET peaks=?2 WHERE id=?1", params![id, peaks])?;
        Ok(())
    }

    /// Newest finished voice memo without waveform points: (id, audio_path).
    pub fn next_missing_peaks(&self) -> Result<Option<(String, String)>> {
        self.conn
            .query_row(
                "SELECT id, audio_path FROM memos
                 WHERE peaks IS NULL AND audio_path<>'' AND status='done' AND deleted_at IS NULL
                 ORDER BY started_at DESC LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
    }

    /// Failed attempt. Re-queued automatically until `MAX_AUTO_ATTEMPTS`, then left `failed`
    /// for a manual retry from the UI. Returns the resulting status.
    pub fn fail_job(&self, id: &str, error: &str) -> Result<Status> {
        let s: String = self.conn.query_row(
            "UPDATE memos SET error=?2,
                 status = CASE WHEN attempts < ?3 THEN 'recorded' ELSE 'failed' END
             WHERE id=?1 RETURNING status",
            params![id, error, MAX_AUTO_ATTEMPTS],
            |r| r.get(0),
        )?;
        Ok(Status::parse(&s))
    }

    pub fn retry(&self, id: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE memos SET status='recorded', attempts=0, error=NULL WHERE id=?1 AND status='failed'",
            params![id],
        )?;
        Ok(())
    }

    /// Queue a finished voice memo to be transcribed again (after a dictionary or model change).
    /// Returns false for typed notes and memos that are not finished.
    pub fn retranscribe(&self, id: &str) -> Result<bool> {
        let n = self.conn.execute(
            "UPDATE memos SET status='recorded', attempts=0, error=NULL
             WHERE id=?1 AND status IN ('done','failed') AND audio_path <> '' AND COALESCE(engine,'') <> 'typed'
               AND deleted_at IS NULL",
            params![id],
        )?;
        Ok(n == 1)
    }

    pub fn edit_transcript(&self, id: &str, text: &str, now: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE memos SET transcript=?2, transcript_search=?3, edited_at=?4 WHERE id=?1",
            params![id, text, search::normalize(text), now],
        )?;
        self.drop_vector(id)?;
        Ok(())
    }

    pub fn revert_transcript(&self, id: &str) -> Result<()> {
        let raw: Option<String> =
            self.conn.query_row("SELECT transcript_raw FROM memos WHERE id=?1", params![id], |r| r.get(0))?;
        let raw = raw.unwrap_or_default();
        self.conn.execute(
            "UPDATE memos SET transcript=?2, transcript_search=?3, edited_at=NULL WHERE id=?1",
            params![id, raw, search::normalize(&raw)],
        )?;
        self.drop_vector(id)?;
        Ok(())
    }

    /// Mark a memo as done at `now`, or open again. Marking it twice keeps the first date.
    pub fn set_completed(&self, id: &str, done: bool, now: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE memos SET completed_at = CASE WHEN ?2 THEN COALESCE(completed_at, ?3) END WHERE id=?1",
            params![id, done, now],
        )?;
        Ok(())
    }

    /// Memos marked as done in [from, to), whenever they were recorded, excluding Trash.
    pub fn count_completed(&self, from: i64, to: i64) -> Result<i64> {
        self.conn.query_row(
            "SELECT COUNT(*) FROM memos WHERE deleted_at IS NULL AND completed_at >= ?1 AND completed_at < ?2",
            params![from, to],
            |r| r.get(0),
        )
    }

    /// Transcribed memos recorded before `before` and not done yet, newest first.
    pub fn open_before(&self, before: i64, limit: i64) -> Result<Vec<Memo>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {MEMO_COLS} FROM memos
             WHERE deleted_at IS NULL AND completed_at IS NULL AND status = 'done'
               AND trim(coalesce(transcript, '')) <> '' AND started_at < ?1
             ORDER BY started_at DESC LIMIT ?2"
        ))?;
        let rows = stmt.query_map(params![before, limit], memo_from_row)?.collect();
        rows
    }

    pub fn soft_delete(&self, id: &str, now: i64) -> Result<()> {
        self.conn.execute("UPDATE memos SET deleted_at=?2 WHERE id=?1", params![id, now])?;
        Ok(())
    }

    /// Bring a memo back from Trash. A cancelled (Esc) recording is queued for transcription.
    pub fn restore(&self, id: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE memos SET deleted_at=NULL,
                 status = CASE WHEN status='cancelled' THEN 'recorded' ELSE status END,
                 attempts = CASE WHEN status='cancelled' THEN 0 ELSE attempts END
             WHERE id=?1",
            params![id],
        )?;
        Ok(())
    }

    /// Trash, newest deletion first.
    pub fn list_trash(&self, limit: i64) -> Result<Vec<Memo>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {MEMO_COLS} FROM memos WHERE deleted_at IS NOT NULL ORDER BY deleted_at DESC LIMIT ?1"
        ))?;
        let rows = stmt.query_map(params![limit], memo_from_row)?.collect();
        rows
    }

    /// Hand a claimed job back without counting the attempt (the failure was not the memo's
    /// fault, e.g. the model could not be loaded).
    pub fn release_job(&self, id: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE memos SET status='recorded', attempts=MAX(attempts-1, 0) WHERE id=?1 AND status='transcribing'",
            params![id],
        )?;
        Ok(())
    }

    /// Permanently remove trashed memos older than `cutoff`. Returns the files to delete: their
    /// audio, then their attachments.
    pub fn purge_trash(&self, cutoff: i64) -> Result<Vec<String>> {
        let tx = self.conn.unchecked_transaction()?;
        let attached: Vec<String> = tx
            .prepare(
                "SELECT a.path FROM attachments a JOIN memos m ON m.id = a.memo_id
                 WHERE m.deleted_at IS NOT NULL AND m.deleted_at < ?1",
            )?
            .query_map(params![cutoff], |r| r.get(0))?
            .collect::<Result<_>>()?;
        let mut paths: Vec<String> = tx
            .prepare("DELETE FROM memos WHERE deleted_at IS NOT NULL AND deleted_at < ?1 RETURNING audio_path")?
            .query_map(params![cutoff], |r| r.get(0))?
            .collect::<Result<_>>()?;
        tx.commit()?;
        paths.extend(attached);
        paths.retain(|p| !p.is_empty()); // typed notes have no audio
        Ok(paths)
    }

    /// Add a file to a memo. False (nothing added) if the memo is gone, in Trash or still recording.
    pub fn add_attachment(&self, a: &Attachment) -> Result<bool> {
        let n = self.conn.execute(
            "INSERT INTO attachments(id, memo_id, name, path, size, added_at)
             SELECT ?1, ?2, ?3, ?4, ?5, ?6
             WHERE EXISTS(SELECT 1 FROM memos WHERE id = ?2 AND deleted_at IS NULL AND status <> 'recording')",
            params![a.id, a.memo_id, a.name, a.path, a.size, a.added_at],
        )?;
        Ok(n == 1)
    }

    /// A memo's files, in the order they were added.
    pub fn attachments(&self, memo_id: &str) -> Result<Vec<Attachment>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, memo_id, name, path, size, added_at FROM attachments
             WHERE memo_id = ?1 AND removed_at IS NULL ORDER BY added_at, id",
        )?;
        let rows = stmt.query_map(params![memo_id], attachment_from_row)?.collect();
        rows
    }

    pub fn attachment(&self, id: &str) -> Result<Option<Attachment>> {
        self.conn
            .query_row(
                "SELECT id, memo_id, name, path, size, added_at FROM attachments WHERE id = ?1",
                params![id],
                attachment_from_row,
            )
            .optional()
    }

    /// Take a file off its memo at `now`, or put it back (None). False if it no longer exists.
    pub fn set_attachment_removed(&self, id: &str, now: Option<i64>) -> Result<bool> {
        Ok(self.conn.execute("UPDATE attachments SET removed_at = ?2 WHERE id = ?1", params![id, now])? == 1)
    }

    /// How many files each memo has (only memos that have any).
    pub fn attachment_counts(&self) -> Result<Vec<(String, i64)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT memo_id, COUNT(*) FROM attachments WHERE removed_at IS NULL GROUP BY memo_id")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect();
        rows
    }

    /// Drop a typed note with no text and no files. One that held a file taken off a moment ago
    /// stays too, so Undo still works. True if it was dropped.
    pub fn discard_if_empty(&self, id: &str) -> Result<bool> {
        let n = self.conn.execute(
            "DELETE FROM memos WHERE id = ?1 AND engine = 'typed'
               AND trim(coalesce(transcript, ''), char(32, 9, 10, 13)) = ''
               AND NOT EXISTS(SELECT 1 FROM attachments a WHERE a.memo_id = memos.id)",
            params![id],
        )?;
        Ok(n == 1)
    }

    /// Forget files taken off their memo before `cutoff`. Returns their paths to delete.
    pub fn purge_removed_attachments(&self, cutoff: i64) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare("DELETE FROM attachments WHERE removed_at < ?1 RETURNING path")?;
        let rows = stmt.query_map(params![cutoff], |r| r.get(0))?.collect();
        rows
    }

    pub fn get(&self, id: &str) -> Result<Option<Memo>> {
        self.conn
            .query_row(&format!("SELECT {MEMO_COLS} FROM memos WHERE id=?1"), params![id], memo_from_row)
            .optional()
    }

    /// Set (or move) a memo's reminder. Moving it makes it pending again.
    pub fn set_reminder(&self, memo_id: &str, due_at: i64, source: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO reminders(memo_id, due_at, text, source) VALUES (?1, ?2, '', ?3)
             ON CONFLICT(memo_id) DO UPDATE SET due_at=excluded.due_at, source=excluded.source, done_at=NULL",
            params![memo_id, due_at, source],
        )?;
        Ok(())
    }

    pub fn clear_reminder(&self, memo_id: &str) -> Result<()> {
        self.conn.execute("DELETE FROM reminders WHERE memo_id=?1", params![memo_id])?;
        Ok(())
    }

    pub fn reminder(&self, memo_id: &str) -> Result<Option<Reminder>> {
        self.conn
            .query_row(
                "SELECT memo_id, due_at, source, done_at FROM reminders WHERE memo_id=?1",
                params![memo_id],
                reminder_from_row,
            )
            .optional()
    }

    /// Every reminder of a memo that is not in Trash (for marking the library list).
    pub fn reminders(&self) -> Result<Vec<Reminder>> {
        let mut stmt = self.conn.prepare(
            "SELECT r.memo_id, r.due_at, r.source, r.done_at FROM reminders r
             JOIN memos m ON m.id = r.memo_id WHERE m.deleted_at IS NULL ORDER BY r.due_at",
        )?;
        let rows = stmt.query_map([], reminder_from_row)?.collect();
        rows
    }

    /// Pending reminders due at or before `now`, oldest first, with their memo.
    /// Reminders of memos in Trash or already done never fire.
    pub fn due_reminders(&self, now: i64) -> Result<Vec<(Reminder, Memo)>> {
        let cols = MEMO_COLS.split(", ").map(|c| format!("m.{c}")).collect::<Vec<_>>().join(", ");
        let mut stmt = self.conn.prepare(&format!(
            "SELECT r.memo_id, r.due_at, r.source, r.done_at, {cols} FROM reminders r
             JOIN memos m ON m.id = r.memo_id
             WHERE r.done_at IS NULL AND r.due_at <= ?1 AND m.deleted_at IS NULL
               AND m.completed_at IS NULL ORDER BY r.due_at"
        ))?;
        let rows = stmt
            .query_map(params![now], |r| {
                let rem = reminder_from_row(r)?;
                let memo = Memo {
                    id: r.get(4)?,
                    started_at: r.get(5)?,
                    duration_ms: r.get(6)?,
                    audio_path: r.get(7)?,
                    status: Status::parse(&r.get::<_, String>(8)?),
                    transcript: r.get(9)?,
                    transcript_raw: r.get(10)?,
                    language: r.get(11)?,
                    engine: r.get(12)?,
                    error: r.get(13)?,
                    attempts: r.get(14)?,
                    edited_at: r.get(15)?,
                    deleted_at: r.get(16)?,
                    peaks: r.get(17)?,
                    completed_at: r.get(18)?,
                };
                Ok((rem, memo))
            })?
            .collect();
        rows
    }

    pub fn mark_reminder_fired(&self, memo_id: &str, now: i64) -> Result<()> {
        self.conn.execute("UPDATE reminders SET done_at=?2 WHERE memo_id=?1", params![memo_id, now])?;
        Ok(())
    }

    pub fn context(&self, id: &str) -> Result<Option<Context>> {
        self.conn
            .query_row(
                "SELECT app_exe, window_title FROM memo_context WHERE memo_id=?1",
                params![id],
                |r| Ok(Context { app_exe: r.get(0)?, window_title: r.get(1)? }),
            )
            .optional()
    }

    /// Library list, newest first, excluding Trash. `app` keeps only memos recorded in that app
    /// (its exe name, compared without case); `done` keeps only done (true) or open (false) ones.
    pub fn list(&self, limit: i64, offset: i64, app: Option<&str>, done: Option<bool>) -> Result<Vec<Memo>> {
        let cols = MEMO_COLS.split(", ").map(|c| format!("m.{c}")).collect::<Vec<_>>().join(", ");
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {cols} FROM memos m LEFT JOIN memo_context c ON c.memo_id = m.id
             WHERE m.deleted_at IS NULL AND (?3 IS NULL OR c.app_exe = ?3 COLLATE NOCASE)
               AND (?4 IS NULL OR (m.completed_at IS NOT NULL) = ?4)
             ORDER BY m.started_at DESC LIMIT ?1 OFFSET ?2"
        ))?;
        let rows = stmt.query_map(params![limit, offset, app, done], memo_from_row)?.collect();
        rows
    }

    fn drop_vector(&self, id: &str) -> Result<()> {
        self.conn.execute("DELETE FROM memo_vectors WHERE memo_id=?1", params![id])?;
        Ok(())
    }

    /// Transcribed memos (not in Trash) that have no meaning-search vector for `model` yet,
    /// newest first: (id, transcript).
    pub fn missing_vectors(&self, model: &str, limit: i64) -> Result<Vec<(String, String)>> {
        let mut stmt = self.conn.prepare(
            "SELECT m.id, m.transcript FROM memos m
             LEFT JOIN memo_vectors v ON v.memo_id = m.id AND v.model = ?1
             WHERE v.memo_id IS NULL AND m.deleted_at IS NULL AND m.status = 'done'
               AND trim(coalesce(m.transcript, '')) <> ''
             ORDER BY m.started_at DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![model, limit], |r| Ok((r.get(0)?, r.get(1)?)))?.collect();
        rows
    }

    /// Stores the vector of `text`, but only while the memo's transcript is still `text`
    /// (an edit between reading and storing would otherwise leave a stale vector). True if stored.
    pub fn set_vector(&self, id: &str, model: &str, vec: &[f32], text: &str) -> Result<bool> {
        let bytes: Vec<u8> = vec.iter().flat_map(|x| x.to_le_bytes()).collect();
        let n = self.conn.execute(
            "INSERT INTO memo_vectors(memo_id, model, vec)
             SELECT ?1, ?2, ?3 WHERE EXISTS(SELECT 1 FROM memos WHERE id = ?1 AND transcript = ?4)
             ON CONFLICT(memo_id) DO UPDATE SET model=excluded.model, vec=excluded.vec",
            params![id, model, bytes, text],
        )?;
        Ok(n > 0)
    }

    /// Every stored vector for `model` of a memo not in Trash.
    pub fn vectors(&self, model: &str) -> Result<Vec<(String, Vec<f32>)>> {
        let mut stmt = self.conn.prepare(
            "SELECT v.memo_id, v.vec FROM memo_vectors v JOIN memos m ON m.id = v.memo_id
             WHERE v.model = ?1 AND m.deleted_at IS NULL",
        )?;
        let rows = stmt
            .query_map(params![model], |r| {
                let bytes: Vec<u8> = r.get(1)?;
                let vec = bytes.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
                Ok((r.get(0)?, vec))
            })?
            .collect();
        rows
    }

    /// (memos with a vector, memos that could have one) for `model`: indexing progress.
    pub fn vector_progress(&self, model: &str) -> Result<(i64, i64)> {
        self.conn
            .query_row(
                "SELECT
                   (SELECT count(*) FROM memo_vectors v JOIN memos m ON m.id = v.memo_id
                     WHERE v.model = ?1 AND m.deleted_at IS NULL),
                   (SELECT count(*) FROM memos WHERE deleted_at IS NULL AND status = 'done'
                     AND trim(coalesce(transcript, '')) <> '')",
                params![model],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
    }

    pub fn clear_vectors(&self) -> Result<()> {
        self.conn.execute("DELETE FROM memo_vectors", [])?;
        Ok(())
    }

    /// Memos recorded in [from, to), oldest first, excluding Trash (the weekly digest).
    pub fn in_range(&self, from: i64, to: i64) -> Result<Vec<Memo>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {MEMO_COLS} FROM memos WHERE deleted_at IS NULL AND started_at >= ?1 AND started_at < ?2
             ORDER BY started_at"
        ))?;
        let rows = stmt.query_map(params![from, to], memo_from_row)?.collect();
        rows
    }

    /// The transcribed memo recorded nearest to `target`, within `window` ms either side
    /// ("Remember this?"). Trash, memos without text and memos already done are skipped.
    pub fn nearest(&self, target: i64, window: i64) -> Result<Option<Memo>> {
        self.conn
            .query_row(
                &format!(
                    "SELECT {MEMO_COLS} FROM memos
                     WHERE deleted_at IS NULL AND completed_at IS NULL AND status = 'done'
                       AND trim(coalesce(transcript, '')) <> ''
                       AND started_at BETWEEN ?1 - ?2 AND ?1 + ?2
                     ORDER BY abs(started_at - ?1) LIMIT 1"
                ),
                params![target, window],
                memo_from_row,
            )
            .optional()
    }

    /// Every word must appear (as a word prefix) in the transcript, or anywhere in the app name
    /// or window title the memo was recorded in. Accents, case and final sigma are ignored.
    pub fn search(&self, query: &str, limit: i64, app: Option<&str>) -> Result<Vec<Memo>> {
        let terms = search::terms(query);
        if terms.is_empty() {
            return Ok(vec![]);
        }
        let cols = MEMO_COLS.split(", ").map(|c| format!("m.{c}")).collect::<Vec<_>>().join(", ");
        let mut sql = format!(
            "SELECT {cols} FROM memos m LEFT JOIN memo_context c ON c.memo_id = m.id
             WHERE m.deleted_at IS NULL AND (?1 IS NULL OR c.app_exe = ?1 COLLATE NOCASE)"
        );
        let mut args: Vec<rusqlite::types::Value> = vec![app.map(str::to_string).into(), limit.into()];
        for t in &terms {
            let n = args.len();
            sql.push_str(&format!(
                " AND (m.rowid IN (SELECT rowid FROM memos_fts WHERE memos_fts MATCH ?{}) \
                  OR COALESCE(c.context_search, '') LIKE ?{})",
                n + 1,
                n + 2
            ));
            args.push(format!("\"{t}\"*").into());
            args.push(format!("%{t}%").into());
        }
        sql.push_str(" ORDER BY m.started_at DESC LIMIT ?2");
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(args), memo_from_row)?.collect();
        rows
    }

    /// Context of every memo outside Trash, for the library list.
    pub fn contexts(&self) -> Result<Vec<(String, Context)>> {
        let mut stmt = self.conn.prepare(
            "SELECT c.memo_id, c.app_exe, c.window_title FROM memo_context c
             JOIN memos m ON m.id = c.memo_id WHERE m.deleted_at IS NULL",
        )?;
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, Context { app_exe: r.get(1)?, window_title: r.get(2)? })))?
            .collect();
        rows
    }

    /// Apps memos were recorded in (outside Trash), most used first, with their memo counts.
    /// `done` counts only open (false) or done (true) memos, like `list`.
    pub fn apps(&self, done: Option<bool>) -> Result<Vec<(String, i64)>> {
        let mut stmt = self.conn.prepare(
            "SELECT MIN(c.app_exe), COUNT(*) AS n FROM memo_context c JOIN memos m ON m.id = c.memo_id
             WHERE m.deleted_at IS NULL AND c.app_exe IS NOT NULL AND c.app_exe <> ''
               AND (?1 IS NULL OR (m.completed_at IS NOT NULL) = ?1)
             GROUP BY LOWER(c.app_exe) ORDER BY n DESC, LOWER(c.app_exe)",
        )?;
        let rows = stmt.query_map(params![done], |r| Ok((r.get(0)?, r.get(1)?)))?.collect();
        rows
    }

    /// Finished memos whose audio is still a WAV (to be compressed), oldest first.
    pub fn uncompressed(&self) -> Result<Vec<(String, String)>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, audio_path FROM memos WHERE status='done' AND LOWER(audio_path) LIKE '%.wav'
             ORDER BY started_at",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect();
        rows
    }

    /// Write a consistent copy of the whole database to `dest` (for backups), even while in use.
    pub fn snapshot(&self, dest: &Path) -> Result<()> {
        self.conn.execute("VACUUM INTO ?1", params![dest.to_string_lossy()])?;
        Ok(())
    }

    /// Memos outside Trash.
    pub fn count(&self) -> Result<i64> {
        self.conn.query_row("SELECT COUNT(*) FROM memos WHERE deleted_at IS NULL", [], |r| r.get(0))
    }

    /// Audio paths of memos already compressed (to clean up a WAV that could not be deleted).
    pub fn compressed_paths(&self) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare("SELECT audio_path FROM memos WHERE LOWER(audio_path) LIKE '%.ogg'")?;
        let rows = stmt.query_map([], |r| r.get(0))?.collect();
        rows
    }

    /// Point a memo at its new audio file (after compression). Only if it still has `old`.
    pub fn set_audio_path(&self, id: &str, old: &str, new: &str) -> Result<bool> {
        Ok(self.conn.execute("UPDATE memos SET audio_path=?3 WHERE id=?1 AND audio_path=?2", params![id, old, new])? == 1)
    }

    /// Memos waiting for or undergoing transcription.
    pub fn queue_len(&self) -> Result<i64> {
        self.conn.query_row(
            "SELECT COUNT(*) FROM memos WHERE status IN ('recorded','transcribing') AND deleted_at IS NULL",
            [],
            |r| r.get(0),
        )
    }

    /// Delete a memo row outright (accidental sub-second taps). Returns its audio path.
    pub fn discard(&self, id: &str) -> Result<Option<String>> {
        self.conn
            .query_row("DELETE FROM memos WHERE id=?1 RETURNING audio_path", params![id], |r| r.get(0))
            .optional()
    }

    /// Startup pass after a crash or kill.
    pub fn recover(&self) -> Result<Recovery> {
        let mut stmt = self.conn.prepare("SELECT id, audio_path FROM memos WHERE status='recording'")?;
        let unfinished = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<Vec<_>>>()?;
        // A memo left 'transcribing' means the process died mid-transcription. That attempt
        // counts, so a memo that crashes the app every time ends up 'failed' instead of
        // crashing every start.
        self.conn.execute(
            "UPDATE memos SET status='failed', error='Mnemo closed while transcribing this memo'
             WHERE status='transcribing' AND attempts >= ?1",
            params![MAX_AUTO_ATTEMPTS],
        )?;
        let requeued = self.conn.execute("UPDATE memos SET status='recorded' WHERE status='transcribing'", [])?;
        Ok(Recovery { unfinished_recordings: unfinished, requeued_transcriptions: requeued })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store_with(id: &str, at: i64) -> Store {
        let s = Store::open_in_memory().unwrap();
        s.create_memo(id, at, &format!("audio/{id}.wav"), None).unwrap();
        s
    }

    fn transcribed(s: &Store, id: &str, at: i64, text: &str) {
        s.create_memo(id, at, &format!("audio/{id}.wav"), None).unwrap();
        s.mark_recorded(id, 1000).unwrap();
        let job = s.claim_next_job().unwrap().unwrap();
        assert_eq!(job.id, id);
        s.complete_job(id, text, Some("el"), "test").unwrap();
    }

    #[test]
    fn memo_exists_as_recording_before_audio() {
        let s = store_with("a", 1);
        assert_eq!(s.get("a").unwrap().unwrap().status, Status::Recording);
        assert_eq!(s.claim_next_job().unwrap(), None, "recording memos are not jobs yet");
    }

    #[test]
    fn full_happy_path() {
        let s = store_with("a", 1);
        s.mark_recorded("a", 4200).unwrap();
        let job = s.claim_next_job().unwrap().unwrap();
        assert_eq!((job.id.as_str(), job.attempts), ("a", 1));
        assert_eq!(s.get("a").unwrap().unwrap().status, Status::Transcribing);
        assert_eq!(s.claim_next_job().unwrap(), None, "a job is claimed once");
        s.complete_job("a", "Μια ιδέα", Some("el"), "whisper").unwrap();
        let m = s.get("a").unwrap().unwrap();
        assert_eq!(m.status, Status::Done);
        assert_eq!(m.duration_ms, Some(4200));
        assert_eq!(m.transcript.as_deref(), Some("Μια ιδέα"));
        assert_eq!(m.transcript_raw.as_deref(), Some("Μια ιδέα"));
    }

    #[test]
    fn jobs_are_claimed_oldest_first() {
        let s = Store::open_in_memory().unwrap();
        for (id, at) in [("new", 30), ("old", 10), ("mid", 20)] {
            s.create_memo(id, at, "x.wav", None).unwrap();
            s.mark_recorded(id, 1).unwrap();
        }
        let order: Vec<_> = std::iter::from_fn(|| s.claim_next_job().unwrap()).map(|j| j.id).collect();
        assert_eq!(order, ["old", "mid", "new"]);
    }

    #[test]
    fn failures_requeue_then_stop_at_max_attempts() {
        let s = store_with("a", 1);
        s.mark_recorded("a", 1).unwrap();
        for _ in 1..MAX_AUTO_ATTEMPTS {
            s.claim_next_job().unwrap().unwrap();
            assert_eq!(s.fail_job("a", "cuda oom").unwrap(), Status::Recorded);
        }
        s.claim_next_job().unwrap().unwrap();
        assert_eq!(s.fail_job("a", "cuda oom").unwrap(), Status::Failed);
        assert_eq!(s.claim_next_job().unwrap(), None);
        let m = s.get("a").unwrap().unwrap();
        assert_eq!(m.error.as_deref(), Some("cuda oom"));
        s.retry("a").unwrap();
        assert_eq!(s.claim_next_job().unwrap().unwrap().attempts, 1);
    }

    #[test]
    fn recovery_finds_unfinished_and_requeues_interrupted() {
        let s = Store::open_in_memory().unwrap();
        s.create_memo("rec", 1, "rec.wav", None).unwrap();
        s.create_memo("tx", 2, "tx.wav", None).unwrap();
        s.mark_recorded("tx", 1).unwrap();
        s.claim_next_job().unwrap().unwrap(); // crash mid-transcription
        let r = s.recover().unwrap();
        assert_eq!(r.unfinished_recordings, vec![("rec".to_string(), "rec.wav".to_string())]);
        assert_eq!(r.requeued_transcriptions, 1);
        let job = s.claim_next_job().unwrap().unwrap();
        assert_eq!((job.id.as_str(), job.attempts), ("tx", 2), "a crash counts as an attempt");
    }

    #[test]
    fn reminders_set_move_fire_and_skip_trash() {
        let s = Store::open_in_memory().unwrap();
        s.create_memo("a", 1, "a.wav", None).unwrap();
        s.create_memo("b", 2, "b.wav", None).unwrap();
        s.set_reminder("a", 100, "auto").unwrap();
        s.set_reminder("b", 200, "manual").unwrap();
        assert!(s.due_reminders(99).unwrap().is_empty());
        let due = s.due_reminders(150).unwrap();
        assert_eq!(due.len(), 1);
        assert_eq!((due[0].0.memo_id.as_str(), due[0].1.id.as_str()), ("a", "a"));
        s.mark_reminder_fired("a", 150).unwrap();
        assert!(s.due_reminders(150).unwrap().is_empty(), "fires once");
        assert_eq!(s.reminder("a").unwrap().unwrap().fired_at, Some(150));
        s.set_reminder("a", 300, "manual").unwrap();
        let r = s.reminder("a").unwrap().unwrap();
        assert_eq!((r.due_at, r.source.as_str(), r.fired_at), (300, "manual", None), "moving re-arms it");
        s.soft_delete("b", 5).unwrap();
        assert!(s.due_reminders(1000).unwrap().iter().all(|(r, _)| r.memo_id != "b"), "Trash never fires");
        assert_eq!(s.reminders().unwrap().len(), 1);
        s.clear_reminder("a").unwrap();
        assert!(s.reminder("a").unwrap().is_none());
    }

    #[test]
    fn v3_migration_adds_reminder_source_on_an_old_database() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("m.db");
        {
            let s = Store::open(&path).unwrap();
            s.conn.execute_batch("DROP INDEX reminders_memo; DROP INDEX reminders_due; ALTER TABLE reminders DROP COLUMN source; PRAGMA user_version=2;").unwrap();
        }
        let s = Store::open(&path).unwrap();
        s.create_memo("a", 1, "a.wav", None).unwrap();
        s.set_reminder("a", 10, "manual").unwrap();
        assert_eq!(s.reminder("a").unwrap().unwrap().source, "manual");
        drop(s);
        Store::open(&path).unwrap(); // re-opening is harmless
    }

    #[test]
    fn memo_that_keeps_crashing_the_app_ends_up_failed() {
        let s = Store::open_in_memory().unwrap();
        s.create_memo("tx", 1, "tx.wav", None).unwrap();
        s.mark_recorded("tx", 1).unwrap();
        for _ in 0..MAX_AUTO_ATTEMPTS {
            s.claim_next_job().unwrap().unwrap(); // crash mid-transcription
            s.recover().unwrap();
        }
        assert!(s.claim_next_job().unwrap().is_none(), "no crash loop on the next start");
        let m = s.get("tx").unwrap().unwrap();
        assert_eq!(m.status, Status::Failed);
        assert!(m.error.unwrap().contains("closed while transcribing"));
        s.retry("tx").unwrap();
        assert!(s.claim_next_job().unwrap().is_some(), "manual retry still works");
    }

    #[test]
    fn vectors_are_stored_listed_and_dropped_when_text_changes() {
        let s = Store::open_in_memory().unwrap();
        transcribed(&s, "a", 1, "pricing for the client");
        transcribed(&s, "b", 2, "buy milk");
        transcribed(&s, "c", 3, "");
        let missing = |s: &Store| s.missing_vectors("m", 10).unwrap().into_iter().map(|r| r.0).collect::<Vec<_>>();
        assert_eq!(missing(&s), ["b", "a"]);
        assert!(!s.set_vector("a", "m", &[0.5, -1.0], "older text").unwrap(), "text changed meanwhile");
        assert!(s.set_vector("a", "m", &[0.5, -1.0], "pricing for the client").unwrap());
        assert_eq!(missing(&s), ["b"]);
        assert_eq!(s.vectors("m").unwrap(), vec![("a".to_string(), vec![0.5, -1.0])]);
        assert_eq!(s.vector_progress("m").unwrap(), (1, 2));
        assert!(s.vectors("other").unwrap().is_empty());
        s.edit_transcript("a", "new text", 5).unwrap();
        assert!(s.vectors("m").unwrap().is_empty(), "edited text needs a new vector");
        assert!(s.set_vector("a", "m", &[1.0], "new text").unwrap());
        s.soft_delete("a", 6).unwrap();
        assert!(s.vectors("m").unwrap().is_empty(), "Trash is never a search result");
    }

    #[test]
    fn range_and_nearest_skip_trash_and_empty() {
        let s = Store::open_in_memory().unwrap();
        transcribed(&s, "a", 1_000, "first");
        transcribed(&s, "b", 5_000, "second");
        transcribed(&s, "c", 9_000, "");
        transcribed(&s, "d", 6_000, "gone");
        s.soft_delete("d", 10).unwrap();
        let ids = |v: Vec<Memo>| v.into_iter().map(|m| m.id).collect::<Vec<_>>();
        assert_eq!(ids(s.in_range(0, 9_001).unwrap()), ["a", "b", "c"]);
        assert_eq!(ids(s.in_range(1_001, 9_000).unwrap()), ["b"]);
        assert_eq!(s.nearest(6_500, 2_000).unwrap().map(|m| m.id).as_deref(), Some("b"));
        assert_eq!(s.nearest(9_000, 100).unwrap(), None, "empty transcript is not resurfaced");
        assert_eq!(s.nearest(20_000, 100).unwrap(), None);
    }

    #[test]
    fn search_ignores_accents_case_and_final_sigma() {
        let s = Store::open_in_memory().unwrap();
        transcribed(&s, "a", 1, "Σκέψη για τις Ιδέες του project");
        transcribed(&s, "b", 2, "Buy milk");
        let ids = |q: &str| s.search(q, 10, None).unwrap().into_iter().map(|m| m.id).collect::<Vec<_>>();
        assert_eq!(ids("σκεψη"), ["a"]);
        assert_eq!(ids("ΙΔΕΕΣ"), ["a"]);
        assert_eq!(ids("ιδε"), ["a"], "prefix match");
        assert_eq!(ids("PROJECT σκέψη"), ["a"]);
        assert_eq!(ids("milk"), ["b"]);
        assert!(ids("nothing").is_empty());
        assert!(ids("\" OR *").is_empty(), "user input never breaks FTS syntax");
    }

    #[test]
    fn edit_updates_search_and_revert_restores_raw() {
        let s = Store::open_in_memory().unwrap();
        transcribed(&s, "a", 1, "Μίλκ");
        s.edit_transcript("a", "Γάλα", 99).unwrap();
        assert_eq!(s.search("γαλα", 10, None).unwrap().len(), 1);
        assert!(s.search("μιλκ", 10, None).unwrap().is_empty());
        let m = s.get("a").unwrap().unwrap();
        assert_eq!((m.transcript.as_deref(), m.transcript_raw.as_deref(), m.edited_at), (Some("Γάλα"), Some("Μίλκ"), Some(99)));
        s.revert_transcript("a").unwrap();
        assert_eq!(s.search("μιλκ", 10, None).unwrap().len(), 1);
        assert_eq!(s.get("a").unwrap().unwrap().edited_at, None);
    }

    #[test]
    fn trash_hides_restores_and_purges() {
        let s = Store::open_in_memory().unwrap();
        transcribed(&s, "a", 1, "keep me");
        s.soft_delete("a", 100).unwrap();
        assert!(s.list(10, 0, None, None).unwrap().is_empty());
        assert!(s.search("keep", 10, None).unwrap().is_empty());
        s.restore("a").unwrap();
        assert_eq!(s.list(10, 0, None, None).unwrap().len(), 1);
        s.soft_delete("a", 100).unwrap();
        assert!(s.purge_trash(100).unwrap().is_empty(), "not old enough");
        assert_eq!(s.purge_trash(101).unwrap(), ["audio/a.wav"]);
        assert_eq!(s.get("a").unwrap(), None);
    }

    #[test]
    fn cancelled_memo_is_never_transcribed() {
        let s = store_with("a", 1);
        s.cancel("a", 5).unwrap();
        s.mark_recorded("a", 1).unwrap(); // late stop event must not resurrect it
        assert_eq!(s.claim_next_job().unwrap(), None);
        assert_eq!(s.get("a").unwrap().unwrap().status, Status::Cancelled);
    }

    #[test]
    fn restoring_a_cancelled_memo_queues_it_and_trash_lists_it() {
        let s = store_with("a", 1);
        s.mark_recorded("a", 3000).unwrap();
        s.cancel("a", 5).unwrap();
        assert_eq!(s.list_trash(10).unwrap().len(), 1);
        s.restore("a").unwrap();
        assert!(s.list_trash(10).unwrap().is_empty());
        let job = s.claim_next_job().unwrap().unwrap();
        assert_eq!((job.id.as_str(), job.attempts), ("a", 1));
    }

    #[test]
    fn released_job_keeps_its_attempts() {
        let s = store_with("a", 1);
        s.mark_recorded("a", 1).unwrap();
        s.claim_next_job().unwrap().unwrap();
        s.release_job("a").unwrap();
        assert_eq!(s.claim_next_job().unwrap().unwrap().attempts, 1);
    }

    #[test]
    fn context_is_stored_with_memo() {
        let s = Store::open_in_memory().unwrap();
        let ctx = Context { app_exe: Some("Code.exe".into()), window_title: Some("main.rs - Mnemo".into()) };
        s.create_memo("a", 1, "a.wav", Some(&ctx)).unwrap();
        assert_eq!(s.context("a").unwrap(), Some(ctx));
    }

    #[test]
    fn list_is_newest_first() {
        let s = Store::open_in_memory().unwrap();
        for (id, at) in [("a", 1), ("c", 3), ("b", 2)] {
            s.create_memo(id, at, "x.wav", None).unwrap();
        }
        let ids: Vec<_> = s.list(10, 0, None, None).unwrap().into_iter().map(|m| m.id).collect();
        assert_eq!(ids, ["c", "b", "a"]);
    }

    #[test]
    fn typed_notes_are_done_searchable_and_counted() {
        let s = Store::open_in_memory().unwrap();
        s.create_text_memo("t", 100, "Αγορά γάλα").unwrap();
        let m = s.get("t").unwrap().unwrap();
        assert_eq!((m.status, m.audio_path.as_str(), m.engine.as_deref()), (Status::Done, "", Some("typed")));
        assert_eq!(s.search("γαλα", 10, None).unwrap().len(), 1);
        assert_eq!(s.claim_next_job().unwrap(), None);
        assert_eq!(s.count_since(100).unwrap(), 1);
        assert_eq!(s.count_since(101).unwrap(), 0);
    }

    #[test]
    fn export_records_round_trip_and_cascade() {
        let s = Store::open_in_memory().unwrap();
        transcribed(&s, "a", 1, "x");
        assert_eq!(s.export_record("a").unwrap(), None);
        let r = ExportRecord { path: "D:/v/a.md".into(), hash: "h1".into(), audio_copy: None, files: vec![] };
        s.set_export("a", &r).unwrap();
        let files = vec![("D:/v/my pic.png".to_string(), "ab".to_string()), ("D:/v/β.png".into(), "cd".into())];
        let r2 = ExportRecord { hash: "h2".into(), files, ..r };
        s.set_export("a", &r2).unwrap();
        assert_eq!(s.export_record("a").unwrap(), Some(r2));
        assert_eq!(s.list_done().unwrap().len(), 1);
        s.discard("a").unwrap();
        assert_eq!(s.export_record("a").unwrap(), None);
    }

    fn file(id: &str, memo: &str, at: i64) -> Attachment {
        Attachment {
            id: id.into(),
            memo_id: memo.into(),
            name: format!("{id}.png"),
            path: format!("attachments/{id}/{id}.png"),
            size: 7,
            added_at: at,
        }
    }

    #[test]
    fn attachments_are_listed_removed_and_put_back() {
        let s = Store::open_in_memory().unwrap();
        transcribed(&s, "a", 1, "x");
        assert!(s.add_attachment(&file("f2", "a", 20)).unwrap());
        assert!(s.add_attachment(&file("f1", "a", 10)).unwrap());
        assert_eq!(s.attachments("a").unwrap(), [file("f1", "a", 10), file("f2", "a", 20)]);
        assert_eq!(s.attachment_counts().unwrap(), [("a".to_string(), 2)]);
        assert!(s.set_attachment_removed("f1", Some(100)).unwrap());
        assert_eq!(s.attachments("a").unwrap().len(), 1);
        assert!(s.purge_removed_attachments(100).unwrap().is_empty(), "not old enough");
        assert!(s.set_attachment_removed("f1", None).unwrap());
        assert_eq!(s.attachments("a").unwrap().len(), 2);
        s.set_attachment_removed("f1", Some(100)).unwrap();
        assert_eq!(s.purge_removed_attachments(101).unwrap(), ["attachments/f1/f1.png"]);
        assert!(!s.set_attachment_removed("f1", None).unwrap(), "gone for good");
        assert_eq!(s.attachments("a").unwrap(), [file("f2", "a", 20)]);
    }

    #[test]
    fn a_memo_that_is_recording_trashed_or_missing_takes_no_attachment() {
        let s = store_with("a", 1);
        assert!(!s.add_attachment(&file("f", "a", 1)).unwrap(), "recording");
        s.mark_recorded("a", 1000).unwrap();
        assert!(s.add_attachment(&file("f", "a", 1)).unwrap());
        s.soft_delete("a", 5).unwrap();
        assert!(!s.add_attachment(&file("g", "a", 1)).unwrap(), "in Trash");
        assert!(!s.add_attachment(&file("g", "nope", 1)).unwrap());
    }

    #[test]
    fn only_a_typed_note_without_text_or_files_is_discarded() {
        let s = Store::open_in_memory().unwrap();
        transcribed(&s, "voice", 1, "");
        s.create_text_memo("text", 2, "x").unwrap();
        s.create_text_memo("empty", 3, " \n").unwrap();
        s.create_text_memo("pic", 4, "").unwrap();
        s.add_attachment(&file("f", "pic", 1)).unwrap();
        for id in ["voice", "text", "pic"] {
            assert!(!s.discard_if_empty(id).unwrap(), "{id}");
        }
        s.set_attachment_removed("f", Some(5)).unwrap();
        assert!(!s.discard_if_empty("pic").unwrap(), "Undo can still bring the file back");
        s.purge_removed_attachments(6).unwrap();
        assert!(s.discard_if_empty("pic").unwrap() && s.discard_if_empty("empty").unwrap());
        assert_eq!(s.count().unwrap(), 2);
    }

    #[test]
    fn attachments_go_and_come_back_with_their_memo() {
        let s = Store::open_in_memory().unwrap();
        transcribed(&s, "a", 1, "x");
        s.create_text_memo("t", 2, "").unwrap();
        s.add_attachment(&file("f", "a", 1)).unwrap();
        s.add_attachment(&file("g", "t", 1)).unwrap();
        assert_eq!(s.list_done().unwrap().len(), 2, "a typed note with only a file is exported");
        s.soft_delete("a", 100).unwrap();
        s.restore("a").unwrap();
        assert_eq!(s.attachments("a").unwrap().len(), 1);
        s.soft_delete("a", 100).unwrap();
        s.soft_delete("t", 100).unwrap();
        let mut purged = s.purge_trash(101).unwrap();
        purged.sort();
        assert_eq!(purged, ["attachments/f/f.png", "attachments/g/g.png", "audio/a.wav"]);
        assert_eq!(s.attachment("f").unwrap(), None);
    }

    #[test]
    fn v8_migration_keeps_memos_and_export_records() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("v7.db");
        {
            let s = Store::open(&p).unwrap();
            transcribed(&s, "a", 1, "x");
            let rec = ExportRecord { path: "p".into(), hash: "h".into(), audio_copy: None, files: vec![] };
            s.set_export("a", &rec).unwrap();
            s.conn
                .execute_batch("DROP TABLE attachments; ALTER TABLE exports DROP COLUMN files; PRAGMA user_version = 7;")
                .unwrap();
        }
        let s = Store::open(&p).unwrap();
        assert_eq!(s.export_record("a").unwrap().unwrap().hash, "h");
        assert!(s.add_attachment(&file("f", "a", 1)).unwrap());
    }

    #[test]
    fn version_1_database_is_migrated() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("v1.db");
        {
            let s = Store::open(&p).unwrap();
            transcribed(&s, "a", 1, "old memo");
            s.conn.execute_batch("DROP TABLE exports; PRAGMA user_version = 1;").unwrap();
        }
        let s = Store::open(&p).unwrap();
        assert_eq!(s.search("old", 10, None).unwrap().len(), 1);
        s.set_export("a", &ExportRecord { path: "p".into(), hash: "h".into(), audio_copy: None, files: vec![] }).unwrap();
        let v: i64 = s.conn.pragma_query_value(None, "user_version", |r| r.get(0)).unwrap();
        assert_eq!(v, SCHEMA_VERSION);
    }

    #[test]
    fn reopening_file_db_keeps_data() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("mnemo.db");
        {
            let s = Store::open(&p).unwrap();
            transcribed(&s, "a", 1, "persist");
        }
        let s = Store::open(&p).unwrap();
        assert_eq!(s.search("persist", 10, None).unwrap().len(), 1);
    }
    fn with_ctx(s: &Store, id: &str, at: i64, text: &str, app: &str, title: &str) {
        let ctx = Context { app_exe: Some(app.into()), window_title: Some(title.into()) };
        s.create_memo(id, at, &format!("audio/{id}.wav"), Some(&ctx)).unwrap();
        s.mark_recorded(id, 1000).unwrap();
        s.claim_next_job().unwrap().unwrap();
        s.complete_job(id, text, Some("el"), "test").unwrap();
    }

    #[test]
    fn search_matches_app_and_window_title() {
        let s = Store::open_in_memory().unwrap();
        with_ctx(&s, "a", 1, "Να δοκιμάσω αυτή τη συνταγή", "chrome.exe", "Μουσακάς - YouTube - Google Chrome");
        with_ctx(&s, "b", 2, "Fix the login bug", "Code.exe", "auth.rs - Mnemo - Visual Studio Code");
        transcribed(&s, "c", 3, "Plain memo with no context");
        let ids = |q: &str| s.search(q, 10, None).unwrap().into_iter().map(|m| m.id).collect::<Vec<_>>();
        assert_eq!(ids("youtube"), vec!["a"]);
        assert_eq!(ids("μουσακα"), vec!["a"], "window title folds accents too");
        assert_eq!(ids("chrome"), vec!["a"]);
        assert_eq!(ids("code"), vec!["b"]);
        assert!(ids("exe").is_empty(), ".exe is not part of the searchable app name");
        assert_eq!(ids("youtube συνταγη"), vec!["a"], "words can match title and transcript");
        assert!(ids("youtube bug").is_empty(), "every word must match");
        assert_eq!(ids("plain"), vec!["c"]);
    }

    #[test]
    fn filter_by_app() {
        let s = Store::open_in_memory().unwrap();
        with_ctx(&s, "a", 1, "one", "chrome.exe", "x");
        with_ctx(&s, "b", 2, "two", "Code.exe", "y");
        with_ctx(&s, "c", 3, "three", "Chrome.exe", "z");
        transcribed(&s, "d", 4, "four");
        let ids = |v: Vec<Memo>| v.into_iter().map(|m| m.id).collect::<Vec<_>>();
        assert_eq!(ids(s.list(10, 0, Some("chrome.exe"), None).unwrap()), vec!["c", "a"]);
        assert_eq!(ids(s.list(10, 0, None, None).unwrap()).len(), 4);
        assert_eq!(ids(s.search("t", 10, Some("CHROME.EXE")).unwrap()), vec!["c"]);
        let (chrome, code) = ("Chrome.exe".to_string(), "Code.exe".to_string());
        assert_eq!(s.apps(None).unwrap(), vec![(chrome.clone(), 2), (code.clone(), 1)]);
        assert_eq!(s.apps(Some(true)).unwrap(), vec![]);
        s.set_completed("c", true, 9).unwrap();
        assert_eq!(s.apps(Some(true)).unwrap(), vec![(chrome.clone(), 1)]);
        assert_eq!(s.apps(Some(false)).unwrap(), vec![("chrome.exe".to_string(), 1), (code, 1)]);
        assert_eq!(s.apps(None).unwrap().len(), 2);
        s.soft_delete("b", 9).unwrap();
        assert_eq!(s.apps(None).unwrap().len(), 1, "apps of trashed memos are not offered");
        assert_eq!(s.contexts().unwrap().len(), 2);
    }

    #[test]
    fn version_3_context_becomes_searchable() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("m.db");
        {
            let s = Store::open(&path).unwrap();
            with_ctx(&s, "a", 1, "text", "Obsidian.exe", "Ιδέες - Obsidian");
            // Simulate a v3 database: no searchable context yet.
            s.conn.execute_batch("UPDATE memo_context SET context_search=''; PRAGMA user_version=3;").unwrap();
            assert!(s.search("ιδεεσ", 10, None).unwrap().is_empty());
        }
        let s = Store::open(&path).unwrap();
        assert_eq!(s.search("ιδεεσ", 10, None).unwrap().len(), 1);
        assert_eq!(s.search("obsidian", 10, None).unwrap().len(), 1);
    }

    #[test]
    fn compressed_audio_path_is_swapped_once() {
        let s = Store::open_in_memory().unwrap();
        transcribed(&s, "a", 1, "done");
        s.create_memo("b", 2, "audio/b.wav", None).unwrap(); // still recording: not compressed
        assert_eq!(s.uncompressed().unwrap(), vec![("a".to_string(), "audio/a.wav".to_string())]);
        assert!(s.set_audio_path("a", "audio/a.wav", "audio/a.ogg").unwrap());
        assert!(!s.set_audio_path("a", "audio/a.wav", "audio/a.ogg").unwrap(), "stale swap does nothing");
        assert!(s.uncompressed().unwrap().is_empty());
        assert_eq!(s.get("a").unwrap().unwrap().audio_path, "audio/a.ogg");
    }

    #[test]
    fn retranscribe_requeues_finished_voice_memos_only() {
        let s = Store::open_in_memory().unwrap();
        transcribed(&s, "a", 1, "old text");
        assert!(s.retranscribe("a").unwrap());
        let job = s.claim_next_job().unwrap().unwrap();
        assert_eq!(job.id, "a");
        s.complete_job("a", "new text", Some("el"), "test").unwrap();
        assert_eq!(s.get("a").unwrap().unwrap().transcript.as_deref(), Some("new text"));
        s.create_memo("b", 2, "audio/b.wav", None).unwrap(); // still recording
        assert!(!s.retranscribe("b").unwrap());
        assert!(!s.retranscribe("nope").unwrap());
    }

    #[test]
    fn peaks_round_trip_and_missing_list() {
        let s = Store::open_in_memory().unwrap();
        transcribed(&s, "a", 1, "text");
        assert_eq!(s.get("a").unwrap().unwrap().peaks, None);
        assert_eq!(s.next_missing_peaks().unwrap().map(|(i, _)| i).as_deref(), Some("a"));
        s.set_peaks("a", &[1, 2, 255]).unwrap();
        assert_eq!(s.get("a").unwrap().unwrap().peaks, Some(vec![1, 2, 255]));
        assert_eq!(s.next_missing_peaks().unwrap(), None);
    }

    #[test]
    fn failed_backfill_is_not_retried() {
        let s = Store::open_in_memory().unwrap();
        transcribed(&s, "a", 1, "text");
        s.set_peaks("a", &[]).unwrap();
        assert_eq!(s.next_missing_peaks().unwrap(), None);
        assert_eq!(s.get("a").unwrap().unwrap().peaks, Some(vec![]));
    }

    #[test]
    fn done_mark_filters_the_list_and_keeps_its_first_date() {
        let s = Store::open_in_memory().unwrap();
        transcribed(&s, "a", 1_000, "call the bank");
        transcribed(&s, "b", 2_000, "fix the door");
        transcribed(&s, "c", 3_000, "");
        let ids = |v: Vec<Memo>| v.into_iter().map(|m| m.id).collect::<Vec<_>>();
        assert_eq!(ids(s.list(10, 0, None, Some(false)).unwrap()), ["c", "b", "a"], "every memo starts open");
        s.set_completed("a", true, 50).unwrap();
        s.set_completed("a", true, 90).unwrap();
        assert_eq!(s.get("a").unwrap().unwrap().completed_at, Some(50));
        assert_eq!(ids(s.list(10, 0, None, Some(true)).unwrap()), ["a"]);
        assert_eq!(ids(s.list(10, 0, None, Some(false)).unwrap()), ["c", "b"]);
        assert_eq!(s.list(10, 0, None, None).unwrap().len(), 3);
        assert_eq!(ids(s.search("bank", 10, None).unwrap()), ["a"], "search still finds done memos");
        assert_eq!(ids(s.open_before(3_001, 10).unwrap()), ["b"], "no done or empty memos");
        assert_eq!((s.count_completed(50, 51).unwrap(), s.count_completed(0, 50).unwrap()), (1, 0));
        // Transcribing again keeps the mark; undo clears it.
        s.retranscribe("a").unwrap();
        s.claim_next_job().unwrap();
        s.complete_job("a", "call the bank", None, "test").unwrap();
        assert_eq!(s.get("a").unwrap().unwrap().completed_at, Some(50));
        s.set_completed("a", false, 99).unwrap();
        assert_eq!(s.get("a").unwrap().unwrap().completed_at, None);
    }

    #[test]
    fn done_memos_are_not_resurfaced_or_reminded() {
        let s = Store::open_in_memory().unwrap();
        transcribed(&s, "a", 1_000, "call the bank");
        s.set_reminder("a", 5_000, "manual").unwrap();
        s.set_completed("a", true, 2_000).unwrap();
        assert!(s.due_reminders(6_000).unwrap().is_empty());
        assert_eq!(s.nearest(1_000, 100).unwrap(), None);
        s.set_completed("a", false, 3_000).unwrap();
        assert_eq!(s.due_reminders(6_000).unwrap()[0].1.completed_at, None);
        assert!(s.nearest(1_000, 100).unwrap().is_some());
    }

    #[test]
    fn v6_database_gains_done_mark() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("v6.db");
        {
            let s = Store::open(&p).unwrap();
            transcribed(&s, "a", 1, "old memo");
            s.conn.execute_batch("ALTER TABLE memos DROP COLUMN completed_at; PRAGMA user_version = 6;").unwrap();
        }
        let s = Store::open(&p).unwrap();
        let a = s.get("a").unwrap().unwrap();
        assert_eq!((a.transcript.as_deref(), a.completed_at), (Some("old memo"), None));
        s.set_completed("a", true, 7).unwrap();
        assert_eq!(s.get("a").unwrap().unwrap().completed_at, Some(7));
    }

    #[test]
    fn v4_database_gains_peaks_column() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("v4.db");
        {
            let s = Store::open(&p).unwrap();
            transcribed(&s, "a", 1, "old memo");
            s.conn.execute_batch("ALTER TABLE memos DROP COLUMN peaks; PRAGMA user_version = 4;").unwrap();
        }
        let s = Store::open(&p).unwrap();
        assert_eq!(s.get("a").unwrap().unwrap().peaks, None);
        s.set_peaks("a", &[9]).unwrap();
        assert_eq!(s.get("a").unwrap().unwrap().peaks, Some(vec![9]));
    }
}
