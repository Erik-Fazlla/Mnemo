import { StrictMode, useEffect, useState } from "react";
import { createRoot } from "react-dom/client";
import { listen } from "@tauri-apps/api/event";
import type { RecorderEvent } from "./api";
import { duration } from "./format";
import "./theme.css";
import "./overlay.css";

const BARS = 7;

function Overlay() {
  const [rec, setRec] = useState<RecorderEvent>({ recording: false, mode: "hold", startedAt: null });
  const [startedAt, setStartedAt] = useState(Date.now());
  const [now, setNow] = useState(Date.now());
  const [levels, setLevels] = useState<number[]>(Array(BARS).fill(0));

  useEffect(() => {
    const subs = [
      listen<RecorderEvent>("recorder", (e) => {
        setRec((prev) => ({ ...prev, ...e.payload }));
        if (e.payload.startedAt) {
          setStartedAt(e.payload.startedAt);
          setLevels(Array(BARS).fill(0));
        }
      }),
      listen<number>("level", (e) => {
        // speech RMS is small; scale up and compress for a lively meter
        const v = Math.min(1, Math.sqrt(e.payload * 6));
        setLevels((l) => [...l.slice(1), v]);
      }),
    ];
    const t = setInterval(() => setNow(Date.now()), 250);
    return () => {
      clearInterval(t);
      subs.forEach((p) => p.then((un) => un()));
    };
  }, []);

  return (
    <div className="pill">
      <span className="rec-dot" />
      <span className="timer">{duration(Math.max(0, now - startedAt))}</span>
      <span className="meter" aria-hidden>
        {levels.map((v, i) => (
          <i key={i} style={{ transform: `scaleY(${0.15 + v * 0.85})` }} />
        ))}
      </span>
      <span className="hint">{rec.mode === "toggle" ? "Tap to save · Esc cancels" : "Release to save"}</span>
    </div>
  );
}

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <Overlay />
  </StrictMode>,
);
