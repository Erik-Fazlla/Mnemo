import { invoke, convertFileSrc } from "@tauri-apps/api/core";

export type MemoStatus =
  "recording" | "recorded" | "transcribing" | "done" | "failed" | "cancelled";

export interface Memo {
  id: string;
  startedAt: number;
  durationMs: number | null;
  status: MemoStatus;
  transcript: string | null;
  language: string | null;
  engine: string | null;
  error: string | null;
  edited: boolean;
  audioPath: string;
  reminder: Reminder | null;
  /** The app and window you were in when recording (null for typed notes). */
  context: MemoContext | null;
  /** Waveform points 0–255 (64 of them); null while not computed or for typed notes. */
  peaks: number[] | null;
  /** Search results found by meaning (not by the words typed): similarity 0–1. */
  similar?: number;
  /** When you marked it as done; null = still open. */
  completedAt: number | null;
  /** How many files are attached. */
  attachments: number;
}

/** A file or screenshot kept with a memo. */
export interface Attachment {
  id: string;
  name: string;
  path: string;
  size: number;
  /** Shown as a picture. */
  image: boolean;
  /** The file is no longer in Mnemo's folder. */
  missing: boolean;
}

export interface AttachResult {
  added: number;
  /** Not copied: larger than 50 MB, so Mnemo asks first. */
  large: { path: string; name: string; size: number }[];
  /** "name: reason" per file. */
  failed: string[];
}

/** Which memos the list shows. */
export type DoneFilter = "all" | "open" | "done";

export interface Digest {
  from: number;
  to: number;
  count: number;
  spokenMs: number;
  /** Memos per day, Monday first. */
  days: number[];
  topics: { word: string; memos: number }[];
  reminders: Memo[];
  /** Memos marked as done that week. */
  done: number;
  /** The latest memos from before that week that are still open. */
  stillOpen: Memo[];
}

export interface Resurfaced {
  label: string;
  memo: Memo;
}

export interface MeaningStatus {
  supported: boolean;
  installed: boolean;
  downloading: boolean;
  indexed: number;
  total: number;
  size: number;
}

export interface MemoContext {
  appExe: string | null;
  windowTitle: string | null;
}

export interface AppCount {
  appExe: string;
  count: number;
}

export interface BackupSummary {
  path: string;
  memos: number;
  recordings: number;
  attachments: number;
  bytes: number;
}

export interface RestorePreview {
  backup: {
    format: number;
    appVersion: string;
    createdAt: number;
    memos: number;
  };
  currentMemos: number;
}

export interface Reminder {
  dueAt: number;
  /** "auto" = read from what you said; "manual" = set in the app. */
  source: "auto" | "manual";
  fired: boolean;
}

export interface MemoDetail extends Memo {
  transcriptRaw: string | null;
  files: Attachment[];
}

export interface ModelInfo {
  id: string;
  label: string;
  file: string;
  size: number;
}

export interface AppStatus {
  recording: boolean;
  transcribing: string | null;
  queue: number;
  model: {
    selected: ModelInfo;
    installed: boolean;
    downloading: boolean;
    options: ModelInfo[];
    gpu: boolean;
  };
  hotkey: string;
  dictationHotkey: string;
  dataDir: string;
}

export interface DictWord {
  word: string;
  heard: string[];
}

export interface Settings {
  hotkey: string;
  /** Second hotkey: types what you say into the focused app. "" = off. */
  dictationHotkey: string;
  /** Also keep each dictation as a memo. */
  dictationSave: boolean;
  language: "auto" | "el" | "en";
  captureContext: boolean;
  /** Pictures copied while a memo records are added to it. */
  autoScreenshots: boolean;
  model: string;
  dictionary: DictWord[];
  micDevice: string;
  micBoostDb: number;
  exportFolder: string;
  exportAuto: boolean;
  exportAudio: boolean;
  chime: boolean;
  checkUpdates: boolean;
  compressAudio: boolean;
  /** Sunday-evening notification summing up the week. */
  weeklyDigest: boolean;
  /** Memos from a week, a month and a year ago above the list. */
  rememberThis: boolean;
}

export interface UpdateInfo {
  version: string;
  current: string;
  notes: string | null;
}

export interface ExportSummary {
  written: number;
  unchanged: number;
  keptUserEdits: number;
  failed: number;
  folder: string;
}

export interface ModelProgress {
  id: string;
  state: "downloading" | "verifying" | "ready" | "error";
  downloaded: number;
  total: number;
  error: string | null;
}

export interface RecorderEvent {
  recording: boolean;
  /** Memo (saved to the library) or dictation (typed into the focused app). */
  kind?: "memo" | "dictation";
  mode: "hold" | "toggle";
  startedAt: number | null;
  /** Sent once when a recording ends; "writing" = a dictation is being transcribed and typed. */
  outcome?: "saved" | "cancelled" | "writing";
}

const doneArg = (f: DoneFilter) => (f === "all" ? null : f === "done");

export const api = {
  list: (app?: string, filter: DoneFilter = "all") =>
    invoke<Memo[]>("list_memos", {
      app: app || null,
      done: doneArg(filter),
    }),
  /** `at` restores an earlier done date (Undo). */
  setDone: (id: string, done: boolean, at: number | null = null) =>
    invoke<void>("set_done", { id, done, at }),
  search: (query: string, app?: string) =>
    invoke<Memo[]>("search_memos", { query, app: app || null }),
  digest: (weekOffset: number) => invoke<Digest>("get_digest", { weekOffset }),
  remember: () => invoke<Resurfaced[]>("get_remember"),
  meaningStatus: () => invoke<MeaningStatus>("meaning_status"),
  downloadMeaning: () => invoke<void>("download_meaning"),
  removeMeaning: () => invoke<void>("remove_meaning"),
  apps: (filter: DoneFilter = "all") =>
    invoke<AppCount[]>("list_apps", { done: doneArg(filter) }),
  backupNow: (path: string) => invoke<BackupSummary>("backup_now", { path }),
  restoreBackup: (path: string) =>
    invoke<RestorePreview>("restore_backup", { path }),
  confirmRestore: () => invoke<void>("confirm_restore"),
  cancelRestore: () => invoke<void>("cancel_restore"),
  get: (id: string) => invoke<MemoDetail | null>("get_memo", { id }),
  updateTranscript: (id: string, text: string) =>
    invoke<void>("update_transcript", { id, text }),
  revertTranscript: (id: string) => invoke<void>("revert_transcript", { id }),
  attachFiles: (id: string, paths: string[], allowLarge: boolean) =>
    invoke<AttachResult>("attach_files", { id, paths, allowLarge }),
  /** The bytes are the request body; headers only carry ASCII. */
  attachPasted: (id: string, name: string, body: Uint8Array) =>
    invoke<void>("attach_pasted", body, {
      headers: { "memo-id": id, "file-name": encodeURIComponent(name) },
    }),
  /** `undo` puts it back. */
  removeAttachment: (id: string, undo = false) =>
    invoke<void>("remove_attachment", { id, undo }),
  /** False = shown in its folder instead of opened. */
  openAttachment: (id: string) => invoke<boolean>("open_attachment", { id }),
  remove: (id: string) => invoke<void>("delete_memo", { id }),
  restore: (id: string) => invoke<void>("restore_memo", { id }),
  trash: () => invoke<Memo[]>("list_trash"),
  exportAll: () => invoke<ExportSummary>("export_all"),
  createNote: () => invoke<string>("create_note"),
  discardEmptyNote: (id: string) => invoke<void>("discard_empty_note", { id }),
  retry: (id: string) => invoke<void>("retry_memo", { id }),
  retranscribe: (id: string) => invoke<void>("retranscribe_memo", { id }),
  listMics: () => invoke<string[]>("list_mics"),
  micTestStart: (device: string, boostDb: number) =>
    invoke<void>("mic_test_start", { device, boostDb }),
  micTestStop: () => invoke<void>("mic_test_stop"),
  toggleRecording: () => invoke<void>("toggle_recording"),
  status: () => invoke<AppStatus>("get_status"),
  settings: () => invoke<Settings>("get_settings"),
  saveSettings: (settings: Settings) =>
    invoke<Settings>("save_settings", { settings }),
  downloadModel: () => invoke<void>("download_model"),
  openDataFolder: () => invoke<void>("open_data_folder"),
  setReminder: (id: string, dueAt: number | null) =>
    invoke<void>("set_reminder", { id, dueAt }),
  checkUpdate: () => invoke<UpdateInfo | null>("check_update"),
  installUpdate: () => invoke<void>("install_update"),
};

export const fileSrc = (path: string) => convertFileSrc(path);
export const audioSrc = (path: string) => convertFileSrc(path);
