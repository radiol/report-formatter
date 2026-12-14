//! The hotkey action: select all -> copy -> format -> paste.
//!
//! Keyboard and clipboard access are abstracted so that the sequence can be
//! tested without a desktop. The Windows implementations live in `tray.rs`.

use crate::format::Formatter;
use std::thread;
use std::time::{Duration, Instant};

pub trait Keyboard {
    fn wait_modifiers_released(&mut self, timeout: Duration) -> bool;
    fn select_all(&mut self) -> bool;
    fn copy(&mut self) -> bool;
    fn paste(&mut self) -> bool;
    /// Move the caret to the start of the text (Ctrl+Home).
    fn move_to_start(&mut self) -> bool;
}

pub trait Clipboard {
    /// `None` when the clipboard is empty or does not hold text.
    fn get_text(&mut self) -> Option<String>;
    fn set_text(&mut self, text: &str) -> Result<(), String>;
    fn clear(&mut self) -> Result<(), String>;
}

#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// Wait between key operations.
    pub key_delay: Duration,
    /// Upper bound for the copied text to appear.
    pub copy_timeout: Duration,
    /// Wait after pasting before the old clipboard is put back.
    pub restore_delay: Duration,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The text was formatted and pasted back.
    Pasted,
    /// The text needed no change; nothing was pasted.
    Unchanged,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ActionError {
    #[error("修飾キーが離されませんでした")]
    ModifiersHeld,
    #[error("キー入力を送れませんでした")]
    SendInput,
    #[error("コピーされたテキストがありません (テキスト欄が選択されていない可能性があります)")]
    NothingCopied,
    #[error("クリップボードを操作できません: {0}")]
    Clipboard(String),
}

pub fn run(
    keys: &mut impl Keyboard,
    clip: &mut impl Clipboard,
    formatter: &Formatter,
    timing: Timing,
    restore_clipboard: bool,
) -> Result<Outcome, ActionError> {
    if !keys.wait_modifiers_released(Duration::from_secs(3)) {
        return Err(ActionError::ModifiersHeld);
    }
    let saved = if restore_clipboard {
        clip.get_text()
    } else {
        None
    };

    let result = copy_format_paste(keys, clip, formatter, timing);

    if let Some(saved) = saved {
        // Pasting is processed asynchronously by the target application;
        // restoring too early would paste the old text instead.
        if matches!(result, Ok(Outcome::Pasted)) {
            thread::sleep(timing.restore_delay);
        }
        if let Err(e) = clip.set_text(&saved) {
            log::warn!("クリップボードを元に戻せませんでした: {e}");
        }
    }
    result
}

fn copy_format_paste(
    keys: &mut impl Keyboard,
    clip: &mut impl Clipboard,
    formatter: &Formatter,
    timing: Timing,
) -> Result<Outcome, ActionError> {
    // Clear first so that stale content is never mistaken for the copy.
    clip.clear().map_err(ActionError::Clipboard)?;

    if !keys.select_all() {
        return Err(ActionError::SendInput);
    }
    thread::sleep(timing.key_delay);
    if !keys.copy() {
        return Err(ActionError::SendInput);
    }

    let original = wait_for_text(clip, timing.copy_timeout).ok_or(ActionError::NothingCopied)?;
    let formatted = formatter.format(&original);
    let outcome = if formatted == original {
        Outcome::Unchanged
    } else {
        clip.set_text(&formatted).map_err(ActionError::Clipboard)?;
        thread::sleep(timing.key_delay);
        if !keys.paste() {
            return Err(ActionError::SendInput);
        }
        Outcome::Pasted
    };

    // Leave the caret at the start instead of a full selection. The keys
    // reach the target in order after the paste. Moving the caret is
    // best effort: a failure does not change the outcome.
    thread::sleep(timing.key_delay);
    if !keys.move_to_start() {
        log::warn!("カーソルを先頭に移動できませんでした");
    }
    Ok(outcome)
}

fn wait_for_text(clip: &mut impl Clipboard, timeout: Duration) -> Option<String> {
    let start = Instant::now();
    loop {
        if let Some(text) = clip.get_text().filter(|t| !t.is_empty()) {
            return Some(text);
        }
        if start.elapsed() >= timeout {
            return None;
        }
        thread::sleep(Duration::from_millis(15));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::{FormatSettings, Rule};
    use std::cell::RefCell;
    use std::rc::Rc;

    /// A fake text field + clipboard pair.
    #[derive(Default)]
    struct Desktop {
        field: String,
        selected: bool,
        clipboard: Option<String>,
        log: Vec<&'static str>,
        copy_works: bool,
        modifiers_held: bool,
        move_fails: bool,
        paste_fails: bool,
        /// Caret position after the last key operation, `Some(0)` means the start.
        caret: Option<usize>,
    }

    struct FakeKeys(Rc<RefCell<Desktop>>);
    struct FakeClip(Rc<RefCell<Desktop>>);

    impl Keyboard for FakeKeys {
        fn wait_modifiers_released(&mut self, _: Duration) -> bool {
            !self.0.borrow().modifiers_held
        }
        fn select_all(&mut self) -> bool {
            let mut d = self.0.borrow_mut();
            d.selected = true;
            d.log.push("select_all");
            true
        }
        fn copy(&mut self) -> bool {
            let mut d = self.0.borrow_mut();
            d.log.push("copy");
            if d.copy_works && d.selected {
                d.clipboard = Some(d.field.clone());
            }
            true
        }
        fn paste(&mut self) -> bool {
            let mut d = self.0.borrow_mut();
            d.log.push("paste");
            if d.paste_fails {
                return false;
            }
            if d.selected {
                d.field = d.clipboard.clone().unwrap_or_default();
                d.selected = false;
                d.caret = Some(d.field.chars().count());
            }
            true
        }
        fn move_to_start(&mut self) -> bool {
            let mut d = self.0.borrow_mut();
            d.log.push("move_to_start");
            if d.move_fails {
                return false;
            }
            d.selected = false;
            d.caret = Some(0);
            true
        }
    }

    impl Clipboard for FakeClip {
        fn get_text(&mut self) -> Option<String> {
            self.0.borrow().clipboard.clone()
        }
        fn set_text(&mut self, text: &str) -> Result<(), String> {
            self.0.borrow_mut().clipboard = Some(text.to_string());
            Ok(())
        }
        fn clear(&mut self) -> Result<(), String> {
            self.0.borrow_mut().clipboard = None;
            Ok(())
        }
    }

    const TIMING: Timing = Timing {
        key_delay: Duration::ZERO,
        copy_timeout: Duration::from_millis(30),
        restore_delay: Duration::ZERO,
    };

    fn setup(field: &str, clipboard: Option<&str>) -> (Rc<RefCell<Desktop>>, FakeKeys, FakeClip) {
        let d = Rc::new(RefCell::new(Desktop {
            field: field.to_string(),
            clipboard: clipboard.map(str::to_string),
            copy_works: true,
            ..Default::default()
        }));
        (d.clone(), FakeKeys(d.clone()), FakeClip(d))
    }

    fn formatter() -> Formatter {
        let settings = FormatSettings {
            rules: vec![Rule::literal("頚", "頸")],
            ..FormatSettings::default()
        };
        Formatter::new(&settings).unwrap()
    }

    #[test]
    fn formats_field_in_place() {
        let (d, mut k, mut c) = setup("頚部ＣＴ", Some("old"));
        let out = run(&mut k, &mut c, &formatter(), TIMING, false).unwrap();
        assert_eq!(out, Outcome::Pasted);
        let d = d.borrow();
        assert_eq!(d.field, "頸部CT");
        assert_eq!(d.log, ["select_all", "copy", "paste", "move_to_start"]);
        assert!(!d.selected);
        assert_eq!(d.caret, Some(0));
        assert_eq!(d.clipboard.as_deref(), Some("頸部CT"));
    }

    #[test]
    fn restores_previous_clipboard() {
        let (d, mut k, mut c) = setup("頚部", Some("old"));
        run(&mut k, &mut c, &formatter(), TIMING, true).unwrap();
        assert_eq!(d.borrow().field, "頸部");
        assert_eq!(d.borrow().clipboard.as_deref(), Some("old"));
    }

    #[test]
    fn unchanged_text_is_not_pasted() {
        let (d, mut k, mut c) = setup("頸部CT", None);
        let out = run(&mut k, &mut c, &formatter(), TIMING, false).unwrap();
        assert_eq!(out, Outcome::Unchanged);
        let d = d.borrow();
        assert_eq!(d.log, ["select_all", "copy", "move_to_start"]);
        assert!(!d.selected);
        assert_eq!(d.caret, Some(0));
    }

    #[test]
    fn failed_paste_does_not_move_caret() {
        let (d, mut k, mut c) = setup("頚部", None);
        d.borrow_mut().paste_fails = true;
        let err = run(&mut k, &mut c, &formatter(), TIMING, false).unwrap_err();
        assert_eq!(err, ActionError::SendInput);
        assert!(!d.borrow().log.contains(&"move_to_start"));
    }

    #[test]
    fn failed_move_keeps_outcome() {
        let (d, mut k, mut c) = setup("頚部", None);
        d.borrow_mut().move_fails = true;
        let out = run(&mut k, &mut c, &formatter(), TIMING, false).unwrap();
        assert_eq!(out, Outcome::Pasted);
        assert_eq!(d.borrow().field, "頸部");

        let (d, mut k, mut c) = setup("頸部", None);
        d.borrow_mut().move_fails = true;
        let out = run(&mut k, &mut c, &formatter(), TIMING, false).unwrap();
        assert_eq!(out, Outcome::Unchanged);
    }

    #[test]
    fn failed_copy_does_not_paste_stale_clipboard() {
        let (d, mut k, mut c) = setup("頚部", Some("頚 stale"));
        d.borrow_mut().copy_works = false;
        let err = run(&mut k, &mut c, &formatter(), TIMING, true).unwrap_err();
        assert_eq!(err, ActionError::NothingCopied);
        let d = d.borrow();
        assert_eq!(d.field, "頚部");
        assert!(!d.log.contains(&"paste"));
        assert!(!d.log.contains(&"move_to_start"));
        // The previous clipboard is put back even on failure.
        assert_eq!(d.clipboard.as_deref(), Some("頚 stale"));
    }

    #[test]
    fn held_modifiers_abort_before_any_key() {
        let (d, mut k, mut c) = setup("頚部", None);
        d.borrow_mut().modifiers_held = true;
        let err = run(&mut k, &mut c, &formatter(), TIMING, false).unwrap_err();
        assert_eq!(err, ActionError::ModifiersHeld);
        assert!(d.borrow().log.is_empty());
    }
}
