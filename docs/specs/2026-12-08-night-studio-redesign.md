# Night studio redesign (v0.5.0)

Status: approved by Erik, 2026-12-08. Design level: Expressive.

## Why

The current look is plain and generic, the memo pane is mostly empty, and small details (spacing, icons,
states, motion) feel unfinished. Mnemo is a voice tool, so the new look is built on one motif that comes
from the product itself: **the waveform**. It appears in the recording overlay, every list row, the player,
the microphone test and the landing page.

Scope: main window, recording overlay, Settings dialog, landing page (+ README screenshots).
Not in scope: new features, changed wording (except the new hints named below), changed shortcuts, any
change to data on disk other than one new column for waveform points.

## 1. Visual system

Tokens live in one place (`ui/src/theme.css`), used by the main window, overlay and landing page.

| Token | Dark (default) | Light |
|---|---|---|
| `--bg` canvas | `#0f0e17` | `#f6f5fc` |
| `--sidebar` | `#141222` | `#efedf9` |
| `--card` | `#1a1730` | `#ffffff` |
| `--card-raised` (selected) | `#221d3d` | `#ebe7fe` |
| `--line` | `#2e2850` | `#e2def2` |
| `--text` | `#e8e6f3` | `#1b1830` |
| `--muted` | `#a49dcc` | `#5f5980` |
| `--faint` | `#77729a` | `#8a85a6` |
| `--accent` | `#8b7cf6` | `#5b4bd6` |
| `--accent-dim` (unplayed bars) | `#5a4fa8` | `#c4bcf5` |
| `--glow` | `rgba(139,124,246,.28)` | `rgba(91,75,214,.18)` |
| `--rec` | `#ff5a52` | `#e53935` |
| `--amber` (reminders, quiet mic) | `#f0b45a` / text `#f6c983` | `#b7791f` / text `#8a5a12` |
| `--amber-soft` | `#3a2f1d` | `#fdf3e1` |
| `--danger-soft` | `#3a2124` | `#fdecec` |
| `--mark` (search hits) | `#5b4f12` | `#fff1a8` |

- Light or dark follows Windows (`prefers-color-scheme`), as now.
- **Type: Commissioner** (variable, SIL OFL, full Greek), bundled as a local `woff2` in `ui/public/fonts/`
  with the licence file. Weights used: 400, 500, 650. Fallback: Segoe UI Variable. Times and lengths use
  `font-variant-numeric: tabular-nums`.
- Sizes: body 14px, transcript 16.5px / 1.65, memo time 28px / 650, section labels 11px uppercase tracking.
- Radii: cards 12px, controls 8px, chips full pill.
- Depth: layered surfaces plus `--glow` on the selected row, the playing waveform and the active overlay only.
  No other drop shadows except dialogs (one soft shadow).
- Motion: 120–200ms ease-out. Selected row slides in, waveform fills while playing, new memos fade in, overlay
  scales in and pulses with voice. All motion off under `prefers-reduced-motion: reduce`.
- Icons: Tabler outline icons via `@tabler/icons-react` (tree-shaken, bundled; no CDN). Replace the hand-drawn
  SVGs and text-only actions.

## 2. Waveform data

- New core function `peaks(samples: &[f32], n: usize) -> Vec<u8>`: splits audio into `n` equal windows,
  takes each window's peak (after auto-gain), maps to 0–255 on a square-root scale so quiet speech is visible.
  `n = 64`.
- Stored per memo in a new column `memos.peaks BLOB` (NULL when unknown). Schema v5, added by migration.
- Computed by the worker right after transcription, from the PCM it already decoded. Typed notes: NULL.
- Backfill: when the worker is idle it fills NULL peaks for voice memos with audio, one memo at a time
  (decoding WAV or Opus). Failures are logged and marked with an empty blob so they are not retried forever.
- `Memo` in the API gains `peaks: number[] | null`. Missing peaks render as a flat dotted line.

## 3. Shared `Waveform` component

`ui/src/Waveform.tsx`: draws bars from `number[]` (0–255) as flexbox bars or SVG.
Props: `peaks`, `progress` (0–1, bars before it use `--accent`, after it `--accent-dim`), `height`, `onSeek?`
(click/drag sets position; keyboard left/right when focused), `live?` (overlay/mic test: newest bar on the right).
Used by list rows (24px tall, 40 bars), player (56px, 64 bars), overlay and mic test (live).

## 4. Main window

`App.tsx` (836 lines) is split: `MemoList.tsx`, `MemoView.tsx`, `Player.tsx`, `EmptyState.tsx`, `TopBar.tsx`.
`App.tsx` keeps state and wiring.

- **Top bar:** logo mark, wide search field with `Ctrl K` hint (shortcut already exists), Note button,
  Record button (accent outline; red fill and pulsing dot while recording), Settings icon button.
- **List:** sticky day headers. Row = time + length (tabular), mini waveform, app name, status chips
  (transcribing / failed / edited / reminder in amber). Selected row = `--card-raised` + glow + 2px accent edge.
  Typed notes show a pen icon instead of a waveform. App filter stays at the top.
- **Memo view:**
  - Header: time large; line with weekday + date, length, language, app link; icon buttons with tooltips:
    Transcribe again, Copy text (new: copies transcript), Delete.
  - Player card: round play/pause button, waveform 56px (click to seek, fills while playing), time
    `0:12 / 0:41`, speed chips 1× 1.25× 1.5× 2×. The native `<audio>` element stays hidden as the engine.
  - Reminder: amber card with bell icon, time, source, Change / Remove; "Add a reminder" when none.
  - Transcript card: 16.5px reading text, height fits the text (min 120px), edit in place as now,
    "Saved / Saving…" status below.
  - "Same day" strip below: up to 5 other memos from that day as small cards (time, first line, mini
    waveform); click selects. Hidden when there are none.
- **Empty state:** the five getting-started steps as a card with an icon per step and the same links.
- **Model download banner:** card with progress bar in accent, size text, Download button.
- **Trash dialog and toasts:** restyled with the tokens; no behaviour change.

## 5. Recording overlay

- Pill stays 300×52 at the same position. Background `rgba(20,18,34,.92)`, 1px `--line` border,
  outer glow whose strength follows the voice level.
- Content: red pulsing dot, timer (tabular), live `Waveform` (about 24 bars, scrolling), hint text.
- Quiet warning: if the level stays under the "too quiet" threshold from `levelVerdict` for 2 s while
  recording, bars turn amber and the hint becomes "Speak up or check your mic". Clears when level recovers.
- Closing: on save, the dot morphs into a check and the pill fades (250ms) before the window hides; on cancel,
  it greys and fades. This needs the backend to emit a `recorder` event with `{ recording:false, outcome:
  "saved" | "cancelled" }` and wait 250ms before hiding the overlay window.
- Scale-in 150ms on show. Reduced motion: no scale, no pulse, no fade.

## 6. Settings

- Dialog 760px wide; tabs become a left sidebar (icon + name + Dictionary count). Save / Cancel pinned in a footer.
- **General:** grouped cards: Recording (hotkey, chime, keep audio compressed), Language and model
  (language select, model as three selectable cards showing size and a "Recommended" badge, GPU/CPU note),
  Export (Obsidian folder, auto, audio), Startup and updates (autostart, check updates).
- Checkboxes become switches; one style for inputs, selects, sliders, buttons across the dialog.
- **Microphone:** device select, boost slider, Test button; the meter becomes a live `Waveform` over a shaded
  "good level" band, with a large verdict line in green / amber / red tone.
- **Dictionary:** add row as now; each word a row with the word, "wrote instead" forms as removable chips
  plus an inline "+ add" input; empty state with the Obsidian example.
- **Data and updates:** same content in cards (backup, restore, data folder, version + update check).

## 7. Landing page and README

- `docs/index.html` restyled with the same tokens and Commissioner (loaded from `docs/fonts/`), dark by default,
  light when the visitor's system is light.
- Hero: animated waveform drawn with inline SVG + CSS (bars breathing, stops under reduced motion).
- New screenshots from the redesigned app via the dev mock (`?shots`, `?empty`): library (dark), reminder
  (dark), dictionary (dark), library (light). README and landing page use them.

## 8. Build order

1. Tokens, font, icons package, base controls (buttons, inputs, switches, chips).
2. Waveform data in core + worker + migration + backfill, API field.
3. `Waveform` component.
4. Main window split and restyle (top bar, list, memo view, player, empty state, banner).
5. Overlay restyle, quiet warning, closing outcome.
6. Settings restyle.
7. Screenshots, README, landing page.
8. Version 0.5.0, build both installers, self-test, release.

## 9. Testing

- Rust: `peaks` unit tests (silence, loud tone, length shorter than `n`, scaling), migration v4→v5 test,
  store round-trip of peaks, backfill marks failures.
- UI: unit tests for waveform bar scaling and seek maths; existing 21 tests stay green; `tsc` clean.
- Visual: every screen in the browser preview with the dev mock, dark and light, at 1200×760 and 900×640;
  no console errors.
- End to end: GPU build, `MNEMO_SELFTEST_WAV` run confirms the memo has 64 peaks stored; CPU build compiles.
