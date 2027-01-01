// Browser-only mock of the Rust backend so the UI can be developed and checked in a normal
// browser (`npm run dev`). Never loaded inside the Tauri app.
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { emit } from "@tauri-apps/api/event";
import type { Attachment, Memo } from "./api";

let micTimer = 0;
const params = new URLSearchParams(location.search);
// ?empty = first run with no memos; ?shots = tidy data for README screenshots.
const EMPTY = params.has("empty");
const SHOTS = params.has("shots");

const h = 3_600_000;
const wave = (seed: number, n = 64): number[] =>
  Array.from({ length: n }, (_, i) =>
    Math.round(
      70 +
        150 *
          Math.abs(Math.sin(i * 0.37 + seed) * Math.cos(i * 0.11 + seed * 2)),
    ),
  );
const now = Date.now();
const memos: Memo[] = [
  {
    id: "m1",
    peaks: wave(1),
    startedAt: now - 0.4 * h,
    durationMs: 23_000,
    status: "transcribing",
    transcript: null,
    language: null,
    engine: null,
    error: null,
    edited: false,
    audioPath: "",
    reminder: null,
    completedAt: null,
    attachments: 0,
    context: null,
  },
  {
    id: "m2",
    peaks: wave(2),
    startedAt: now - 2 * h,
    durationMs: 41_000,
    status: "done",
    transcript:
      "Θέλω να φτιάξω ένα dashboard για το project, πριν το deadline της Παρασκευής. Να ρωτήσω τον Νίκο αν έχει τα δεδομένα.",
    language: "el",
    engine: "whisper-large-v3-turbo-q8_0-gpu",
    error: null,
    edited: false,
    audioPath: "",
    reminder: null,
    completedAt: null,
    attachments: 0,
    context: {
      appExe: "chrome.exe",
      windowTitle: "Dashboard ideas - YouTube - Google Chrome",
    },
  },
  {
    id: "m3",
    peaks: wave(3),
    startedAt: now - 5 * h,
    durationMs: 12_500,
    status: "done",
    transcript:
      "Idea: the app could remember which window I was in and link related memos together.",
    language: "en",
    engine: "whisper-large-v3-turbo-q8_0-gpu",
    error: null,
    edited: true,
    audioPath: "",
    reminder: null,
    completedAt: null,
    attachments: 0,
    context: {
      appExe: "Code.exe",
      windowTitle: "main.rs - Mnemo - Visual Studio Code",
    },
  },
  {
    id: "m4",
    peaks: wave(4),
    startedAt: now - 27 * h,
    durationMs: 8_000,
    status: "failed",
    transcript: null,
    language: null,
    engine: null,
    error: "the speech model could not be loaded",
    edited: false,
    audioPath: "",
    reminder: null,
    completedAt: null,
    attachments: 0,
    context: { appExe: "chrome.exe", windowTitle: "Gmail - Google Chrome" },
  },
];

if (SHOTS) {
  memos[1] = { ...memos[1], audioPath: "x" };
  memos[0] = {
    ...memos[0],
    status: "done",
    transcript:
      "Remind me tomorrow at 9 to call Nikos about the venue for Saturday.",
    language: "en",
    engine: "whisper-large-v3-turbo-q8_0-gpu",
    reminder: {
      dueAt: new Date(new Date().setHours(33, 0, 0, 0)).getTime(),
      source: "auto",
      fired: false,
    },
    context: { appExe: "OUTLOOK.EXE", windowTitle: "Inbox - Outlook" },
  };
  memos[3] = {
    ...memos[3],
    status: "done",
    error: null,
    transcript:
      "Βιβλίο που πρότεινε η Μαρία: «Η τέχνη του να σκέφτεσαι καθαρά». Να το βρω στο Obsidian αργότερα.",
    language: "el",
    engine: "whisper-large-v3-turbo-q8_0-gpu",
  };
  for (let i = 0; i < memos.length; i++)
    memos[i] = { ...memos[i], audioPath: "x" };
  memos.splice(3, 0, {
    id: "m5",
    peaks: null,
    startedAt: now - 7 * h,
    durationMs: null,
    status: "done",
    transcript: "Groceries: oat milk, lemons, coffee beans, the good bread.",
    language: "en",
    engine: "typed",
    error: null,
    edited: false,
    audioPath: "",
    reminder: null,
    completedAt: null,
    attachments: 0,
    context: null,
  });
}

const picture = (a: string, b: string) =>
  `data:image/svg+xml,${encodeURIComponent(
    `<svg xmlns="http://www.w3.org/2000/svg" width="960" height="600"><rect width="960" height="600" fill="${a}"/><rect x="60" y="60" width="520" height="44" rx="8" fill="${b}"/><rect x="60" y="140" width="840" height="300" rx="14" fill="#fff" opacity=".85"/><rect x="60" y="480" width="200" height="60" rx="10" fill="${b}"/></svg>`,
  )}`;
const mockFile = (name: string, size: number, path = ""): Attachment => ({
  id: `f${Math.random()}`,
  name,
  path,
  size,
  image: path.startsWith("data:image") || path.startsWith("blob:"),
  missing: false,
});
/** Files per memo id; the removed ones are kept for Undo. */
const files: Record<string, (Attachment & { removed?: boolean })[]> =
  params.has("files")
    ? {
        m2: [
          mockFile("Screenshot 2027-01-01 09.05.07.png", 184_320, picture("#dfe7fb", "#5b4bd6")),
          mockFile("Σχέδιο dashboard.png", 92_160, picture("#fdf3e1", "#b7791f")),
          mockFile("Προσφορά πελάτη.pdf", 1_245_184),
        ],
      }
    : {};
const filesOf = (id: string) => (files[id] ?? []).filter((f) => !f.removed);
let openId = "";

export function installDevMock() {
  mockWindows("main");
  mockIPC(
    (cmd, args) => {
      const a = (args ?? {}) as Record<string, string>;
      switch (cmd) {
        case "list_memos":
          return EMPTY
            ? []
            : memos
                .filter(
                  (m) =>
                    (!a.app || m.context?.appExe === a.app) &&
                    (a.done == null ||
                      (m.completedAt != null) === Boolean(a.done)),
                )
                .map((m) => ({ ...m, attachments: filesOf(m.id).length }));
        case "attach_files": {
          const paths = (args as { paths: string[] }).paths;
          const big = a.allowLarge ? [] : paths.filter((p) => /big/.test(p));
          const ok = paths.filter((p) => !big.includes(p));
          const name = (p: string) => p.split(/[\\/]/).pop()!;
          (files[a.id] ??= []).push(...ok.map((p) => mockFile(name(p), 48_200)));
          emit("memos-changed");
          return {
            added: ok.length,
            large: big.map((path) => ({ path, name: name(path), size: 9e7 })),
            failed: [],
          };
        }
        case "attach_pasted": {
          const body = args as unknown as Uint8Array<ArrayBuffer>;
          const url = URL.createObjectURL(new Blob([body]));
          (files[openId] ??= []).push(mockFile("Pasted.png", body.length, url));
          emit("memos-changed");
          return null;
        }
        case "remove_attachment": {
          const f = Object.values(files).flat().find((x) => x.id === a.id);
          if (f) f.removed = !a.undo;
          emit("memos-changed");
          return null;
        }
        case "open_attachment":
          return true;
        case "plugin:dialog|message":
          return "Yes";
        case "plugin:dialog|ask":
          return true;
        case "set_done": {
          const m = memos.find((x) => x.id === a.id);
          if (m) m.completedAt = a.done ? Number(a.at ?? Date.now()) : null;
          emit("memos-changed");
          return null;
        }
        case "search_memos": {
          const q = String(a.query).toLowerCase();
          const words = memos.filter(
            (m) =>
              (!a.app || m.context?.appExe === a.app) &&
              ((m.transcript ?? "").toLowerCase().includes(q) ||
                (m.context?.windowTitle ?? "").toLowerCase().includes(q)),
          );
          // ?meaning: pretend the meaning model found two more.
          const similar = params.has("meaning")
            ? memos
                .filter((m) => !words.includes(m) && m.transcript)
                .slice(0, 2)
                .map((m, k) => ({ ...m, similar: 0.5 - k * 0.08 }))
            : [];
          return [...words, ...similar];
        }
        case "get_digest":
          return {
            from: Date.now() - 3 * 86400000,
            to: Date.now() + 4 * 86400000,
            count: EMPTY ? 0 : 12,
            spokenMs: 14 * 60000 + 20000,
            days: [2, 4, 0, 3, 1, 2, 0],
            topics: [
              { word: "client", memos: 5 },
              { word: "pricing", memos: 3 },
              { word: "Obsidian", memos: 3 },
              { word: "οδοντίατρο", memos: 2 },
            ],
            reminders: memos.filter((m) => m.reminder).slice(0, 2),
            done: EMPTY ? 0 : 4,
            stillOpen: EMPTY
              ? []
              : [
                  { ...memos[1], startedAt: Date.now() - 9 * 86400000 },
                  { ...memos[2], startedAt: Date.now() - 16 * 86400000 },
                ],
          };
        case "get_remember":
          return EMPTY
            ? []
            : [
                {
                  label: "A week ago",
                  memo: { ...memos[1], startedAt: Date.now() - 7 * 86400000 },
                },
                {
                  label: "A month ago",
                  memo: { ...memos[2], startedAt: Date.now() - 30 * 86400000 },
                },
              ];
        case "meaning_status":
          return {
            supported: true,
            installed: params.has("meaning"),
            downloading: false,
            indexed: 31,
            total: 34,
            size: 151612498,
          };
        case "list_apps":
          return EMPTY
            ? []
            : Object.entries(
                memos
                  .filter((m) => a.done == null || (m.completedAt != null) === Boolean(a.done))
                  .reduce<Record<string, number>>((n, m) => {
                    const app = m.context?.appExe;
                    if (app) n[app] = (n[app] ?? 0) + 1;
                    return n;
                  }, {}),
              )
                .map(([appExe, count]) => ({ appExe, count }))
                .sort((x, y) => y.count - x.count);
        case "backup_now":
          return {
            path: String(a.path),
            memos: 4,
            recordings: 3,
            attachments: 2,
            bytes: 1_234_567,
          };
        case "restore_backup":
          return {
            backup: {
              format: 1,
              appVersion: "0.4.0",
              createdAt: now - 48 * h,
              memos: 3,
            },
            currentMemos: 4,
          };
        case "plugin:dialog|save":
          return "C:/Users/me/Documents/Mnemo backup.zip";
        case "plugin:dialog|open":
          if ((args as { options?: { multiple?: boolean } }).options?.multiple)
            return ["C:/Users/me/Documents/notes.docx"];
          return "C:/Users/me/Documents/Mnemo backup.zip";
        case "get_memo": {
          const m = memos.find((x) => x.id === a.id);
          openId = a.id;
          return m
            ? {
                ...m,
                files: filesOf(a.id),
                attachments: filesOf(a.id).length,
                transcriptRaw: m.transcript,
              }
            : null;
        }
        case "get_status":
          return {
            recording: false,
            transcribing: SHOTS || EMPTY ? null : "m1",
            queue: SHOTS || EMPTY ? 0 : 1,
            hotkey: "Ctrl+Alt+Space",
            dictationHotkey: "Ctrl+Shift+Space",
            dataDir: "C:/Users/me/AppData/Roaming/com.erikfazlla.mnemo",
            model: {
              selected: {
                id: "large-v3-turbo-q8_0",
                label: "Whisper large-v3-turbo (recommended, 874 MB)",
                file: "",
                size: 874188075,
              },
              installed: params.has("ready") || SHOTS || EMPTY,
              downloading: false,
              options: [
                {
                  id: "large-v3-turbo-q8_0",
                  label: "Whisper large-v3-turbo (recommended, 874 MB)",
                  file: "",
                  size: 874188075,
                },
                {
                  id: "large-v3-turbo-q5_0",
                  label: "Whisper large-v3-turbo, compact (574 MB)",
                  file: "",
                  size: 574041195,
                },
                {
                  id: "large-v3-turbo",
                  label: "Whisper large-v3-turbo, full precision (1.6 GB)",
                  file: "",
                  size: 1624555275,
                },
              ],
              gpu: true,
            },
          };
        case "list_trash":
          return [
            { ...memos[2], id: "t1", status: "cancelled", transcript: null },
          ];
        case "get_settings":
          return {
            hotkey: "Ctrl+Alt+Space",
            dictationHotkey: "Ctrl+Shift+Space",
            dictationSave: false,
            language: "auto",
            captureContext: true,
            autoScreenshots: true,
            model: "large-v3-turbo-q8_0",
            dictionary: [
              { word: "Obsidian", heard: ["Oxideon"] },
              { word: "Tauri", heard: [] },
            ],
            micDevice: "",
            micBoostDb: 0,
            exportFolder: "D:\\Obsidian Vault\\Mnemo",
            exportAuto: true,
            exportAudio: false,
            chime: true,
            checkUpdates: true,
            compressAudio: true,
            weeklyDigest: false,
            rememberThis: true,
          };
        case "create_note": {
          const id = `n${Date.now()}`;
          memos.unshift({
            id,
            startedAt: Date.now(),
            durationMs: null,
            status: "done",
            transcript: "",
            language: null,
            engine: "typed",
            error: null,
            edited: false,
            audioPath: "",
            reminder: null,
            completedAt: null,
            attachments: 0,
            context: null,
            peaks: null,
          });
          return id;
        }
        case "export_all":
          return {
            written: 3,
            unchanged: 0,
            keptUserEdits: 1,
            failed: 0,
            folder: "D:/Obsidian Vault/Mnemo",
          };
        case "check_update":
          return new URLSearchParams(location.search).has("update")
            ? { version: "0.3.0", current: "0.2.1", notes: null }
            : null;
        case "plugin:app|version":
          return "0.2.1";
        case "set_reminder": {
          const m = memos.find((x) => x.id === a.id);
          if (m)
            m.reminder = a.dueAt
              ? { dueAt: Number(a.dueAt), source: "manual", fired: false }
              : null;
          return null;
        }
        case "list_mics":
          return [
            "Microphone (Realtek High Definition Audio)",
            "Headset Microphone (USB Audio)",
          ];
        case "mic_test_start": {
          clearInterval(micTimer);
          const gain = Math.pow(10, Number(a.boostDb) / 20);
          micTimer = window.setInterval(
            () => emit("mic-level", (0.003 + Math.random() * 0.004) * gain),
            66,
          );
          return null;
        }
        case "mic_test_stop":
          clearInterval(micTimer);
          return null;
        case "retranscribe_memo":
          return null;
        case "plugin:event|listen":
          return 0;
        default:
          return null;
      }
    },
    { shouldMockEvents: true },
  );
  (
    window as unknown as { __TAURI_INTERNALS__: Record<string, unknown> }
  ).__TAURI_INTERNALS__.convertFileSrc = (p: string) =>
    /^(data|blob):/.test(p) ? p : `data:audio/wav;base64,${p}`;
}

/**
 * overlay.html in a browser: ?demo plays a recording (toggle mode) with speech-like levels;
 * add ?shot for a screenshot after 1.5 s, ?quiet for near-silence (the warning appears after 2 s) or ?saved to end it after 3 s.
 */
export function installOverlayDemo() {
  mockWindows("overlay");
  mockIPC(() => null, { shouldMockEvents: true });
  if (!params.has("demo")) return;
  const quiet = params.has("quiet");
  const kind = params.has("dictation") ? "dictation" : "memo";
  setTimeout(() => {
    emit("recorder", {
      recording: true,
      kind,
      mode: "toggle",
      startedAt: Date.now(),
    });
    let t = 0;
    const timer = window.setInterval(() => {
      t += 1;
      const speech =
        0.04 * Math.abs(Math.sin(t / 3)) * (0.4 + Math.random() * 0.8);
      emit("level", quiet ? 0.002 * Math.random() : speech);
    }, 66);
    if (params.has("writing") || params.has("admin")) {
      setTimeout(() => {
        clearInterval(timer);
        emit("recorder", {
          recording: false,
          kind,
          mode: "hold",
          startedAt: null,
          outcome: "writing",
        });
        if (params.has("admin")) {
          setTimeout(
            () =>
              emit("dictation", {
                message:
                  "Task Manager runs as administrator, so Mnemo can't type there. Press Ctrl+V to paste.",
              }),
            900,
          );
        }
      }, 2500);
    }
    if (params.has("shot")) setTimeout(() => emit("screenshot", 1), 1500);
    if (params.has("saved")) {
      setTimeout(() => {
        clearInterval(timer);
        emit("recorder", {
          recording: false,
          mode: "hold",
          startedAt: null,
          outcome: "saved",
        });
      }, 3000);
    }
  }, 300);
}
