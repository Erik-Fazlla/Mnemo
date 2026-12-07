# Mnemo

A free, private, offline **thought inbox** for Windows.

Press a global hotkey from any app, speak, and Mnemo saves the audio first, transcribes it locally on your
GPU (Greek and English, including both mixed), and files it in a searchable library with the date and time.
No account, no cloud, no subscription.

> Status: early development. The core library (storage, crash recovery, search, hotkey logic) is built and
> tested; the desktop app is next.

## How it will work

- **Hold** the hotkey to record while held, or **tap** it to start and tap again to stop.
- A small overlay and a red tray icon show it is recording.
- Audio is written to disk before anything else, so a thought survives a failed transcription or a crash.
- Library: list by day, playback, edit the text (the original transcript is kept), delete to Trash, and
  search that ignores accents and case (`σκεψη` finds `Σκέψη`).
- Runs quietly in the tray and can start with Windows.

## Stack

Tauri 2 · Rust · React + TypeScript · SQLite + FTS5 · whisper.cpp (Whisper large-v3-turbo, CUDA).

## Repository

| Path | What |
|---|---|
| `crates/mnemo-core` | Core logic: hotkey state machine, WAV writer/repair, SQLite store, search normalization |
| `docs/specs/` | Design spec |
| `docs/spike-results-*.md` | Speech-to-text engine comparison |
| `spike/` | Throwaway Python benchmark: Whisper vs Parakeet on Greek/English audio |

## Development

```powershell
cargo test
```

## License

MIT — see [LICENSE](LICENSE).
