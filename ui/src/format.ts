import type { Memo } from "./api";

const DAY = 86_400_000;

function startOfDay(ts: number): number {
  const d = new Date(ts);
  d.setHours(0, 0, 0, 0);
  return d.getTime();
}

/** "Today", "Yesterday", weekday within the last week, else "5 Dec 2026". */
export function dayLabel(ts: number, now = Date.now()): string {
  const diff = Math.round((startOfDay(now) - startOfDay(ts)) / DAY);
  if (diff === 0) return "Today";
  if (diff === 1) return "Yesterday";
  if (diff > 1 && diff < 7) return new Date(ts).toLocaleDateString("en-GB", { weekday: "long" });
  const sameYear = new Date(ts).getFullYear() === new Date(now).getFullYear();
  return new Date(ts).toLocaleDateString("en-GB", {
    day: "numeric",
    month: "short",
    ...(sameYear ? {} : { year: "numeric" }),
  });
}

/** "Done today", "Done 24 Dec". */
export function doneLabel(ts: number, now = Date.now()): string {
  const d = new Date(ts);
  const today = new Date(now);
  if (d.toDateString() === today.toDateString()) return "Done today";
  const date = d.toLocaleDateString(undefined, {
    day: "numeric",
    month: "short",
    year: d.getFullYear() === today.getFullYear() ? undefined : "numeric",
  });
  return `Done ${date}`;
}

export function timeLabel(ts: number): string {
  return new Date(ts).toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });
}

export function fullDate(ts: number): string {
  return new Date(ts).toLocaleDateString("en-GB", { weekday: "long", day: "numeric", month: "long", year: "numeric" });
}

export function duration(ms: number | null | undefined): string {
  if (ms == null) return "–";
  const s = Math.round(ms / 1000);
  const m = Math.floor(s / 60);
  return `${m}:${String(s % 60).padStart(2, "0")}`;
}

/** Name for pasted content: screenshots arrive as "image.png", so they get the date and time. */
export function pastedName(name: string, type: string, now = new Date()): string {
  if (name && name !== "image.png") return name;
  const p = (n: number) => String(n).padStart(2, "0");
  const day = `${now.getFullYear()}-${p(now.getMonth() + 1)}-${p(now.getDate())}`;
  const time = `${p(now.getHours())}.${p(now.getMinutes())}.${p(now.getSeconds())}`;
  const ext = type === "image/jpeg" ? "jpg" : type.startsWith("image/") ? type.slice(6).replace(/\W.*/, "") : "png";
  return `Screenshot ${day} ${time}.${ext}`;
}

export function bytes(n: number): string {
  if (n >= 1e9) return `${(n / 1e9).toFixed(1)} GB`;
  if (n >= 1e6) return `${Math.round(n / 1e6)} MB`;
  return `${Math.round(n / 1e3)} KB`;
}

export interface DayGroup {
  key: string;
  label: string;
  memos: Memo[];
}

/** Group newest-first memos by local calendar day, keeping order. */
export function groupByDay(memos: Memo[], now = Date.now()): DayGroup[] {
  const groups: DayGroup[] = [];
  for (const m of memos) {
    const key = String(startOfDay(m.startedAt));
    let g = groups[groups.length - 1];
    if (!g || g.key !== key) {
      g = { key, label: dayLabel(m.startedAt, now), memos: [] };
      groups.push(g);
    }
    g.memos.push(m);
  }
  return groups;
}

/** Same normalization as the Rust search index: lowercase, strip accents, final sigma → sigma. */
export function normalize(s: string): string {
  return s
    .normalize("NFD")
    .replace(/\p{M}/gu, "")
    .toLowerCase()
    .replace(/ς/g, "σ")
    .normalize("NFC");
}

export interface Piece {
  text: string;
  hit: boolean;
}

/** Split `text` into pieces, marking words that start with any query term (accent/case-insensitive). */
export function highlight(text: string, query: string): Piece[] {
  const terms = normalize(query)
    .split(/[^\p{L}\p{N}]+/u)
    .filter(Boolean);
  if (!terms.length || !text) return [{ text, hit: false }];
  const pieces: Piece[] = [];
  const re = /[\p{L}\p{N}]+|[^\p{L}\p{N}]+/gu;
  for (const m of text.matchAll(re)) {
    const w = m[0];
    const n = normalize(w);
    const hit = /[\p{L}\p{N}]/u.test(w) && terms.some((t) => n.startsWith(t));
    const last = pieces[pieces.length - 1];
    if (last && last.hit === hit) last.text += w;
    else pieces.push({ text: w, hit });
  }
  return pieces;
}

const APP_NAMES: Record<string, string> = {
  chrome: "Chrome",
  msedge: "Edge",
  firefox: "Firefox",
  brave: "Brave",
  opera: "Opera",
  code: "VS Code",
  "code - insiders": "VS Code",
  cursor: "Cursor",
  devenv: "Visual Studio",
  idea64: "IntelliJ IDEA",
  explorer: "File Explorer",
  obsidian: "Obsidian",
  notion: "Notion",
  winword: "Word",
  excel: "Excel",
  powerpnt: "PowerPoint",
  onenote: "OneNote",
  outlook: "Outlook",
  olk: "Outlook",
  "ms-teams": "Teams",
  teams: "Teams",
  discord: "Discord",
  slack: "Slack",
  whatsapp: "WhatsApp",
  telegram: "Telegram",
  spotify: "Spotify",
  zoom: "Zoom",
  notepad: "Notepad",
  windowsterminal: "Terminal",
  cmd: "Command Prompt",
  powershell: "PowerShell",
  pwsh: "PowerShell",
  acrobat: "Acrobat",
  acrord32: "Acrobat Reader",
  vlc: "VLC",
  steam: "Steam",
  claude: "Claude",
  mnemo: "Mnemo",
};

/** Friendly app name from its exe: "chrome.exe" → "Chrome", "Foo.exe" → "Foo". */
export function appName(exe: string | null | undefined): string | null {
  if (!exe) return null;
  const stem = exe.replace(/\.exe$/i, "");
  return APP_NAMES[stem.toLowerCase()] ?? stem;
}

/** True when a search term appears in the memo's app or window title (as the search does). */
export function contextMatches(ctx: { appExe: string | null; windowTitle: string | null } | null, query: string): boolean {
  if (!ctx) return false;
  const hay = normalize(`${(ctx.appExe ?? "").replace(/\.exe$/i, "")} ${ctx.windowTitle ?? ""}`);
  return normalize(query)
    .split(/[^\p{L}\p{N}]+/u)
    .filter(Boolean)
    .some((t) => hay.includes(t));
}

/** First ~140 chars of the transcript for the list. */
export function preview(m: Memo): string {
  const t = (m.transcript ?? "").replace(/\s+/g, " ").trim();
  return t.length > 140 ? `${t.slice(0, 140).trimEnd()}…` : t;
}

export function languageName(code: string | null): string | null {
  if (!code) return null;
  return ({ el: "Greek", en: "English" } as Record<string, string>)[code] ?? code.toUpperCase();
}

/** When a reminder is due, relative to today: "Today 17:00", "Tomorrow 09:00", "Fri 11 Dec, 09:00". */
export function reminderLabel(ts: number, now = Date.now()): string {
  const diff = Math.round((startOfDay(ts) - startOfDay(now)) / DAY);
  const time = timeLabel(ts);
  if (diff === 0) return `Today ${time}`;
  if (diff === 1) return `Tomorrow ${time}`;
  if (diff === -1) return `Yesterday ${time}`;
  const sameYear = new Date(ts).getFullYear() === new Date(now).getFullYear();
  const day = new Date(ts).toLocaleDateString("en-GB", {
    weekday: "short",
    day: "numeric",
    month: "short",
    ...(sameYear ? {} : { year: "numeric" }),
  });
  return `${day}, ${time}`;
}

/** Value for <input type="datetime-local"> in local time. */
export function toLocalInput(ts: number): string {
  const d = new Date(ts);
  const p = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}T${p(d.getHours())}:${p(d.getMinutes())}`;
}

/** Parse a datetime-local value (local time). null when empty or invalid. */
export function fromLocalInput(v: string): number | null {
  if (!v) return null;
  const t = new Date(v).getTime();
  return Number.isNaN(t) ? null : t;
}

/** Microphone RMS level (0..1) in dBFS, floored at -90. */
export function levelDb(rms: number): number {
  return rms > 0 ? Math.max(-90, 20 * Math.log10(rms)) : -90;
}

/** Below this RMS (-40 dBFS) the microphone is too quiet to transcribe well. */
export const QUIET_RMS = 0.01;

/** Plain-words verdict on the loudest level seen during the microphone test. */
export function levelVerdict(loudestRms: number): { tone: "bad" | "ok" | "good"; text: string } {
  const db = levelDb(loudestRms);
  if (loudestRms < QUIET_RMS) return { tone: "bad", text: "Very quiet. Raise the boost, or move closer to the microphone." };
  if (db < -28) return { tone: "ok", text: "A bit quiet, but Mnemo evens it out. More boost can still help." };
  if (db > -6) return { tone: "ok", text: "Very loud; it may distort. Lower the boost a little." };
  return { tone: "good", text: "Good level." };
}
