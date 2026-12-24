import { useCallback, useEffect, useState } from "react";
import {
  IconBell,
  IconChevronLeft,
  IconChevronRight,
  IconSparkles,
  IconX,
} from "@tabler/icons-react";
import { api, type Digest, type Resurfaced } from "./api";
import { dayLabel, duration, preview, reminderLabel } from "./format";

const DISMISS_KEY = "mnemo.rememberDismissed";
const MEANING_HINT_KEY = "mnemo.meaningHintHidden";

/** Under search results while search by meaning isn't installed: says what it adds and where to get it. */
export function MeaningHint({ onOpen }: { onOpen: () => void }) {
  const [hidden, setHidden] = useState(
    () => localStorage.getItem(MEANING_HINT_KEY) === "1",
  );
  if (hidden) return null;
  return (
    <div className="meaning-hint" role="note">
      <IconSparkles size={16} aria-hidden="true" />
      <p>
        Also find memos that say this in other words or in the other language.{" "}
        <button className="link" onClick={onOpen}>
          Turn on search by meaning
        </button>
      </p>
      <button
        className="icon-btn small"
        aria-label="Don't show this again"
        title="Don't show this again"
        onClick={() => {
          localStorage.setItem(MEANING_HINT_KEY, "1");
          setHidden(true);
        }}
      >
        <IconX size={14} />
      </button>
    </div>
  );
}
const today = () => new Date().toDateString();

/** "Remember this?": a memo from about a week, a month and a year ago. Hidden for the day with ×. */
export function RememberStrip({
  items,
  onOpen,
}: {
  items: Resurfaced[];
  onOpen: (id: string) => void;
}) {
  const [dismissed, setDismissed] = useState(
    () => localStorage.getItem(DISMISS_KEY) === today(),
  );
  if (dismissed || !items.length) return null;
  return (
    <section className="remember" aria-label="Remember this?">
      <div className="remember-head">
        <h2 className="day label">Remember this?</h2>
        <button
          className="icon-btn small"
          aria-label="Hide until tomorrow"
          title="Hide until tomorrow"
          onClick={() => {
            localStorage.setItem(DISMISS_KEY, today());
            setDismissed(true);
          }}
        >
          <IconX size={14} />
        </button>
      </div>
      {items.map((r) => (
        <button
          key={r.memo.id}
          className="remember-card"
          onClick={() => onOpen(r.memo.id)}
        >
          <span className="remember-when">{r.label}</span>
          <span className="remember-text">{preview(r.memo)}</span>
        </button>
      ))}
    </section>
  );
}

const DAYS = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

function rangeLabel(d: Digest): string {
  // "Dec 7 – 13" / "7–13 Dec", following the system's date style.
  return new Intl.DateTimeFormat(undefined, {
    day: "numeric",
    month: "short",
  }).formatRange(new Date(d.from), new Date(d.to - 1));
}

/** The weekly digest: count, time spoken, memos per day, main topics and reminders,
 *  what got done and what is still open from before. */
export function DigestDialog({
  onClose,
  onTopic,
  onOpen,
}: {
  onClose: () => void;
  onTopic: (word: string) => void;
  onOpen: (id: string) => void;
}) {
  const [offset, setOffset] = useState(0);
  const [d, setD] = useState<Digest | null>(null);
  const load = useCallback(() => api.digest(offset).then(setD), [offset]);
  useEffect(() => {
    load();
  }, [load]);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);
  const max = Math.max(1, ...(d?.days ?? [0]));
  const title =
    offset === 0
      ? "This week"
      : offset === 1
        ? "Last week"
        : `${offset} weeks ago`;

  return (
    <div
      className="modal-backdrop"
      onMouseDown={(e) => e.target === e.currentTarget && onClose()}
    >
      <div
        className="modal digest"
        role="dialog"
        aria-modal="true"
        aria-labelledby="digest-title"
      >
        <div className="digest-head">
          <button
            className="icon-btn"
            aria-label="Previous week"
            onClick={() => setOffset((o) => o + 1)}
          >
            <IconChevronLeft size={18} />
          </button>
          <div>
            <h2 id="digest-title">{title}</h2>
            {d && <p className="soft small num">{rangeLabel(d)}</p>}
          </div>
          <button
            className="icon-btn"
            aria-label="Next week"
            disabled={offset === 0}
            onClick={() => setOffset((o) => Math.max(0, o - 1))}
          >
            <IconChevronRight size={18} />
          </button>
        </div>

        {d && d.count === 0 && d.done === 0 && <p className="soft">No memos this week.</p>}
        {d && (d.count > 0 || d.done > 0) && (
          <>
            <div className="digest-stats">
              <div>
                <strong className="num">{d.count}</strong>
                <span>memo{d.count === 1 ? "" : "s"}</span>
              </div>
              <div>
                <strong className="num">{duration(d.spokenMs)}</strong>
                <span>spoken</span>
              </div>
              <div>
                <strong className="num">{d.reminders.length}</strong>
                <span>reminder{d.reminders.length === 1 ? "" : "s"}</span>
              </div>
              <div>
                <strong className="num">{d.done}</strong>
                <span>done</span>
              </div>
            </div>

            <div className="digest-days" aria-label="Memos per day">
              {d.days.map((n, i) => (
                <div key={i} className="digest-day" title={`${DAYS[i]}: ${n}`}>
                  <span
                    className="bar"
                    style={{ height: `${(n / max) * 100}%` }}
                    data-empty={n === 0 || undefined}
                  />
                  <span className="soft small">{DAYS[i]}</span>
                </div>
              ))}
            </div>

            {d.topics.length > 0 && (
              <div>
                <h3 className="label">Main topics</h3>
                <div className="topic-chips">
                  {d.topics.map((t) => (
                    <button
                      key={t.word}
                      className="chip topic"
                      onClick={() => onTopic(t.word)}
                      title={`In ${t.memos} memos. Search for it`}
                    >
                      {t.word} <span className="num soft">{t.memos}</span>
                    </button>
                  ))}
                </div>
              </div>
            )}

            {d.reminders.length > 0 && (
              <div>
                <h3 className="label">With a reminder</h3>
                <div className="digest-reminders">
                  {d.reminders.map((m) => (
                    <button
                      key={m.id}
                      className="remember-card"
                      onClick={() => onOpen(m.id)}
                    >
                      <span className="remember-when">
                        <IconBell size={12} aria-hidden="true" />{" "}
                        {m.reminder ? reminderLabel(m.reminder.dueAt) : ""}
                      </span>
                      <span className="remember-text">{preview(m)}</span>
                    </button>
                  ))}
                </div>
              </div>
            )}
          </>
        )}

        {d && d.stillOpen.length > 0 && (
          <div>
            <h3 className="label">Still open from before</h3>
            <div className="digest-reminders">
              {d.stillOpen.map((m) => (
                <button
                  key={m.id}
                  className="remember-card"
                  onClick={() => onOpen(m.id)}
                >
                  <span className="remember-when">{dayLabel(m.startedAt)}</span>
                  <span className="remember-text">{preview(m)}</span>
                </button>
              ))}
            </div>
          </div>
        )}

        <div className="modal-actions">
          <span className="spacer" />
          <button className="btn primary" onClick={onClose}>
            Close
          </button>
        </div>
      </div>
    </div>
  );
}
