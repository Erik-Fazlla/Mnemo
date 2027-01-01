import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import {
  api,
  type AppCount,
  type AppStatus,
  type DoneFilter,
  type Memo,
  type ModelProgress,
  type RecorderEvent,
  type Resurfaced,
  type UpdateInfo,
} from "./api";
import { DigestDialog } from "./Resurface";
import {
  dayLabel as dayLabelShort,
  duration,
  groupByDay,
  preview,
  timeLabel,
} from "./format";
import { SettingsDialog, type Tab as SettingsTab } from "./Settings";
import { TopBar } from "./TopBar";
import { MemoList } from "./MemoList";
import { MemoView } from "./MemoView";
import { EmptyState } from "./EmptyState";
import { Banners } from "./Banners";
import { MeaningHint } from "./Resurface";

const DONE_FILTER_KEY = "mnemo.doneFilter";

function savedDoneFilter(): DoneFilter {
  const v = localStorage.getItem(DONE_FILTER_KEY);
  return v === "open" || v === "done" ? v : "all";
}

interface Toast {
  id: number;
  text: string;
  action?: { label: string; run: () => void };
}

export function App() {
  const [memos, setMemos] = useState<Memo[]>([]);
  const [query, setQuery] = useState("");
  const [appFilter, setAppFilter] = useState("");
  const [doneFilter, setDoneFilter] = useState<DoneFilter>(savedDoneFilter);
  const [apps, setApps] = useState<AppCount[]>([]);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [status, setStatus] = useState<AppStatus | null>(null);
  const [progress, setProgress] = useState<ModelProgress | null>(null);
  const [recorder, setRecorder] = useState<RecorderEvent>({
    recording: false,
    mode: "hold",
    startedAt: null,
  });
  const [toasts, setToasts] = useState<Toast[]>([]);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [settingsTab, setSettingsTab] = useState<SettingsTab>("general");
  const openSettings = (tab: SettingsTab = "general") => {
    setSettingsTab(tab);
    setSettingsOpen(true);
  };
  const [trashOpen, setTrashOpen] = useState(false);
  const [digestOpen, setDigestOpen] = useState(false);
  const [remember, setRemember] = useState<Resurfaced[]>([]);
  // Search by meaning could run on this PC but isn't downloaded: searches show a hint.
  const [meaningOff, setMeaningOff] = useState(false);
  const loadMeaning = useCallback(
    () =>
      api
        .meaningStatus()
        .then((m) =>
          setMeaningOff(m.supported && !m.installed && !m.downloading),
        )
        .catch(() => setMeaningOff(false)),
    [],
  );
  const [update, setUpdate] = useState<UpdateInfo | null>(null);
  const [installing, setInstalling] = useState(false);
  /** "Later" hides a version for a day. */
  const snoozed = useRef({ version: "", until: 0 });
  const searchRef = useRef<HTMLInputElement>(null);
  const queryRef = useRef(query);
  queryRef.current = query;
  const appRef = useRef(appFilter);
  appRef.current = appFilter;
  const doneRef = useRef(doneFilter);
  doneRef.current = doneFilter;
  useEffect(
    () => localStorage.setItem(DONE_FILTER_KEY, doneFilter),
    [doneFilter],
  );

  const toast = useCallback((text: string, action?: Toast["action"]) => {
    const id = Date.now() + Math.random();
    setToasts((t) => [...t, { id, text, action }]);
    setTimeout(
      () => setToasts((t) => t.filter((x) => x.id !== id)),
      action ? 7000 : 5000,
    );
  }, []);

  const requestSeq = useRef(0);
  const reload = useCallback(async () => {
    const seq = ++requestSeq.current;
    const q = queryRef.current.trim();
    try {
      const app = appRef.current;
      const [rows, st, appList, old] = await Promise.all([
        q ? api.search(q, app) : api.list(app, doneRef.current),
        api.status(),
        // A search looks through open and done memos alike.
        api.apps(q ? "all" : doneRef.current),
        q || app
          ? Promise.resolve([] as Resurfaced[])
          : api.remember().catch(() => [] as Resurfaced[]),
      ]);
      if (seq !== requestSeq.current) return; // a newer request superseded this one
      setMemos(rows);
      setRemember(old);
      setStatus(st);
      setApps(appList);
    } catch (e) {
      toast(String(e));
    }
  }, [toast]);

  useEffect(() => {
    const t = setTimeout(reload, query ? 180 : 0);
    return () => clearTimeout(t);
  }, [query, appFilter, doneFilter, reload]);

  useEffect(() => {
    loadMeaning();
  }, [loadMeaning]);

  useEffect(() => {
    const subs = [
      listen("memos-changed", () => reload()),
      listen("meaning-progress", () => loadMeaning()),
      listen<RecorderEvent>("recorder", (e) => setRecorder(e.payload)),
      listen<ModelProgress>("model-progress", (e) => {
        if (e.payload.id.startsWith("meaning-")) return; // Settings shows that download
        setProgress(e.payload);
        if (e.payload.state === "ready" || e.payload.state === "error")
          reload();
        if (e.payload.state === "error")
          toast(`Model download failed: ${e.payload.error}`);
      }),
      listen<string>("notice", (e) => toast(e.payload)),
      listen<UpdateInfo>("update-available", (e) => {
        const s = snoozed.current;
        if (s.version !== e.payload.version || Date.now() > s.until)
          setUpdate(e.payload);
      }),
    ];
    return () => subs.forEach((p) => p.then((un) => un()));
  }, [reload, toast, loadMeaning]);

  // A memo opened from the week summary or "Remember this?" may be older than the list holds:
  // keep it selected anyway (the detail pane loads it by id).
  const pinned = useRef<string | null>(null);
  const openPinned = useCallback((id: string) => {
    pinned.current = id;
    setSelectedId(id);
  }, []);

  // Searching or filtering moves on from that memo: the selection follows the list again.
  const unpin =
    <T,>(set: (v: T) => void) =>
    (v: T) => {
      pinned.current = null;
      set(v);
    };

  // Keep a valid selection: default to the newest memo.
  useEffect(() => {
    if (selectedId && selectedId === pinned.current) return;
    if (!memos.length) setSelectedId(null);
    else if (!selectedId || !memos.some((m) => m.id === selectedId))
      setSelectedId(memos[0].id);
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
      if (
        tag === "TEXTAREA" ||
        (tag === "INPUT" && e.target !== searchRef.current)
      )
        return;
      if ((e.target as HTMLElement).getAttribute?.("role") === "slider") return;
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        e.preventDefault();
        const i = memos.findIndex((m) => m.id === selectedId);
        const next =
          memos[
            Math.min(
              memos.length - 1,
              Math.max(0, i + (e.key === "ArrowDown" ? 1 : -1)),
            )
          ];
        if (next) {
          setSelectedId(next.id);
          document
            .getElementById(`memo-${next.id}`)
            ?.scrollIntoView({ block: "nearest" });
        }
      }
      if (e.key === "Escape" && e.target === searchRef.current) setQuery("");
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [memos, selectedId]);

  // Word matches grouped by day; meaning matches ("similar") in their own section after them.
  const groups = useMemo(
    () => groupByDay(memos.filter((m) => m.similar == null)),
    [memos],
  );
  const similar = useMemo(
    () => memos.filter((m) => m.similar != null),
    [memos],
  );
  const lastDeleted = useRef<string | null>(null);
  const [newNoteId, setNewNoteId] = useState<string | null>(null);

  const remove = useCallback(
    async (m: Memo) => {
      await api.remove(m.id);
      if (pinned.current === m.id) pinned.current = null;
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

  const toggleDone = useCallback(
    async (m: Memo) => {
      const set = async (done: boolean) => {
        try {
          await api.setDone(m.id, done, m.completedAt);
        } catch (e) {
          toast(String(e));
          return false;
        }
        return true;
      };
      const done = m.completedAt == null;
      // Under Open or Done the memo leaves the list: keep it open on the right, and offer Undo.
      const leaves =
        !queryRef.current.trim() &&
        doneRef.current === (done ? "open" : "done");
      if (leaves && m.id === selectedId) pinned.current = m.id;
      if (!(await set(done)) || !leaves) return;
      // Keyboard users: the button they pressed is about to disappear with its row.
      const i = memos.findIndex((x) => x.id === m.id);
      const next = memos[i + 1] ?? memos[i - 1];
      if (next && document.activeElement?.closest(".row-wrap"))
        document.getElementById(`memo-${next.id}`)?.focus();
      toast(done ? "Marked as done" : "Open again", {
        label: "Undo",
        run: () => void set(!done),
      });
    },
    [memos, selectedId, toast],
  );

  const newNote = useCallback(async () => {
    setQuery("");
    // A new note is open, so it would be missing from the Done list.
    if (doneRef.current === "done") {
      setDoneFilter("all");
      doneRef.current = "all";
    }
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
      if (typing || document.querySelector(".modal, dialog[open]")) return;
      if (e.key === "Delete" && selectedId) {
        e.preventDefault();
        const m = memos.find((x) => x.id === selectedId);
        // An open memo that has left the list (just marked as done) can be deleted too.
        if (m) remove(m);
        else api.get(selectedId).then((d) => d && remove(d));
      }
      if (
        (e.ctrlKey || e.metaKey) &&
        e.key.toLowerCase() === "z" &&
        lastDeleted.current
      ) {
        e.preventDefault();
        const id = lastDeleted.current;
        lastDeleted.current = null;
        api.restore(id).then(() => setSelectedId(id));
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [memos, selectedId, remove, newNote]);

  const modelMissing = !!status && !status.model.installed;

  return (
    <div className="app">
      <TopBar
        query={query}
        setQuery={unpin(setQuery)}
        searchRef={searchRef}
        recording={recorder.recording}
        hotkey={status?.hotkey}
        onRecord={() => api.toggleRecording()}
        onNote={newNote}
        onSettings={() => openSettings()}
        onDigest={() => setDigestOpen(true)}
      />

      <Banners
        update={update}
        installing={installing}
        onLater={() => {
          if (update)
            snoozed.current = {
              version: update.version,
              until: Date.now() + 86_400_000,
            };
          setUpdate(null);
        }}
        onInstall={async () => {
          setInstalling(true);
          try {
            await api.installUpdate();
          } catch (e) {
            toast(String(e));
            setInstalling(false);
          }
        }}
        status={status}
        progress={progress}
        onDownload={() => api.downloadModel().then(reload)}
      />

      <main className="panes">
        <MemoList
          memos={memos}
          groups={groups}
          similar={similar}
          remember={remember}
          onOpenPinned={openPinned}
          apps={apps}
          appFilter={appFilter}
          setAppFilter={unpin(setAppFilter)}
          doneFilter={doneFilter}
          setDoneFilter={unpin(setDoneFilter)}
          onToggleDone={toggleDone}
          selectedId={selectedId}
          setSelectedId={setSelectedId}
          query={query}
          status={status}
          modelMissing={modelMissing}
          onTrash={() => setTrashOpen(true)}
          hint={
            meaningOff && query.trim().length >= 3 ? (
              <MeaningHint onOpen={() => openSettings("data")} />
            ) : null
          }
          empty={
            <EmptyState
              searching={!!query.trim() || !!appFilter}
              filter={query.trim() ? "all" : doneFilter}
              hotkey={status?.hotkey}
              openSettings={openSettings}
            />
          }
        />

        <section className="detail">
          {selectedId ? (
            <MemoView
              key={selectedId}
              id={selectedId}
              memos={memos}
              onSelect={setSelectedId}
              onDelete={remove}
              onToggleDone={toggleDone}
              toast={toast}
              autoFocus={selectedId === newNoteId}
              onFilterApp={(exe) => {
                setQuery("");
                setAppFilter(exe);
              }}
            />
          ) : (
            <div className="detail-empty">
              <span className="detail-empty-mark" aria-hidden="true">
                <i />
                <i />
                <i />
                <i />
                <i />
              </span>
              {memos.length || query || appFilter
                ? "Select a memo"
                : `Press ${status?.hotkey ?? "the hotkey"} and say what's on your mind`}
            </div>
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

      {trashOpen && (
        <TrashDialog onClose={() => setTrashOpen(false)} toast={toast} />
      )}
      {digestOpen && (
        <DigestDialog
          onClose={() => setDigestOpen(false)}
          onTopic={(word) => {
            setDigestOpen(false);
            setAppFilter("");
            setQuery(word);
          }}
          onOpen={(id) => {
            setDigestOpen(false);
            setQuery("");
            setAppFilter("");
            openPinned(id);
          }}
        />
      )}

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

function TrashDialog({
  onClose,
  toast,
}: {
  onClose: () => void;
  toast: (t: string) => void;
}) {
  const [items, setItems] = useState<Memo[] | null>(null);
  const load = useCallback(() => api.trash().then(setItems), []);
  useEffect(() => {
    load();
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [load, onClose]);
  return (
    <div
      className="modal-backdrop"
      onMouseDown={(e) => e.target === e.currentTarget && onClose()}
    >
      <div
        className="modal"
        role="dialog"
        aria-modal="true"
        aria-labelledby="trash-title"
      >
        <div>
          <h2 id="trash-title">Trash</h2>
          <p className="soft small">
            Deleted and cancelled (Esc) recordings stay here for 30 days.
          </p>
        </div>
        {items && !items.length && <p className="soft">Trash is empty.</p>}
        <div className="trash-list">
          {items?.map((m) => (
            <div key={m.id} className="trash-row">
              <div>
                <div className="row-top">
                  <span className="time num">
                    {dayLabelShort(m.startedAt)} {timeLabel(m.startedAt)}
                  </span>
                  <span className="len num">{duration(m.durationMs)}</span>
                  {m.status === "cancelled" && (
                    <span className="chip">Cancelled</span>
                  )}
                  {m.attachments > 0 && (
                    <span className="chip">
                      {m.attachments} file{m.attachments > 1 ? "s" : ""}
                    </span>
                  )}
                </div>
                <div className="row-text">
                  {m.transcript ? (
                    preview(m)
                  ) : (
                    <span className="muted">No transcript</span>
                  )}
                </div>
              </div>
              <button
                className="btn"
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
          <button className="btn primary" onClick={onClose}>
            Done
          </button>
        </div>
      </div>
    </div>
  );
}
