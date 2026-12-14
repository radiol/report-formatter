//! Pure logic that turns a pressed key plus modifiers into a global-hotkey string.

use eframe::egui::{Key, Modifiers};

/// Result of interpreting one key press while capturing a hotkey.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Capture {
    /// A complete hotkey string such as "Ctrl+Shift+F".
    Done(String),
    /// Capture was cancelled (Escape).
    Cancel,
    /// Only a modifier key was pressed; keep waiting.
    Wait,
    /// The key cannot be used as a hotkey.
    Unsupported,
    /// A key that needs at least one of Ctrl/Shift/Alt.
    NeedsModifier,
}

/// Interpret a key press. The physical key is preferred so that shifted
/// symbols (e.g. "!" on Shift+1) resolve to the key actually pressed.
pub fn capture(modifiers: Modifiers, key: Key, physical_key: Option<Key>) -> Capture {
    let key = physical_key.unwrap_or(key);
    if key == Key::Escape {
        return Capture::Cancel;
    }
    if matches!(
        key,
        Key::ShiftLeft
            | Key::ShiftRight
            | Key::ControlLeft
            | Key::ControlRight
            | Key::AltLeft
            | Key::AltRight
    ) {
        return Capture::Wait;
    }
    let Some(name) = key_name(key) else {
        return Capture::Unsupported;
    };
    let has_modifier = modifiers.ctrl || modifiers.shift || modifiers.alt;
    if !has_modifier && !is_function_key(key) {
        return Capture::NeedsModifier;
    }
    let mut parts: Vec<&str> = Vec::new();
    if modifiers.ctrl {
        parts.push("Ctrl");
    }
    if modifiers.shift {
        parts.push("Shift");
    }
    if modifiers.alt {
        parts.push("Alt");
    }
    parts.push(name);
    Capture::Done(parts.join("+"))
}

fn is_function_key(key: Key) -> bool {
    matches!(
        key,
        Key::F1
            | Key::F2
            | Key::F3
            | Key::F4
            | Key::F5
            | Key::F6
            | Key::F7
            | Key::F8
            | Key::F9
            | Key::F10
            | Key::F11
            | Key::F12
            | Key::F13
            | Key::F14
            | Key::F15
            | Key::F16
            | Key::F17
            | Key::F18
            | Key::F19
            | Key::F20
            | Key::F21
            | Key::F22
            | Key::F23
            | Key::F24
    )
}

/// Name understood by global-hotkey for a supported key, or `None`.
/// Symbol keys are excluded on purpose: their position differs between
/// US and JIS layouts.
pub fn key_name(key: Key) -> Option<&'static str> {
    Some(match key {
        Key::A => "A",
        Key::B => "B",
        Key::C => "C",
        Key::D => "D",
        Key::E => "E",
        Key::F => "F",
        Key::G => "G",
        Key::H => "H",
        Key::I => "I",
        Key::J => "J",
        Key::K => "K",
        Key::L => "L",
        Key::M => "M",
        Key::N => "N",
        Key::O => "O",
        Key::P => "P",
        Key::Q => "Q",
        Key::R => "R",
        Key::S => "S",
        Key::T => "T",
        Key::U => "U",
        Key::V => "V",
        Key::W => "W",
        Key::X => "X",
        Key::Y => "Y",
        Key::Z => "Z",
        Key::Num0 => "0",
        Key::Num1 => "1",
        Key::Num2 => "2",
        Key::Num3 => "3",
        Key::Num4 => "4",
        Key::Num5 => "5",
        Key::Num6 => "6",
        Key::Num7 => "7",
        Key::Num8 => "8",
        Key::Num9 => "9",
        Key::F1 => "F1",
        Key::F2 => "F2",
        Key::F3 => "F3",
        Key::F4 => "F4",
        Key::F5 => "F5",
        Key::F6 => "F6",
        Key::F7 => "F7",
        Key::F8 => "F8",
        Key::F9 => "F9",
        Key::F10 => "F10",
        Key::F11 => "F11",
        Key::F12 => "F12",
        Key::F13 => "F13",
        Key::F14 => "F14",
        Key::F15 => "F15",
        Key::F16 => "F16",
        Key::F17 => "F17",
        Key::F18 => "F18",
        Key::F19 => "F19",
        Key::F20 => "F20",
        Key::F21 => "F21",
        Key::F22 => "F22",
        Key::F23 => "F23",
        Key::F24 => "F24",
        Key::ArrowUp => "Up",
        Key::ArrowDown => "Down",
        Key::ArrowLeft => "Left",
        Key::ArrowRight => "Right",
        Key::Space => "Space",
        Key::Enter => "Enter",
        Key::Tab => "Tab",
        Key::Backspace => "Backspace",
        Key::Insert => "Insert",
        Key::Delete => "Delete",
        Key::Home => "Home",
        Key::End => "End",
        Key::PageUp => "PageUp",
        Key::PageDown => "PageDown",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Key, Modifiers};

    const CTRL_SHIFT: Modifiers = Modifiers {
        ctrl: true,
        shift: true,
        ..Modifiers::NONE
    };

    #[test]
    fn ctrl_shift_letter() {
        assert_eq!(
            capture(CTRL_SHIFT, Key::F, Some(Key::F)),
            Capture::Done("Ctrl+Shift+F".into())
        );
    }

    #[test]
    fn modifier_order_is_ctrl_shift_alt() {
        let m = Modifiers {
            ctrl: true,
            shift: true,
            alt: true,
            ..Modifiers::NONE
        };
        assert_eq!(
            capture(m, Key::K, None),
            Capture::Done("Ctrl+Shift+Alt+K".into())
        );
        assert_eq!(
            capture(Modifiers::ALT, Key::Num1, None),
            Capture::Done("Alt+1".into())
        );
    }

    #[test]
    fn function_key_alone_is_allowed() {
        assert_eq!(
            capture(Modifiers::NONE, Key::F9, Some(Key::F9)),
            Capture::Done("F9".into())
        );
    }

    #[test]
    fn letter_alone_needs_modifier() {
        assert_eq!(
            capture(Modifiers::NONE, Key::A, None),
            Capture::NeedsModifier
        );
        assert_eq!(
            capture(Modifiers::NONE, Key::Space, None),
            Capture::NeedsModifier
        );
    }

    #[test]
    fn uses_physical_key_when_present() {
        assert_eq!(
            capture(CTRL_SHIFT, Key::Exclamationmark, Some(Key::Num1)),
            Capture::Done("Ctrl+Shift+1".into())
        );
    }

    #[test]
    fn escape_cancels_even_with_modifiers() {
        assert_eq!(capture(Modifiers::NONE, Key::Escape, None), Capture::Cancel);
        assert_eq!(capture(CTRL_SHIFT, Key::Escape, None), Capture::Cancel);
    }

    #[test]
    fn modifier_keys_keep_waiting() {
        for k in [
            Key::ShiftLeft,
            Key::ShiftRight,
            Key::ControlLeft,
            Key::ControlRight,
            Key::AltLeft,
            Key::AltRight,
        ] {
            assert_eq!(capture(CTRL_SHIFT, k, Some(k)), Capture::Wait, "{k:?}");
        }
    }

    #[test]
    fn unsupported_keys_are_rejected() {
        assert_eq!(
            capture(Modifiers::CTRL, Key::Comma, None),
            Capture::Unsupported
        );
        assert_eq!(
            capture(Modifiers::CTRL, Key::F25, None),
            Capture::Unsupported
        );
        assert_eq!(
            capture(Modifiers::NONE, Key::MediaPlayPause, None),
            Capture::Unsupported
        );
    }

    #[test]
    fn every_captured_hotkey_parses() {
        use global_hotkey::hotkey::HotKey;
        let mut named = 0;
        for key in Key::ALL.iter().copied() {
            if key_name(key).is_none() {
                continue;
            }
            named += 1;
            for bits in 0..8u8 {
                let modifiers = Modifiers {
                    ctrl: bits & 1 != 0,
                    shift: bits & 2 != 0,
                    alt: bits & 4 != 0,
                    ..Modifiers::NONE
                };
                let result = capture(modifiers, key, None);
                match &result {
                    Capture::Done(s) => {
                        assert!(s.parse::<HotKey>().is_ok(), "{s}");
                    }
                    other => {
                        // Only a bare non-function key may be refused.
                        assert_eq!(bits, 0, "{key:?}: {other:?}");
                        assert_eq!(*other, Capture::NeedsModifier, "{key:?}");
                    }
                }
                if bits == 0 {
                    let is_function = format!("{key:?}")
                        .strip_prefix('F')
                        .is_some_and(|n| n.parse::<u8>().is_ok());
                    assert_eq!(matches!(result, Capture::Done(_)), is_function, "{key:?}");
                }
            }
        }
        assert_eq!(named, 26 + 10 + 24 + 4 + 10);
    }
}
