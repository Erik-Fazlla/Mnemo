import { describe, expect, it } from "vitest";
import { acceleratorFrom, hotkeyLabel, mouseHotkeyFrom, sameHotkey } from "./hotkey";

const key = (code: string, k = "x", mods: Partial<Record<"ctrlKey" | "altKey" | "shiftKey" | "metaKey", boolean>> = {}) => ({
  code,
  key: k,
  ctrlKey: false,
  altKey: false,
  shiftKey: false,
  metaKey: false,
  ...mods,
});

describe("acceleratorFrom", () => {
  it("builds combos with modifiers", () => {
    expect(acceleratorFrom(key("KeyM", "m", { ctrlKey: true, altKey: true }))).toEqual({ hotkey: "Ctrl+Alt+M" });
    expect(acceleratorFrom(key("Space", " ", { ctrlKey: true, shiftKey: true }))).toEqual({ hotkey: "Ctrl+Shift+Space" });
    expect(acceleratorFrom(key("Digit5", "5", { altKey: true }))).toEqual({ hotkey: "Alt+5" });
    expect(acceleratorFrom(key("Semicolon", ";", { ctrlKey: true }))).toEqual({ hotkey: "Ctrl+Semicolon" });
  });

  it("allows keys that never type text on their own", () => {
    for (const code of ["F9", "F13", "F24", "Pause", "ScrollLock", "Insert", "Numpad5", "NumpadAdd", "MediaPlayPause"]) {
      expect(acceleratorFrom(key(code))).toEqual({ hotkey: code });
    }
  });

  it("explains instead of silently ignoring a bare typing key", () => {
    const r = acceleratorFrom(key("KeyA", "a"));
    expect(r && "error" in r && r.error).toMatch(/Hold Ctrl, Alt or Shift/);
    const sp = acceleratorFrom(key("Space", " "));
    expect(sp && "error" in sp).toBe(true);
  });

  it("rejects keys the OS hotkey API can't register", () => {
    const r = acceleratorFrom(key("IntlBackslash", "<", { ctrlKey: true }));
    expect(r && "error" in r && r.error).toMatch(/can't be used/);
  });

  it("waits while only a modifier is held", () => {
    expect(acceleratorFrom(key("ControlLeft", "Control", { ctrlKey: true }))).toBeNull();
  });
});

describe("mouseHotkeyFrom", () => {
  const m = (button: number, mods = {}) => ({ button, ctrlKey: false, altKey: false, shiftKey: false, metaKey: false, ...mods });
  it("maps side and middle buttons", () => {
    expect(mouseHotkeyFrom(m(3))).toEqual({ hotkey: "Mouse4" });
    expect(mouseHotkeyFrom(m(4, { ctrlKey: true }))).toEqual({ hotkey: "Ctrl+Mouse5" });
    expect(mouseHotkeyFrom(m(1))).toEqual({ hotkey: "MouseMiddle" });
  });
  it("never uses left or right click", () => {
    expect(mouseHotkeyFrom(m(0))).toBeNull();
    expect(mouseHotkeyFrom(m(2))).toBeNull();
  });
  it("labels mouse hotkeys", () => {
    expect(hotkeyLabel("Mouse4")).toBe("Mouse 4 (back button)");
    expect(hotkeyLabel("Ctrl+Shift+Space")).toBe("Ctrl+Shift+Space");
  });
});

describe("sameHotkey", () => {
  it("ignores order and case of modifiers", () => {
    expect(sameHotkey("Ctrl+Shift+Space", "shift+ctrl+Space")).toBe(true);
    expect(sameHotkey("Ctrl+Shift+Space", "Ctrl+Space")).toBe(false);
    expect(sameHotkey("", "")).toBe(false);
  });
});
