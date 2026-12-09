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
    if (a.paused) a.play().catch(() => setPlaying(false));
    else a.pause();
  };
  const seek = (f: number) => {
    const a = audio.current;
    if (len > 0) {
      const t = f * len;
      if (a) a.currentTime = t;
      setPos(t);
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
        onLoadedMetadata={(e) => {
          const d = e.currentTarget.duration;
          if (Number.isFinite(d) && d > 0) setLen(d);
          e.currentTarget.playbackRate = speed;
        }}
      />
      <button className="play" onClick={toggle} aria-label={playing ? "Pause" : "Play"} title={playing ? "Pause" : "Play"}>
        {playing ? <IconPlayerPauseFilled size={18} /> : <IconPlayerPlayFilled size={18} />}
      </button>
      <Waveform
        peaks={peaks}
        bars={64}
        height={44}
        progress={len ? Math.min(1, pos / len) : 0}
        onSeek={seek}
        label="Playback position"
        className="player-wave"
      />
      <span className="num player-time">
        {duration(pos * 1000)} / {duration(len * 1000)}
      </span>
      <div className="speeds" role="group" aria-label="Playback speed">
        {SPEEDS.map((s) => (
          <button key={s} className={s === speed ? "on" : ""} onClick={() => setSpeed(s)} aria-pressed={s === speed}>
            {s}×
          </button>
        ))}
      </div>
    </div>
  );
}
