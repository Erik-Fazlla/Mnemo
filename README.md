# Mnemo

**Talk to your PC, find the thought later.** A free, private, offline voice inbox for Windows.

Press a hotkey in any app, say what's on your mind, let go. Mnemo saves the recording, turns it into text on
your own computer and files it in a searchable library with the time and the app you were in. Greek, English,
and both mixed in one sentence. No account, no cloud, no subscription.

<p align="center">
  <img src="docs/img/library.png" alt="Mnemo's library: memos with their waveforms, grouped by day, a Greek memo open in the waveform player" width="800">
</p>

**[Download for Windows](https://github.com/Erik-Fazlla/mnemo/releases/latest)** · [Website](https://erik-fazlla.github.io/Mnemo/)

## What it does

- **One hotkey, from anywhere.** Hold it while you talk, or tap to start and tap to stop. A key combination
  or a mouse button (middle, back, forward).
- **Dictation into any app.** A second hotkey (`Ctrl+Shift+Space`) types what you say straight into the app
  you're in: a chat, an email, your code editor. Your clipboard is put back afterwards. Optionally keeps
  each dictation as a memo too.
- **Never loses a thought.** The audio is saved before anything else, so a memo survives a crash or a failed
  transcription.
- **Search that understands Greek.** Ignores accents and case (`σκεψη` finds `Σκέψη`), and also finds memos by
  the app or window you were in ("that thing I said while on YouTube").
- **Search by meaning (optional).** A small extra download (about 150 MB) lets "pricing" find «πόσα να χρεώσω»
  and "how much should I charge", in Greek, English or both. Runs on your PC; without it, search works as before.
- **Mark it done.** Click the circle on a memo when you've done what it says. Filter the list by Open or Done;
  done memos stay searchable, and Mnemo stops bringing them up.
- **Attach screenshots and files.** Paste a screenshot with `Ctrl+V`, drop files on the window or click Attach.
  Screenshots you take while recording a memo are added to it automatically.
  Mnemo keeps its own copy with the memo, in the backup and, for pictures, in the exported note.
- **Look back.** A week summary (memos per day, main topics, reminders, what you got done and what is still
  open), an optional Sunday notification, and "Remember this?" with a memo from about a week, a month and a
  year ago.
- **Reminders by voice.** "Remind me tomorrow at 9 to call Nikos" or «θύμισέ μου την Παρασκευή στις 5 να
  πληρώσω το νοίκι» and you get a Windows notification. Also "in 20 minutes", "tonight", «μεθαύριο το πρωί»…
- **Dictionary.** Teach it names and made-up words (*Obsidian*, *Tauri*) and fix what it keeps mishearing.
- **Works with quiet microphones.** Recordings are levelled automatically; Settings has a mic picker, a boost
  slider and a live level test.
- **Obsidian / Markdown export.** One note per memo, kept in sync. Notes you edit in Obsidian are never
  overwritten.
- **Small and safe.** Recordings are kept as Opus (about 0.2 MB a minute). One-click backup and restore.
  Typed notes (`Ctrl+N`) for when you can't talk. Updates itself, signed.

<p align="center">
  <img src="docs/img/reminder-dark.png" alt="A memo with a spoken reminder for tomorrow at 09:00, its waveform player and the Same day strip" width="49%">
  <img src="docs/img/dictionary.png" alt="Settings, Dictionary tab: Obsidian and Tauri, with what Mnemo wrote instead" width="49%">
</p>

<p align="center">
  <img src="docs/img/library-light.png" alt="Light mode" width="800">
</p>

## Install

1. Download from [Releases](https://github.com/Erik-Fazlla/mnemo/releases/latest):
   - `Mnemo_x.y.z_x64-setup.exe` if your PC has an **NVIDIA** graphics card (fast: a 10-second memo in about 2 s).
   - `Mnemo_x.y.z_x64-cpu-setup.exe` for **any other PC** (works on the processor; slower, about as long as the
     memo itself).
2. Run it. Windows may show **"Windows protected your PC"**, because Mnemo is a free project without a paid
   code-signing certificate. Click **More info → Run anyway**. The source is all here if you want to check.
3. On first start Mnemo downloads its speech model (874 MB, once). After that it never needs the internet,
   except to check for updates (can be turned off).
4. Press `Ctrl+Alt+Space` (or the hotkey shown in the app) and talk.

Needs Windows 10 or 11, 64-bit, about 2 GB free disk space and 4 GB of RAM.

## Questions

**Does anything leave my PC?** No. Speech recognition runs locally ([whisper.cpp](https://github.com/ggml-org/whisper.cpp)
with OpenAI's Whisper large-v3-turbo model). The only network traffic is the one-time model download from
Hugging Face and the update check against GitHub.

**Where are my memos?** In `%APPDATA%\com.erikfazlla.mnemo` (database, recordings, attached files, settings). Settings → Open
data folder. Backups are a single .zip.

**It got a word wrong.** Add it to Settings → Dictionary, with what Mnemo wrote instead, then click
*Transcribe again* on the memo. If many words are wrong, run Settings → Microphone → Test microphone: a very
quiet mic is the most common cause.

**Which languages?** Greek and English, detected automatically per memo. Settings can force one of them.

**How do I uninstall?** Windows Settings → Apps → Mnemo. Your memos stay in the data folder until you delete it.

## Stack

Tauri 2 · Rust · React + TypeScript · SQLite + FTS5 · whisper.cpp (Whisper large-v3-turbo, CUDA).

## Repository

| Path | What |
|---|---|
| `crates/mnemo-core` | Core logic: hotkey state machine, WAV writer/repair, resampler, SQLite store, search, loop guard |
| `src-tauri` | Desktop app: recorder, hotkey, tray, overlay, transcription worker, model download |
| `ui` | React UI: library window and recording overlay |
| `docs/specs/` | Design spec |
| `docs/spike-results-*.md` | Speech-to-text engine comparison |
| `docs/accuracy-*.md` | Accuracy checks on real recordings (`cargo run --release --features cuda --example accuracy`) |
| `spike/` | Throwaway Python benchmark: Whisper vs Parakeet on Greek/English audio |

## Development

Requirements: Rust (MSVC), Visual Studio 2022 Build Tools (C++ workload, includes CMake), Node 20+,
libclang (for `whisper-rs` bindings), for GPU builds the CUDA Toolkit 12.x, and for CPU builds the
VS "C++ Clang tools for Windows" component (whisper.cpp built with MSVC is ~10x slower).
Point cargo at them in a git-ignored `.cargo/config.toml`:

```toml
[env]
CMAKE = "C:\\Program Files (x86)\\Microsoft Visual Studio\\2022\\BuildTools\\Common7\\IDE\\CommonExtensions\\Microsoft\\CMake\\CMake\\bin\\cmake.exe"
LIBCLANG_PATH = "<folder containing libclang.dll>"   # e.g. from `pip install libclang`
CUDA_PATH = "C:\\Program Files\\NVIDIA GPU Computing Toolkit\\CUDA\\v12.9"
CUDAARCHS = "75"                                      # your GPU's compute capability
```

```powershell
npm install
cargo test --workspace          # Rust unit tests
npm test                        # UI unit tests
npm run dev                     # UI in a browser with a mocked backend
npm run tauri dev -- --features cuda      # run the app (drop --features cuda for CPU-only)
npm run build:gpu               # NVIDIA installer in target/release/bundle/nsis
npm run build:cpu               # CPU-only installer (clang-cl via scripts/cpu-env.cmd) in target-cpu/release/bundle/nsis
```

### Releasing

Updates are signed with the updater key in `%USERPROFILE%\.tauri\mnemo-updater.key` (never committed;
the public key is in `tauri.conf.json`). Losing it means installed copies can no longer update.

```powershell
$env:TAURI_SIGNING_PRIVATE_KEY = Get-Content -Raw "$env:USERPROFILE\.tauri\mnemo-updater.key"
$env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = ""
npm run build:gpu; npm run build:cpu
node scripts/release.mjs "What changed"     # -> release/<version>/ with latest.json + latest-cpu.json
gh release create v<version> release/<version>/*
```

The GPU build updates from `latest.json`, the CPU build from `latest-cpu.json`.

Unattended end-to-end check: `MNEMO_SELFTEST=1` records ~4 s from the microphone, waits for the
transcript and writes `selftest.json` to the data folder; add `MNEMO_SELFTEST_WAV=<16 kHz mono wav>` to
transcribe a file instead. `MNEMO_SELFTEST_UPDATE=1` instead checks GitHub for a newer version and
downloads it, which verifies its signature. `MNEMO_SELFTEST_ATTACH=1` instead pastes a picture and attaches
a file in the real window. Self-test runs may run beside an open Mnemo.

Data lives in `%APPDATA%\com.erikfazlla.mnemo` (database, audio, attachments, model, settings, log).

## License

All rights reserved — see [LICENSE](LICENSE).
