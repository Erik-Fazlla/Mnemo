import { useState, type ReactNode } from "react";
import { acceleratorFrom, hotkeyLabel, mouseHotkeyFrom, type Capture } from "./hotkey";

/**
 * Click, then press a key combo or a mouse button. `onCapturing` tells the dialog not to close
 * on Esc while capturing. With `onClear`, the hotkey can also be turned off (empty value).
 */
export function HotkeyField({
  label,
  value,
  onChange,
  onCapturing,
  onClear,
  validate,
  children,
}: {
  label: string;
  value: string;
  onChange: (hotkey: string) => void;
  onCapturing: (on: boolean) => void;
  onClear?: () => void;
  /** Extra check on a captured hotkey; return an error to reject it. */
  validate?: (hotkey: string) => string | null;
  children?: ReactNode;
}) {
  const [capturing, setCapturing] = useState(false);
  const [hint, setHint] = useState<string | null>(null);
  const capture = (on: boolean) => {
    setCapturing(on);
    onCapturing(on);
  };
  const apply = (c: Capture, input: HTMLInputElement) => {
    if (!c) return;
    const error = "error" in c ? c.error : (validate?.(c.hotkey) ?? null);
    if (error) {
      setHint(error);
      return;
    }
    setHint(null);
    if (!("error" in c)) onChange(c.hotkey);
    input.blur();
  };
  const shown = capturing ? "Press a key combo or a mouse button…" : value ? hotkeyLabel(value) : "Off";

  return (
    <label className="field">
      <span>{label}</span>
      <span className="hotkey-row">
        <input
          readOnly
          className={`input hotkey ${capturing ? "capturing" : ""} ${value ? "" : "off"}`}
          value={shown}
          onFocus={() => {
            capture(true);
            setHint(null);
          }}
          onBlur={() => capture(false)}
          onKeyDown={(e) => {
            e.preventDefault();
            if (e.key === "Escape") {
              // Esc only leaves the field; it must not also close the dialog.
              e.stopPropagation();
              (e.target as HTMLInputElement).blur();
              return;
            }
            apply(acceleratorFrom(e.nativeEvent), e.target as HTMLInputElement);
          }}
          onMouseDown={(e) => {
            if (!capturing || e.button === 0 || e.button === 2) return;
            e.preventDefault();
            apply(mouseHotkeyFrom(e.nativeEvent), e.target as HTMLInputElement);
          }}
          onMouseUp={(e) => e.button !== 0 && e.preventDefault()}
          onAuxClick={(e) => e.preventDefault()}
        />
        {onClear && value && (
          <button type="button" className="btn" onClick={onClear}>
            Turn off
          </button>
        )}
      </span>
      {hint && <small className="form-error">{hint}</small>}
      {children && <small>{children}</small>}
    </label>
  );
}
