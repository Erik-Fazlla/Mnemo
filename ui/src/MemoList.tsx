import type { ReactNode } from "react";
import { IconBell, IconPaperclip, IconPencil, IconTrash } from "@tabler/icons-react";
import type { AppCount, AppStatus, DoneFilter, Memo, Resurfaced } from "./api";
import { DoneCheck, DoneFilterBar } from "./DoneCheck";
import { RememberStrip } from "./Resurface";
import {
  appName,
  contextMatches,
  dayLabel,
  doneLabel,
  duration,
  highlight,
  preview,
  reminderLabel,
  timeLabel,
  type DayGroup,
} from "./format";
import { Waveform } from "./Waveform";

export function MemoList({
  memos,
  groups,
  similar,
  remember,
  onOpenPinned,
  apps,
  appFilter,
  setAppFilter,
  doneFilter,
  setDoneFilter,
  onToggleDone,
  selectedId,
  setSelectedId,
  query,
  status,
  modelMissing,
  onTrash,
  hint,
  empty,
}: {
  memos: Memo[];
  groups: DayGroup[];
  similar: Memo[];
  remember: Resurfaced[];
  onOpenPinned: (id: string) => void;
  apps: AppCount[];
  appFilter: string;
  setAppFilter: (exe: string) => void;
  doneFilter: DoneFilter;
  setDoneFilter: (f: DoneFilter) => void;
  onToggleDone: (m: Memo) => void;
  selectedId: string | null;
  setSelectedId: (id: string) => void;
  query: string;
  status: AppStatus | null;
  modelMissing: boolean;
  onTrash: () => void;
  /** Shown after the results (the search-by-meaning hint). */
  hint?: ReactNode;
  empty: ReactNode;
}) {
  const row = (m: Memo) => {
    const selected = m.id === selectedId;
    const done = m.completedAt != null;
    return (
      <div key={m.id} className={`row-wrap ${done ? "done" : ""}`}>
        <button
          id={`memo-${m.id}`}
          className={`row ${selected ? "selected" : ""}`}
          onClick={() => setSelectedId(m.id)}
        >
          <div className="row-top">
            <span className="time num">
              {m.similar != null && `${dayLabel(m.startedAt)} `}
              {timeLabel(m.startedAt)}
            </span>
            {m.engine !== "typed" && m.durationMs != null && (
              <span className="len num">{duration(m.durationMs)}</span>
            )}
            <StatusChip memo={m} />
            {done && (
              <span className="chip good">{doneLabel(m.completedAt!)}</span>
            )}
            {m.reminder && !m.reminder.fired && !done && (
              <span
                className="chip amber"
                title={`Reminder: ${reminderLabel(m.reminder.dueAt)}`}
              >
                <IconBell size={12} aria-hidden="true" />
                {reminderLabel(m.reminder.dueAt)}
              </span>
            )}
            {m.attachments > 0 && (
              <span
                className="clip num"
                title={`${m.attachments} attached file${m.attachments > 1 ? "s" : ""}`}
              >
                <IconPaperclip size={13} aria-hidden="true" />
                <span className="sr-only">Attached files: </span>
                {m.attachments}
              </span>
            )}
            {m.context?.appExe && (
              <span className="app" title={m.context.windowTitle ?? undefined}>
                {appName(m.context.appExe)}
              </span>
            )}
          </div>
          {m.engine === "typed" ? (
            <span className="typed-mark">
              <IconPencil size={14} aria-hidden="true" /> Note
            </span>
          ) : (
            <Waveform
              peaks={m.peaks}
              bars={40}
              height={20}
              tone={selected ? "accent" : "muted"}
              className="row-wave"
            />
          )}
          {query.trim() &&
            m.context?.windowTitle &&
            contextMatches(m.context, query) && (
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
        {m.status !== "recording" && (
          <DoneCheck
          done={done}
          name={`${dayLabel(m.startedAt)} ${timeLabel(m.startedAt)}`}
          onToggle={() => onToggleDone(m)}
        />
        )}
      </div>
    );
  };
  return (
    <nav className="list" aria-label="Memos">
      {!query.trim() &&
        (memos.length > 0 || doneFilter !== "all" || appFilter) && (
          <div className="list-filter">
            <DoneFilterBar value={doneFilter} onChange={setDoneFilter} />
          </div>
        )}
      {/* Under Open or Done even a single app says something: where those memos came from. */}
      {(apps.length > (doneFilter === "all" ? 1 : 0) || appFilter) && (
        <div className="list-filter">
          <select
            className="select"
            value={appFilter}
            onChange={(e) => setAppFilter(e.target.value)}
            aria-label="Show memos recorded in"
          >
            <option value="">All apps</option>
            {appFilter &&
              !apps.some(
                (a) => a.appExe.toLowerCase() === appFilter.toLowerCase(),
              ) && <option value={appFilter}>{appName(appFilter)} (0)</option>}
            {apps.map((a) => (
              <option key={a.appExe} value={a.appExe}>
                {appName(a.appExe)} ({a.count})
              </option>
            ))}
          </select>
        </div>
      )}
      {!query.trim() && !appFilter && doneFilter !== "done" && (
        <RememberStrip items={remember} onOpen={onOpenPinned} />
      )}
      {status && status.queue > 0 && !modelMissing && (
        <div className="queue-note">
          <span className="pulse" aria-hidden="true" />
          Transcribing {status.queue} memo{status.queue > 1 ? "s" : ""}…
        </div>
      )}
      {groups.map((g) => (
        <section key={g.key}>
          <h2 className="day label">{g.label}</h2>
          {g.memos.map((m) => row(m))}
        </section>
      ))}
      {similar.length > 0 && (
        <section>
          <h2
            className="day label"
            title="Memos about the same thing, in other words or another language"
          >
            Similar in meaning
          </h2>
          {similar.map((m) => row(m))}
        </section>
      )}
      {!memos.length && empty}
      {hint}
      <button className="trash-link" onClick={onTrash}>
        <IconTrash size={14} aria-hidden="true" />
        Trash
      </button>
    </nav>
  );
}

export function placeholderText(m: Memo): string {
  if (m.engine === "typed")
    return m.attachments ? "Attached files only" : "Empty note";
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
    recording: ["chip danger", "Recording"],
    recorded: ["chip amber", "Queued"],
    transcribing: ["chip amber", "Transcribing"],
    failed: ["chip danger", "Failed"],
  };
  const c = map[memo.status];
  if (c) return <span className={c[0]}>{c[1]}</span>;
  if (memo.edited) return <span className="chip">Edited</span>;
  return null;
}

export function Highlighted({ text, query }: { text: string; query: string }) {
  return (
    <>
      {highlight(text, query).map((p, i) =>
        p.hit ? <mark key={i}>{p.text}</mark> : <span key={i}>{p.text}</span>,
      )}
    </>
  );
}
