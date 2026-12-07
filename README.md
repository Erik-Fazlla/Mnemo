# Mnemo

A free, private, offline **thought inbox** for Windows.

Press a global hotkey from any app, speak, and Mnemo saves the audio first, transcribes it locally on your
GPU (Greek and English, including both mixed), and files it in a searchable library with the date and time.
No account, no cloud, no subscription.

> Status: v0.2. Works end to end on an NVIDIA GPU (self-tested); not yet used day-to-day with a real microphone by its author.

## How it works

- **Hold** the hotkey to record while held, or **tap** it to start and tap again to stop.
- A small overlay and a red tray icon show it is recording.
- Audio is written to disk before anything else, so a thought survives a failed transcription or a crash.
- Library: list by day, playback, edit the text (the original transcript is kept), delete to Trash, and
  search that ignores accents and case (`σκεψη` finds `Σκέψη`).
- Typed notes too (`Ctrl+N`), for when you can't talk.
- **Export to Obsidian / Markdown:** one note per memo (date, length, the app you were in, transcript,
  audio link or embedded copy), kept in sync automatically. Notes you edit in Obsidian are never
  overwritten or deleted.
- Short start/stop sound, a "today" count in the tray tooltip, `Delete` / `Ctrl+Z` in the list.
- Runs quietly in the tray and can start with Windows.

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

Unattended end-to-end check: `MNEMO_SELFTEST=1` records ~4 s from the microphone, waits for the
transcript and writes `selftest.json` to the data folder; add `MNEMO_SELFTEST_WAV=<16 kHz mono wav>` to
transcribe a file instead.

Data lives in `%APPDATA%\com.erikfazlla.mnemo` (database, audio, model, settings, log).

## License

MIT — see [LICENSE](LICENSE).
