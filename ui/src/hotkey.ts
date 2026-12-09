/** Hotkey capture helpers for the Settings dialog (pure, unit-tested). */

const MODIFIERS = new Set(["Control", "Shift", "Alt", "Meta", "AltGraph", "OS"]);

/** Keys that are safe on their own: they never type text, so they can't fire while typing. */
const BARE_OK = /^(F([1-9]|1\d|2[0-4])|Pause|ScrollLock|Insert|PrintScreen|NumLock|Numpad\w+|Media\w+|AudioVolume\w+)$/;

/** Key codes the OS hotkey API accepts (anything else would fail on save). */
const SUPPORTED =
  /^([A-Z]|\d|F([1-9]|1\d|2[0-4])|Backquote|Backslash|BracketLeft|BracketRight|Comma|Equal|Minus|Period|Quote|Semicolon|Slash|Backspace|CapsLock|Enter|Space|Tab|Delete|End|Home|Insert|PageDown|PageUp|PrintScreen|ScrollLock|Pause|Arrow(Down|Left|Right|Up)|NumLock|Numpad(\d|Add|Decimal|Divide|Enter|Equal|Multiply|Subtract)|AudioVolume(Down|Up|Mute)|Media(PlayPause|Stop|TrackNext|TrackPrevious))$/;

type Mods = Pick<KeyboardEvent, "ctrlKey" | "altKey" | "shiftKey" | "metaKey">;
export type Capture = { hotkey: string } | { error: string } | null;

function modsOf(e: Mods): string[] {
  return [e.ctrlKey && "Ctrl", e.altKey && "Alt", e.shiftKey && "Shift", e.metaKey && "Super"].filter(Boolean) as string[];
}

/** Turn a keydown into a hotkey like "Ctrl+Alt+Space". null = keep waiting (a modifier alone). */
export function acceleratorFrom(e: Mods & Pick<KeyboardEvent, "key" | "code">): Capture {
  if (MODIFIERS.has(e.key)) return null;
  let key = e.code;
  if (/^Key[A-Z]$/.test(key)) key = key.slice(3);
  else if (/^Digit\d$/.test(key)) key = key.slice(5);
  if (!key || !SUPPORTED.test(key)) return { error: `${e.code || e.key} can't be used as a hotkey. Try another key.` };
  const mods = modsOf(e);
  if (!mods.length && !BARE_OK.test(key)) {
    return { error: `${key} on its own would fire while you type. Hold Ctrl, Alt or Shift with it, or use an F-key or a mouse side button.` };
  }
  return { hotkey: [...mods, key].join("+") };
}

/** Turn a mouse press into a hotkey. Left and right click are never used. */
export function mouseHotkeyFrom(e: Mods & Pick<MouseEvent, "button">): Capture {
  const name = ({ 1: "MouseMiddle", 3: "Mouse4", 4: "Mouse5" } as Record<number, string>)[e.button];
  if (!name) return null;
  return { hotkey: [...modsOf(e), name].join("+") };
}

/** Friendly label: "Mouse4" -> "Mouse 4 (back button)". */
export function hotkeyLabel(h: string): string {
  return h
    .replace("MouseMiddle", "Middle mouse button")
    .replace("Mouse4", "Mouse 4 (back button)")
    .replace("Mouse5", "Mouse 5 (forward button)");
}

/** Two hotkeys name the same keys ("ctrl+alt+space" = "Alt+Ctrl+Space"). Empty never matches. */
export function sameHotkey(a: string, b: string): boolean {
  const norm = (h: string) => {
    const parts = h.split("+").map((p) => p.trim().toLowerCase()).filter(Boolean);
    const key = parts.pop() ?? "";
    return [...parts.sort(), key].join("+");
  };
  return !!a.trim() && norm(a) === norm(b);
}
