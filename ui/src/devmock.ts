// Browser-only mock of the Rust backend so the UI can be developed and checked in a normal
// browser (`npm run dev`). Never loaded inside the Tauri app.
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { emit } from "@tauri-apps/api/event";
import type { Memo } from "./api";

let micTimer = 0;

const h = 3_600_000;
const now = Date.now();
const memos: Memo[] = [
  {
    id: "m1",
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
    context: null,
  },
  {
    id: "m2",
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
    context: { appExe: "chrome.exe", windowTitle: "Dashboard ideas - YouTube - Google Chrome" },
  },
  {
    id: "m3",
    startedAt: now - 5 * h,
    durationMs: 12_500,
    status: "done",
    transcript: "Idea: the app could remember which window I was in and link related memos together.",
    language: "en",
    engine: "whisper-large-v3-turbo-q8_0-gpu",
    error: null,
    edited: true,
    audioPath: "",
    reminder: null,
    context: { appExe: "Code.exe", windowTitle: "main.rs - Mnemo - Visual Studio Code" },
  },
  {
    id: "m4",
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
    context: { appExe: "chrome.exe", windowTitle: "Gmail - Google Chrome" },
  },
];

export function installDevMock() {
  mockWindows("main");
  mockIPC((cmd, args) => {
    const a = (args ?? {}) as Record<string, string>;
    switch (cmd) {
      case "list_memos":
        return memos.filter((m) => !a.app || m.context?.appExe === a.app);
      case "search_memos": {
        const q = String(a.query).toLowerCase();
        return memos.filter(
          (m) =>
            (!a.app || m.context?.appExe === a.app) &&
            ((m.transcript ?? "").toLowerCase().includes(q) || (m.context?.windowTitle ?? "").toLowerCase().includes(q)),
        );
      }
      case "list_apps":
        return [
          { appExe: "chrome.exe", count: 2 },
          { appExe: "Code.exe", count: 1 },
        ];
      case "backup_now":
        return { path: String(a.path), memos: 4, recordings: 3, bytes: 1_234_567 };
      case "restore_backup":
        return { backup: { format: 1, appVersion: "0.4.0", createdAt: now - 48 * h, memos: 3 }, currentMemos: 4 };
      case "plugin:dialog|save":
        return "C:/Users/me/Documents/Mnemo backup.zip";
      case "plugin:dialog|open":
        return "C:/Users/me/Documents/Mnemo backup.zip";
      case "get_memo": {
        const m = memos.find((x) => x.id === a.id);
        return m
          ? {
              ...m,
              transcriptRaw: m.transcript,
            }
          : null;
      }
      case "get_status":
        return {
          recording: false,
          transcribing: "m1",
          queue: 1,
          hotkey: "Ctrl+Alt+Space",
          dataDir: "C:/Users/me/AppData/Roaming/com.erikfazlla.mnemo",
          model: {
            selected: { id: "large-v3-turbo-q8_0", label: "Whisper large-v3-turbo (recommended, 874 MB)", file: "", size: 874188075 },
            installed: new URLSearchParams(location.search).has("ready"),
            downloading: false,
            options: [{ id: "large-v3-turbo-q8_0", label: "Whisper large-v3-turbo (recommended, 874 MB)", file: "", size: 874188075 }],
            gpu: true,
          },
        };
      case "list_trash":
        return [{ ...memos[2], id: "t1", status: "cancelled", transcript: null }];
      case "get_settings":
        return { hotkey: "Ctrl+Shift+Space", language: "auto", captureContext: true, model: "large-v3-turbo-q8_0", dictionary: [{ word: "Obsidian", heard: ["Oxideon"] }, { word: "Tauri", heard: [] }], micDevice: "", micBoostDb: 0, exportFolder: "D:\\Obsidian Vault\\Mnemo", exportAuto: true, exportAudio: false, chime: true, checkUpdates: true, compressAudio: true };
      case "create_note": {
        const id = `n${Date.now()}`;
        memos.unshift({ id, startedAt: Date.now(), durationMs: null, status: "done", transcript: "", language: null, engine: "typed", error: null, edited: false, audioPath: "", reminder: null, context: null });
        return id;
      }
      case "export_all":
        return { written: 3, unchanged: 0, keptUserEdits: 1, failed: 0, folder: "D:/Obsidian Vault/Mnemo" };
      case "check_update":
        return new URLSearchParams(location.search).has("update") ? { version: "0.3.0", current: "0.2.1", notes: null } : null;
      case "plugin:app|version":
        return "0.2.1";
      case "set_reminder": {
        const m = memos.find((x) => x.id === a.id);
        if (m) m.reminder = a.dueAt ? { dueAt: Number(a.dueAt), source: "manual", fired: false } : null;
        return null;
      }
      case "list_mics":
        return ["Microphone (Realtek High Definition Audio)", "Headset Microphone (USB Audio)"];
      case "mic_test_start": {
        clearInterval(micTimer);
        const gain = Math.pow(10, Number(a.boostDb) / 20);
        micTimer = window.setInterval(() => emit("mic-level", (0.003 + Math.random() * 0.004) * gain), 66);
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
  }, { shouldMockEvents: true });
  (window as unknown as { __TAURI_INTERNALS__: Record<string, unknown> }).__TAURI_INTERNALS__.convertFileSrc =
    (p: string) => `data:audio/wav;base64,${p}`;
}
