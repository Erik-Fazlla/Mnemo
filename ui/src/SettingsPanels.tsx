import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { api, type DictWord, type Settings } from "./api";
import { levelDb, levelVerdict } from "./format";

type Set = <K extends keyof Settings>(k: K, v: Settings[K]) => void;

/** Microphone choice, boost and a live level meter (nothing is recorded or saved). */
export function MicPanel({ s, set }: { s: Settings; set: Set }) {
  const [mics, setMics] = useState<string[] | null>(null);
  const [testing, setTesting] = useState(false);
  const [level, setLevel] = useState(0);
  const [loudest, setLoudest] = useState(0);
  const [error, setError] = useState<string | null>(null);
  const loudRef = useRef(0);

  useEffect(() => {
    api.listMics().then(setMics).catch(() => setMics([]));
    const un = listen<number>("mic-level", (e) => {
      setLevel(e.payload);
      if (e.payload > loudRef.current) {
        loudRef.current = e.payload;
        setLoudest(e.payload);
      }
    });
    return () => {
      un.then((f) => f());
      api.micTestStop().catch(() => {});
    };
  }, []);

  // Restart the test when the device or boost changes, so the meter shows the new setting.
  useEffect(() => {
    if (!testing) return;
    loudRef.current = 0;
    setLoudest(0);
    api.micTestStart(s.micDevice, s.micBoostDb).catch((e) => {
      setError(String(e));
      setTesting(false);
    });
  }, [testing, s.micDevice, s.micBoostDb]);

  const toggle = async () => {
    setError(null);
    if (testing) {
      setTesting(false);
      await api.micTestStop();
      setLevel(0);
    } else {
      setTesting(true);
    }
  };

  const pct = Math.max(0, Math.min(100, ((levelDb(level) + 60) / 60) * 100));
  const verdict = levelVerdict(loudest);

  return (
    <>
      <label className="field">
        <span>Microphone</span>
        <select value={s.micDevice} onChange={(e) => set("micDevice", e.target.value)}>
          <option value="">Windows default{mics && mics[0] ? ` (${mics[0]})` : ""}</option>
          {mics?.map((m) => (
            <option key={m} value={m}>
              {m}
            </option>
          ))}
          {s.micDevice && mics && !mics.includes(s.micDevice) && (
            <option value={s.micDevice}>{s.micDevice} (not connected)</option>
          )}
        </select>
      </label>

      <label className="field">
        <span>
          Boost <strong>{s.micBoostDb > 0 ? "+" : ""}{s.micBoostDb} dB</strong>
        </span>
        <input
          type="range"
          min={-12}
          max={30}
          step={1}
          value={s.micBoostDb}
          onChange={(e) => set("micBoostDb", Number(e.target.value))}
          aria-label="Microphone boost in decibels"
        />
        <small>
          Raise it if your microphone is quiet. Mnemo also evens out quiet recordings before transcribing, so this
          mainly helps very weak mics.
        </small>
      </label>

      <div className="mic-test">
        <button className="ghost" onClick={toggle}>
          {testing ? "Stop test" : "Test microphone"}
        </button>
        <div className={`meter ${testing ? "on" : ""}`} aria-hidden="true">
          <div className="meter-fill" style={{ width: `${testing ? pct : 0}%` }} />
          <div className="meter-zone" title="Good speaking level" />
        </div>
      </div>
      {testing && (
        <small className={`mic-verdict ${verdict.tone}`}>
          {loudest > 0 ? verdict.text : "Say a sentence in your normal voice…"}
        </small>
      )}
      {error && <small className="form-error">{error}</small>}
    </>
  );
}

const splitHeard = (v: string) =>
  v
    .split(",")
    .map((x) => x.trim())
    .filter(Boolean);

/** Words Mnemo should know, and what it wrote instead when it misheard them. */
export function DictionaryPanel({ s, set }: { s: Settings; set: Set }) {
  const [word, setWord] = useState("");
  const [heard, setHeard] = useState("");
  const list = s.dictionary;
  const update = (next: DictWord[]) => set("dictionary", next);

  const add = () => {
    const w = word.trim();
    if (!w) return;
    const h = splitHeard(heard);
    const i = list.findIndex((d) => d.word.toLowerCase() === w.toLowerCase());
    if (i >= 0) {
      const merged = { word: w, heard: [...new Set([...list[i].heard, ...h])] };
      update(list.map((d, j) => (j === i ? merged : d)));
    } else {
      update([...list, { word: w, heard: h }]);
    }
    setWord("");
    setHeard("");
  };

  return (
    <>
      <p className="muted panel-intro">
        Names, products and made-up words Mnemo doesn't know, like <em>Obsidian</em> or <em>Tauri</em>. Mnemo listens
        for them, and if you add what it wrote instead (for example <em>Oxideon</em>), it fixes that in every new memo.
      </p>
      <div className="dict-add">
        <input
          value={word}
          onChange={(e) => setWord(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && add()}
          placeholder="Word, e.g. Obsidian"
          aria-label="Word"
          maxLength={80}
        />
        <input
          value={heard}
          onChange={(e) => setHeard(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && add()}
          placeholder="Mnemo wrote instead (optional), e.g. Oxideon, Οψίντιαν"
          aria-label="What Mnemo wrote instead"
        />
        <button className="ghost" onClick={add} disabled={!word.trim()}>
          Add
        </button>
      </div>
      {list.length === 0 ? (
        <p className="muted">No words yet.</p>
      ) : (
        <ul className="dict-list">
          {list.map((d, i) => (
            <li key={d.word}>
              <strong>{d.word}</strong>
              <input
                value={d.heard.join(", ")}
                onChange={(e) =>
                  update(list.map((x, j) => (j === i ? { ...x, heard: e.target.value.split(",").map((t) => t.trimStart()) } : x)))
                }
                onBlur={() => update(list.map((x, j) => (j === i ? { ...x, heard: splitHeard(x.heard.join(",")) } : x)))}
                placeholder="also fix: …"
                aria-label={`What Mnemo wrote instead of ${d.word}`}
              />
              <button className="link" onClick={() => update(list.filter((_, j) => j !== i))} aria-label={`Remove ${d.word}`}>
                Remove
              </button>
            </li>
          ))}
        </ul>
      )}
      <small className="muted">Changes apply to new memos. To fix an older one, open it and click Transcribe again.</small>
    </>
  );
}
