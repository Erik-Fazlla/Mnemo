import { describe, expect, it } from "vitest";
import { appName, contextMatches, dayLabel, doneLabel, duration, groupByDay, highlight, normalize, pastedName } from "./format";
import type { Memo } from "./api";

const memo = (id: string, startedAt: number): Memo => ({
  id,
  startedAt,
  durationMs: 1000,
  peaks: null,
  completedAt: null,
  attachments: 0,
  status: "done",
  transcript: "",
  language: null,
  engine: null,
  error: null,
  edited: false,
  audioPath: "",
  reminder: null,
  context: null,
});

describe("format", () => {
  const now = new Date(2026, 11, 7, 15, 0).getTime();

  it("labels days relative to now", () => {
    expect(dayLabel(new Date(2026, 11, 7, 9, 0).getTime(), now)).toBe("Today");
    expect(dayLabel(new Date(2026, 11, 6, 23, 59).getTime(), now)).toBe("Yesterday");
    expect(dayLabel(new Date(2026, 11, 3, 12).getTime(), now)).toBe("Thursday");
    expect(dayLabel(new Date(2026, 10, 20).getTime(), now)).toBe("20 Nov");
    expect(dayLabel(new Date(2025, 10, 20).getTime(), now)).toBe("20 Nov 2025");
  });

  it("formats durations", () => {
    expect(duration(0)).toBe("0:00");
    expect(duration(61_400)).toBe("1:01");
    expect(duration(null)).toBe("–");
  });

  it("groups by local day keeping order", () => {
    const g = groupByDay(
      [memo("a", new Date(2026, 11, 7, 10).getTime()), memo("b", new Date(2026, 11, 7, 8).getTime()), memo("c", new Date(2026, 11, 5, 8).getTime())],
      now,
    );
    expect(g.map((x) => [x.label, x.memos.map((m) => m.id)])).toEqual([
      ["Today", ["a", "b"]],
      ["Saturday", ["c"]],
    ]);
  });

  it("normalizes like the Rust index", () => {
    expect(normalize("Σκέψη")).toBe("σκεψη");
    expect(normalize("Ιδέες")).toBe("ιδεεσ");
    expect(normalize("ΐ Café")).toBe("ι cafe");
  });

  it("highlights accent-insensitive word prefixes", () => {
    expect(highlight("Μια Σκέψη για το app", "σκεψ APP")).toEqual([
      { text: "Μια ", hit: false },
      { text: "Σκέψη", hit: true },
      { text: " για το ", hit: false },
      { text: "app", hit: true },
    ]);
    expect(highlight("text", "")).toEqual([{ text: "text", hit: false }]);
  });
});

import { fromLocalInput, reminderLabel, toLocalInput } from "./format";

describe("reminders", () => {
  const now = new Date(2026, 11, 9, 10, 15).getTime(); // Wed 9 Dec 2026, 10:15 local
  it("labels due times relative to today", () => {
    expect(reminderLabel(new Date(2026, 11, 9, 17, 0).getTime(), now)).toBe("Today 17:00");
    expect(reminderLabel(new Date(2026, 11, 10, 9, 0).getTime(), now)).toBe("Tomorrow 09:00");
    expect(reminderLabel(new Date(2026, 11, 11, 9, 0).getTime(), now)).toBe("Fri 11 Dec, 09:00");
  });
  it("round-trips the datetime-local input in local time", () => {
    const t = new Date(2026, 11, 10, 9, 30).getTime();
    expect(toLocalInput(t)).toBe("2026-12-10T09:30");
    expect(fromLocalInput(toLocalInput(t))).toBe(t);
    expect(fromLocalInput("")).toBeNull();
  });
});

describe("appName", () => {
  it("uses friendly names for common apps", () => {
    expect(appName("chrome.exe")).toBe("Chrome");
    expect(appName("Code.exe")).toBe("VS Code");
    expect(appName("WINWORD.EXE")).toBe("Word");
  });
  it("falls back to the exe name without .exe", () => {
    expect(appName("SomeTool.exe")).toBe("SomeTool");
    expect(appName(null)).toBeNull();
  });
});

describe("contextMatches", () => {
  const ctx = { appExe: "chrome.exe", windowTitle: "Μουσακάς - YouTube - Google Chrome" };
  it("finds terms in the window title or app, ignoring accents and case", () => {
    expect(contextMatches(ctx, "youtube")).toBe(true);
    expect(contextMatches(ctx, "ΜΟΥΣΑΚΑ")).toBe(true);
    expect(contextMatches(ctx, "chrome")).toBe(true);
  });
  it("is false without a match or context", () => {
    expect(contextMatches(ctx, "exe")).toBe(false);
    expect(contextMatches(ctx, "pizza")).toBe(false);
    expect(contextMatches(null, "youtube")).toBe(false);
  });
});

import { levelDb, levelVerdict } from "./format";

describe("microphone level", () => {
  it("converts RMS to dBFS", () => {
    expect(levelDb(1)).toBe(0);
    expect(Math.round(levelDb(0.1))).toBe(-20);
    expect(levelDb(0)).toBe(-90);
  });
  it("calls Erik's mic (about -46 dBFS) very quiet and normal speech good", () => {
    expect(levelVerdict(0.005).tone).toBe("bad");
    expect(levelVerdict(0.03).tone).toBe("ok");
    expect(levelVerdict(0.1).tone).toBe("good");
    expect(levelVerdict(0.8).tone).toBe("ok");
  });
});

describe("doneLabel", () => {
  const now = new Date(2026, 11, 24, 0, 5).getTime();
  it("says today only for the same calendar day", () => {
    expect(doneLabel(new Date(2026, 11, 24, 0, 1).getTime(), now)).toBe("Done today");
    expect(doneLabel(new Date(2026, 11, 23, 23, 59).getTime(), now)).toContain("23");
  });
  it("adds the year only for another year", () => {
    expect(doneLabel(new Date(2026, 0, 3).getTime(), now)).not.toContain("2026");
    expect(doneLabel(new Date(2025, 0, 3).getTime(), now)).toContain("2025");
  });
});

describe("pastedName", () => {
  const at = new Date(2027, 0, 1, 9, 5, 7);
  it("dates screenshots and keeps the name of copied files", () => {
    expect(pastedName("image.png", "image/png", at)).toBe("Screenshot 2027-01-01 09.05.07.png");
    expect(pastedName("", "image/jpeg", at)).toBe("Screenshot 2027-01-01 09.05.07.jpg");
    expect(pastedName("", "image/svg+xml", at)).toBe("Screenshot 2027-01-01 09.05.07.svg");
    expect(pastedName("Προσφορά.pdf", "application/pdf", at)).toBe("Προσφορά.pdf");
  });
});
