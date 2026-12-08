# Night Studio Redesign Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Restyle Mnemo (main window, recording overlay, Settings, landing page) to the "Night studio" design with a waveform motif, per `docs/specs/2026-12-08-night-studio-redesign.md`, and ship it as v0.5.0.

**Architecture:** Waveform data (64 loudness points per memo) is computed in `mnemo-core`, stored in a new `memos.peaks` column (schema v5), filled by the worker after transcription and backfilled for old memos, and sent to the UI as `peaks: number[] | null`. The UI gets a token file (`theme.css`), a bundled font and icon set, one shared `Waveform` component, and `App.tsx` is split into focused components. The overlay and Settings reuse the same tokens and `Waveform`.

**Tech Stack:** Rust (mnemo-core, Tauri 2), SQLite (rusqlite), React 19 + TypeScript + Vite, vitest, `@fontsource-variable/commissioner`, `@tabler/icons-react`.

**Conventions for every task**
- Repo: `D:\Projects\Owned\Mnemo`. Commit as `-c user.email=212158117+Erik-Fazlla@users.noreply.github.com`, message ends with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
- Rust tests: `cargo test -p mnemo-core` and `cargo test -p mnemo --release`. UI: `npx tsc --noEmit -p ui` and `npx vitest run`.
- UI preview: dev server `mnemo-ui` (port 1420) with the mock in `ui/src/devmock.ts`; `?shots` = tidy demo data, `?empty` = first run.
- Never kill the user's running Mnemo. Never print or commit `C:\Users\erikf\.tauri\mnemo-updater.key`.

---

## File structure

| File | Responsibility |
|---|---|
| `crates/mnemo-core/src/peaks.rs` (new) | `peaks(samples, n)`: loudness points from 16 kHz audio |
| `crates/mnemo-core/src/store.rs` | `peaks` column (v5), `set_peaks`, `next_missing_peaks`, `Memo.peaks` |
| `src-tauri/src/worker.rs` | compute peaks after transcription; backfill when idle |
| `src-tauri/src/commands.rs` | `MemoDto.peaks` |
| `src-tauri/src/controller.rs` | `RecorderEvent.outcome`, delayed overlay hide |
| `ui/src/theme.css` (new) | tokens (dark + light), font face, base controls |
| `ui/src/waveform.ts` (new) | pure maths: resample bars, progress split, seek position |
| `ui/src/Waveform.tsx` (new) | shared bar renderer |
| `ui/src/Player.tsx` (new) | waveform audio player |
| `ui/src/TopBar.tsx`, `MemoList.tsx`, `MemoView.tsx`, `EmptyState.tsx` (new) | pieces split out of `App.tsx` |
| `ui/src/App.tsx` | state + wiring only |
| `ui/src/overlay.tsx`, `ui/src/overlay.css` | restyled pill, quiet warning, outcome animation |
| `ui/src/Settings.tsx`, `ui/src/SettingsPanels.tsx` | sidebar tabs, cards, switches, model cards, chips |
| `ui/src/styles.css` | layout/component styles using tokens only |
| `docs/index.html`, `docs/img/*`, `docs/fonts/*`, `README.md` | landing page and screenshots |

---

### Task 1: `peaks` function in core

**Files:**
- Create: `crates/mnemo-core/src/peaks.rs`
- Modify: `crates/mnemo-core/src/lib.rs` (add `pub mod peaks;`)

- [ ] **Step 1: Write the failing tests** (bottom of the new file)

```rust
//! Loudness points for drawing a memo's waveform: `n` values 0–255, one per equal slice of the audio.

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_is_all_zero() {
        assert_eq!(peaks(&vec![0.0; 16_000], 64), vec![0u8; 64]);
    }

    #[test]
    fn empty_audio_gives_n_zeros() {
        assert_eq!(peaks(&[], 8), vec![0u8; 8]);
    }

    #[test]
    fn loud_slice_is_high_and_quiet_slice_low() {
        let mut s = vec![0.001f32; 16_000];
        for x in &mut s[8_000..] {
            *x = 0.5;
        }
        let p = peaks(&s, 2);
        assert!(p[1] > 200, "loud half {}", p[1]);
        assert!(p[0] < 60, "quiet half {}", p[0]);
    }

    #[test]
    fn shorter_than_n_still_returns_n() {
        let p = peaks(&[0.5, -0.5, 0.25], 64);
        assert_eq!(p.len(), 64);
        assert!(p.iter().any(|&v| v > 0));
    }

    #[test]
    fn quiet_recording_is_levelled_up() {
        // -40 dBFS speech-like level must still draw visible bars.
        let s: Vec<f32> = (0..16_000).map(|i| 0.01 * ((i as f32) * 0.05).sin()).collect();
        let p = peaks(&s, 16);
        assert!(p.iter().all(|&v| v > 80), "{p:?}");
    }
}
```

- [ ] **Step 2: Add `pub mod peaks;` to `crates/mnemo-core/src/lib.rs`, run** `cargo test -p mnemo-core peaks` — Expected: FAIL, `cannot find function peaks`.

- [ ] **Step 3: Implement** (top of `peaks.rs`, above the tests)

```rust
use crate::resample::auto_gain_factor;

/// `n` loudness points (0–255) for `samples` (16 kHz mono f32). Quiet recordings are levelled
/// with the same auto-gain used before transcription, and a square-root curve keeps soft
/// speech visible. Always returns exactly `n` values.
pub fn peaks(samples: &[f32], n: usize) -> Vec<u8> {
    if samples.is_empty() || n == 0 {
        return vec![0; n];
    }
    let gain = auto_gain_factor(samples);
    let len = samples.len();
    (0..n)
        .map(|i| {
            let start = i * len / n;
            let end = (((i + 1) * len) / n).max(start + 1).min(len);
            if start >= len {
                return 0;
            }
            let peak = samples[start..end].iter().fold(0f32, |m, x| m.max(x.abs()));
            ((peak * gain).min(1.0).sqrt() * 255.0).round() as u8
        })
        .collect()
}
```

- [ ] **Step 4: Run** `cargo test -p mnemo-core peaks` — Expected: 5 passed. If `quiet_recording_is_levelled_up` fails because `auto_gain_factor` caps at 30×, lower the threshold to `> 60` only after printing `p` and confirming bars are clearly visible (≥ 25% height).

- [ ] **Step 5: Commit** — `git add crates/mnemo-core/src && git commit -m "core: peaks() for memo waveforms"`

---

### Task 2: `peaks` column, schema v5, store functions

**Files:**
- Modify: `crates/mnemo-core/src/store.rs` (`SCHEMA_VERSION`, `MEMO_COLS`, `memo_from_row`, `Memo`, migration block, new fns, tests)

- [ ] **Step 1: Write failing tests** (in the existing `#[cfg(test)] mod tests` of `store.rs`; reuse its in-memory store helper — check its name with `grep -n "fn mem\|fn store()\|Store::open_in_memory" crates/mnemo-core/src/store.rs` and use it as `s`; create a finished voice memo the same way existing tests do, e.g. via the helper that inserts a recorded memo then `complete_job`)

```rust
    #[test]
    fn peaks_round_trip_and_missing_list() {
        let s = test_store();
        let id = done_voice_memo(&s, "a.wav");
        assert_eq!(s.get(&id).unwrap().unwrap().peaks, None);
        assert_eq!(s.next_missing_peaks().unwrap().map(|(i, _)| i), Some(id.clone()));
        s.set_peaks(&id, &[1, 2, 255]).unwrap();
        assert_eq!(s.get(&id).unwrap().unwrap().peaks, Some(vec![1, 2, 255]));
        assert_eq!(s.next_missing_peaks().unwrap(), None);
    }

    #[test]
    fn failed_backfill_is_not_retried() {
        let s = test_store();
        let id = done_voice_memo(&s, "gone.wav");
        s.set_peaks(&id, &[]).unwrap();
        assert_eq!(s.next_missing_peaks().unwrap(), None);
        assert_eq!(s.get(&id).unwrap().unwrap().peaks, Some(vec![]));
    }
```

If no helpers named `test_store` / `done_voice_memo` exist, add them inside the test module, built from the same calls the existing tests use to create a memo and finish it (`begin_recording`/`finish_recording`/`claim_next_job`/`complete_job` — copy the sequence from an existing test such as `retranscribe_requeues_finished_voice_memos_only`).

- [ ] **Step 2: Run** `cargo test -p mnemo-core peaks_round_trip` — Expected: FAIL (`no field peaks`).

- [ ] **Step 3: Implement**

```rust
const SCHEMA_VERSION: i64 = 5;
```

```rust
const MEMO_COLS: &str = "id, started_at, duration_ms, audio_path, status, transcript, transcript_raw, \
    language, engine, error, attempts, edited_at, deleted_at, peaks";
```

In `Memo` add after `deleted_at`:

```rust
    /// Waveform points (0–255). None = not computed yet; empty = could not be computed.
    pub peaks: Option<Vec<u8>>,
```

In `memo_from_row` add `peaks: r.get(13)?,`.

Migration, after the `if version < 4 { … }` block:

```rust
        if version < 5 {
            // v5: waveform points per memo, filled after transcription and backfilled by the worker.
            let has_col: bool = conn
                .prepare("SELECT 1 FROM pragma_table_info('memos') WHERE name='peaks'")?
                .exists([])?;
            if !has_col {
                conn.execute_batch("ALTER TABLE memos ADD COLUMN peaks BLOB;")?;
            }
        }
```

Also add `peaks BLOB` to the `CREATE TABLE memos(...)` statement for fresh databases (after `deleted_at INTEGER`), so new and migrated databases match.

New methods on `Store`:

```rust
    pub fn set_peaks(&self, id: &str, peaks: &[u8]) -> Result<()> {
        self.conn.execute("UPDATE memos SET peaks=?2 WHERE id=?1", params![id, peaks])?;
        Ok(())
    }

    /// Oldest finished voice memo without waveform points: (id, audio_path).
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
```

Fix every other place that builds a `Memo { … }` literal: `grep -rn "Memo {" crates src-tauri/src` and add `peaks: None`.

- [ ] **Step 4: Run** `cargo test -p mnemo-core` — Expected: all pass (82 + 2 new). The existing schema test asserting `SCHEMA_VERSION` passes unchanged.

- [ ] **Step 5: Add a migration test** next to the v1→ tests (the file has tests that downgrade with `PRAGMA user_version=…`):

```rust
    #[test]
    fn v4_database_gains_peaks_column() {
        let s = test_store();
        s.conn.execute_batch("ALTER TABLE memos DROP COLUMN peaks; PRAGMA user_version=4;").unwrap();
        let s = Store::from_conn(s.conn).unwrap();
        let has: bool = s.conn.prepare("SELECT 1 FROM pragma_table_info('memos') WHERE name='peaks'").unwrap().exists([]).unwrap();
        assert!(has);
    }
```

Use whatever constructor the existing downgrade tests use to re-open a connection (look at the test around `DROP TABLE exports; PRAGMA user_version = 1;`) instead of `Store::from_conn` if that name differs. Run `cargo test -p mnemo-core v4_database` — Expected: PASS.

- [ ] **Step 6: Commit** — `git commit -am "store: schema v5 with memos.peaks"`

---

### Task 3: Worker computes and backfills peaks; API field

**Files:**
- Modify: `src-tauri/src/worker.rs`, `src-tauri/src/commands.rs`, `ui/src/api.ts`, `ui/src/devmock.ts`

- [ ] **Step 1: Compute after transcription.** In `worker.rs`, inside the `catch_unwind` closure, keep the decoded audio's points. Change the closure to return them:

```rust
            let audio = mnemo_core::opus_file::read_any(&path)?;
            let points = mnemo_core::peaks::peaks(&audio, PEAKS);
```

and make the success value `(tr, eng.name(), points)`; at the top add `const PEAKS: usize = 64;`. In the `Ok((tr, name, points))` arm, after `complete_job` succeeds:

```rust
                        if let Err(e) = store.set_peaks(&job.id, &points) {
                            log::warn!("save waveform for {}: {e}", job.id);
                        }
```

- [ ] **Step 2: Backfill when idle.** In the `Ok(None)` branch, before the keep-warm check, add:

```rust
                if backfill_one(&st) {
                    continue; // more may be missing; check the queue again first
                }
```

and the function:

```rust
/// Computes waveform points for one older memo. Returns true when one was handled.
fn backfill_one(st: &AppState) -> bool {
    let next = lock(&st.store).next_missing_peaks();
    let Ok(Some((id, rel))) = next else { return false };
    let points = match mnemo_core::opus_file::read_any(&st.paths.resolve(&rel)) {
        Ok(audio) => mnemo_core::peaks::peaks(&audio, PEAKS),
        Err(e) => {
            log::warn!("waveform for {id}: {e}");
            Vec::new() // marks it as tried
        }
    };
    if let Err(e) = lock(&st.store).set_peaks(&id, &points) {
        log::warn!("save waveform for {id}: {e}");
        return false;
    }
    true
}
```

Decoding happens without holding the store lock (the lock is taken only for the two short calls).

- [ ] **Step 3: DTO.** In `commands.rs` `MemoDto` add `pub peaks: Option<Vec<u8>>,` and in `dto()` add `peaks: m.peaks.filter(|p| !p.is_empty()),` (place it before `id: m.id` moves `m`'s fields — put it first in the struct literal).

- [ ] **Step 4: TS type.** In `ui/src/api.ts` `Memo` add:

```ts
  /** Waveform points 0–255 (64 of them); null while not computed or for typed notes. */
  peaks: number[] | null;
```

In `devmock.ts`, give each mock memo `peaks` from a helper at the top:

```ts
const wave = (seed: number, n = 64): number[] =>
  Array.from({ length: n }, (_, i) => Math.round(70 + 150 * Math.abs(Math.sin(i * 0.37 + seed) * Math.cos(i * 0.11 + seed * 2))));
```

`peaks: wave(1)` … `wave(4)` on m1–m4, and `peaks: null` for the typed note created in `create_note`.

- [ ] **Step 5: Run** `cargo test -p mnemo --release`, `npx tsc --noEmit -p ui`, `npx vitest run` — Expected: all pass.

- [ ] **Step 6: Commit** — `git commit -am "worker: store waveform points, backfill older memos; API peaks field"`

---

### Task 4: Theme tokens, font, icons, base controls

**Files:**
- Create: `ui/src/theme.css`
- Modify: `package.json` (deps), `ui/src/main.tsx` (import order), `ui/src/styles.css` (remove old `:root` blocks, map old names), `ui/src/overlay.tsx` (import theme)

- [ ] **Step 1: Install** — `npm install @fontsource-variable/commissioner @tabler/icons-react` (both bundle their files locally; the font is SIL OFL). Expected: added to `dependencies`.

- [ ] **Step 2: Create `ui/src/theme.css`**

```css
@import "@fontsource-variable/commissioner";

:root {
  --bg: #f6f5fc; --sidebar: #efedf9; --card: #ffffff; --card-raised: #ebe7fe;
  --line: #e2def2; --text: #1b1830; --muted: #5f5980; --faint: #8a85a6;
  --accent: #5b4bd6; --accent-dim: #c4bcf5; --accent-text: #ffffff; --glow: rgba(91, 75, 214, 0.18);
  --rec: #e53935; --amber: #b7791f; --amber-text: #8a5a12; --amber-soft: #fdf3e1;
  --good: #1f9d6b; --danger-soft: #fdecec; --mark: #fff1a8;
  --shadow-dialog: 0 24px 60px rgba(27, 24, 48, 0.18);
  --font: "Commissioner Variable", "Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif;
  --r-card: 12px; --r-ctl: 8px;
  --ease: cubic-bezier(0.2, 0.7, 0.2, 1);
  color-scheme: light;
}
@media (prefers-color-scheme: dark) {
  :root {
    --bg: #0f0e17; --sidebar: #141222; --card: #1a1730; --card-raised: #221d3d;
    --line: #2e2850; --text: #e8e6f3; --muted: #a49dcc; --faint: #77729a;
    --accent: #8b7cf6; --accent-dim: #5a4fa8; --accent-text: #0f0e17; --glow: rgba(139, 124, 246, 0.28);
    --rec: #ff5a52; --amber: #f0b45a; --amber-text: #f6c983; --amber-soft: #3a2f1d;
    --good: #4cd39a; --danger-soft: #3a2124; --mark: #5b4f12;
    --shadow-dialog: 0 24px 60px rgba(0, 0, 0, 0.55);
    color-scheme: dark;
  }
}

body { font-family: var(--font); font-feature-settings: "tnum" 0; }
.num { font-variant-numeric: tabular-nums; }

button, input, select, textarea { font: inherit; color: inherit; }
.btn {
  display: inline-flex; align-items: center; gap: 6px; height: 34px; padding: 0 14px;
  border-radius: 999px; border: 1px solid var(--line); background: var(--card); cursor: pointer;
  transition: background 120ms var(--ease), border-color 120ms var(--ease), transform 80ms;
}
.btn:hover { border-color: var(--accent-dim); }
.btn:active { transform: scale(0.98); }
.btn.primary { background: var(--accent); border-color: var(--accent); color: var(--accent-text); font-weight: 600; }
.icon-btn {
  width: 34px; height: 34px; display: inline-grid; place-items: center; border-radius: var(--r-ctl);
  border: 1px solid transparent; background: transparent; color: var(--muted); cursor: pointer;
}
.icon-btn:hover { background: var(--card-raised); color: var(--text); }
.input, .select {
  height: 36px; padding: 0 12px; border-radius: var(--r-ctl); border: 1px solid var(--line);
  background: var(--bg); outline: none;
}
.input:focus-visible, .select:focus-visible, .btn:focus-visible, .icon-btn:focus-visible {
  outline: 2px solid var(--accent); outline-offset: 2px;
}
.chip {
  display: inline-flex; align-items: center; gap: 4px; height: 22px; padding: 0 9px; border-radius: 999px;
  font-size: 12px; background: var(--card-raised); color: var(--muted);
}
.chip.amber { background: var(--amber-soft); color: var(--amber-text); }
.chip.danger { background: var(--danger-soft); color: var(--rec); }
.switch { appearance: none; width: 36px; height: 20px; border-radius: 999px; background: var(--line);
  position: relative; cursor: pointer; transition: background 150ms var(--ease); flex: none; }
.switch::after { content: ""; position: absolute; top: 2px; left: 2px; width: 16px; height: 16px;
  border-radius: 50%; background: #fff; transition: transform 150ms var(--ease); }
.switch:checked { background: var(--accent); }
.switch:checked::after { transform: translateX(16px); }
.card { background: var(--card); border: 1px solid var(--line); border-radius: var(--r-card); }
.label { font-size: 11px; font-weight: 600; letter-spacing: 0.08em; text-transform: uppercase; color: var(--faint); }

@media (prefers-reduced-motion: reduce) {
  *, *::before, *::after { animation: none !important; transition: none !important; }
}
```

- [ ] **Step 3: Wire it.** In `ui/src/main.tsx` import `"./theme.css"` before `"./styles.css"`. In `overlay.tsx` import `"./theme.css"` before `"./overlay.css"`. In `styles.css` delete both old `:root` token blocks (lines 1–38) and replace old variable names throughout the file: `--surface`→`--card`, `--surface-2`→`--card-raised`, `--accent-strong`→`--accent`, `--accent-soft`→`--card-raised`, `--wait`→`--amber`, `--wait-soft`→`--amber-soft`, `--fail-soft`→`--danger-soft`, `--shadow`→`--shadow-dialog`. Remove the `font-family` line from `body` in `styles.css`. Check: `grep -n "var(--surface\|--accent-strong\|--accent-soft\|--wait\|--fail-soft\|var(--shadow)" ui/src/styles.css` returns nothing.

- [ ] **Step 4: Verify** `npx tsc --noEmit -p ui && npx vitest run`; open `http://localhost:1420/?shots` in the preview, dark and light: app renders in Commissioner, no console errors, nothing unreadable.

- [ ] **Step 5: Commit** — `git commit -am "ui: Night studio tokens, Commissioner font, Tabler icons, base controls"`

---

### Task 5: Waveform maths + `Waveform` component

**Files:**
- Create: `ui/src/waveform.ts`, `ui/src/waveform.test.ts`, `ui/src/Waveform.tsx`

- [ ] **Step 1: Failing tests** `ui/src/waveform.test.ts`

```ts
import { describe, expect, it } from "vitest";
import { resample, seekFraction, barHeight } from "./waveform";

describe("resample", () => {
  it("returns exactly n bars", () => {
    expect(resample([10, 20, 30, 40], 2)).toEqual([20, 40]);
    expect(resample([10, 20, 30, 40], 8)).toHaveLength(8);
  });
  it("keeps the peak of each group", () => {
    expect(resample([0, 255, 0, 0], 2)).toEqual([255, 0]);
  });
  it("handles empty input", () => {
    expect(resample([], 4)).toEqual([0, 0, 0, 0]);
  });
});

describe("barHeight", () => {
  it("never draws a bar thinner than the minimum", () => {
    expect(barHeight(0, 40)).toBe(3);
    expect(barHeight(255, 40)).toBe(40);
  });
});

describe("seekFraction", () => {
  it("maps a click position to 0..1 and clamps", () => {
    expect(seekFraction(50, 0, 200)).toBe(0.25);
    expect(seekFraction(-10, 0, 200)).toBe(0);
    expect(seekFraction(500, 0, 200)).toBe(1);
  });
});
```

- [ ] **Step 2: Run** `npx vitest run waveform` — Expected: FAIL (module not found).

- [ ] **Step 3: Implement** `ui/src/waveform.ts`

```ts
/** Peak-preserving resample of 0–255 points to exactly `n` bars. */
export function resample(points: number[], n: number): number[] {
  if (!points.length) return Array(n).fill(0);
  return Array.from({ length: n }, (_, i) => {
    const start = Math.floor((i * points.length) / n);
    const end = Math.max(start + 1, Math.floor(((i + 1) * points.length) / n));
    let m = 0;
    for (let j = start; j < end && j < points.length; j++) m = Math.max(m, points[j]);
    return m;
  });
}

const MIN_BAR = 3;
/** Pixel height of a bar for a 0–255 value in a waveform `height` px tall. */
export function barHeight(v: number, height: number): number {
  return Math.max(MIN_BAR, Math.round((v / 255) * height));
}

/** Fraction 0..1 for a pointer at clientX over an element starting at `left`, `width` wide. */
export function seekFraction(clientX: number, left: number, width: number): number {
  if (width <= 0) return 0;
  return Math.min(1, Math.max(0, (clientX - left) / width));
}
```

- [ ] **Step 4: Run** `npx vitest run waveform` — Expected: PASS.

- [ ] **Step 5: Component** `ui/src/Waveform.tsx`

```tsx
import { useRef } from "react";
import { barHeight, resample, seekFraction } from "./waveform";

type Props = {
  peaks: number[] | null;
  bars: number;
  height: number;
  /** 0..1; bars before it are drawn in the accent colour. Omit for a uniform waveform. */
  progress?: number;
  onSeek?: (fraction: number) => void;
  tone?: "accent" | "amber" | "muted";
  className?: string;
  label?: string;
};

/** Shared waveform: list rows, player, overlay and mic test. Missing peaks draw a dotted line. */
export function Waveform({ peaks, bars, height, progress, onSeek, tone = "accent", className = "", label }: Props) {
  const ref = useRef<HTMLDivElement>(null);
  if (!peaks) {
    return <div className={`wave wave-empty ${className}`} style={{ height }} aria-hidden="true" />;
  }
  const values = resample(peaks, bars);
  const cut = progress === undefined ? bars : Math.round(progress * bars);
  const seek = (clientX: number) => {
    const r = ref.current?.getBoundingClientRect();
    if (r && onSeek) onSeek(seekFraction(clientX, r.left, r.width));
  };
  return (
    <div
      ref={ref}
      className={`wave wave-${tone} ${onSeek ? "seekable" : ""} ${className}`}
      style={{ height }}
      role={onSeek ? "slider" : undefined}
      aria-label={label}
      aria-valuemin={onSeek ? 0 : undefined}
      aria-valuemax={onSeek ? 100 : undefined}
      aria-valuenow={onSeek ? Math.round((progress ?? 0) * 100) : undefined}
      tabIndex={onSeek ? 0 : undefined}
      onPointerDown={onSeek ? (e) => { e.currentTarget.setPointerCapture(e.pointerId); seek(e.clientX); } : undefined}
      onPointerMove={onSeek ? (e) => { if (e.buttons) seek(e.clientX); } : undefined}
      onKeyDown={
        onSeek
          ? (e) => {
              if (e.key === "ArrowRight") onSeek(Math.min(1, (progress ?? 0) + 0.05));
              if (e.key === "ArrowLeft") onSeek(Math.max(0, (progress ?? 0) - 0.05));
            }
          : undefined
      }
    >
      {values.map((v, i) => (
        <i key={i} className={i < cut ? "on" : ""} style={{ height: barHeight(v, height) }} />
      ))}
    </div>
  );
}
```

CSS, appended to `ui/src/theme.css` (the overlay uses it too):

```css
.wave { display: flex; align-items: center; gap: 2px; min-width: 0; }
.wave i { flex: 1 1 0; min-width: 2px; max-width: 4px; border-radius: 2px; background: var(--accent-dim);
  transition: background 120ms var(--ease), height 120ms var(--ease); }
.wave i.on { background: var(--accent); }
.wave-amber i, .wave-amber i.on { background: var(--amber); }
.wave-muted i, .wave-muted i.on { background: var(--line); }
.wave.seekable { cursor: pointer; touch-action: none; }
.wave-empty { border-bottom: 2px dotted var(--line); align-self: center; height: 0 !important; }
```

- [ ] **Step 6: Verify + commit** — `npx tsc --noEmit -p ui && npx vitest run`; `git add ui && git commit -m "ui: Waveform component"`

---

### Task 6: Split `App.tsx` (no visual change yet)

**Files:**
- Create: `ui/src/TopBar.tsx`, `ui/src/MemoList.tsx`, `ui/src/MemoView.tsx`, `ui/src/EmptyState.tsx`
- Modify: `ui/src/App.tsx`

- [ ] **Step 1:** Move, without changing behaviour:
  - the `<header>` top bar JSX → `TopBar({ query, setQuery, searchRef, recording, onRecord, onNote, onSettings })`;
  - the `<nav className="list">` JSX with app filter, queue note, day groups, rows, `StatusChip`, trash link → `MemoList({ memos, groups, apps, appFilter, setAppFilter, selectedId, setSelectedId, query, status, onTrash, empty })`;
  - `EmptyList` → `EmptyState.tsx` (export as `EmptyState`);
  - the memo detail component (the function rendering header, reminder bar, audio, transcript; currently defined below `App` in the same file, with its helpers `ReminderBar`, `BellIcon`, highlight helpers) → `MemoView.tsx`.
  Keep exact prop names the existing code already uses; `App.tsx` imports them. `TrashDialog` stays in `App.tsx`.
- [ ] **Step 2: Verify** `npx tsc --noEmit -p ui && npx vitest run`; preview `?shots`, `?empty`: identical to before; click a memo, search, filter by app, open trash — all work; no console errors. `wc -l ui/src/App.tsx` < 350.
- [ ] **Step 3: Commit** — `git commit -am "ui: split App.tsx into TopBar, MemoList, MemoView, EmptyState"`

---

### Task 7: Top bar and list restyle

**Files:** Modify `ui/src/TopBar.tsx`, `ui/src/MemoList.tsx`, `ui/src/styles.css`

- [ ] **Step 1: Top bar.** Icons from `@tabler/icons-react`: `IconSearch`, `IconPencilPlus`, `IconMicrophone`, `IconSettings`. Structure:

```tsx
<header className="topbar">
  <div className="brand"><span className="logo" aria-hidden="true"><i /><i /><i /></span>Mnemo</div>
  <label className="search">
    <IconSearch size={16} aria-hidden="true" />
    <input ref={searchRef} value={query} onChange={(e) => setQuery(e.target.value)} placeholder="Search your thoughts" aria-label="Search memos" />
    <kbd>Ctrl K</kbd>
  </label>
  <button className="btn" onClick={onNote} title="New typed note (Ctrl+N)"><IconPencilPlus size={16} aria-hidden="true" />Note</button>
  <button className={`btn record ${recording ? "on" : ""}`} onClick={onRecord}><span className="dot" />{recording ? "Stop" : "Record"}</button>
  <button className="icon-btn" onClick={onSettings} aria-label="Settings" title="Settings"><IconSettings size={18} /></button>
</header>
```

CSS (in `styles.css`, replacing the old header rules):

```css
.topbar { display: flex; align-items: center; gap: 10px; height: 60px; padding: 0 16px; border-bottom: 1px solid var(--line); background: var(--sidebar); }
.brand { display: flex; align-items: center; gap: 9px; font-weight: 650; font-size: 16px; width: 200px; }
.logo { width: 24px; height: 24px; border-radius: 7px; background: var(--accent); display: inline-flex; align-items: center; justify-content: center; gap: 2px; }
.logo i { width: 2.5px; border-radius: 2px; background: var(--accent-text); }
.logo i:nth-child(1) { height: 8px; } .logo i:nth-child(2) { height: 14px; } .logo i:nth-child(3) { height: 10px; }
.search { flex: 1; max-width: 560px; display: flex; align-items: center; gap: 8px; height: 38px; padding: 0 12px; border-radius: 10px; background: var(--card); border: 1px solid var(--line); color: var(--faint); }
.search:focus-within { border-color: var(--accent); box-shadow: 0 0 0 3px var(--glow); }
.search input { flex: 1; border: 0; background: transparent; outline: none; color: var(--text); }
.search kbd { font-size: 11px; color: var(--faint); border: 1px solid var(--line); border-radius: 5px; padding: 1px 6px; }
.topbar .btn:first-of-type { margin-left: auto; }
.btn.record .dot { width: 9px; height: 9px; border-radius: 50%; background: var(--rec); }
.btn.record.on { background: var(--rec); border-color: var(--rec); color: #fff; }
.btn.record.on .dot { background: #fff; animation: recpulse 1.2s ease-out infinite; }
@keyframes recpulse { 0% { box-shadow: 0 0 0 0 rgba(255,255,255,.6); } 100% { box-shadow: 0 0 0 7px rgba(255,255,255,0); } }
```

- [ ] **Step 2: List rows.** Each row:

```tsx
<button id={`memo-${m.id}`} key={m.id} className={`row ${m.id === selectedId ? "selected" : ""}`} onClick={() => setSelectedId(m.id)}>
  <div className="row-top">
    <span className="time num">{timeLabel(m.startedAt)}</span>
    {m.durationMs != null && <span className="len num">{duration(m.durationMs)}</span>}
    <StatusChip memo={m} />
    {m.reminder && !m.reminder.fired && <span className="chip amber"><IconBell size={12} aria-hidden="true" />{reminderLabel(m.reminder.dueAt)}</span>}
    {m.context?.appExe && <span className="app">{appName(m.context.appExe)}</span>}
  </div>
  {m.engine === "typed" ? (
    <span className="typed-mark"><IconPencil size={14} aria-hidden="true" /> Note</span>
  ) : (
    <Waveform peaks={m.peaks} bars={40} height={20} tone={m.id === selectedId ? "accent" : "muted"} />
  )}
  <div className="row-text">{/* existing highlighted preview */}</div>
</button>
```

Keep the existing `StatusChip` logic but render it with `.chip` / `.chip.amber` (transcribing) / `.chip.danger` (failed). CSS:

```css
.list { background: var(--sidebar); border-right: 1px solid var(--line); overflow-y: auto; }
.day { position: sticky; top: 0; z-index: 1; margin: 0; padding: 14px 16px 6px; background: var(--sidebar); }
.row { display: grid; gap: 6px; width: calc(100% - 16px); margin: 2px 8px; padding: 10px 12px; text-align: left;
  border: 1px solid transparent; border-radius: var(--r-card); background: transparent; cursor: pointer;
  transition: background 120ms var(--ease), border-color 120ms var(--ease); animation: rowin 200ms var(--ease); }
.row:hover { background: var(--card); }
.row.selected { background: var(--card-raised); border-color: var(--accent-dim); box-shadow: inset 2px 0 0 var(--accent), 0 0 24px -8px var(--glow); }
.row-top { display: flex; align-items: center; gap: 8px; font-size: 12px; color: var(--faint); }
.row-top .time { color: var(--text); font-weight: 600; }
.row-top .app { margin-left: auto; }
.row-text { font-size: 13.5px; line-height: 1.45; display: -webkit-box; -webkit-line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden; }
.typed-mark { display: inline-flex; align-items: center; gap: 4px; font-size: 12px; color: var(--faint); }
@keyframes rowin { from { opacity: 0; transform: translateY(-3px); } to { opacity: 1; transform: none; } }
```

Use the `.day` element with `className="day label"`. The app filter select uses `className="select"`.

- [ ] **Step 3: Verify** in preview (`?shots`, dark and light, 1200×760 and 900×640): rows show waveforms, selected glow, sticky day headers, typed note shows pen; arrows/search/filter still work; no console errors.
- [ ] **Step 4: Commit** — `git commit -am "ui: Night studio top bar and memo list"`

---

### Task 8: Player and memo view restyle

**Files:** Create `ui/src/Player.tsx`; modify `ui/src/MemoView.tsx`, `ui/src/styles.css`, `ui/src/api.ts` (no change needed if `audioSrc` exists)

- [ ] **Step 1: Player**

```tsx
import { useEffect, useRef, useState } from "react";
import { IconPlayerPauseFilled, IconPlayerPlayFilled } from "@tabler/icons-react";
import { Waveform } from "./Waveform";
import { duration } from "./format";

const SPEEDS = [1, 1.25, 1.5, 2];

/** Waveform audio player; the hidden <audio> element does the playing. */
export function Player({ src, peaks, durationMs }: { src: string; peaks: number[] | null; durationMs: number | null }) {
  const audio = useRef<HTMLAudioElement>(null);
  const [playing, setPlaying] = useState(false);
  const [pos, setPos] = useState(0);
  const [len, setLen] = useState((durationMs ?? 0) / 1000);
  const [speed, setSpeed] = useState(1);

  useEffect(() => {
    setPlaying(false);
    setPos(0);
  }, [src]);
  useEffect(() => {
    if (audio.current) audio.current.playbackRate = speed;
  }, [speed]);

  const toggle = () => {
    const a = audio.current;
    if (!a) return;
    if (a.paused) void a.play();
    else a.pause();
  };
  const seek = (f: number) => {
    const a = audio.current;
    if (a && len > 0) {
      a.currentTime = f * len;
      setPos(a.currentTime);
    }
  };

  return (
    <div className="player card">
      <audio
        ref={audio}
        src={src}
        preload="metadata"
        onPlay={() => setPlaying(true)}
        onPause={() => setPlaying(false)}
        onEnded={() => setPlaying(false)}
        onTimeUpdate={(e) => setPos(e.currentTarget.currentTime)}
        onLoadedMetadata={(e) => Number.isFinite(e.currentTarget.duration) && setLen(e.currentTarget.duration)}
      />
      <button className="play" onClick={toggle} aria-label={playing ? "Pause" : "Play"}>
        {playing ? <IconPlayerPauseFilled size={18} /> : <IconPlayerPlayFilled size={18} />}
      </button>
      <Waveform peaks={peaks} bars={64} height={48} progress={len ? pos / len : 0} onSeek={seek} label="Playback position" className="player-wave" />
      <span className="num player-time">{duration(pos * 1000)} / {duration(len * 1000)}</span>
      <div className="speeds" role="group" aria-label="Playback speed">
        {SPEEDS.map((s) => (
          <button key={s} className={s === speed ? "on" : ""} onClick={() => setSpeed(s)}>{s}×</button>
        ))}
      </div>
    </div>
  );
}
```

Check `duration()` in `format.ts` accepts ms (it is used with `durationMs` elsewhere); if it takes ms, the calls above are right.

- [ ] **Step 2: MemoView.** Replace the old `<audio controls …>` + speed buttons with `<Player src={audioSrc(memo.audioPath)} peaks={memo.peaks} durationMs={memo.durationMs} />` (keep whatever `audioSrc` call the old code used). Header:

```tsx
<header className="memo-head">
  <div>
    <h1 className="memo-time num">{timeLabel(memo.startedAt)}</h1>
    <p className="memo-meta">{/* existing: weekday date · length · language */}{memo.context && <> · <ContextLink … /></>}</p>
  </div>
  <div className="memo-actions">
    {canRetranscribe && <button className="icon-btn" onClick={retranscribe} title="Transcribe again" aria-label="Transcribe again"><IconRefresh size={18} /></button>}
    {memo.transcript && <button className="icon-btn" onClick={copy} title="Copy text" aria-label="Copy text"><IconCopy size={18} /></button>}
    <button className="icon-btn" onClick={onDelete} title="Delete (Del)" aria-label="Delete"><IconTrash size={18} /></button>
  </div>
</header>
```

`copy = () => navigator.clipboard.writeText(text).then(() => toast("Copied"))` where `text` is the current transcript state and `toast` the existing toast prop. Reminder bar: wrap in `.reminder-card` (amber) with `IconBell`; keep its buttons. Transcript: keep the textarea/editing logic; wrap in `<div className="transcript card">`, textarea auto-height (set `style.height = scrollHeight + "px"` on input and when text changes; min 120px).

"Same day" strip below the transcript:

```tsx
{sameDay.length > 0 && (
  <section className="same-day">
    <h2 className="label">Same day</h2>
    <div className="same-day-row">
      {sameDay.slice(0, 5).map((m) => (
        <button key={m.id} className="mini card" onClick={() => onSelect(m.id)}>
          <span className="num">{timeLabel(m.startedAt)}</span>
          <Waveform peaks={m.peaks} bars={24} height={16} tone="muted" />
          <span className="mini-text">{(m.transcript ?? "").slice(0, 60)}</span>
        </button>
      ))}
    </div>
  </section>
)}
```

`sameDay` = memos from `App`'s list with the same local date as the open memo, excluding it; pass `memos` and `onSelect={setSelectedId}` into `MemoView` from `App`. CSS:

```css
.detail { padding: 28px 36px; overflow-y: auto; display: flex; flex-direction: column; gap: 16px; max-width: 900px; }
.memo-head { display: flex; justify-content: space-between; align-items: flex-start; }
.memo-time { margin: 0; font-size: 28px; font-weight: 650; }
.memo-meta { margin: 2px 0 0; color: var(--faint); font-size: 13px; }
.memo-actions { display: flex; gap: 4px; }
.player { display: flex; align-items: center; gap: 14px; padding: 12px 16px; }
.player .play { width: 40px; height: 40px; flex: none; border-radius: 50%; border: 0; background: var(--accent); color: var(--accent-text); display: grid; place-items: center; cursor: pointer; box-shadow: 0 0 20px -4px var(--glow); }
.player-wave { flex: 1; }
.player-time { font-size: 12px; color: var(--faint); white-space: nowrap; }
.speeds { display: flex; border: 1px solid var(--line); border-radius: 999px; overflow: hidden; }
.speeds button { border: 0; background: transparent; padding: 4px 9px; font-size: 12px; color: var(--faint); cursor: pointer; }
.speeds button.on { background: var(--card-raised); color: var(--text); }
.reminder-card { display: flex; align-items: center; gap: 10px; padding: 10px 14px; border-radius: var(--r-card); background: var(--amber-soft); color: var(--amber-text); }
.transcript { padding: 18px 20px; }
.transcript textarea { width: 100%; min-height: 120px; border: 0; resize: none; background: transparent; outline: none; font-size: 16.5px; line-height: 1.65; overflow: hidden; }
.same-day-row { display: grid; grid-template-columns: repeat(auto-fill, minmax(150px, 1fr)); gap: 10px; margin-top: 8px; }
.mini { display: grid; gap: 6px; padding: 10px; text-align: left; cursor: pointer; font-size: 12px; color: var(--faint); }
.mini:hover { border-color: var(--accent-dim); }
.mini-text { color: var(--text); display: -webkit-box; -webkit-line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden; }
```

- [ ] **Step 3: Verify** in preview: play/pause (mock audio may not play; check the button toggles without console errors), click waveform moves the time, speed chips switch, copy shows the toast, delete still works, reminder Change/Remove work, edit transcript saves ("Saved"), same-day cards switch memo. Dark + light, both sizes.
- [ ] **Step 4: Commit** — `git commit -am "ui: waveform player and Night studio memo view"`

---

### Task 9: Empty state, model banner, trash dialog, toasts

**Files:** Modify `ui/src/EmptyState.tsx`, `ui/src/App.tsx` (banner markup), `ui/src/styles.css`

- [ ] **Step 1: EmptyState** — keep the five steps and the two links; render as:

```tsx
<div className="empty">
  <div className="empty-card card">
    <Waveform peaks={[40, 120, 200, 150, 90, 220, 130, 60, 170, 110, 70, 190, 140, 80]} bars={14} height={28} />
    <h2>Your thought inbox is empty</h2>
    <ol className="start-steps">
      <li><IconKeyboard size={18} aria-hidden="true" /><div><strong>Talk.</strong> …existing text…</div></li>
      <li><IconMicrophone size={18} aria-hidden="true" /><div><strong>Check your mic.</strong> …</div></li>
      <li><IconBook size={18} aria-hidden="true" /><div><strong>Teach it your words.</strong> …</div></li>
      <li><IconBell size={18} aria-hidden="true" /><div><strong>Ask for a reminder.</strong> …</div></li>
      <li><IconPencil size={18} aria-hidden="true" /><div><strong>Can't talk?</strong> …</div></li>
    </ol>
  </div>
</div>
```

CSS: `.empty-card { padding: 22px; margin: 16px 8px; display: grid; gap: 12px; } .start-steps { list-style: none; padding: 0; margin: 0; display: grid; gap: 12px; } .start-steps li { display: grid; grid-template-columns: 18px 1fr; gap: 10px; color: var(--muted); font-size: 13px; } .start-steps svg { color: var(--accent); margin-top: 2px; }` (replace the old `.start-steps` rules added in 0.4.1).

- [ ] **Step 2: Banner** — model banner and update banner become `.banner.card` with accent progress: `.progress { height: 6px; border-radius: 999px; background: var(--line); overflow: hidden; } .progress > div { height: 100%; background: var(--accent); transition: width 300ms var(--ease); }` and buttons `className="btn primary"`.
- [ ] **Step 3: Trash dialog + toasts + dialogs** — dialogs use `.card` + `box-shadow: var(--shadow-dialog)`, backdrop `rgba(8,7,14,.55)`; toast `background: var(--card-raised); border: 1px solid var(--line); border-radius: 999px`.
- [ ] **Step 4: Verify** `?empty` (both modes), model banner (`/` without `?ready`), trash dialog, a toast (copy). **Commit** — `git commit -am "ui: empty state, banners, dialogs restyled"`

---

### Task 10: Overlay — restyle, quiet warning, outcome

**Files:** Modify `src-tauri/src/controller.rs`, `ui/src/api.ts`, `ui/src/overlay.tsx`, `ui/src/overlay.css`, `ui/src/format.ts` (export threshold)

- [ ] **Step 1: Backend outcome.** In `controller.rs` add to `RecorderEvent`: `#[serde(skip_serializing_if = "Option::is_none")] pub outcome: Option<&'static str>,` and set `outcome: None` in the existing `emit_state_at`. In `stop()` replace `hide_overlay(app); emit_state(app, false, "hold");` with:

```rust
    let _ = app.emit(
        "recorder",
        RecorderEvent { recording: false, mode: "hold", started_at: None, outcome: Some(if cancel { "cancelled" } else { "saved" }) },
    );
    // Let the overlay play its short closing animation, unless a new recording started meanwhile.
    let handle = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(260));
        if !handle.state::<AppState>().recording.load(Ordering::SeqCst) {
            hide_overlay(&handle);
        }
    });
```

Check `RecorderEvent`'s exact field names/types first (`sed -n 15,30p src-tauri/src/controller.rs`) and match them. `cargo test -p mnemo --release` — Expected: pass.

- [ ] **Step 2: TS** — `RecorderEvent` gains `outcome?: "saved" | "cancelled"`. In `format.ts` export the quiet threshold used by `levelVerdict` (e.g. `export const QUIET_RMS = …` using the same number as the "bad" branch, −40 dBFS ⇒ `0.01`) and use it inside `levelVerdict`; tests in `format.test.ts` stay green.

- [ ] **Step 3: Overlay component**

```tsx
const BARS = 24;
const QUIET_MS = 2000;

function Overlay() {
  const [rec, setRec] = useState<RecorderEvent>({ recording: false, mode: "hold", startedAt: null });
  const [startedAt, setStartedAt] = useState(Date.now());
  const [now, setNow] = useState(Date.now());
  const [levels, setLevels] = useState<number[]>(Array(BARS).fill(0));
  const [quietSince, setQuietSince] = useState<number | null>(null);
  const [outcome, setOutcome] = useState<"saved" | "cancelled" | null>(null);

  useEffect(() => {
    const subs = [
      listen<RecorderEvent>("recorder", (e) => {
        setRec((prev) => ({ ...prev, ...e.payload }));
        setOutcome(e.payload.outcome ?? null);
        if (e.payload.startedAt) {
          setStartedAt(e.payload.startedAt);
          setLevels(Array(BARS).fill(0));
          setQuietSince(Date.now());
        }
      }),
      listen<number>("level", (e) => {
        const v = Math.min(255, Math.round(Math.sqrt(e.payload * 6) * 255));
        setLevels((l) => [...l.slice(1), v]);
        setQuietSince((q) => (e.payload < QUIET_RMS ? q ?? Date.now() : null));
      }),
    ];
    const t = setInterval(() => setNow(Date.now()), 250);
    return () => { clearInterval(t); subs.forEach((p) => p.then((un) => un())); };
  }, []);

  const quiet = !outcome && quietSince !== null && now - quietSince > QUIET_MS;
  const energy = levels.slice(-6).reduce((a, b) => a + b, 0) / (6 * 255);
  const hint = quiet ? "Speak up or check your mic" : rec.mode === "toggle" ? "Tap to save · Esc cancels" : "Release to save";

  return (
    <div className={`pill ${outcome ?? ""} ${quiet ? "quiet" : ""}`} style={{ ["--energy" as string]: energy.toFixed(2) }}>
      <span className="rec-dot">{outcome === "saved" && <IconCheck size={12} stroke={3} />}</span>
      <span className="timer num">{duration(Math.max(0, now - startedAt))}</span>
      <Waveform peaks={levels} bars={BARS} height={22} tone={quiet ? "amber" : "accent"} className="live" />
      <span className="hint">{outcome === "saved" ? "Saved" : outcome === "cancelled" ? "Cancelled" : hint}</span>
    </div>
  );
}
```

Imports: `Waveform`, `IconCheck` from `@tabler/icons-react`, `QUIET_RMS` from `./format`.

- [ ] **Step 4: overlay.css** (replace `.pill`, `.rec-dot`, `.meter` rules; keep the body/html transparency rules)

```css
.pill { box-sizing: border-box; height: 52px; width: 300px; padding: 0 16px; display: flex; align-items: center; gap: 10px;
  border-radius: 26px; background: rgba(20, 18, 34, 0.92); color: #e8e6f3; border: 1px solid #2e2850;
  font-family: var(--font); box-shadow: 0 0 calc(8px + 22px * var(--energy, 0)) rgba(139, 124, 246, calc(0.15 + 0.35 * var(--energy, 0)));
  animation: pillin 150ms var(--ease); transition: opacity 250ms var(--ease), box-shadow 120ms linear; }
.pill .wave { flex: 1; --accent: #8b7cf6; --accent-dim: #8b7cf6; --amber: #f0b45a; }
.rec-dot { width: 12px; height: 12px; flex: none; border-radius: 50%; background: #ff5a52; display: grid; place-items: center; color: #0f0e17; animation: pulse 1.4s ease-out infinite; }
.pill.saved .rec-dot { background: #4cd39a; animation: none; }
.pill.saved, .pill.cancelled { opacity: 0; transition-delay: 60ms; }
.pill.cancelled .rec-dot { background: #77729a; animation: none; }
.pill.quiet .hint { color: #f6c983; }
.timer { font-weight: 600; font-size: 15px; width: 38px; }
.hint { font-size: 12px; color: #a49dcc; white-space: nowrap; }
@keyframes pillin { from { opacity: 0; transform: scale(0.94); } to { opacity: 1; transform: none; } }
```

The pill uses fixed night colours in both Windows modes (it floats over any app); the overlay window is transparent.

- [ ] **Step 5: Verify** — `cargo test -p mnemo --release`, `npx tsc --noEmit -p ui`, `npx vitest run`. Visual: open `http://localhost:1420/overlay.html` in preview, then in the browser console emit mock events is not possible without the mock — instead add to `devmock.ts` a branch: when `location.pathname.endsWith("overlay.html")` and `?demo`, emit `recorder` `{recording:true, mode:"toggle", startedAt: Date.now()}` and random `level` events every 66 ms (and with `?quiet`, levels of 0.002). Install the mock in `overlay.tsx` in dev the same way `main.tsx` does (copy its `import.meta.env.DEV && !window.__TAURI_INTERNALS__` guard). Check: waveform scrolls, glow follows level, `?quiet` turns amber with the warning after 2 s.
- [ ] **Step 6: Commit** — `git commit -am "overlay: Night studio pill, live waveform, quiet warning, closing animation"`

---

### Task 11: Settings restyle

**Files:** Modify `ui/src/Settings.tsx`, `ui/src/SettingsPanels.tsx`, `ui/src/styles.css`

- [ ] **Step 1: Layout.** Dialog markup:

```tsx
<div className="dialog settings card" role="dialog" aria-label="Settings">
  <nav className="settings-nav" role="tablist" aria-orientation="vertical">
    {TABS.map(([id, label]) => (
      <button key={id} role="tab" aria-selected={tab === id} className={tab === id ? "on" : ""} onClick={() => setTab(id)}>
        {TAB_ICONS[id]}<span>{label}</span>{id === "dictionary" && s.dictionary.length > 0 && <span className="chip">{s.dictionary.length}</span>}
      </button>
    ))}
  </nav>
  <div className="settings-body" role="tabpanel">{/* tab content */}</div>
  <footer className="settings-foot">{/* Open data folder link, Cancel, Save (btn primary) */}</footer>
</div>
```

`TAB_ICONS = { general: <IconAdjustments size={18}/>, mic: <IconMicrophone size={18}/>, dictionary: <IconBook size={18}/>, data: <IconDatabase size={18}/> }`. CSS:

```css
.settings { width: min(760px, 94vw); height: min(560px, 90vh); display: grid; grid-template-columns: 190px 1fr; grid-template-rows: 1fr auto; overflow: hidden; box-shadow: var(--shadow-dialog); }
.settings-nav { grid-row: 1 / 3; background: var(--sidebar); border-right: 1px solid var(--line); padding: 16px 10px; display: grid; align-content: start; gap: 2px; }
.settings-nav button { display: flex; align-items: center; gap: 10px; height: 38px; padding: 0 10px; border: 0; border-radius: var(--r-ctl); background: transparent; color: var(--muted); cursor: pointer; text-align: left; }
.settings-nav button.on { background: var(--card-raised); color: var(--text); box-shadow: inset 2px 0 0 var(--accent); }
.settings-nav .chip { margin-left: auto; }
.settings-body { padding: 20px 24px; overflow-y: auto; display: grid; align-content: start; gap: 14px; }
.settings-foot { display: flex; align-items: center; gap: 8px; padding: 12px 24px; border-top: 1px solid var(--line); }
.settings-foot .link { margin-right: auto; }
.group { padding: 14px 16px; display: grid; gap: 12px; }
.group h3 { margin: 0; }
.setting-row { display: flex; align-items: center; justify-content: space-between; gap: 16px; }
.setting-row small { display: block; color: var(--faint); }
```

- [ ] **Step 2: General tab** — group existing fields into `<section className="group card"><h3 className="label">Recording</h3>…</section>` cards: Recording (hotkey picker, chime, compress audio), Language and model, Export, Startup and updates. Each checkbox → `<label className="setting-row"><span>Title<small>help</small></span><input type="checkbox" className="switch" checked=… onChange=… /></label>` (same state handlers). Model select → radio cards:

```tsx
<div className="model-cards" role="radiogroup" aria-label="Speech model">
  {status?.model.options.map((o) => (
    <label key={o.id} className={`model-card card ${s.model === o.id ? "on" : ""}`}>
      <input type="radio" name="model" value={o.id} checked={s.model === o.id} onChange={() => set("model", o.id)} />
      <strong>{o.label.split(" (")[0]}</strong>
      <span className="num">{bytes(o.size)}</span>
      {o.id === "large-v3-turbo-q8_0" && <span className="chip">Recommended</span>}
    </label>
  ))}
</div>
```

CSS: `.model-cards { display: grid; grid-template-columns: repeat(3, 1fr); gap: 8px; } .model-card { padding: 10px 12px; display: grid; gap: 4px; cursor: pointer; } .model-card input { position: absolute; opacity: 0; } .model-card.on { border-color: var(--accent); box-shadow: 0 0 0 3px var(--glow); }`. Keep the existing model help text under it. Inputs/selects get `className="input"` / `"select"`.

- [ ] **Step 3: Microphone** — in `MicPanel`, keep a rolling `history` of the last 32 levels (state array updated in the `mic-level` listener, scaled like the overlay: `Math.round(Math.sqrt(v * 6) * 255)`), and replace the meter with:

```tsx
<div className="mic-wave card">
  <div className="good-band" aria-hidden="true" />
  <Waveform peaks={testing ? history : null} bars={32} height={56} tone={verdict.tone === "bad" ? "amber" : "accent"} />
</div>
<p className={`mic-verdict ${verdict.tone}`}>{testing ? (loudest > 0 ? verdict.text : "Say a sentence in your normal voice…") : "Press Test microphone and talk."}</p>
```

`.mic-wave { position: relative; padding: 12px 16px; } .good-band { position: absolute; left: 16px; right: 16px; top: 30%; height: 40%; border-radius: 6px; background: var(--glow); } .mic-verdict { font-size: 15px; font-weight: 600; margin: 0; } .mic-verdict.good { color: var(--good); } .mic-verdict.ok { color: var(--amber-text); } .mic-verdict.bad { color: var(--rec); }`. Check `levelVerdict`'s tone values (`format.ts`) and match the class names to them.

- [ ] **Step 4: Dictionary** — each word row: word, then chips for `heard` with an × button each (`onClick` removes that form), then a small inline input "+ add" (on Enter adds the trimmed value to `heard`), then Remove (`icon-btn` with `IconTrash`). Empty state: `<div className="dict-empty card"><IconBook size={20} aria-hidden="true" /><p>Add names and made-up words, like <em>Obsidian</em>. If Mnemo writes something else, add that too.</p></div>`. Keep the existing `add()` / merge logic.
- [ ] **Step 5: Data and updates** — wrap backup, restore, export-all, version/update blocks in `.group.card` sections; buttons `btn`.
- [ ] **Step 6: Verify** each tab in preview (dark + light, 1200×760 and 900×640): switches toggle and Save persists (mock), model cards select, mic test animates and verdict changes with boost, dictionary chips add/remove, Escape closes. **Commit** — `git commit -am "ui: Night studio settings"`

---

### Task 12: Screenshots, README, landing page

**Files:** Modify `docs/index.html`, `README.md`, `docs/img/*`; create `docs/fonts/` (copy `node_modules/@fontsource-variable/commissioner/files/commissioner-latin-wght-normal.woff2`, `…-greek-wght-normal.woff2` and the package `LICENSE`)

- [ ] **Step 1: Screenshots** with Playwright MCP at 1200×760 (it can only write under `C:\Users\erikf`, so save to `C:\Users\erikf\.playwright-mcp\` and copy): `?shots` memo m2 dark → `docs/img/library.png`; `?shots` m1 dark → `reminder-dark.png`; `?shots` Settings → Dictionary dark → `dictionary.png`; `?shots` m2 light → `library-light.png`. Read each image back and check it before copying.
- [ ] **Step 2: Landing page** — in `docs/index.html` replace the `:root` blocks with the Task 4 token values (dark as the default `:root`, light under `@media (prefers-color-scheme: light)`), add `@font-face { font-family: "Commissioner"; src: url(fonts/commissioner-latin-wght-normal.woff2) format("woff2-variations"); font-weight: 100 900; unicode-range: U+0000-00FF, U+0131, U+0152-0153, U+02BB-02BC, U+02C6, U+02DA, U+02DC, U+2000-206F, U+2074, U+20AC, U+2122, U+2191, U+2193, U+2212, U+2215; }` plus the Greek file with `unicode-range: U+0370-03FF;`, set `body { font-family: "Commissioner", "Segoe UI", system-ui, sans-serif; }`. Add the hero waveform above the screenshot:

```html
<div class="hero-wave" aria-hidden="true">
  <i style="--h:30%;--d:0s"></i><i style="--h:60%;--d:.1s"></i><i style="--h:90%;--d:.2s"></i><i style="--h:50%;--d:.3s"></i>
  <i style="--h:75%;--d:.4s"></i><i style="--h:40%;--d:.5s"></i><i style="--h:85%;--d:.6s"></i><i style="--h:55%;--d:.7s"></i>
  <i style="--h:95%;--d:.8s"></i><i style="--h:35%;--d:.9s"></i><i style="--h:70%;--d:1s"></i><i style="--h:45%;--d:1.1s"></i>
  <i style="--h:80%;--d:1.2s"></i><i style="--h:25%;--d:1.3s"></i><i style="--h:65%;--d:1.4s"></i><i style="--h:50%;--d:1.5s"></i>
</div>
```

```css
.hero-wave { display: flex; justify-content: center; align-items: center; gap: 5px; height: 56px; margin: 0 auto 26px; }
.hero-wave i { width: 5px; height: var(--h); border-radius: 3px; background: var(--accent); animation: breathe 1.8s var(--d) ease-in-out infinite alternate; transform-origin: center; }
@keyframes breathe { from { transform: scaleY(.35); opacity: .6; } to { transform: scaleY(1); opacity: 1; } }
@media (prefers-reduced-motion: reduce) { .hero-wave i { animation: none; } }
```

Cards/buttons in the page use `--card`, `--line`, `--accent`, `--glow`. Add `library-light.png` nowhere new except README.
- [ ] **Step 3: README** — swap the hero image to the new `library.png`, keep the two side images, add `library-light.png` below "What it does" with alt "Light mode". Update "Status" wording to v0.5.
- [ ] **Step 4: Verify** — serve `docs/` with `python -m http.server 8765 --bind 127.0.0.1` from `docs/`, check with Playwright at 1200×760 and 390×844 (dark and light), images sharp, no stretched images, Greek renders in Commissioner (`document.fonts.check('16px Commissioner', 'Σκέψη')` is true). Stop the server.
- [ ] **Step 5: Commit** — `git add docs README.md && git commit -m "docs: Night studio landing page and screenshots"`

---

### Task 13: Release 0.5.0

**Files:** `package.json`, `src-tauri/Cargo.toml`, `src-tauri/tauri.conf.json`, `Cargo.lock`

- [ ] **Step 1: Full checks** — `cargo test --workspace --release`, `cargo clippy --workspace --release` (no new warnings vs. before), `npx tsc --noEmit -p ui`, `npx vitest run`.
- [ ] **Step 2: Bump** `0.4.1` → `0.5.0` in the three files.
- [ ] **Step 3: Build** (background, ~10 min), signing env from the key file without printing it:

```bash
export TAURI_SIGNING_PRIVATE_KEY="$(cat /c/Users/erikf/.tauri/mnemo-updater.key)" TAURI_SIGNING_PRIVATE_KEY_PASSWORD=""
npm run build:gpu > /d/Temp/mnemo-debug/build-gpu-050.log 2>&1; echo gpu=$?
cmd //c "npm run build:cpu" > /d/Temp/mnemo-debug/build-cpu-050.log 2>&1; echo cpu=$?
```

Expected: `gpu=0`, `cpu=0`.
- [ ] **Step 4: Self-test** from PowerShell with CUDA on PATH (`$env:PATH = "C:\Program Files\NVIDIA GPU Computing Toolkit\CUDA\v12.9\bin;" + $env:PATH`), `MNEMO_SELFTEST=1` and `MNEMO_SELFTEST_WAV=<a 16 kHz mono test wav used before>` running `target\release\mnemo.exe`; then confirm in that run's database (`sqlite3` or a short Rust/Python read) that the memo has a 64-byte `peaks` blob. Does not touch the user's running Mnemo (self-test runs may run beside it).
- [ ] **Step 5: Commit, release, push**

```bash
git commit -am "0.5.0: Night studio redesign"
node scripts/release.mjs "New look: Night studio design with waveforms everywhere, a waveform player, restyled overlay and settings."
git tag v0.5.0
GH_TOKEN="$(gh auth token --user Erik-Fazlla)" git -c credential.helper= -c "credential.helper=!gh auth git-credential" push origin main v0.5.0
GH_TOKEN="$(gh auth token --user Erik-Fazlla)" gh release create v0.5.0 --repo Erik-Fazlla/mnemo --title "Mnemo 0.5.0" --notes-file <notes.md> release/0.5.0/*
curl -sL https://github.com/Erik-Fazlla/mnemo/releases/latest/download/latest.json | head -c 80
```

Expected: `"version": "0.5.0"`. Release notes follow the 0.4.1 format (what changed, which file, the "Run anyway" line).
- [ ] **Step 6: Vault** — add a "2026-12-xx — v0.5.0" section to `D:\Obsidian Vault\Projects\Owned\Mnemo.md` and update its `next:`; update the Mnemo row in `D:\Obsidian Vault\Memory\active_projects.md`.

---

## Spec coverage check

| Spec section | Task |
|---|---|
| 1 Visual system (tokens, font, radii, motion, icons, reduced motion) | 4 (+ used in 7–12) |
| 2 Waveform data (peaks, v5, worker, backfill, API) | 1, 2, 3 |
| 3 Shared Waveform component | 5 |
| 4 Main window (split, top bar, list, memo view, player, same day, empty, banner, dialogs) | 6, 7, 8, 9 |
| 5 Overlay (restyle, live waveform, quiet warning, outcome, scale-in) | 10 |
| 6 Settings (sidebar, cards, switches, model cards, mic, dictionary, data) | 11 |
| 7 Landing page and README | 12 |
| 8 Build order / release | 13 |
| 9 Testing | 1, 2, 5 (unit), every task (preview), 13 (end to end) |
