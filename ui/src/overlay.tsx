import { StrictMode, useEffect, useState } from "react";
import { createRoot } from "react-dom/client";
import { listen } from "@tauri-apps/api/event";
import { IconCheck } from "@tabler/icons-react";
import type { RecorderEvent } from "./api";
import { duration, QUIET_RMS } from "./format";
import { Waveform } from "./Waveform";
import "./theme.css";
import "./overlay.css";

if (import.meta.env.DEV && !("__TAURI_INTERNALS__" in window)) {
  const { installOverlayDemo } = await import("./devmock");
  installOverlayDemo();
}

const BARS = 24;
/** After this long below QUIET_RMS the pill warns that nothing is being heard. */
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
        // Speech RMS is small; scale up and compress for a lively waveform.
        const v = Math.min(255, Math.round(Math.sqrt(e.payload * 6) * 255));
        setLevels((l) => [...l.slice(1), v]);
        setQuietSince((q) => (e.payload < QUIET_RMS ? (q ?? Date.now()) : null));
      }),
    ];
    const t = setInterval(() => setNow(Date.now()), 250);
    return () => {
      clearInterval(t);
      subs.forEach((p) => p.then((un) => un()));
    };
  }, []);

  const quiet = !outcome && quietSince !== null && now - quietSince > QUIET_MS;
  const energy = levels.slice(-6).reduce((a, b) => a + b, 0) / (6 * 255);
  const hint = quiet ? "Can't hear you" : rec.mode === "toggle" ? "Tap to save · Esc cancels" : "Release to save";

  return (
    <div className="stage">
      <div
        className={`pill ${outcome ?? ""} ${quiet ? "quiet" : ""}`}
        style={{ ["--energy" as string]: outcome ? "0" : energy.toFixed(2) }}
      >
        <span className="rec-dot">{outcome === "saved" && <IconCheck size={10} stroke={3.5} />}</span>
        <span className="timer num">{duration(Math.max(0, now - startedAt))}</span>
        <Waveform peaks={levels} bars={BARS} height={22} tone={quiet ? "amber" : "accent"} className="live" />
        <span className="hint">{outcome === "saved" ? "Saved" : outcome === "cancelled" ? "Cancelled" : hint}</span>
      </div>
    </div>
  );
}

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <Overlay />
  </StrictMode>,
);
