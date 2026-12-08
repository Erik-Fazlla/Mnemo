//! Mouse-button hotkeys ("Mouse4", "Ctrl+MouseMiddle"). The OS global-shortcut API only knows
//! keyboard keys, so these are caught with a low-level mouse hook in the app; this module is
//! the platform-free part: parsing and a compact encoding the hook can read atomically.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Middle,
    /// Side button "back" (XBUTTON1).
    X1,
    /// Side button "forward" (XBUTTON2).
    X2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MouseBinding {
    pub button: MouseButton,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
}

impl MouseBinding {
    /// Parse "Mouse4", "Mouse5", "MouseMiddle", optionally with Ctrl/Alt/Shift/Super in front.
    /// None when the string is not a mouse binding (it may still be a keyboard shortcut).
    pub fn parse(s: &str) -> Option<Self> {
        let mut b = MouseBinding { button: MouseButton::Middle, ctrl: false, alt: false, shift: false, win: false };
        let tokens: Vec<&str> = s.split('+').map(str::trim).collect();
        let (last, mods) = tokens.split_last()?;
        b.button = match last.to_ascii_uppercase().as_str() {
            "MOUSEMIDDLE" | "MOUSE3" => MouseButton::Middle,
            "MOUSE4" | "MOUSEBACK" => MouseButton::X1,
            "MOUSE5" | "MOUSEFORWARD" => MouseButton::X2,
            _ => return None,
        };
        for m in mods {
            match m.to_ascii_uppercase().as_str() {
                "CTRL" | "CONTROL" => b.ctrl = true,
                "ALT" | "OPTION" => b.alt = true,
                "SHIFT" => b.shift = true,
                "SUPER" | "WIN" | "META" | "CMD" | "COMMAND" => b.win = true,
                _ => return None,
            }
        }
        Some(b)
    }

    /// Non-zero encoding for an atomic (0 means "no mouse binding").
    pub fn encode(&self) -> u32 {
        let btn = match self.button {
            MouseButton::Middle => 1,
            MouseButton::X1 => 2,
            MouseButton::X2 => 3,
        };
        btn | (self.ctrl as u32) << 4 | (self.alt as u32) << 5 | (self.shift as u32) << 6 | (self.win as u32) << 7
    }

    pub fn decode(v: u32) -> Option<Self> {
        let button = match v & 0xF {
            1 => MouseButton::Middle,
            2 => MouseButton::X1,
            3 => MouseButton::X2,
            _ => return None,
        };
        Some(MouseBinding { button, ctrl: v & 1 << 4 != 0, alt: v & 1 << 5 != 0, shift: v & 1 << 6 != 0, win: v & 1 << 7 != 0 })
    }

    /// Exact modifier match, so "Mouse4" does not fire while Ctrl is held (and vice versa).
    pub fn modifiers_match(&self, ctrl: bool, alt: bool, shift: bool, win: bool) -> bool {
        (self.ctrl, self.alt, self.shift, self.win) == (ctrl, alt, shift, win)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_buttons_and_modifiers() {
        let b = MouseBinding::parse("Mouse4").unwrap();
        assert_eq!(b.button, MouseButton::X1);
        assert!(!b.ctrl && !b.alt && !b.shift && !b.win);
        let b = MouseBinding::parse("Ctrl+Shift+Mouse5").unwrap();
        assert_eq!((b.button, b.ctrl, b.shift, b.alt), (MouseButton::X2, true, true, false));
        assert_eq!(MouseBinding::parse("mousemiddle").unwrap().button, MouseButton::Middle);
    }

    #[test]
    fn keyboard_shortcuts_are_not_mouse_bindings() {
        for s in ["Ctrl+Shift+Space", "F9", "Mouse4+Ctrl", "Hyper+Mouse4", "", "Mouse1", "Mouse2"] {
            assert!(MouseBinding::parse(s).is_none(), "{s}");
        }
    }

    #[test]
    fn encoding_round_trips() {
        for s in ["Mouse4", "Mouse5", "MouseMiddle", "Ctrl+Alt+Shift+Super+Mouse5", "Alt+Mouse4"] {
            let b = MouseBinding::parse(s).unwrap();
            assert_ne!(b.encode(), 0);
            assert_eq!(MouseBinding::decode(b.encode()), Some(b));
        }
        assert_eq!(MouseBinding::decode(0), None);
    }

    #[test]
    fn modifiers_must_match_exactly() {
        let b = MouseBinding::parse("Ctrl+Mouse4").unwrap();
        assert!(b.modifiers_match(true, false, false, false));
        assert!(!b.modifiers_match(false, false, false, false));
        assert!(!b.modifiers_match(true, false, true, false));
    }
}
