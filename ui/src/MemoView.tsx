import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { ask } from "@tauri-apps/plugin-dialog";
import { IconBell, IconBellPlus, IconCopy, IconRefresh, IconTrash } from "@tabler/icons-react";
import { api, audioSrc, type Memo, type MemoDetail } from "./api";
import { appName, doneLabel, duration, fromLocalInput, fullDate, languageName, preview, reminderLabel, timeLabel, toLocalInput } from "./format";
import { Attachments, isCopying, type Notify } from "./Attachments";
import { DoneCheck } from "./DoneCheck";
import { Player } from "./Player";
import { Waveform } from "./Waveform";

const HOUR = 60 * 60 * 1000;

/** Next 09:00 after now (tomorrow morning). */
function tomorrowMorning(now = Date.now()): number {
  const d = new Date(now);
  d.setDate(d.getDate() + 1);
  d.setHours(9, 0, 0, 0);
  return d.getTime();
}

function ReminderCard({ memo, toast, onChanged }: { memo: MemoDetail; toast: (t: string) => void; onChanged: () => void }) {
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
      <div className="reminder-card">
        <IconBell size={18} aria-hidden="true" />
        <input
          className="input"
          type="datetime-local"
          value={value}
          onChange={(e) => setValue(e.target.value)}
          aria-label="Remind me at"
          autoFocus
        />
        <span className="spacer" />
        <button className="btn primary" disabled={!due || due <= Date.now()} onClick={() => due && set(due)}>
          Set reminder
        </button>
        <button className="btn" onClick={() => setEditing(false)}>
          Cancel
        </button>
      </div>
    );
  }
  if (!r) {
    return (
      <div className="reminder-add">
        <button className="btn" onClick={startEdit}>
          <IconBellPlus size={16} aria-hidden="true" />
          Add a reminder
        </button>
        <span className="hint">or say “remind me tomorrow at 9…” / «θύμισέ μου αύριο στις 9…» in a memo</span>
      </div>
    );
  }
  if (r.fired) {
    return (
      <div className="reminder-card fired">
        <IconBell size={18} aria-hidden="true" />
        <span>Reminded {reminderLabel(r.dueAt)}</span>
        <span className="spacer" />
        <span className="reminder-actions">
          <button className="btn" onClick={() => set(Date.now() + HOUR)}>
            Again in 1 hour
          </button>
          <button className="btn" onClick={() => set(tomorrowMorning())}>
            Tomorrow 9:00
          </button>
          <button className="link" onClick={startEdit}>
            Other time…
          </button>
          <button className="link" onClick={() => set(null)}>
            Clear
          </button>
        </span>
      </div>
    );
  }
  return (
    <div className="reminder-card">
      <IconBell size={18} aria-hidden="true" />
      <span>
        Reminder <strong>{reminderLabel(r.dueAt)}</strong>
        {r.source === "auto" && <span className="soft"> · from what you said</span>}
      </span>
      <span className="spacer" />
      <span className="reminder-actions">
        <button className="link" onClick={startEdit}>
          Change
        </button>
        <button className="link" onClick={() => set(null)}>
          Remove
        </button>
      </span>
    </div>
  );
}

function sameDate(a: number, b: number): boolean {
  return new Date(a).toDateString() === new Date(b).toDateString();
}

export function MemoView({
  id,
  memos,
  onSelect,
  onDelete,
  onToggleDone,
  toast,
  autoFocus,
  onFilterApp,
}: {
  id: string;
  memos: Memo[];
  onSelect: (id: string) => void;
  onDelete: (m: Memo) => void;
  onToggleDone: (m: Memo) => void;
  toast: Notify;
  autoFocus?: boolean;
  onFilterApp: (appExe: string) => void;
}) {
  const [memo, setMemo] = useState<MemoDetail | null>(null);
  const [text, setText] = useState("");
  const [saving, setSaving] = useState(false);
  const areaRef = useRef<HTMLTextAreaElement>(null);
  // What the textarea shows, and what the database is known to hold. They differ = unsaved.
  const textRef = useRef("");
  const savedRef = useRef("");
  const loadedRef = useRef(false);

  const loadSeq = useRef(0);
  const load = useCallback(async () => {
    const seq = ++loadSeq.current;
    const m = await api.get(id);
    if (seq !== loadSeq.current) return; // a newer request superseded this one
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
      } else if (loadedRef.current && !textRef.current.trim() && !isCopying(id)) {
        // Only after the note was actually shown: React dev mode runs this cleanup right after mount.
        api.discardEmptyNote(id).catch(() => {});
      }
    },
    [id],
  );

  // The transcript grows with its text instead of scrolling inside a box.
  useLayoutEffect(() => {
    const a = areaRef.current;
    if (!a) return;
    a.style.height = "auto";
    a.style.height = `${Math.max(120, a.scrollHeight)}px`;
  }, [text, memo?.status]);

  if (!memo) return null;
  const editable = memo.status === "done";
  const typed = memo.engine === "typed";
  const lang = languageName(memo.language);
  const ctx = memo.context;
  const sameDay = memos.filter((m) => m.id !== memo.id && sameDate(m.startedAt, memo.startedAt)).slice(0, 6);

  const retranscribe = async () => {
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
  };
  const copy = () =>
    navigator.clipboard.writeText(textRef.current).then(
      () => toast("Copied"),
      () => {
        // Fallback when the async clipboard is not allowed: copy from the transcript box itself.
        const a = areaRef.current;
        if (!a) return toast("Could not copy");
        a.select();
        toast(document.execCommand("copy") ? "Copied" : "Could not copy");
        a.setSelectionRange(a.value.length, a.value.length);
      },
    );

  return (
    <article className="memo">
      <header className="memo-head">
        <div className="memo-title">
          <h1 className="memo-time num">{timeLabel(memo.startedAt)}</h1>
          <p className="memo-meta">
            {fullDate(memo.startedAt)}
            {typed ? " · Typed note" : ` · ${duration(memo.durationMs)}`}
            {lang && ` · ${lang}`}
          </p>
          {ctx && (ctx.appExe || ctx.windowTitle) && (
            <p className="context" title={`Where you were when you recorded this:\n${ctx.windowTitle ?? ""}`}>
              {ctx.appExe && (
                <button className="app-link" onClick={() => onFilterApp(ctx.appExe!)} title={`Show all memos recorded in ${appName(ctx.appExe)}`}>
                  {appName(ctx.appExe)}
                </button>
              )}
              {ctx.windowTitle && <span className="soft">{ctx.windowTitle}</span>}
            </p>
          )}
        </div>
        <div className="memo-actions">
          {memo.status !== "recording" && (
            <DoneCheck
              done={memo.completedAt != null}
              name="this memo"
              onToggle={() => onToggleDone(memo)}
              label={memo.completedAt != null ? doneLabel(memo.completedAt) : "Mark done"}
            />
          )}
          {editable && !typed && memo.audioPath && (
            <button className="icon-btn" onClick={retranscribe} title="Transcribe again with your current dictionary, microphone and model settings" aria-label="Transcribe again">
              <IconRefresh size={18} />
            </button>
          )}
          {editable && text.trim() && (
            <button className="icon-btn" onClick={copy} title="Copy text" aria-label="Copy text">
              <IconCopy size={18} />
            </button>
          )}
          <button
            className="icon-btn danger"
            title="Delete (Del)"
            aria-label="Delete"
            onClick={async () => {
              await save(textRef.current);
              onDelete(memo);
            }}
          >
            <IconTrash size={18} />
          </button>
        </div>
      </header>

      {memo.audioPath && <Player src={audioSrc(memo.audioPath)} peaks={memo.peaks} durationMs={memo.durationMs} />}

      {/* A done memo never rings, so its reminder is not offered either. */}
      {memo.completedAt == null && (memo.status === "done" || memo.reminder) && <ReminderCard memo={memo} toast={toast} onChanged={load} />}

      {memo.status === "failed" && (
        <div className="callout fail">
          <div>
            <strong>Transcription failed.</strong> The audio is safe.
            {memo.error && <div className="soft small">{memo.error}</div>}
          </div>
          <button className="btn primary" onClick={() => api.retry(memo.id)}>
            Retry
          </button>
        </div>
      )}
      {(memo.status === "recorded" || memo.status === "transcribing") && (
        <div className="callout wait">
          <span className="pulse" aria-hidden="true" />
          {memo.status === "transcribing" ? "Transcribing…" : "Queued for transcription. The audio is already saved."}
        </div>
      )}

      {editable && (
        <div className="transcript card">
          <textarea
            ref={areaRef}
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
            <span className={`save-state ${saving || text !== savedRef.current ? "busy" : ""}`}>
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
        </div>
      )}

      {memo.status !== "recording" && memo.status !== "cancelled" && (
        <Attachments memoId={memo.id} files={memo.files} toast={toast} />
      )}

      {sameDay.length > 0 && (
        <section className="same-day">
          <h2 className="label">Same day</h2>
          <div className="same-day-row">
            {sameDay.map((m) => (
              <button key={m.id} className="mini card" onClick={() => onSelect(m.id)}>
                <span className="num mini-time">{timeLabel(m.startedAt)}</span>
                {m.engine === "typed" ? (
                  <span className="typed-mark">Note</span>
                ) : (
                  <Waveform peaks={m.peaks} bars={24} height={16} tone="muted" />
                )}
                <span className="mini-text">{m.transcript ? preview(m) : "—"}</span>
              </button>
            ))}
          </div>
        </section>
      )}
    </article>
  );
}
