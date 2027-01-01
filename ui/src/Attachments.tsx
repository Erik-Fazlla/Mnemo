import { useCallback, useEffect, useRef, useState } from "react";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { ask, open } from "@tauri-apps/plugin-dialog";
import {
  IconChevronLeft,
  IconChevronRight,
  IconExternalLink,
  IconFile,
  IconPaperclip,
  IconX,
} from "@tabler/icons-react";
import { api, fileSrc, type Attachment } from "./api";
import { bytes, pastedName } from "./format";

/** Pasted content travels through memory; larger files are copied from disk instead. */
const PASTE_LIMIT = 50 * 1024 * 1024;

/** Memos a file is being copied into right now: an empty note must not be dropped meanwhile. */
const copying = new Map<string, number>();
export const isCopying = (memoId: string) => !!copying.get(memoId);

export type Notify = (
  text: string,
  action?: { label: string; run: () => void },
) => void;

const dialogOpen = () => !!document.querySelector(".modal, dialog[open]");

/** A memo's files: thumbnails, other files, and the three ways to add one (paste, drop, button). */
export function Attachments({
  memoId,
  files,
  toast,
}: {
  memoId: string;
  files: Attachment[];
  toast: Notify;
}) {
  const [busy, setBusy] = useState(0);
  const [dragging, setDragging] = useState(false);
  const [viewing, setViewing] = useState<string | null>(null);
  // Images the browser can't show are listed as files.
  const [broken, setBroken] = useState<string[]>([]);

  const working = useCallback(
    async (job: () => Promise<void>) => {
      copying.set(memoId, (copying.get(memoId) ?? 0) + 1);
      setBusy((n) => n + 1);
      try {
        await job();
      } catch (e) {
        toast(`Could not attach: ${e instanceof Error ? e.message : e}`);
      } finally {
        copying.set(memoId, copying.get(memoId)! - 1);
        setBusy((n) => n - 1);
      }
    },
    [memoId, toast],
  );

  const addPaths = useCallback(
    (paths: string[]) =>
      working(async () => {
        const r = await api.attachFiles(memoId, paths, false);
        r.failed.forEach((f) => toast(`Could not attach ${f}`));
        if (!r.large.length) return;
        const list = r.large.map((f) => `${f.name} (${bytes(f.size)})`);
        const yes = await ask(
          `${list.join("\n")}\n\nMnemo keeps its own copy, so this also makes every backup larger. Attach anyway?`,
          { title: "Large file", kind: "warning" },
        );
        if (!yes) return;
        const again = await api.attachFiles(
          memoId,
          r.large.map((f) => f.path),
          true,
        );
        again.failed.forEach((f) => toast(`Could not attach ${f}`));
      }),
    [memoId, toast, working],
  );

  useEffect(() => {
    const onPaste = (e: ClipboardEvent) => {
      const data = e.clipboardData;
      const target = e.target as HTMLElement;
      if (!data?.files.length || target.tagName === "INPUT" || dialogOpen())
        return;
      // Word and Excel also put a picture of the text on the clipboard: that is a text paste.
      if (data.getData("text/plain")) return;
      e.preventDefault();
      // The clipboard is only readable during the event, so take the files out now.
      const pasted = Array.from(data.files);
      working(async () => {
        for (const f of pasted) {
          const name = pastedName(f.name, f.type);
          if (f.size > PASTE_LIMIT) {
            toast(`${name} is too large to paste. Drag it in or use Attach.`);
            continue;
          }
          try {
            const body = new Uint8Array(await f.arrayBuffer());
            await api.attachPasted(memoId, name, body);
          } catch (e) {
            toast(`Could not attach ${name}: ${e instanceof Error ? e.message : e}`);
          }
        }
      });
    };
    window.addEventListener("paste", onPaste);
    return () => window.removeEventListener("paste", onPaste);
  }, [memoId, toast, working]);

  useEffect(() => {
    const un = getCurrentWebview().onDragDropEvent(({ payload }) => {
      if (payload.type === "enter")
        setDragging(payload.paths.length > 0 && !dialogOpen());
      else if (payload.type === "leave") setDragging(false);
      else if (payload.type === "drop") {
        setDragging(false);
        if (payload.paths.length && !dialogOpen()) addPaths(payload.paths);
      }
    });
    return () => {
      un.then((f) => f());
    };
  }, [addPaths]);

  const pick = async () => {
    const paths = await open({ title: "Attach files", multiple: true });
    if (paths?.length) addPaths(paths);
  };
  const openFile = async (f: Attachment) => {
    try {
      if (!(await api.openAttachment(f.id)))
        toast(`Shown in its folder. Mnemo doesn't start ${f.name} itself.`);
    } catch (e) {
      toast(String(e));
    }
  };
  const remove = async (f: Attachment) => {
    try {
      await api.removeAttachment(f.id);
      toast(`Removed ${f.name}`, {
        label: "Undo",
        run: () =>
          void api
            .removeAttachment(f.id, true)
            .catch((e) => toast(String(e))),
      });
    } catch (e) {
      toast(String(e));
    }
  };

  const images = files.filter(
    (f) => f.image && !f.missing && !broken.includes(f.id),
  );
  const others = files.filter((f) => !images.includes(f));
  const shown = images.findIndex((f) => f.id === viewing);

  const removeButton = (f: Attachment) => (
    <button
      className="icon-btn small file-remove"
      onClick={() => remove(f)}
      title="Remove from this memo"
      aria-label={`Remove ${f.name}`}
    >
      <IconX size={14} />
    </button>
  );

  return (
    <section
      className="files"
      aria-label="Attachments"
      onKeyDown={(e) => {
        if (e.key !== "Delete") return;
        // Here Delete takes off the focused file; elsewhere it deletes the whole memo.
        e.stopPropagation();
        const id = (e.target as HTMLElement).closest("li")?.dataset.file;
        const f = files.find((x) => x.id === id);
        if (f) remove(f);
      }}
    >
      {images.length > 0 && (
        <ul className="thumbs">
          {images.map((f) => (
            <li key={f.id} data-file={f.id} className="thumb">
              <button
                className="thumb-open"
                onClick={() => setViewing(f.id)}
                title={f.name}
                aria-label={`Enlarge ${f.name}`}
              >
                <img
                  src={fileSrc(f.path)}
                  alt=""
                  loading="lazy"
                  decoding="async"
                  onError={() => setBroken((b) => [...b, f.id])}
                />
              </button>
              {removeButton(f)}
            </li>
          ))}
        </ul>
      )}
      {others.length > 0 && (
        <ul className="file-list">
          {others.map((f) => (
            <li key={f.id} data-file={f.id} className="file-row card">
              <button
                className="file-open"
                onClick={() => openFile(f)}
                disabled={f.missing}
                title={f.missing ? undefined : `Open ${f.name}`}
              >
                <IconFile size={18} aria-hidden="true" />
                <span className="file-name">{f.name}</span>
                <span className="soft num">
                  {f.missing ? "File missing" : bytes(f.size)}
                </span>
              </button>
              {removeButton(f)}
            </li>
          ))}
        </ul>
      )}
      <div className="reminder-add attach-add">
        <button className="btn" onClick={pick}>
          <IconPaperclip size={16} aria-hidden="true" />
          Attach
        </button>
        <span className="hint" role="status">
          {busy
            ? "Copying…"
            : files.length
              ? ""
              : "or paste a screenshot with Ctrl+V, or drop files here"}
        </span>
      </div>

      {dragging && (
        <div className="drop-hint" aria-hidden="true">
          <span>
            <IconPaperclip size={20} /> Drop to attach to this memo
          </span>
        </div>
      )}
      {shown >= 0 && (
        <ImageViewer
          image={images[shown]}
          onClose={() => setViewing(null)}
          onOpen={() => openFile(images[shown])}
          step={
            images.length > 1
              ? (by) =>
                  setViewing(
                    images[(shown + by + images.length) % images.length].id,
                  )
              : undefined
          }
        />
      )}
    </section>
  );
}

function ImageViewer({
  image,
  onClose,
  onOpen,
  step,
}: {
  image: Attachment;
  onClose: () => void;
  onOpen: () => void;
  /** Previous (-1) or next (1) image; undefined when there is only one. */
  step?: (by: number) => void;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  const closeRef = useRef<HTMLButtonElement>(null);
  // A native modal dialog keeps the focus inside, closes on Esc and gives the focus back.
  useEffect(() => {
    const d = ref.current;
    if (d && !d.open) d.showModal();
    closeRef.current?.focus();
  }, []);
  const close = () => ref.current?.close();
  return (
    <dialog
      ref={ref}
      className="viewer"
      aria-label={image.name}
      onClose={onClose}
      onClick={(e) => e.target === e.currentTarget && close()}
      onKeyDown={(e) => {
        // The list behind must not react (arrows move it, Delete removes the memo).
        e.stopPropagation();
        if (e.key === "ArrowLeft") step?.(-1);
        if (e.key === "ArrowRight") step?.(1);
      }}
    >
      <img src={fileSrc(image.path)} alt={image.name} onClick={close} />
      <div className="viewer-bar">
        {step && (
          <button className="icon-btn" onClick={() => step(-1)} title="Previous (←)" aria-label="Previous image">
            <IconChevronLeft size={18} />
          </button>
        )}
        {step && (
          <button className="icon-btn" onClick={() => step(1)} title="Next (→)" aria-label="Next image">
            <IconChevronRight size={18} />
          </button>
        )}
        <span className="file-name">{image.name}</span>
        <span className="soft num">{bytes(image.size)}</span>
        <button className="btn" onClick={onOpen}>
          <IconExternalLink size={16} aria-hidden="true" />
          Open in app
        </button>
        <button ref={closeRef} className="icon-btn" onClick={close} title="Close (Esc)" aria-label="Close">
          <IconX size={18} />
        </button>
      </div>
    </dialog>
  );
}
