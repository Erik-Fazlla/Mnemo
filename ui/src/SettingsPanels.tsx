import { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import {
  IconBook,
  IconPlayerStopFilled,
  IconMicrophone,
  IconPlus,
  IconTrash,
  IconX,
} from "@tabler/icons-react";
import {
  api,
  type DictWord,
  type MeaningStatus,
  type ModelProgress,
  type Settings,
} from "./api";
import { bytes, levelVerdict } from "./format";
import { Waveform } from "./Waveform";

type Set = <K extends keyof Settings>(k: K, v: Settings[K]) => void;

const HISTORY = 32;
/** Same scaling as the recording overlay, so both show speech the same way. */
const toBar = (rms: number) =>
  Math.min(255, Math.round(Math.sqrt(rms * 6) * 255));

/** Microphone choice, boost and a live waveform (nothing is recorded or saved). */
export function MicPanel({ s, set }: { s: Settings; set: Set }) {
  const [mics, setMics] = useState<string[] | null>(null);
  const [testing, setTesting] = useState(false);
  const [history, setHistory] = useState<number[]>(Array(HISTORY).fill(0));
  const [loudest, setLoudest] = useState(0);
  const [error, setError] = useState<string | null>(null);
  const loudRef = useRef(0);

  useEffect(() => {
    api
      .listMics()
      .then(setMics)
      .catch(() => setMics([]));
    const un = listen<number>("mic-level", (e) => {
      setHistory((h) => [...h.slice(1), toBar(e.payload)]);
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

  // Restart the test when the device or boost changes, so the waveform shows the new setting.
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
      setHistory(Array(HISTORY).fill(0));
    } else {
      setTesting(true);
    }
  };

  const verdict = levelVerdict(loudest);

  return (
    <>
      <section className="group card">
        <h3 className="label">Input</h3>
        <label className="field">
          <span>Microphone</span>
          <select
            className="select"
            value={s.micDevice}
            onChange={(e) => set("micDevice", e.target.value)}
          >
            <option value="">
              Windows default{mics && mics[0] ? ` (${mics[0]})` : ""}
            </option>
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
          <span className="field-head">
            Boost
            <strong className="num">
              {s.micBoostDb > 0 ? "+" : ""}
              {s.micBoostDb} dB
            </strong>
          </span>
          <input
            type="range"
            className="range"
            min={-12}
            max={30}
            step={1}
            value={s.micBoostDb}
            onChange={(e) => set("micBoostDb", Number(e.target.value))}
            aria-label="Microphone boost in decibels"
          />
          <small>
            Raise it if your microphone is quiet. Mnemo also evens out quiet
            recordings, so this mainly helps very weak mics.
          </small>
        </label>
      </section>

      <section className="group card">
        <div className="group-head">
          <h3 className="label">Test</h3>
          <button
            className={`btn ${testing ? "" : "primary"}`}
            onClick={toggle}
          >
            {testing ? (
              <IconPlayerStopFilled size={14} aria-hidden="true" />
            ) : (
              <IconMicrophone size={16} aria-hidden="true" />
            )}
            {testing ? "Stop test" : "Test microphone"}
          </button>
        </div>
        <div className="mic-wave">
          <div
            className="good-band"
            aria-hidden="true"
            title="Good speaking level"
          />
          <Waveform
            peaks={testing ? history : null}
            bars={HISTORY}
            height={56}
            tone={
              testing && loudest > 0 && verdict.tone === "bad"
                ? "amber"
                : "accent"
            }
          />
        </div>
        <p
          className={`mic-verdict ${testing && loudest > 0 ? verdict.tone : ""}`}
          aria-live="polite"
        >
          {!testing
            ? "Press Test microphone and talk. Nothing is recorded."
            : loudest > 0
              ? verdict.text
              : "Say a sentence in your normal voice…"}
        </p>
        {error && <small className="form-error">{error}</small>}
      </section>
    </>
  );
}

const splitHeard = (v: string) =>
  v
    .split(",")
    .map((x) => x.trim())
    .filter(Boolean);

/** One word: its misheard forms as removable chips, plus an inline field to add another. */
function WordRow({
  d,
  onChange,
  onRemove,
}: {
  d: DictWord;
  onChange: (d: DictWord) => void;
  onRemove: () => void;
}) {
  const [draft, setDraft] = useState("");
  const addHeard = () => {
    const h = splitHeard(draft).filter(
      (x) => !d.heard.some((y) => y.toLowerCase() === x.toLowerCase()),
    );
    if (h.length) onChange({ ...d, heard: [...d.heard, ...h] });
    setDraft("");
  };
  return (
    <li>
      <strong className="dict-word">{d.word}</strong>
      <div className="dict-heard">
        {d.heard.map((h) => (
          <span key={h} className="chip">
            {h}
            <button
              className="chip-x"
              onClick={() =>
                onChange({ ...d, heard: d.heard.filter((x) => x !== h) })
              }
              aria-label={`Stop fixing ${h}`}
            >
              <IconX size={11} />
            </button>
          </span>
        ))}
        <input
          className="heard-add"
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") {
              e.preventDefault();
              addHeard();
            }
          }}
          onBlur={addHeard}
          placeholder={d.heard.length ? "+ add" : "+ what Mnemo wrote instead"}
          aria-label={`What Mnemo wrote instead of ${d.word}`}
        />
      </div>
      <button
        className="icon-btn danger"
        onClick={onRemove}
        aria-label={`Remove ${d.word}`}
        title="Remove"
      >
        <IconTrash size={16} />
      </button>
    </li>
  );
}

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
      <p className="panel-intro">
        Names, products and made-up words Mnemo doesn't know, like{" "}
        <em>Obsidian</em> or <em>Tauri</em>. Mnemo listens for them, and if you
        add what it wrote instead (for example <em>Oxideon</em>), it fixes that
        in every new memo.
      </p>
      <div className="dict-add card">
        <input
          className="input"
          value={word}
          onChange={(e) => setWord(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && add()}
          placeholder="Word, e.g. Obsidian"
          aria-label="Word"
          maxLength={80}
        />
        <input
          className="input"
          value={heard}
          onChange={(e) => setHeard(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && add()}
          placeholder="Wrote instead (optional), e.g. Oxideon"
          aria-label="What Mnemo wrote instead"
        />
        <button className="btn primary" onClick={add} disabled={!word.trim()}>
          <IconPlus size={16} aria-hidden="true" />
          Add
        </button>
      </div>
      {list.length === 0 ? (
        <div className="dict-empty card">
          <IconBook size={20} aria-hidden="true" />
          <p>
            Add names and made-up words, like <em>Obsidian</em>. If Mnemo writes
            something else, add that too.
          </p>
        </div>
      ) : (
        <ul className="dict-list card">
          {list.map((d, i) => (
            <WordRow
              key={d.word}
              d={d}
              onChange={(nd) => update(list.map((x, j) => (j === i ? nd : x)))}
              onRemove={() => update(list.filter((_, j) => j !== i))}
            />
          ))}
        </ul>
      )}
      <small className="help">
        Changes apply to new memos. To fix an older one, open it and click
        Transcribe again.
      </small>
    </>
  );
}

/** Bytes downloaded before each file starts (model, tokenizer, runtime), and in all. */
const MEANING_BEFORE: Record<string, number> = {
  "meaning-model": 0,
  "meaning-tokenizer": 118_054_609,
  "meaning-runtime": 135_137_522,
};
const MEANING_TOTAL_BYTES = 151_612_498;

/** Optional "search by meaning" model: download, indexing progress, remove. */
export function MeaningPanel() {
  const [m, setM] = useState<MeaningStatus | null>(null);
  const [progress, setProgress] = useState<{
    done: number;
    total: number;
  } | null>(null);
  const [error, setError] = useState("");
  const load = useCallback(
    () =>
      api
        .meaningStatus()
        .then(setM)
        .catch((e) => setError(String(e))),
    [],
  );
  useEffect(() => {
    load();
    const subs = [
      listen("meaning-progress", () => load()),
      listen<ModelProgress>("model-progress", (e) => {
        if (!e.payload.id.startsWith("meaning-")) return;
        // Three files, shown as one download.
        const before = MEANING_BEFORE[e.payload.id] ?? 0;
        if (e.payload.state === "downloading")
          setProgress({
            done: before + e.payload.downloaded,
            total: MEANING_TOTAL_BYTES,
          });
        if (e.payload.state === "error")
          setError(`Download failed: ${e.payload.error}`);
        if (e.payload.state === "ready") load();
      }),
    ];
    return () => subs.forEach((p) => p.then((un) => un()));
  }, [load]);
  if (!m) return null;
  return (
    <section className="group card">
      <h3 className="label">Search by meaning</h3>
      <p className="help">
        Finds memos about the same thing in other words or the other language:
        “pricing” finds “πόσα να χρεώσω”. A small model ({bytes(m.size)}) that
        runs on this PC; nothing is sent anywhere.
      </p>
      {!m.supported ? (
        <small className="help">
          Search by meaning needs a 64-bit Intel or AMD processor. Search works
          as before.
        </small>
      ) : m.installed ? (
        <div className="folder-row">
          <small className="help num">
            {m.indexed >= m.total
              ? `On. All ${m.total} memos are searchable by meaning.`
              : `On. Reading memos: ${m.indexed} of ${m.total}…`}
          </small>
          <span className="spacer" />
          <button
            className="btn"
            onClick={() =>
              api
                .removeMeaning()
                .then(load)
                .catch((e) => setError(String(e)))
            }
          >
            Remove
          </button>
        </div>
      ) : (
        <div className="folder-row">
          <button
            className="btn primary"
            disabled={m.downloading}
            onClick={() => {
              setError("");
              api
                .downloadMeaning()
                .then(load)
                .catch((e) => setError(String(e)));
            }}
          >
            {m.downloading ? "Downloading…" : `Download (${bytes(m.size)})`}
          </button>
          {m.downloading && progress && progress.total > 0 && (
            <small className="help num">
              {Math.round((progress.done / progress.total) * 100)}%
            </small>
          )}
        </div>
      )}
      {error && <small className="help">{error}</small>}
    </section>
  );
}
