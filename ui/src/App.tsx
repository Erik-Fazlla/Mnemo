import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { ask } from "@tauri-apps/plugin-dialog";
import { api, audioSrc, type AppCount, type AppStatus, type Memo, type MemoDetail, type ModelProgress, type RecorderEvent, type UpdateInfo } from "./api";
import { appName, bytes, contextMatches, dayLabel as dayLabelShort, duration, fromLocalInput, fullDate, groupByDay, highlight, languageName, preview, reminderLabel, timeLabel, toLocalInput } from "./format";
import { SettingsDialog, type Tab as SettingsTab } from "./Settings";

interface Toast {
  id: number;
  text: string;
  action?: { label: string; run: () => void };
}

export function App() {
  const [memos, setMemos] = useState<Memo[]>([]);
  const [query, setQuery] = useState("");
  const [appFilter, setAppFilter] = useState("");
  const [apps, setApps] = useState<AppCount[]>([]);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [status, setStatus] = useState<AppStatus | null>(null);
  const [progress, setProgress] = useState<ModelProgress | null>(null);
  const [recorder, setRecorder] = useState<RecorderEvent>({ recording: false, mode: "hold", startedAt: null });
  const [toasts, setToasts] = useState<Toast[]>([]);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [settingsTab, setSettingsTab] = useState<SettingsTab>("general");
  const openSettings = (tab: SettingsTab = "general") => {
    setSettingsTab(tab);
    setSettingsOpen(true);
  };
  const [trashOpen, setTrashOpen] = useState(false);
  const [update, setUpdate] = useState<UpdateInfo | null>(null);
  const [installing, setInstalling] = useState(false);
  const searchRef = useRef<HTMLInputElement>(null);
  const queryRef = useRef(query);
  queryRef.current = query;
  const appRef = useRef(appFilter);
  appRef.current = appFilter;

  const toast = useCallback((text: string, action?: Toast["action"]) => {
    const id = Date.now() + Math.random();
    setToasts((t) => [...t, { id, text, action }]);
    setTimeout(() => setToasts((t) => t.filter((x) => x.id !== id)), action ? 7000 : 5000);
  }, []);

  const requestSeq = useRef(0);
  const reload = useCallback(async () => {
    const seq = ++requestSeq.current;
    const q = queryRef.current.trim();
    try {
      const app = appRef.current;
      const [rows, st, appList] = await Promise.all([q ? api.search(q, app) : api.list(app), api.status(), api.apps()]);
      if (seq !== requestSeq.current) return; // a newer request superseded this one
      setMemos(rows);
      setStatus(st);
      setApps(appList);
    } catch (e) {
      toast(String(e));
    }
  }, [toast]);

  useEffect(() => {
    const t = setTimeout(reload, query ? 180 : 0);
    return () => clearTimeout(t);
  }, [query, appFilter, reload]);

  useEffect(() => {
    const subs = [
      listen("memos-changed", () => reload()),
      listen<RecorderEvent>("recorder", (e) => setRecorder(e.payload)),
      listen<ModelProgress>("model-progress", (e) => {
        setProgress(e.payload);
        if (e.payload.state === "ready" || e.payload.state === "error") reload();
        if (e.payload.state === "error") toast(`Model download failed: ${e.payload.error}`);
      }),
      listen<string>("notice", (e) => toast(e.payload)),
      listen<UpdateInfo>("update-available", (e) => setUpdate(e.payload)),
    ];
    return () => subs.forEach((p) => p.then((un) => un()));
  }, [reload, toast]);

  // Keep a valid selection: default to the newest memo.
  useEffect(() => {
    if (!memos.length) setSelectedId(null);
    else if (!selectedId || !memos.some((m) => m.id === selectedId)) setSelectedId(memos[0].id);
  }, [memos, selectedId]);

  // Keyboard: Ctrl+F / Ctrl+K search, arrows move through the list.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && (e.key === "f" || e.key === "k")) {
        e.preventDefault();
        searchRef.current?.focus();
        searchRef.current?.select();
        return;
      }
      const tag = (e.target as HTMLElement).tagName;
      if (tag === "TEXTAREA" || (tag === "INPUT" && e.target !== searchRef.current)) return;
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        e.preventDefault();
        const i = memos.findIndex((m) => m.id === selectedId);
        const next = memos[Math.min(memos.length - 1, Math.max(0, i + (e.key === "ArrowDown" ? 1 : -1)))];
        if (next) {
          setSelectedId(next.id);
          document.getElementById(`memo-${next.id}`)?.scrollIntoView({ block: "nearest" });
        }
      }
      if (e.key === "Escape" && e.target === searchRef.current) setQuery("");
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [memos, selectedId]);

  const groups = useMemo(() => groupByDay(memos), [memos]);
  const lastDeleted = useRef<string | null>(null);
  const [newNoteId, setNewNoteId] = useState<string | null>(null);

  const remove = useCallback(
    async (m: Memo) => {
      await api.remove(m.id);
      lastDeleted.current = m.id;
      toast("Memo moved to Trash", {
        label: "Undo",
        run: async () => {
          await api.restore(m.id);
          setSelectedId(m.id);
        },
      });
    },
    [toast],
  );

  const newNote = useCallback(async () => {
    setQuery("");
    const id = await api.createNote();
    queryRef.current = "";
    await reload(); // the note must be in the list before it is selected, or selection snaps away
    setNewNoteId(id);
    setSelectedId(id);
  }, [reload]);

  // Delete removes the selected memo, Ctrl+Z brings back the last one, Ctrl+N starts a typed note.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const tag = (e.target as HTMLElement).tagName;
      const typing = tag === "TEXTAREA" || tag === "INPUT" || tag === "SELECT";
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "n") {
        e.preventDefault();
        newNote();
        return;
      }
      if (typing || document.querySelector(".modal")) return;
      if (e.key === "Delete" && selectedId) {
        const m = memos.find((x) => x.id === selectedId);
        if (m) {
          e.preventDefault();
          remove(m);
        }
      }
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "z" && lastDeleted.current) {
        e.preventDefault();
        const id = lastDeleted.current;
        lastDeleted.current = null;
        api.restore(id).then(() => setSelectedId(id));
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [memos, selectedId, remove, newNote]);

  const modelMissing = status && !status.model.installed;
  const downloading = progress?.state === "downloading" || progress?.state === "verifying" || status?.model.downloading;

  return (
    <div className="app">
      <header className="topbar">
        <div className="brand">
          <span className="brand-mark" aria-hidden />
          Mnemo
        </div>
        <div className="search">
          <SearchIcon />
          <input
            ref={searchRef}
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="Search your thoughts…"
            aria-label="Search memos"
            spellCheck={false}
          />
          {query && (
            <button className="icon-btn" onClick={() => setQuery("")} aria-label="Clear search">
              ×
            </button>
          )}
        </div>
        <button className="ghost note-btn" onClick={newNote} title="New typed note (Ctrl+N)">
          + Note
        </button>
        <button
          className={`record-btn ${recorder.recording ? "is-recording" : ""}`}
          onClick={() => api.toggleRecording()}
          title={`Or press ${status?.hotkey ?? "the hotkey"} anywhere`}
        >
          <span className="dot" />
          {recorder.recording ? "Stop" : "Record"}
        </button>
        <button className="icon-btn" onClick={() => openSettings()} aria-label="Settings" title="Settings">
          <GearIcon />
        </button>
      </header>

      {update && (
        <div className="banner">
          <div>
            <strong>Mnemo {update.version} is available.</strong>
            <span>
              {installing
                ? "Downloading… Mnemo restarts by itself when the update is installed."
                : "It installs in a few seconds and keeps all your memos and settings."}
            </span>
          </div>
          <button className="ghost" onClick={() => setUpdate(null)} disabled={installing}>
            Later
          </button>
          <button
            className="primary"
            disabled={installing}
            onClick={async () => {
              setInstalling(true);
              try {
                await api.installUpdate();
              } catch (e) {
                toast(String(e));
                setInstalling(false);
              }
            }}
          >
            Install and restart
          </button>
        </div>
      )}

      {modelMissing && (
        <div className="banner">
          <div>
            <strong>One more step: download the speech model.</strong>
            <span>
              {status.model.selected.label}. It downloads once, then Mnemo works fully offline. Recordings made
              before it finishes are kept and transcribed afterwards.
            </span>
            {downloading && progress && (
              <div className="progress" aria-label="Download progress">
                <div style={{ width: `${(100 * progress.downloaded) / progress.total}%` }} />
                <em>
                  {progress.state === "verifying"
                    ? "Verifying…"
                    : `${bytes(progress.downloaded)} of ${bytes(progress.total)}`}
                </em>
              </div>
            )}
          </div>
          {!downloading && (
            <button className="primary" onClick={() => api.downloadModel().then(reload)}>
              Download
            </button>
          )}
        </div>
      )}

      <main className="panes">
        <nav className="list" aria-label="Memos">
          {(apps.length > 1 || appFilter) && (
            <div className="list-filter">
              <select value={appFilter} onChange={(e) => setAppFilter(e.target.value)} aria-label="Show memos recorded in">
                <option value="">All apps</option>
                {appFilter && !apps.some((a) => a.appExe.toLowerCase() === appFilter.toLowerCase()) && (
                  <option value={appFilter}>{appName(appFilter)}</option>
                )}
                {apps.map((a) => (
                  <option key={a.appExe} value={a.appExe}>
                    {appName(a.appExe)} ({a.count})
                  </option>
                ))}
              </select>
            </div>
          )}
          {status && status.queue > 0 && !modelMissing && (
            <div className="queue-note">
              Transcribing {status.queue} memo{status.queue > 1 ? "s" : ""}…
            </div>
          )}
          {groups.map((g) => (
            <section key={g.key}>
              <h2 className="day">{g.label}</h2>
              {g.memos.map((m) => (
                <button
                  id={`memo-${m.id}`}
                  key={m.id}
                  className={`row ${m.id === selectedId ? "selected" : ""}`}
                  onClick={() => setSelectedId(m.id)}
                >
                  <div className="row-meta">
                    <span className="time">{timeLabel(m.startedAt)}</span>
                    <span className="len">{duration(m.durationMs)}</span>
                    <StatusChip memo={m} />
                    {m.reminder && !m.reminder.fired && (
                      <span className="chip bell" title={`Reminder: ${reminderLabel(m.reminder.dueAt)}`}>
                        <BellIcon /> {reminderLabel(m.reminder.dueAt)}
                      </span>
                    )}
                    {m.context?.appExe && (
                      <span className="app" title={m.context.windowTitle ?? undefined}>
                        {appName(m.context.appExe)}
                      </span>
                    )}
                  </div>
                  {query.trim() && m.context?.windowTitle && contextMatches(m.context, query) && (
                    <div className="row-ctx">
                      in <Highlighted text={m.context.windowTitle} query={query} />
                    </div>
                  )}
                  <div className="row-text">
                    {m.transcript ? (
                      <Highlighted text={preview(m)} query={query} />
                    ) : (
                      <span className="muted">{placeholderText(m)}</span>
                    )}
                  </div>
                </button>
              ))}
            </section>
          ))}
          {!memos.length && <EmptyList searching={!!query.trim() || !!appFilter} hotkey={status?.hotkey} openSettings={openSettings} />}
          <button className="trash-link link" onClick={() => setTrashOpen(true)}>
            Trash
          </button>
        </nav>

        <section className="detail">
          {selectedId ? (
            <Detail
              key={selectedId}
              id={selectedId}
              onDelete={remove}
              toast={toast}
              autoFocus={selectedId === newNoteId}
              onFilterApp={(exe) => {
                setQuery("");
                setAppFilter(exe);
              }}
            />
          ) : (
            <div className="detail-empty">Select a memo</div>
          )}
        </section>
      </main>

      <div className="toasts" role="status" aria-live="polite">
        {toasts.map((t) => (
          <div key={t.id} className="toast">
            <span>{t.text}</span>
            {t.action && (
              <button
                onClick={() => {
                  t.action!.run();
                  setToasts((x) => x.filter((y) => y.id !== t.id));
                }}
              >
                {t.action.label}
              </button>
            )}
          </div>
        ))}
      </div>

      {trashOpen && <TrashDialog onClose={() => setTrashOpen(false)} toast={toast} />}

      {settingsOpen && (
        <SettingsDialog
          onClose={() => setSettingsOpen(false)}
          onSaved={() => {
            setSettingsOpen(false);
            toast("Settings saved");
            reload();
          }}
          status={status}
          initialTab={settingsTab}
        />
      )}
    </div>
  );
}

function placeholderText(m: Memo): string {
  switch (m.status) {
    case "recording":
      return "Recording…";
    case "recorded":
      return "Waiting to be transcribed";
    case "transcribing":
      return "Transcribing…";
    case "failed":
      return "Transcription failed";
    default:
      return "No speech detected";
  }
}

function StatusChip({ memo }: { memo: Memo }) {
  const map: Partial<Record<Memo["status"], [string, string]>> = {
    recording: ["chip rec", "Recording"],
    recorded: ["chip wait", "Queued"],
    transcribing: ["chip wait", "Transcribing"],
    failed: ["chip fail", "Failed"],
  };
  const c = map[memo.status];
  if (c) return <span className={c[0]}>{c[1]}</span>;
  if (memo.edited) return <span className="chip edited">Edited</span>;
  return null;
}

function Highlighted({ text, query }: { text: string; query: string }) {
  return (
    <>
      {highlight(text, query).map((p, i) => (p.hit ? <mark key={i}>{p.text}</mark> : <span key={i}>{p.text}</span>))}
    </>
  );
}

function EmptyList({
  searching,
  hotkey,
  openSettings,
}: {
  searching: boolean;
  hotkey?: string;
  openSettings: (tab: SettingsTab) => void;
}) {
  if (searching) return <div className="empty">No memos match your search.</div>;
  return (
    <div className="empty">
      <p className="empty-title">Your thought inbox is empty</p>
      <ol className="start-steps">
        <li>
          <strong>Talk.</strong> Press <kbd>{hotkey ?? "Ctrl+Alt+Space"}</kbd> in any app: hold it while you talk, or tap
          once to start and again to stop.
        </li>
        <li>
          <strong>Check your mic.</strong> A quiet microphone makes mistakes.{" "}
          <button className="link" onClick={() => openSettings("mic")}>
            Test it
          </button>
        </li>
        <li>
          <strong>Teach it your words.</strong> Names and made-up words go in the{" "}
          <button className="link" onClick={() => openSettings("dictionary")}>
            Dictionary
          </button>
          .
        </li>
        <li>
          <strong>Ask for a reminder.</strong> Say "remind me tomorrow at 9 to call Nikos" and Mnemo will notify you.
        </li>
        <li>
          <strong>Can't talk?</strong> <kbd>Ctrl+N</kbd> writes a note instead.
        </li>
      </ol>
    </div>
  );
}

function BellIcon() {
  return (
    <svg width="12" height="12" viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round">
      <path d="M6 8a6 6 0 1 1 12 0c0 7 3 9 3 9H3s3-2 3-9" />
      <path d="M10.3 21a1.94 1.94 0 0 0 3.4 0" />
    </svg>
  );
}

const HOUR = 60 * 60 * 1000;

/** Next 09:00 after now (tomorrow morning). */
function tomorrowMorning(now = Date.now()): number {
  const d = new Date(now);
  d.setDate(d.getDate() + 1);
  d.setHours(9, 0, 0, 0);
  return d.getTime();
}

function ReminderBar({ memo, toast, onChanged }: { memo: MemoDetail; toast: (t: string) => void; onChanged: () => void }) {
  const r = memo.reminder;
  const [editing, setEditing] = useState(false);
  const [value, setValue] = useState("");
  const set = async (dueAt: number | null) => {
    try {
      await api.setReminder(memo.id, dueAt);
      setEditing(false);
      onChanged();
      if (dueAt) toast(`Reminder set for ${reminderLabel(dueAt)}`);
    } catch (e) {
      toast(String(e));
    }
  };
  const startEdit = () => {
    setValue(toLocalInput(r && !r.fired ? r.dueAt : tomorrowMorning()));
    setEditing(true);
  };

  if (editing) {
    const due = fromLocalInput(value);
    return (
      <div className="reminder-bar">
        <BellIcon />
        <input type="datetime-local" value={value} onChange={(e) => setValue(e.target.value)} aria-label="Remind me at" autoFocus />
        <button className="primary" disabled={!due || due <= Date.now()} onClick={() => due && set(due)}>
          Set reminder
        </button>
        <button className="ghost" onClick={() => setEditing(false)}>
          Cancel
        </button>
      </div>
    );
  }
  if (!r) {
    return (
      <div className="reminder-bar empty">
        <button className="link" onClick={startEdit}>
          <BellIcon /> Add a reminder
        </button>
        <span className="muted small">or say “remind me tomorrow at 9…” / «θύμισέ μου αύριο στις 9…» in a memo</span>
      </div>
    );
  }
  if (r.fired) {
    return (
      <div className="reminder-bar fired">
        <BellIcon />
        <span>Reminded {reminderLabel(r.dueAt)}</span>
        <span className="spacer" />
        <button className="ghost" onClick={() => set(Date.now() + HOUR)}>
          Again in 1 hour
        </button>
        <button className="ghost" onClick={() => set(tomorrowMorning())}>
          Tomorrow 9:00
        </button>
        <button className="link" onClick={startEdit}>
          Other time…
        </button>
        <button className="link" onClick={() => set(null)}>
          Clear
        </button>
      </div>
    );
  }
  return (
    <div className="reminder-bar on">
      <BellIcon />
      <span>
        Reminder <strong>{reminderLabel(r.dueAt)}</strong>
        {r.source === "auto" && <span className="muted small"> · from what you said</span>}
      </span>
      <span className="spacer" />
      <button className="link" onClick={startEdit}>
        Change
      </button>
      <button className="link" onClick={() => set(null)}>
        Remove
      </button>
    </div>
  );
}

const RATES = [1, 1.25, 1.5, 2];

function Detail({
  id,
  onDelete,
  toast,
  autoFocus,
  onFilterApp,
}: {
  id: string;
  onDelete: (m: Memo) => void;
  toast: (t: string) => void;
  autoFocus?: boolean;
  onFilterApp: (appExe: string) => void;
}) {
  const [memo, setMemo] = useState<MemoDetail | null>(null);
  const [text, setText] = useState("");
  const [saving, setSaving] = useState(false);
  const [rate, setRate] = useState(1);
  const audioRef = useRef<HTMLAudioElement>(null);
  // What the textarea shows, and what the database is known to hold. They differ = unsaved.
  const textRef = useRef("");
  const savedRef = useRef("");
  const loadedRef = useRef(false);

  const load = useCallback(async () => {
    const m = await api.get(id);
    loadedRef.current = true;
    setMemo(m);
    const server = m?.transcript ?? "";
    if (textRef.current === savedRef.current) {
      // No unsaved typing: follow the database (e.g. a transcript that just arrived).
      textRef.current = server;
      setText(server);
    }
    savedRef.current = server;
  }, [id]);

  const save = useCallback(
    async (value: string) => {
      if (value === savedRef.current) return;
      setSaving(true);
      try {
        await api.updateTranscript(id, value);
        savedRef.current = value;
      } catch (e) {
        toast(`Could not save: ${e}`);
      } finally {
        setSaving(textRef.current !== savedRef.current);
      }
    },
    [id, toast],
  );

  useEffect(() => {
    load();
    const un = listen("memos-changed", () => load());
    return () => {
      un.then((f) => f());
    };
  }, [load]);

  // Autosave 700 ms after typing stops.
  useEffect(() => {
    if (text === savedRef.current) return;
    const t = setTimeout(() => save(text), 700);
    return () => clearTimeout(t);
  }, [text, save]);

  // Leaving this memo (switching, searching, closing) flushes any unsaved edit immediately,
  // and drops a typed note that was never written in.
  useEffect(
    () => () => {
      if (textRef.current !== savedRef.current) {
        api.updateTranscript(id, textRef.current).catch(() => {});
      } else if (loadedRef.current && !textRef.current.trim()) {
        // Only after the note was actually shown: React dev mode runs this cleanup right after mount.
        api.discardEmptyNote(id).catch(() => {});
      }
    },
    [id],
  );

  useEffect(() => {
    if (audioRef.current) audioRef.current.playbackRate = rate;
  }, [rate]);

  if (!memo) return null;
  const editable = memo.status === "done";
  const typed = memo.engine === "typed";
  const lang = languageName(memo.language);
  const ctx = memo.context;

  return (
    <article className="memo">
      <header className="memo-head">
        <div>
          <h1>{timeLabel(memo.startedAt)}</h1>
          <p className="sub">
            {fullDate(memo.startedAt)}
            {typed ? " · Typed note" : ` · ${duration(memo.durationMs)}`}
            {lang && ` · ${lang}`}
          </p>
          {ctx && (ctx.appExe || ctx.windowTitle) && (
            <p className="context" title={`Where you were when you recorded this:\n${ctx.windowTitle ?? ""}`}>
              {ctx.appExe && (
                <button className="link" onClick={() => onFilterApp(ctx.appExe!)} title={`Show all memos recorded in ${appName(ctx.appExe)}`}>
                  {appName(ctx.appExe)}
                </button>
              )}
              {ctx.windowTitle && <span className="muted"> — {ctx.windowTitle}</span>}
            </p>
          )}
        </div>
        <div className="head-actions">
          {editable && !typed && memo.audioPath && (
            <button
              className="ghost"
              title="Transcribe the recording again with your current dictionary, microphone and model settings"
              onClick={async () => {
                if (
                  memo.edited &&
                  !(await ask("This replaces the text, including your edits. Transcribe again?", {
                    title: "Transcribe again",
                    kind: "warning",
                  }))
                )
                  return;
                await save(textRef.current);
                try {
                  await api.retranscribe(memo.id);
                  load();
                } catch (e) {
                  toast(String(e));
                }
              }}
            >
              Transcribe again
            </button>
          )}
          <button
            className="ghost danger"
            onClick={async () => {
              await save(textRef.current);
              onDelete(memo);
            }}
          >
            Delete
          </button>
        </div>
      </header>

      {(memo.status === "done" || memo.reminder) && <ReminderBar memo={memo} toast={toast} onChanged={load} />}

      {memo.audioPath && <div className="player">
        <audio
          ref={audioRef}
          controls
          controlsList="noplaybackrate nodownload"
          preload="metadata"
          src={audioSrc(memo.audioPath)}
        />
        <div className="rates" role="group" aria-label="Playback speed">
          {RATES.map((r) => (
            <button key={r} className={r === rate ? "on" : ""} onClick={() => setRate(r)}>
              {r}×
            </button>
          ))}
        </div>
      </div>}

      {memo.status === "failed" && (
        <div className="callout fail">
          <div>
            <strong>Transcription failed.</strong> The audio is safe.
            {memo.error && <div className="muted small">{memo.error}</div>}
          </div>
          <button className="primary" onClick={() => api.retry(memo.id)}>
            Retry
          </button>
        </div>
      )}
      {(memo.status === "recorded" || memo.status === "transcribing") && (
        <div className="callout wait">
          {memo.status === "transcribing" ? "Transcribing…" : "Queued for transcription. The audio is already saved."}
        </div>
      )}

      {editable && (
        <>
          <textarea
            className="transcript"
            value={text}
            onChange={(e) => {
              textRef.current = e.target.value;
              setText(e.target.value);
            }}
            onBlur={() => save(textRef.current)}
            placeholder={typed ? "Write your note…" : "No speech detected. You can type a note here."}
            autoFocus={autoFocus}
            spellCheck
            lang={memo.language ?? undefined}
            aria-label="Transcript"
          />
          <div className="edit-bar">
            <span className="muted small">
              {saving || text !== savedRef.current ? "Saving…" : memo.edited ? "Edited · saved" : "Saved"}
            </span>
            {memo.edited && memo.transcriptRaw != null && (
              <button
                className="link"
                onClick={async () => {
                  const raw = memo.transcriptRaw ?? "";
                  await api.revertTranscript(memo.id);
                  textRef.current = raw;
                  savedRef.current = raw;
                  setText(raw);
                }}
              >
                Revert to original transcript
              </button>
            )}
          </div>
        </>
      )}
    </article>
  );
}

function TrashDialog({ onClose, toast }: { onClose: () => void; toast: (t: string) => void }) {
  const [items, setItems] = useState<Memo[] | null>(null);
  const load = useCallback(() => api.trash().then(setItems), []);
  useEffect(() => {
    load();
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [load, onClose]);
  return (
    <div className="modal-backdrop" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="modal" role="dialog" aria-modal="true" aria-labelledby="trash-title">
        <h2 id="trash-title">Trash</h2>
        <p className="muted small">Deleted and cancelled (Esc) recordings stay here for 30 days.</p>
        {items && !items.length && <p className="muted">Trash is empty.</p>}
        <div className="trash-list">
          {items?.map((m) => (
            <div key={m.id} className="trash-row">
              <div>
                <div className="row-meta">
                  <span className="time">
                    {dayLabelShort(m.startedAt)} {timeLabel(m.startedAt)}
                  </span>
                  <span className="len">{duration(m.durationMs)}</span>
                  {m.status === "cancelled" && <span className="chip edited">Cancelled</span>}
                </div>
                <div className="row-text">{m.transcript ? preview(m) : <span className="muted">No transcript</span>}</div>
              </div>
              <button
                className="ghost"
                onClick={async () => {
                  await api.restore(m.id);
                  toast("Memo restored");
                  load();
                }}
              >
                Restore
              </button>
            </div>
          ))}
        </div>
        <div className="modal-actions">
          <span className="spacer" />
          <button className="primary" onClick={onClose}>
            Done
          </button>
        </div>
      </div>
    </div>
  );
}

function SearchIcon() {
  return (
    <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" aria-hidden>
      <circle cx="11" cy="11" r="7" />
      <path d="m20 20-3.5-3.5" />
    </svg>
  );
}

function GearIcon() {
  return (
    <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" aria-hidden>
      <circle cx="12" cy="12" r="3" />
      <path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06A1.65 1.65 0 0 0 4.68 15a1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06A1.65 1.65 0 0 0 9 4.68a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06A1.65 1.65 0 0 0 19.4 9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z" />
    </svg>
  );
}
