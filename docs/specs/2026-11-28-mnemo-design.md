# Mnemo — Design Spec (v1)

_Date: 2026-11-28 · Status: draft, pending speech-spike result_

## 1. Goal

A free, private, offline "thought inbox" for Windows. Press a global hotkey from any app, speak, and the
thought is saved as audio first, then transcribed locally, then listed in a searchable library.

Non-goals for v1: cloud sync, mobile, pasting text at the cursor (that is what dictation apps do).

## 2. Target machine

- Windows 11, NVIDIA RTX 2060 SUPER (8 GB VRAM, Turing, CUDA compute 7.5), driver 610.88.
- 8 GB VRAM fits Whisper large-v3-turbo (~1.6 GB fp16) or Parakeet TDT 0.6B v3 with room to spare.

## 3. Stack

| Layer | Choice |
|---|---|
| Shell | Tauri 2 |
| Core | Rust |
| UI | React + TypeScript (Vite) |
| Audio capture | `cpal` → streaming WAV writer (`hound`) |
| Speech-to-text | `Transcriber` trait; first engine chosen by spike (§9): whisper.cpp via `whisper-rs` (CUDA) **or** Parakeet TDT 0.6B v3 via ONNX Runtime |
| Storage | SQLite (`rusqlite`, bundled) + FTS5 |
| Plugins | `tauri-plugin-global-shortcut`, `tauri-plugin-autostart`, `tauri-plugin-single-instance`, tray API |

Rejected: Electron (idle RAM in tray), C#/WPF (Windows-only UI stack Erik doesn't use), Python (packaging,
background reliability).

## 4. Hotkey behaviour

One configurable hotkey (default `Ctrl+Alt+Space`, rebindable in Settings).

| Gesture | Result |
|---|---|
| Key down, held ≥ 350 ms, released | **Hold-to-talk**: recording starts on key down, stops on release |
| Key down + released < 350 ms (tap) while idle | **Toggle on**: recording starts and keeps going |
| Tap while toggled recording | **Toggle off**: stops |
| `Esc` while recording (overlay focused-free hotkey) | Cancel: audio kept in Trash for 7 days, not transcribed |

Recording starts on key **down** in both modes so the first word is never clipped; the hold/tap decision only
decides when it stops. Recordings shorter than 0.5 s are discarded (accidental taps). Hold state machine is a
pure function with unit tests.

## 5. Recording indicator

- Overlay: small always-on-top, click-through, non-focus-stealing pill near the bottom-centre of the active
  monitor: red dot, elapsed time, live input level, mode label (Hold / Toggle).
- Tray icon switches to a red variant while recording; amber while transcribing.
- Optional start/stop chime (Settings, default on).

## 6. Data safety pipeline

The rule: **audio hits disk before anything else can fail.**

```
key down   → INSERT memo (status=recording, started_at, context)   ← row exists before audio
           → open audio/YYYY/MM/<id>.wav, write PCM chunks every ~250 ms, flush
stop       → finalize WAV header, fsync → status=recorded, duration
           → enqueue transcription job
worker     → status=transcribing → write transcript → status=done
on error   → status=failed, error text, attempts++  (retry from UI; auto-retry ×2 with backoff)
startup    → rows in recording: repair WAV header from file size → recorded
           → rows in transcribing: back to recorded, re-queue
```

- Format: 16 kHz mono 16-bit PCM WAV (~1.9 MB/min). Opus compression is a later option.
- Location: `%APPDATA%\Mnemo\` → `mnemo.db`, `audio\`, `models\`, `logs\`.
- SQLite in WAL mode. One transcription worker thread, in-process, fed from the DB (the DB is the queue,
  so nothing lives only in memory).
- Model is loaded lazily and kept warm for 10 min after the last job, then unloaded to free VRAM.

## 7. Data model

```sql
memos(
  id TEXT PRIMARY KEY,            -- ULID (time-sortable)
  started_at INTEGER NOT NULL,    -- unix ms, local tz shown in UI
  duration_ms INTEGER,
  audio_path TEXT NOT NULL,
  status TEXT NOT NULL,           -- recording|recorded|transcribing|done|failed|cancelled
  transcript TEXT,                -- user-editable
  transcript_raw TEXT,            -- engine output, never edited
  transcript_search TEXT,         -- normalized copy for FTS (§8)
  language TEXT,                  -- detected, e.g. el / en / mixed
  engine TEXT,                    -- e.g. whisper-large-v3-turbo
  error TEXT, attempts INTEGER DEFAULT 0,
  edited_at INTEGER, deleted_at INTEGER   -- soft delete → Trash, purge after 30 days
);
memo_context(memo_id, app_exe, window_title, captured_at);   -- captured in v1, shown in v2
tags(id, name, kind);  memo_tags(memo_id, tag_id, source);   -- v2
reminders(id, memo_id, due_at, text, done_at);                -- v2
memo_links(a_id, b_id, score, source);                        -- v2
schema_version(version);
```

**Context is captured from v1** (foreground window title + exe via `GetForegroundWindow` at key down) even
though the UI only shows it later: context that is not recorded now is lost forever for those memos.
Settings toggle to turn it off.

## 8. Search (Greek + English)

FTS5 over `transcript_search`, a normalized copy maintained on every write:
lowercase → Unicode NFD → strip combining marks (tonos, dialytika) → `ς`→`σ` → NFC.
The query goes through the same function, so `σκεψη` matches `Σκέψη`. Prefix search on (`idea*`).
Snippets/highlights are mapped back onto the original `transcript` for display.

## 9. Speech-to-text and the Greek/English risk

Whisper decides language per 30 s window, so mid-sentence Greek↔English switching can come out translated
or transliterated. Mitigations:

1. **Spike first** (`spike/`): Erik records ~10 real memos (Greek, English, mixed). Compare on his GPU:
   - Whisper large-v3-turbo (auto language; and with a mixed el/en initial prompt)
   - Parakeet TDT 0.6B v3 (lists Greek `el` and English among its 25 languages, auto language detection)
   Metrics: word accuracy by eye/WER against Erik's own reference text, real-time factor, VRAM.
2. `Transcriber` trait: `transcribe(path, hints) -> Transcript { text, segments, language }`, so engines
   can be swapped or offered as a Settings choice.
3. Optional user "vocabulary" list (names, English tech terms) fed as the initial prompt.

Decision rule: pick the engine with the fewest meaning-changing errors on the mixed recordings; speed is a
tie-breaker unless one is slower than ~0.3× real time.

**Round 1 result (public data, see `docs/spike-results-2026-11-28.md`):** Whisper large-v3-turbo leads
(Greek WER 11.6% vs Parakeet 31.1%); v1 engine = whisper.cpp via `whisper-rs` (CUDA), language Auto by
default with an Auto / Greek / English setting. Hallucination guards: VAD, no conditioning on previous
text, repeated-n-gram detection → retry or flag. Mixed-language accuracy still unverified until round 2
with Erik's recordings.

**Model delivery:** not bundled. First run shows a one-time download (~0.6–1.6 GB) with progress and SHA-256
check into `models\`. After that, fully offline. Smaller fallback model selectable in Settings.

## 10. Main window

- Left: list grouped by day (Today, Yesterday, dates). Row: time, duration, status chip, 2-line preview.
- Top: search box (Ctrl+K / Ctrl+F), live results with highlighted matches.
- Right: detail — audio player (play/pause, scrub, 1×/1.5×/2×), editable transcript (autosave, "revert to
  original" from `transcript_raw`), metadata, Retry on failed, Delete (to Trash).
- Light/dark follows Windows. Greek-capable font stack (Segoe UI Variable covers Greek).
- Closing the window hides to tray; Quit from the tray menu.

## 11. Tray and startup

Tray menu: Start/Stop recording, Open Mnemo, Pause hotkey, Settings, Quit.
Start with Windows (autostart plugin, launches hidden). Single instance enforced.

## 12. Extension points (v2+, not built now)

- **Post-transcription processors**: ordered list of `Processor` steps that read a memo and write
  annotations (tags, reminders, links) with `source` recorded. v1 ships the pipeline with zero processors.
- Auto-tag Idea/Task/Question, reminder detection ("remind me Friday"), digests and related-memo links run
  on a local LLM (Ollama or llama.cpp) so the app stays offline.
- Markdown export: one `.md` per memo with YAML front matter (date, duration, tags, context) and a link to
  the audio; target folder pickable (e.g. an Obsidian vault).

## 13. Testing

- Rust unit tests: hotkey state machine, WAV header repair, recovery pass, search normalization (Greek
  cases), status transitions.
- Integration: fake `Transcriber` to test the queue end-to-end without a GPU.
- Manual checklist: kill the process mid-recording and mid-transcription → nothing lost after restart.

## 14. Build order

1. Speech spike → engine decision (this doc's §9).
2. Rust core: storage, recorder, pipeline, recovery (TDD).
3. Hotkey + overlay + tray + autostart.
4. Library UI.
5. Installer (NSIS/MSI via Tauri bundler), GitHub repo on Erik-Fazlla (public → MIT, no-reply email).

## 14b. As built (v0.1, 2026-12-07)

- Data folder is Tauri's app data dir: `%APPDATA%\com.erikfazlla.mnemo\` (not `%APPDATA%\Mnemo`).
- Default model: Whisper large-v3-turbo **q8_0** (874 MB); q5_0 and full precision selectable.
- GPU build (`--features cuda`, CUDA 12.9, compute 7.5): 9.2 s Greek clip transcribed in 1.7 s.
- Default hotkey `Ctrl+Alt+Space`; if another app holds it, Mnemo falls back to the first free of
  `Ctrl+Shift+Space`, `Ctrl+Alt+M`, `Ctrl+Alt+N`, `Ctrl+Shift+F12` and tells the user.
- Silence detection uses the loudest 100 ms window, not the whole-clip average.
- Trash view restores deleted and Esc-cancelled memos (cancelled ones get transcribed on restore).
- v0.2: Markdown export (hash-guarded, never overwrites user edits), typed notes, chime, tray
  "today" count, Delete / Ctrl+Z / Ctrl+N, CPU build script.
- CPU speed (i5-9400F, 9.2 s Greek clip): MSVC build 308 s → clang-cl 130 s → + no separate
  full-size language-detection pass 24 s → + encoder context sized to the clip (`audio_ctx`) **11 s**.
  CPU path: greedy decoding; transcribe in the last-used language, detect el vs en on the same
  reduced-context state, re-run only if it differs (English 7.9 s clip: 15 s). Clips over 28 s use
  the full context. Small accuracy cost from `audio_ctx` (one inserted word on the test clip).
- Export rules: a note whose file no longer matches what Mnemo wrote (edited, renamed, moved or deleted
  in the vault) is the user's; Mnemo never rewrites, resurrects or deletes it, nor the audio it embeds.
  Changing the export folder or turning audio copies off leaves the old files where they are (by design:
  Mnemo never deletes vault files it is no longer tracking).

## 15. Open items

- Rust toolchain + MSVC C++ Build Tools are not installed yet (needed from step 2).
- CUDA Toolkit needed only if the whisper.cpp engine wins; Parakeet/ONNX can use the CUDA execution
  provider runtime libraries instead.
