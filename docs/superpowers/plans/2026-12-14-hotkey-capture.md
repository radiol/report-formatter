# Hotkey Capture Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** In the settings window, a button puts the hotkey field into a "press a key" mode; the next key combination pressed is written into the hotkey field as a string global-hotkey can parse.

**Architecture:** A pure module `src/hotkey_capture.rs` turns an egui key + modifiers into a `Capture` decision (done / cancel / keep waiting / rejected). `SettingsApp` in `src/gui.rs` holds a `capturing` flag, drains key events from egui input while capturing, and applies the decision to `draft.hotkey`.

**Tech Stack:** Rust 2021, eframe/egui 0.38, global-hotkey 0.11.

**Spec:** `docs/superpowers/specs/2026-12-14-hotkey-capture-design.md`

## Global Constraints

- Modifiers are written in the order `Ctrl`, `Shift`, `Alt`, joined with `+`, key last. Example: `Ctrl+Shift+F`.
- Every string produced must parse as `global_hotkey::hotkey::HotKey`.
- Without modifiers, only F1-F24 are accepted.
- Win key combinations are out of scope (egui `mac_cmd` / `command`-only modifiers are ignored; `command` is not used, only `ctrl`, `shift`, `alt`).
- The existing text field and its OK / 認識できません indicator stay.
- UI copy (Japanese, exact):
  - button: `キーを押して設定`
  - waiting: `キーを押してください... (Esc で取り消し)`
  - cancel button while waiting: `取り消し`
  - unsupported key: `このキーは使えません`
  - needs modifier: `Ctrl / Shift / Alt と組み合わせてください`
  - note: `いま登録されているホットキーを押すと、整形が動きます。`
- Code comments and docstrings: ASCII punctuation only (no full-width symbols). Japanese UI strings are fine.
- Known limitation (accepted, no work): egui-winit turns Ctrl+C / Ctrl+X / Ctrl+V into clipboard events, so those combinations are never captured. They are poor hotkeys for this app anyway (the action itself sends them).

## Review Focus

- Shift+digit: the logical key may be a symbol (e.g. `!`); the physical key must be used so `Ctrl+Shift+1` is produced. Test in Task 1 (`uses_physical_key_when_present`).
- Key auto-repeat while holding: repeat events must be ignored so a held key does not re-fire after cancel/done. Test in Task 2 (`ignores_repeat_and_release_events`).
- Pressing only a modifier (ShiftLeft, ControlRight ...): must keep waiting, not reject. Test in Task 1 (`modifier_keys_keep_waiting`).
- Key events while capturing must not reach other widgets (e.g. Enter / Tab moving focus or Escape closing a popup). Test in Task 2 (`capture_consumes_key_events`).
- Escape with modifiers held still cancels. Test in Task 1 (`escape_cancels_even_with_modifiers`).

---

### Task 1: Pure capture logic

**Files:**
- Create: `src/hotkey_capture.rs` (module + unit tests in `#[cfg(test)] mod tests`)
- Modify: `src/lib.rs` (add `pub mod hotkey_capture;`, not cfg-gated)

**Interfaces:**
- Produces:
  - `pub enum Capture { Done(String), Cancel, Wait, Unsupported, NeedsModifier }` (derive `Debug, Clone, PartialEq, Eq`)
  - `pub fn capture(modifiers: egui::Modifiers, key: egui::Key, physical_key: Option<egui::Key>) -> Capture`
  - `pub fn key_name(key: egui::Key) -> Option<&'static str>`

Behavior of `capture`:
1. Effective key = `physical_key.unwrap_or(key)`.
2. Effective key `Escape` -> `Cancel` (regardless of modifiers).
3. Effective key is a modifier key (`ShiftLeft`, `ShiftRight`, `ControlLeft`, `ControlRight`, `AltLeft`, `AltRight`) -> `Wait`.
4. `key_name` is `None` -> `Unsupported`.
5. No ctrl/shift/alt and key is not F1-F24 -> `NeedsModifier`.
6. Otherwise `Done("Ctrl+Shift+Alt+<name>")` with only the held modifiers, in that order.

`key_name` table (egui Key -> name): `A`..`Z` -> `"A"`..`"Z"`; `Num0`..`Num9` -> `"0"`..`"9"`; `F1`..`F24` -> `"F1"`..`"F24"`; `ArrowUp/Down/Left/Right` -> `"Up"/"Down"/"Left"/"Right"`; `Space`, `Enter`, `Tab`, `Backspace`, `Insert`, `Delete`, `Home`, `End`, `PageUp`, `PageDown` -> same name. Everything else (symbols, F25+, media keys, Escape, modifier keys) -> `None`. Symbols are excluded on purpose: their position differs between US and JIS layouts.

- [ ] **Step 1: Write the failing tests**

```rust
use egui::{Key, Modifiers};

const CTRL_SHIFT: Modifiers = Modifiers { ctrl: true, shift: true, ..Modifiers::NONE };

#[test]
fn ctrl_shift_letter() {
    assert_eq!(capture(CTRL_SHIFT, Key::F, Some(Key::F)), Capture::Done("Ctrl+Shift+F".into()));
}

#[test]
fn modifier_order_is_ctrl_shift_alt() {
    let m = Modifiers { ctrl: true, shift: true, alt: true, ..Modifiers::NONE };
    assert_eq!(capture(m, Key::K, None), Capture::Done("Ctrl+Shift+Alt+K".into()));
    assert_eq!(capture(Modifiers::ALT, Key::Num1, None), Capture::Done("Alt+1".into()));
}

#[test]
fn function_key_alone_is_allowed() {
    assert_eq!(capture(Modifiers::NONE, Key::F9, Some(Key::F9)), Capture::Done("F9".into()));
}

#[test]
fn letter_alone_needs_modifier() {
    assert_eq!(capture(Modifiers::NONE, Key::A, None), Capture::NeedsModifier);
    assert_eq!(capture(Modifiers::NONE, Key::Space, None), Capture::NeedsModifier);
}

#[test]
fn uses_physical_key_when_present() {
    assert_eq!(capture(CTRL_SHIFT, Key::Exclamationmark, Some(Key::Num1)), Capture::Done("Ctrl+Shift+1".into()));
}

#[test]
fn escape_cancels_even_with_modifiers() {
    assert_eq!(capture(Modifiers::NONE, Key::Escape, None), Capture::Cancel);
    assert_eq!(capture(CTRL_SHIFT, Key::Escape, None), Capture::Cancel);
}

#[test]
fn modifier_keys_keep_waiting() {
    for k in [Key::ShiftLeft, Key::ShiftRight, Key::ControlLeft, Key::ControlRight, Key::AltLeft, Key::AltRight] {
        assert_eq!(capture(CTRL_SHIFT, k, Some(k)), Capture::Wait, "{k:?}");
    }
}

#[test]
fn unsupported_keys_are_rejected() {
    assert_eq!(capture(Modifiers::CTRL, Key::Comma, None), Capture::Unsupported);
    assert_eq!(capture(Modifiers::CTRL, Key::F25, None), Capture::Unsupported);
    assert_eq!(capture(Modifiers::NONE, Key::MediaPlayPause, None), Capture::Unsupported);
}

#[test]
fn every_named_key_parses_as_hotkey() {
    use global_hotkey::hotkey::HotKey;
    let mut named = 0;
    for key in Key::ALL.iter().copied() {
        if let Some(name) = key_name(key) {
            named += 1;
            for text in [format!("Ctrl+{name}"), format!("Ctrl+Shift+Alt+{name}")] {
                assert!(text.parse::<HotKey>().is_ok(), "{text}");
            }
        }
    }
    assert_eq!(named, 26 + 10 + 24 + 4 + 10);
}
```


- [ ] **Step 2: Run to verify they fail**

Run: `cargo test hotkey_capture`
Expected: compile error, `capture` / `key_name` not found.

- [ ] **Step 3: Implement `capture` and `key_name` in `src/hotkey_capture.rs` per the behavior and table above; add `pub mod hotkey_capture;` to `src/lib.rs`.**

- [ ] **Step 4: Run to verify they pass**

Run: `cargo test hotkey_capture && cargo clippy --all-targets -- -D warnings && cargo fmt --check`
Expected: 9 tests pass, no clippy warnings, fmt clean.

- [ ] **Step 5: Commit**

```bash
git add src/hotkey_capture.rs src/lib.rs
git commit -m "feat: convert pressed keys into hotkey strings"
```

---

### Task 2: Capture mode in the settings window

**Files:**
- Modify: `src/gui.rs` (`SettingsApp` fields + `new`, `general_tab` around line 349, tests module)
- Modify: `README.md` (ホットキー・動作 row of the settings table, line ~61)

**Interfaces:**
- Consumes: `hotkey_capture::{capture, Capture}` from Task 1.
- Produces (private to gui.rs): fields `capturing: bool`, `capture_hint: Option<&'static str>` on `SettingsApp`; method `fn handle_capture(&mut self, ctx: &egui::Context)`.

Behavior:
- `general_tab`: next to the existing text field, if not capturing show button `キーを押して設定`; clicking sets `capturing = true`, `capture_hint = None`. While capturing, show the waiting text in place of the button, a `取り消し` button, and `capture_hint` (if any) in the error color. Below the example line, show the note text.
- `handle_capture` runs only while `capturing`. Inside `ctx.input_mut`, take every `egui::Event::Key` out of `events` (retain the rest), so no other widget sees them. For the first event with `pressed && !repeat`, call `capture(modifiers, key, physical_key)`:
  - `Done(s)` -> `draft.hotkey = s`, `capturing = false`, `capture_hint = None`
  - `Cancel` -> `capturing = false`, `capture_hint = None`
  - `Wait` -> keep scanning the remaining events of this frame
  - `Unsupported` / `NeedsModifier` -> set `capture_hint` to the matching copy, keep capturing, stop scanning this frame
- Call `handle_capture` at the start of `general_tab` (before widgets are drawn).
- Leaving the General tab (`open_tab` with another tab) sets `capturing = false`.

- [ ] **Step 1: Write the failing tests** (in `gui.rs` tests module; add a helper that runs one frame with given events)

```rust
fn key(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::Key { key, physical_key: Some(key), pressed: true, repeat: false, modifiers }
}

/// Run one frame of the General tab with these input events.
fn frame_with(app: &mut SettingsApp, events: Vec<egui::Event>) { /* ctx.run_ui with RawInput { events, screen_rect like render(), .. } and app.draw */ }

fn capturing_app() -> SettingsApp {
    let mut app = app();
    app.open_tab(Tab::General);
    app.capturing = true;
    app
}

#[test]
fn captured_key_sets_hotkey() {
    let mut app = capturing_app();
    let m = egui::Modifiers { ctrl: true, alt: true, ..egui::Modifiers::NONE };
    frame_with(&mut app, vec![key(egui::Key::J, m)]);
    assert_eq!(app.draft.hotkey, "Ctrl+Alt+J");
    assert!(!app.capturing);
}

#[test]
fn escape_cancels_capture() {
    let mut app = capturing_app();
    frame_with(&mut app, vec![key(egui::Key::Escape, egui::Modifiers::NONE)]);
    assert_eq!(app.draft.hotkey, Config::default().hotkey);
    assert!(!app.capturing);
}

#[test]
fn rejected_key_keeps_waiting_with_hint() {
    let mut app = capturing_app();
    frame_with(&mut app, vec![key(egui::Key::A, egui::Modifiers::NONE)]);
    assert!(app.capturing);
    assert_eq!(app.capture_hint, Some("Ctrl / Shift / Alt と組み合わせてください"));
    assert_eq!(app.draft.hotkey, Config::default().hotkey);
}

#[test]
fn ignores_repeat_and_release_events() {
    let mut app = capturing_app();
    let mut repeat = key(egui::Key::J, egui::Modifiers::CTRL);
    if let egui::Event::Key { repeat: r, .. } = &mut repeat { *r = true; }
    let release = egui::Event::Key { key: egui::Key::J, physical_key: None, pressed: false, repeat: false, modifiers: egui::Modifiers::CTRL };
    frame_with(&mut app, vec![repeat, release]);
    assert!(app.capturing);
    assert_eq!(app.draft.hotkey, Config::default().hotkey);
}

#[test]
fn capture_consumes_key_events() {
    let mut app = capturing_app();
    let ctx = egui::Context::default();
    // run a frame with Ctrl+J and assert, after app.draw, that ctx.input(|i| i.events) has no Event::Key
}

#[test]
fn not_capturing_leaves_hotkey_alone() {
    let mut app = app();
    app.open_tab(Tab::General);
    frame_with(&mut app, vec![key(egui::Key::J, egui::Modifiers::CTRL)]);
    assert_eq!(app.draft.hotkey, Config::default().hotkey);
}

#[test]
fn leaving_tab_stops_capture() {
    let mut app = capturing_app();
    app.open_tab(Tab::Rules);
    assert!(!app.capturing);
}
```

Also keep `renders_every_tab` passing, and add a render of the General tab with `capturing = true` and `capture_hint = Some(...)` to it (layout must not panic).

- [ ] **Step 2: Run to verify they fail**

Run: `cargo test gui::tests`
Expected: compile error, no field `capturing`.

- [ ] **Step 3: Implement fields, `handle_capture`, `general_tab` UI, and `open_tab` reset in `src/gui.rs` per the behavior above.**

- [ ] **Step 4: Update `README.md`**: in the 設定画面 table, change the ホットキー・動作 row to mention 「キーを押して設定」で実際にキーを押して登録できること; in the うまく動かないとき / ホットキー section nothing else changes.

- [ ] **Step 5: Run all checks**

Run: `cargo test && cargo clippy --all-targets -- -D warnings && cargo fmt --check && cargo xwin build --release --target x86_64-pc-windows-msvc`
Expected: all tests pass, no warnings, fmt clean, Windows build finishes.

- [ ] **Step 6: Commit**

```bash
git add src/gui.rs README.md
git commit -m "feat: set the hotkey by pressing keys in the settings window"
```
