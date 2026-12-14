# Line Cleanup Options Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add four toggleable formatter steps (swap the comparison line with the heading, trim line start spaces, trim line end spaces, collapse blank lines) and a settings tab for them.

**Architecture:** New fields on `FormatSettings` (serde default = on). `Formatter::format` runs the new steps after the half-width conversion, each as a small pure function over LF text. The settings window gets a "行の整理" tab bound to those fields.

**Tech Stack:** Rust 2021, serde/toml, eframe/egui 0.38.

**Spec:** `docs/superpowers/specs/2026-12-14-line-cleanup-design.md`

## Global Constraints

- Pipeline order: duplicate lines -> rules -> half-width -> swap -> trim start -> trim end -> collapse blank lines.
- "Space" means only U+0020 and U+3000. Tabs are not spaces here.
- A blank line for the swap is a line that is empty or made only of U+0020 / U+3000.
- Collapse: two or more consecutive empty (length 0) lines become one empty line. Leading/trailing blank lines of the whole text get no special treatment beyond this.
- Line endings: the input's CRLF / LF is kept (existing behavior in `format`).
- Defaults: all four options on; swap text `と比較しました`. A config file without these keys gets these defaults.
- Field names (exact): `swap_heading: bool`, `swap_heading_text: String`, `trim_line_start: bool`, `trim_line_end: bool`, `collapse_blank_lines: bool`.
- UI copy (exact): tab `行の整理`; checkboxes `1行目と見出しを入れ替える`, `行頭のスペースを削除する`, `行末のスペースを削除する`, `2行以上続く空行を1行にまとめる`; swap text label `1行目にこの文言を含むとき:`.
- Code comments and docstrings: ASCII punctuation only (no full-width symbols). Japanese words and UI strings are fine.

## Review Focus

- Swap where no non-blank line follows line 1 (e.g. single line, or only blank lines after): text unchanged. Test in Task 1 (`swap_without_heading_is_noop`).
- Swap where line 1 does not contain the text, or the text is empty: unchanged. Test in Task 1 (`swap_needs_text_in_first_line`, `swap_with_empty_text_is_noop`).
- CRLF input through the new steps keeps CRLF and does not leave stray `\r` (trim end must not treat `\r` specially because format converts to LF first). Test in Task 1 (`crlf_is_kept_with_cleanup`).
- Existing formatter tests must not change meaning: the test helper `settings()` in format.rs builds FormatSettings with explicit fields; set the four new booleans to false there so old tests keep their inputs/outputs, and test new steps explicitly.
- Text that ends with a newline keeps exactly its final newline after collapse/trim. Test in Task 1 (`final_newline_is_kept`).

---

### Task 1: Formatter steps and settings

**Files:**
- Modify: `src/format.rs` (FormatSettings fields + Default, Formatter fields + new + format, new private fns, tests)
- Modify: `src/config.rs` tests only (add a defaults test)

**Interfaces:**
- Produces: the five `FormatSettings` fields above (pub), used by Task 2's GUI.
- Private helpers in format.rs (exact names): `fn swap_heading(text: &str, needle: &str) -> String`, `fn trim_lines(text: &str, start: bool, end: bool) -> String`, `fn collapse_blank_lines(text: &str) -> String`. All take and return LF text.

- [ ] **Step 1: Write the failing tests** (format.rs tests module; build settings with the new options explicitly)

```rust
#[test]
fn swap_moves_heading_above_comparison_line() {
    assert_eq!(
        swap_heading("2026/12/12 CTと比較しました。\n\n胸部CT\n所見\n", "と比較しました"),
        "胸部CT\n2026/12/12 CTと比較しました。\n所見\n"
    );
}

#[test]
fn swap_skips_space_only_lines() {
    assert_eq!(
        swap_heading("2026/12/12 CTと比較しました。\n \n\u{3000}\n胸部CT", "と比較しました"),
        "胸部CT\n2026/12/12 CTと比較しました。"
    );
}

#[test]
fn swap_without_heading_is_noop() {
    for s in ["2026/12/12 CTと比較しました。", "2026/12/12 CTと比較しました。\n\n \n"] {
        assert_eq!(swap_heading(s, "と比較しました"), s);
    }
}

#[test]
fn swap_needs_text_in_first_line() {
    let s = "胸部CT\n\n2026/12/12 CTと比較しました。";
    assert_eq!(swap_heading(s, "と比較しました"), s);
}

#[test]
fn swap_with_empty_text_is_noop() {
    let s = "a\n\nb";
    assert_eq!(swap_heading(s, ""), s);
}

#[test]
fn trims_spaces_at_line_start_and_end() {
    let s = " \u{3000}a b \u{3000}\n\tc \n";
    assert_eq!(trim_lines(s, true, false), "a b \u{3000}\n\tc \n");
    assert_eq!(trim_lines(s, false, true), " \u{3000}a b\n\tc\n");
    assert_eq!(trim_lines(s, true, true), "a b\n\tc\n");
}

#[test]
fn collapses_two_or_more_blank_lines() {
    assert_eq!(collapse_blank_lines("a\n\nb\n\n\nc\n\n\n\nd"), "a\n\nb\n\nc\n\nd");
}

#[test]
fn final_newline_is_kept() {
    assert_eq!(collapse_blank_lines("a\n\n\n"), "a\n\n");
    assert_eq!(trim_lines("a \n", false, true), "a\n");
}

#[test]
fn cleanup_runs_after_rules_and_in_order() {
    // Dedupe removes the previous report's comparison line (line 3), the rule turns
    // the full-width comma into ", ", then swap, trims and collapse apply.
    let mut s = FormatSettings::default();
    s.halfwidth = false;
    let input = "2026/12/12 CTと比較しました。\n\n2026/12/10 CTと比較しました。\n胸部CT \n\n\n 所見\uff0cあり\n";
    assert_eq!(
        Formatter::new(&s).unwrap().format(input),
        "胸部CT\n2026/12/12 CTと比較しました。\n\n所見, あり\n"
    );
}

#[test]
fn options_off_leave_text_alone() {
    let mut s = FormatSettings::default();
    s.duplicate_lines.clear();
    s.rules.clear();
    s.halfwidth = false;
    s.swap_heading = false;
    s.trim_line_start = false;
    s.trim_line_end = false;
    s.collapse_blank_lines = false;
    let input = "x と比較しました\n\n\n head \n";
    assert_eq!(Formatter::new(&s).unwrap().format(input), input);
}

#[test]
fn crlf_is_kept_with_cleanup() {
    let mut s = FormatSettings::default();
    s.rules.clear();
    assert_eq!(
        Formatter::new(&s).unwrap().format("aと比較しました \r\n\r\n\r\n 胸部CT\r\n"),
        "胸部CT\r\naと比較しました\r\n"
    );
}
```

In `src/config.rs` tests:

```rust
#[test]
fn line_cleanup_defaults_when_missing() {
    let parsed = parse("[format]\nhalfwidth = true\n").unwrap();
    let f = parsed.config.format;
    assert!(f.swap_heading && f.trim_line_start && f.trim_line_end && f.collapse_blank_lines);
    assert_eq!(f.swap_heading_text, "と比較しました");
}
```

- [ ] **Step 2: Run to verify they fail**

Run: `cargo test format:: config::`
Expected: compile errors (unknown fields / functions).

- [ ] **Step 3: Implement** the five fields (doc comments, Default values from Global Constraints), copy them into `Formatter` in `new`, the three helpers, and call them in `format` after half-width in the Global Constraints order. Set the four booleans to false in the existing test helper `settings()`.

- [ ] **Step 4: Run to verify they pass**

Run: `cargo test && cargo clippy --all-targets -- -D warnings && cargo fmt --check`
Expected: all pass, no warnings, fmt clean.

- [ ] **Step 5: Commit**

```bash
git add src/format.rs src/config.rs
git commit -m "feat: add line cleanup steps to the formatter"
```

---

### Task 2: "行の整理" settings tab and README

**Files:**
- Modify: `src/gui.rs` (`Tab` enum, `Tab::ALL`, `label`, tab dispatch near line 706, new `fn line_cleanup_tab(&mut self, ui: &mut egui::Ui)`)
- Modify: `README.md` (整形の内容 list, 設定画面 table)

**Interfaces:**
- Consumes: `FormatSettings` fields from Task 1 via `self.draft.format`.

Behavior:
- New `Tab::LineCleanup` placed after `Tab::DuplicateLines` in `Tab::ALL` and the tab bar; label `行の整理`.
- Tab content: a short explanation label (`半角変換の後に、上から順に行います。`), the four checkboxes in pipeline order (swap, trim start, trim end, collapse), and under the swap checkbox a horizontal row with the label `1行目にこの文言を含むとき:` and a single-line text edit bound to `swap_heading_text` (disabled when `swap_heading` is off is optional, implementer's call).
- The existing preview reflects changes (it already uses `built()`), no extra work expected.

- [ ] **Step 1: Write the failing test** (gui.rs tests)

```rust
#[test]
fn line_cleanup_tab_is_listed_after_duplicate_lines() {
    let i = Tab::ALL.iter().position(|&t| t == Tab::LineCleanup).unwrap();
    assert_eq!(Tab::ALL[i - 1], Tab::DuplicateLines);
    assert_eq!(Tab::LineCleanup.label(), "行の整理");
}
```

`renders_every_tab` covers rendering the new tab once it is in `Tab::ALL`.

- [ ] **Step 2: Run to verify it fails**

Run: `cargo test gui::tests`
Expected: compile error, no variant `LineCleanup`.

- [ ] **Step 3: Implement** the tab per Behavior.

- [ ] **Step 4: Update README.md**: in 整形の内容, add steps 4-7 after 半角変換 with one line each (matching the spec wording), and the note that 重複行の削除 runs first so a duplicated comparison line from the previous report is removed before the swap; in the 設定画面 table, add a row `| 行の整理 | 1行目と見出しの入れ替え(判定の文言)、行頭・行末のスペースの削除、連続した空行のまとめ のオン/オフ |`. Also add one line saying that rules previously written for these (e.g. `\n\n\n` -> `\n\n`) can be removed.

- [ ] **Step 5: Run all checks**

Run: `cargo test && cargo clippy --all-targets -- -D warnings && cargo fmt --check && cargo xwin build --release --target x86_64-pc-windows-msvc`
Expected: all pass, Windows build finishes.

- [ ] **Step 6: Commit**

```bash
git add src/gui.rs README.md
git commit -m "feat: add line cleanup settings tab"
```
