import { useRef } from "react";
import { barHeight, resample, seekFraction } from "./waveMath";

type Props = {
  peaks: number[] | null;
  bars: number;
  height: number;
  /** 0..1; bars before it are drawn in the accent colour. Omit for a fully lit waveform. */
  progress?: number;
  onSeek?: (fraction: number) => void;
  tone?: "accent" | "amber" | "muted";
  className?: string;
  label?: string;
};

/** Shared waveform for list rows, the player, the overlay and the mic test. Missing peaks draw a dotted line, or a flat seekable track in the player. */
export function Waveform({ peaks, bars, height, progress, onSeek, tone = "accent", className = "", label }: Props) {
  const ref = useRef<HTMLDivElement>(null);
  if (!peaks && !onSeek) {
    return <div className={`wave wave-empty ${className}`} style={{ height }} aria-hidden="true" />;
  }
  // A seekable waveform without points (older memo, not backfilled yet) stays usable as a flat track.
  const values = peaks ? resample(peaks, bars) : Array<number>(bars).fill(0);
  const cut = progress === undefined ? bars : Math.round(progress * bars);
  const seek = (clientX: number) => {
    const r = ref.current?.getBoundingClientRect();
    if (r && onSeek) onSeek(seekFraction(clientX, r.left, r.width));
  };
  const interactive = onSeek
    ? {
        role: "slider",
        "aria-label": label,
        "aria-valuemin": 0,
        "aria-valuemax": 100,
        "aria-valuenow": Math.round((progress ?? 0) * 100),
        tabIndex: 0,
        onPointerDown: (e: React.PointerEvent<HTMLDivElement>) => {
          e.currentTarget.setPointerCapture(e.pointerId);
          seek(e.clientX);
        },
        onPointerMove: (e: React.PointerEvent<HTMLDivElement>) => {
          if (e.buttons) seek(e.clientX);
        },
        onKeyDown: (e: React.KeyboardEvent<HTMLDivElement>) => {
          if (e.key === "ArrowRight") onSeek(Math.min(1, (progress ?? 0) + 0.05));
          if (e.key === "ArrowLeft") onSeek(Math.max(0, (progress ?? 0) - 0.05));
        },
      }
    : { "aria-hidden": true as const };
  return (
    <div ref={ref} className={`wave wave-${tone} ${onSeek ? "seekable" : ""} ${className}`} style={{ height }} {...interactive}>
      {values.map((v, i) => (
        <i key={i} className={i < cut ? "on" : ""} style={{ height: barHeight(v, height) }} />
      ))}
    </div>
  );
}
