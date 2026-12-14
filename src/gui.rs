//! Settings window (egui). Runs as its own process: `report-formatter settings`.
//! The tray process watches config.toml and reloads it after saving here.

use crate::config::{self, Config};
use crate::format::{halfwidth_of, DuplicateLineRule, Formatter, MatchPosition, Rule};
use crate::hotkey_capture::{capture, Capture};
use anyhow::{anyhow, Result};
use eframe::egui;
use global_hotkey::hotkey::HotKey;
use std::path::PathBuf;

/// Japanese fonts tried in order. The first readable one is used for CJK text;
/// eframe's system font provider is the last resort.
const JAPANESE_FONTS: &[&str] = &[
    r"C:\Windows\Fonts\YuGothM.ttc",
    r"C:\Windows\Fonts\meiryo.ttc",
    r"C:\Windows\Fonts\msgothic.ttc",
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
    "/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc",
];

/// Initial size of the settings window: large enough for the tables.
const WINDOW_SIZE: [f32; 2] = [840.0, 620.0];
const MIN_WINDOW_SIZE: [f32; 2] = [640.0, 480.0];
/// Width of each text field in the tables. Fixed, so that a narrower
/// window scrolls the table instead of shrinking it.
const TABLE_FIELD_WIDTH: f32 = 220.0;

pub fn run(path: PathBuf, show_log: bool) -> Result<()> {
    let config = config::load_or_init(&path)?;
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("report-formatter 設定")
            .with_inner_size(WINDOW_SIZE)
            .with_min_inner_size(MIN_WINDOW_SIZE),
        ..Default::default()
    };
    eframe::run_native(
        "report-formatter-settings",
        options,
        Box::new(move |cc| {
            install_japanese_font(&cc.egui_ctx);
            let mut app = SettingsApp::new(path, config);
            if show_log {
                app.open_tab(Tab::Log);
            }
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| anyhow!("設定画面を開けません: {e}"))
}

fn install_japanese_font(ctx: &egui::Context) {
    use egui::epaint::text::{FontInsert, FontPriority, InsertFontFamily};
    let Some(bytes) = JAPANESE_FONTS.iter().find_map(|p| std::fs::read(p).ok()) else {
        log::warn!("日本語フォントが見つかりません。システムフォントで代用します");
        return;
    };
    let families = [egui::FontFamily::Proportional, egui::FontFamily::Monospace]
        .into_iter()
        .map(|family| InsertFontFamily {
            family,
            priority: FontPriority::Lowest,
        })
        .collect();
    ctx.add_font(FontInsert::new(
        "japanese",
        egui::FontData::from_owned(bytes),
        families,
    ));
}

/// Show control characters as escape sequences so that they can be typed
/// in a single line text field.
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str(r"\\"),
            '\n' => out.push_str(r"\n"),
            '\r' => out.push_str(r"\r"),
            '\t' => out.push_str(r"\t"),
            _ => out.push(c),
        }
    }
    out
}

/// Inverse of [`escape`]. Unknown sequences are kept as typed.
pub fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// A rule as shown in the editor. Literal text is shown escaped;
/// a regex pattern is shown as is (regex already understands `\n`).
#[derive(Clone, PartialEq)]
struct RuleRow {
    from: String,
    to: String,
    regex: bool,
    enabled: bool,
}

impl RuleRow {
    fn from_rule(rule: &Rule) -> Self {
        Self {
            from: if rule.regex {
                rule.from.clone()
            } else {
                escape(&rule.from)
            },
            to: escape(&rule.to),
            regex: rule.regex,
            enabled: rule.enabled,
        }
    }

    fn to_rule(&self) -> Rule {
        Rule {
            from: if self.regex {
                self.from.clone()
            } else {
                unescape(&self.from)
            },
            to: unescape(&self.to),
            regex: self.regex,
            enabled: self.enabled,
        }
    }
}

enum RowAction {
    Up(usize),
    Down(usize),
    Remove(usize),
}

impl RowAction {
    fn apply<T>(self, items: &mut Vec<T>) {
        match self {
            Self::Up(i) => items.swap(i - 1, i),
            Self::Down(i) => items.swap(i, i + 1),
            Self::Remove(i) => {
                items.remove(i);
            }
        }
    }
}

/// Up / down / delete buttons for row `i` of `count` rows.
fn row_buttons(ui: &mut egui::Ui, i: usize, count: usize, action: &mut Option<RowAction>) {
    ui.horizontal(|ui| {
        if ui.add_enabled(i > 0, egui::Button::new("↑")).clicked() {
            *action = Some(RowAction::Up(i));
        }
        if ui
            .add_enabled(i + 1 < count, egui::Button::new("↓"))
            .clicked()
        {
            *action = Some(RowAction::Down(i));
        }
        if ui.button("削除").clicked() {
            *action = Some(RowAction::Remove(i));
        }
    });
}

/// Single line text field of the given width.
///
/// `desired_width` alone is not enough inside a `Grid`: a text edit shrinks
/// to the available width, and a grid column starts at its minimum width
/// (about 2 full-width characters) and then keeps that width. Allocating
/// the size explicitly makes the column as wide as requested.
fn text_field(ui: &mut egui::Ui, text: &mut String, width: f32) -> egui::Response {
    let height = ui.spacing().interact_size.y;
    let response = ui.add_sized([width, height], egui::TextEdit::singleline(text));
    #[cfg(test)]
    tests::FIELD_WIDTHS.with(|w| w.borrow_mut().push(response.rect.width()));
    response
}

const PREVIEW_FIELD_ID: &str = "preview_input";
const HOTKEY_FIELD_ID: &str = "hotkey_field";

/// A table that keeps its width and scrolls sideways when the window is
/// narrower than the table.
fn table(ui: &mut egui::Ui, id: &str, add: impl FnOnce(&mut egui::Ui)) {
    let output = egui::ScrollArea::horizontal().id_salt(id).show(ui, add);
    #[cfg(test)]
    tests::TABLE_FITS.with(|t| {
        t.borrow_mut()
            .push(output.content_size.x <= output.inner_rect.width() + 0.5)
    });
    #[cfg(not(test))]
    let _ = output;
}

/// Human readable name of an excluded character.
fn char_label(c: char) -> String {
    match c {
        '\u{3000}' => "全角スペース".to_string(),
        c if c.is_whitespace() || c.is_control() => format!("U+{:04X}", c as u32),
        c => c.to_string(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tab {
    Rules,
    Halfwidth,
    DuplicateLines,
    LineCleanup,
    General,
    Log,
}

impl Tab {
    /// In the order the formatter applies them.
    const ALL: [Tab; 6] = [
        Tab::DuplicateLines,
        Tab::Rules,
        Tab::Halfwidth,
        Tab::LineCleanup,
        Tab::General,
        Tab::Log,
    ];

    fn label(self) -> &'static str {
        match self {
            Tab::Rules => "置換ルール",
            Tab::Halfwidth => "半角変換",
            Tab::DuplicateLines => "重複行の削除",
            Tab::LineCleanup => "行の整理",
            Tab::General => "ホットキー・動作",
            Tab::Log => "ログ",
        }
    }
}

struct SettingsApp {
    path: PathBuf,
    saved: Config,
    draft: Config,
    rows: Vec<RuleRow>,
    preview_input: String,
    exclusion_input: String,
    tab: Tab,
    /// Contents of the log file, loaded when the log tab is opened.
    log_text: String,
    status: Option<(String, bool)>,
    confirm_close: bool,
    allow_close: bool,
    /// True while waiting for the user to press the new hotkey.
    capturing: bool,
    /// Why the last pressed key was rejected during capture.
    capture_hint: Option<&'static str>,
    /// Keys currently held down, to tell auto-repeat from a fresh press.
    held_keys: std::collections::HashSet<egui::Key>,
}

impl SettingsApp {
    fn new(path: PathBuf, config: Config) -> Self {
        let rows = config.format.rules.iter().map(RuleRow::from_rule).collect();
        Self {
            path,
            saved: config.clone(),
            draft: config,
            rows,
            preview_input: "前回 2026/01/05 CT\n前回 2026/01/05 CT\n2026/01/05のCTと比較しました。\n2026/01/05のCTと比較しました。\n頚部ＣＴ，CRLF肝Ｓ８に１０ｍｍ大の結節あり！".to_string(),
            exclusion_input: String::new(),
            tab: Tab::ALL[0],
            log_text: String::new(),
            status: None,
            confirm_close: false,
            allow_close: false,
            capturing: false,
            capture_hint: None,
            held_keys: Default::default(),
        }
    }

    fn open_tab(&mut self, tab: Tab) {
        self.tab = tab;
        if tab != Tab::General {
            self.capturing = false;
        }
        if tab == Tab::Log {
            self.load_log();
        }
    }

    fn load_log(&mut self) {
        self.log_text = match config::log_path().and_then(|p| Ok(std::fs::read(p)?)) {
            Ok(bytes) => String::from_utf8_lossy(&bytes).replace("\r\n", "\n"),
            Err(_) => "ログはまだありません。".to_string(),
        };
    }

    fn log_tab(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.button("再読み込み").clicked() {
                self.load_log();
            }
            if let Ok(path) = config::log_path() {
                ui.label(format!("{}", path.display()));
            }
        });
        ui.label("常駐アプリを起動するたびに新しく書き直されます。レポートの本文は記録しません。");
        ui.separator();
        egui::ScrollArea::both()
            .id_salt("log_scroll")
            .stick_to_bottom(true)
            .auto_shrink(false)
            .show(ui, |ui| {
                // A &str buffer is read-only but still selectable for copying.
                ui.add(
                    egui::TextEdit::multiline(&mut self.log_text.as_str())
                        .font(egui::TextStyle::Monospace)
                        .desired_width(f32::INFINITY),
                );
            });
    }

    /// The config as it would be saved.
    fn built(&self) -> Config {
        let mut config = self.draft.clone();
        config.format.rules = self.rows.iter().map(RuleRow::to_rule).collect();
        config
    }

    fn validate(config: &Config) -> Result<Formatter, String> {
        config
            .hotkey
            .parse::<HotKey>()
            .map_err(|e| format!("ホットキー: {e}"))?;
        Formatter::new(&config.format).map_err(|e| e.to_string())
    }

    fn save(&mut self) -> bool {
        let config = self.built();
        if let Err(e) = Self::validate(&config) {
            self.status = Some((e, true));
            return false;
        }
        match config::save(&self.path, &config) {
            Ok(()) => {
                self.saved = config;
                self.status = Some(("保存しました".to_string(), false));
                true
            }
            Err(e) => {
                self.status = Some((format!("保存に失敗しました: {e:#}"), true));
                false
            }
        }
    }

    fn revert(&mut self) {
        self.draft = self.saved.clone();
        self.rows = self
            .draft
            .format
            .rules
            .iter()
            .map(RuleRow::from_rule)
            .collect();
        self.status = None;
    }

    /// Track held keys and, while capturing, take keyboard events out of
    /// `events` so that no widget (or egui focus handling) sees them. The first
    /// fresh key press is turned into a hotkey.
    fn process_capture(&mut self, events: &mut Vec<egui::Event>) {
        let mut presses = Vec::new();
        for event in events.iter() {
            match event {
                egui::Event::Key {
                    key,
                    physical_key,
                    pressed,
                    modifiers,
                    ..
                } => {
                    // The physical key is stable while Shift changes the logical one.
                    let id = physical_key.unwrap_or(*key);
                    if *pressed {
                        // egui recomputes `repeat` after this hook, so decide it here.
                        if self.held_keys.insert(id) {
                            presses.push((*key, *physical_key, *modifiers));
                        }
                    } else {
                        self.held_keys.remove(&id);
                    }
                }
                // Releases are not delivered while unfocused (egui clears its keys too).
                egui::Event::WindowFocused(false) => self.held_keys.clear(),
                _ => {}
            }
        }
        if !self.capturing {
            return;
        }
        events.retain(|e| {
            // Releases stay so that egui's own key state is cleared too.
            !matches!(
                e,
                egui::Event::Key { pressed: true, .. }
                    | egui::Event::Text(_)
                    | egui::Event::Copy
                    | egui::Event::Cut
                    | egui::Event::Paste(_)
                    | egui::Event::Ime(_)
            )
        });
        for (key, physical_key, modifiers) in presses {
            match capture(modifiers, key, physical_key) {
                Capture::Done(hotkey) => {
                    self.draft.hotkey = hotkey;
                    self.capturing = false;
                    self.capture_hint = None;
                    return;
                }
                Capture::Cancel => {
                    self.capturing = false;
                    self.capture_hint = None;
                    return;
                }
                Capture::Wait => {}
                Capture::Unsupported => {
                    self.capture_hint = Some("このキーは使えません");
                }
                Capture::NeedsModifier => {
                    self.capture_hint = Some("Ctrl / Shift / Alt と組み合わせてください");
                }
            }
        }
    }

    fn general_tab(&mut self, ui: &mut egui::Ui) {
        ui.strong("ホットキー");
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.draft.hotkey)
                    .id(egui::Id::unique(HOTKEY_FIELD_ID))
                    .desired_width(200.0),
            );
            match self.draft.hotkey.parse::<HotKey>() {
                Ok(_) => ui.label("OK"),
                Err(_) => ui.colored_label(ui.visuals().error_fg_color, "認識できません"),
            };
            if self.capturing {
                if ui.button("取り消し").clicked() {
                    self.capturing = false;
                    self.capture_hint = None;
                }
            } else if ui.button("キーを押して設定").clicked() {
                self.capturing = true;
                self.capture_hint = None;
            }
        });
        // On its own line, so that it is not cut off in a narrow window.
        if self.capturing {
            ui.label("キーを押してください... (Esc で取り消し)");
            if let Some(hint) = self.capture_hint {
                ui.colored_label(ui.visuals().error_fg_color, hint);
            }
        }
        ui.label("例: Ctrl+Shift+F、Ctrl+Alt+F、F9。押すと Ctrl+A → コピー → 整形 → 貼り付け を行います。");
        ui.label("いま登録されているホットキーを押すと、整形が動きます。");
        ui.separator();

        ui.strong("動作");
        ui.checkbox(
            &mut self.draft.restore_clipboard,
            "貼り付け後、クリップボードを元の内容に戻す",
        );
        egui::Grid::new("timing").num_columns(2).show(ui, |ui| {
            ui.label("キー操作の間隔");
            ui.add(
                egui::DragValue::new(&mut self.draft.key_delay_ms)
                    .range(10..=1000)
                    .suffix(" ms"),
            );
            ui.end_row();
            ui.label("コピーを待つ時間の上限");
            ui.add(
                egui::DragValue::new(&mut self.draft.copy_timeout_ms)
                    .range(100..=10000)
                    .suffix(" ms"),
            );
            ui.end_row();
        });
        ui.label("貼り付けがうまくいかないときは「キー操作の間隔」を長くしてください。");
        ui.separator();

        ui.strong("設定ファイル");
        let mode = if config::is_portable(&self.path) {
            "ポータブル (exe と同じフォルダ)"
        } else {
            "ユーザーごとの設定フォルダ"
        };
        ui.label(format!("使用中: {} [{mode}]", self.path.display()));
        ui.label(format!(
            "exe と同じフォルダに {} があると、そちらを優先して読み書きします。ログも同じフォルダに出力します。",
            config::PORTABLE_FILE_NAME
        ));
        if !config::is_portable(&self.path)
            && ui
                .button("今の設定を exe と同じフォルダにコピーしてポータブルにする")
                .clicked()
        {
            self.make_portable();
        }
    }

    fn make_portable(&mut self) {
        let target = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|d| d.join(config::PORTABLE_FILE_NAME)));
        let Some(target) = target else {
            self.status = Some(("exe の場所がわかりません".to_string(), true));
            return;
        };
        if target.exists() {
            self.status = Some((format!("{} は既にあります", target.display()), true));
            return;
        }
        match config::save(&target, &self.saved) {
            Ok(()) => {
                self.path = target;
                self.status = Some((
                    "ポータブル設定を作成しました。常駐中の report-formatter を終了して起動し直すと切り替わります。".to_string(),
                    false,
                ));
            }
            Err(e) => self.status = Some((format!("作成できませんでした: {e:#}"), true)),
        }
    }

    fn halfwidth_tab(&mut self, ui: &mut egui::Ui) {
        let f = &mut self.draft.format;
        ui.label(
            "全角英数字・記号 (！〜～) と全角スペースを半角にします。置換ルールの後に行います。",
        );
        ui.separator();

        ui.checkbox(
            &mut f.halfwidth,
            "全角英数字・記号・全角スペースを半角にする",
        );
        ui.add_space(4.0);
        ui.add_enabled_ui(f.halfwidth, |ui| {
            ui.strong("半角にしない文字");
            let mut remove = None;
            egui::Grid::new("exclusions")
                .num_columns(3)
                .striped(true)
                .spacing([8.0, 4.0])
                .show(ui, |ui| {
                    for (i, c) in f.halfwidth_exclusions.chars().enumerate() {
                        ui.label(char_label(c));
                        if halfwidth_of(c).is_none() {
                            ui.label("(もともと変換されない文字)");
                        } else {
                            ui.label("");
                        }
                        if ui.button("削除").clicked() {
                            remove = Some(i);
                        }
                        ui.end_row();
                    }
                });
            if let Some(i) = remove {
                f.halfwidth_exclusions = f
                    .halfwidth_exclusions
                    .chars()
                    .enumerate()
                    .filter(|&(j, _)| j != i)
                    .map(|(_, c)| c)
                    .collect();
            }

            ui.horizontal(|ui| {
                ui.label("追加する文字");
                let edit = text_field(ui, &mut self.exclusion_input, 160.0);
                let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if ui.button("追加").clicked() || enter {
                    for c in self.exclusion_input.chars() {
                        if !f.halfwidth_exclusions.contains(c) {
                            f.halfwidth_exclusions.push(c);
                        }
                    }
                    self.exclusion_input.clear();
                }
            });
            ui.label("複数の文字をまとめて入力できます。全角スペースは「　」をそのまま入力してください。");
        });
    }

    fn line_cleanup_tab(&mut self, ui: &mut egui::Ui) {
        let f = &mut self.draft.format;
        ui.label("比較日の行の移動と、スペース・空行の整理を行います。半角変換の後に、上から順に行います。");
        ui.separator();

        ui.checkbox(
            &mut f.swap_heading,
            "先頭の比較日の行を、見出し (胸部CT など) の下に移す",
        );
        ui.horizontal(|ui| {
            ui.add_space(24.0);
            ui.label("比較日の行と見なす文言 (1行目に含むとき):");
            ui.add_enabled_ui(f.swap_heading, |ui| {
                text_field(ui, &mut f.swap_heading_text, 200.0);
            });
        });
        ui.checkbox(&mut f.trim_line_start, "行頭のスペースを削除する");
        ui.checkbox(&mut f.trim_line_end, "行末のスペースを削除する");
        ui.checkbox(
            &mut f.collapse_blank_lines,
            "2行以上続く空行を1行にまとめる",
        );
    }

    fn duplicate_lines_tab(&mut self, ui: &mut egui::Ui) {
        ui.label("先頭から指定した行数の中に、条件に合う行が2つ以上あれば、最初の1行だけを残して残りを削除します。");
        ui.label("最初に行う処理です。上の条件から順に適用します。行頭・行末の空白は無視して判定します。");
        ui.separator();

        let rules = &mut self.draft.format.duplicate_lines;
        let mut action = None;
        let count = rules.len();
        table(ui, "duplicate_lines_table", |ui| {
            egui::Grid::new("duplicate_lines")
                .num_columns(7)
                .striped(true)
                .spacing([8.0, 4.0])
                .show(ui, |ui| {
                    ui.label("No.");
                    ui.label("有効");
                    ui.label("正規表現");
                    ui.label("文言");
                    ui.label("条件");
                    ui.label("先頭から");
                    ui.label("");
                    ui.end_row();

                    for (i, rule) in rules.iter_mut().enumerate() {
                        ui.label(format!("{}", i + 1));
                        ui.checkbox(&mut rule.enabled, "");
                        ui.checkbox(&mut rule.regex, "");
                        text_field(ui, &mut rule.text, TABLE_FIELD_WIDTH);
                        egui::ComboBox::from_id_salt(("position", i))
                            .selected_text(rule.position.label())
                            .show_ui(ui, |ui| {
                                for p in MatchPosition::ALL {
                                    ui.selectable_value(&mut rule.position, p, p.label());
                                }
                            });
                        ui.horizontal(|ui| {
                            ui.add(egui::DragValue::new(&mut rule.lines).range(0..=100));
                            ui.label(if rule.lines == 0 {
                                "行 (すべての行)"
                            } else {
                                "行"
                            });
                        });
                        row_buttons(ui, i, count, &mut action);
                        ui.end_row();
                    }
                });
        });
        if let Some(action) = action {
            action.apply(rules);
        }
        if ui.button("+ 条件を追加").clicked() {
            rules.push(DuplicateLineRule::default());
        }
        ui.label("行数を 0 にすると、すべての行を対象にします。");
        ui.label(r"正規表現の例: \d{4}/\d{1,2}/\d{1,2} を「を含む」にすると、日付を含む行が対象になります。");
    }

    fn rules_tab(&mut self, ui: &mut egui::Ui) {
        ui.label("上から順に1回ずつ適用します。半角変換より前に行うので、置換前は変換前の文字 (全角のまま) で書いてください。");
        ui.label(r"改行は \n、タブは \t、\ 自体は \\ と入力します。正規表現では置換後に $1 などが使えます。");
        ui.separator();

        let mut action = None;
        let count = self.rows.len();
        table(ui, "rules_table", |ui| {
            egui::Grid::new("rules")
                .num_columns(6)
                .striped(true)
                .spacing([8.0, 4.0])
                .show(ui, |ui| {
                    ui.label("No.");
                    ui.label("有効");
                    ui.label("正規表現");
                    ui.label("置換前");
                    ui.label("置換後");
                    ui.label("");
                    ui.end_row();

                    for (i, row) in self.rows.iter_mut().enumerate() {
                        ui.label(format!("{}", i + 1));
                        ui.checkbox(&mut row.enabled, "");
                        ui.checkbox(&mut row.regex, "");
                        text_field(ui, &mut row.from, TABLE_FIELD_WIDTH);
                        text_field(ui, &mut row.to, TABLE_FIELD_WIDTH);
                        row_buttons(ui, i, count, &mut action);
                        ui.end_row();
                    }
                });
        });
        if let Some(action) = action {
            action.apply(&mut self.rows);
        }
        if ui.button("+ ルールを追加").clicked() {
            self.rows.push(RuleRow::from_rule(&Rule::default()));
        }
    }

    fn preview_section(&mut self, ui: &mut egui::Ui, result: &Result<Formatter, String>) {
        ui.add_space(4.0);
        ui.strong("プレビュー");
        let output = match result {
            Ok(formatter) => formatter.format(&self.preview_input),
            Err(e) => {
                ui.colored_label(ui.visuals().error_fg_color, e);
                String::new()
            }
        };
        ui.columns(2, |cols| {
            cols[0].label("入力 (自由に書き換えて試せます)");
            cols[0].add(
                egui::TextEdit::multiline(&mut self.preview_input)
                    .id(egui::Id::unique(PREVIEW_FIELD_ID))
                    .desired_rows(5)
                    .desired_width(f32::INFINITY),
            );
            cols[1].label("整形結果");
            let mut output = output;
            cols[1].add(
                egui::TextEdit::multiline(&mut output)
                    .desired_rows(5)
                    .desired_width(f32::INFINITY)
                    .interactive(false),
            );
        });
    }

    fn close_dialog(&mut self, ctx: &egui::Context) {
        egui::Modal::new(egui::Id::unique("confirm_close")).show(ctx, |ui| {
            ui.label("保存していない変更があります。");
            ui.horizontal(|ui| {
                if ui.button("保存して閉じる").clicked() && self.save() {
                    self.allow_close = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                if ui.button("保存せずに閉じる").clicked() {
                    self.allow_close = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                if ui.button("キャンセル").clicked() {
                    self.confirm_close = false;
                }
            });
        });
    }
}

impl eframe::App for SettingsApp {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        self.process_capture(&mut raw_input.events);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.draw(ui);
    }
}

impl SettingsApp {
    fn draw(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let dirty = self.built() != self.saved;
        let result = Self::validate(&self.built());

        if ctx.input(|i| i.viewport().close_requested()) && dirty && !self.allow_close {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.confirm_close = true;
        }

        egui::Panel::bottom("buttons").show(ui, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(dirty && result.is_ok(), egui::Button::new("保存"))
                    .clicked()
                {
                    self.save();
                }
                if ui
                    .add_enabled(dirty, egui::Button::new("変更を取り消す"))
                    .clicked()
                {
                    self.revert();
                }
                if dirty {
                    ui.label("保存していない変更があります");
                }
                if let Some((msg, is_error)) = &self.status {
                    if *is_error {
                        ui.colored_label(ui.visuals().error_fg_color, msg);
                    } else {
                        ui.label(msg);
                    }
                }
            });
            ui.label(format!("設定ファイル: {}", self.path.display()));
            ui.add_space(6.0);
        });

        if self.tab != Tab::Log {
            egui::Panel::bottom("preview")
                .resizable(true)
                .default_size(170.0)
                .show(ui, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        self.preview_section(ui, &result);
                    });
                });
        }

        egui::Panel::top("tabs").show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                for tab in Tab::ALL {
                    if ui.selectable_label(self.tab == tab, tab.label()).clicked() {
                        self.open_tab(tab);
                    }
                }
            });
            ui.add_space(4.0);
        });

        egui::CentralPanel::default().show(ui, |ui| {
            if self.tab == Tab::Log {
                self.log_tab(ui);
                return;
            }
            // Vertical only, so that text wraps at the window width; the
            // tables scroll sideways on their own.
            egui::ScrollArea::vertical()
                .id_salt(("tab_scroll", self.tab.label()))
                .show(ui, |ui| match self.tab {
                    Tab::Rules => self.rules_tab(ui),
                    Tab::Halfwidth => self.halfwidth_tab(ui),
                    Tab::DuplicateLines => self.duplicate_lines_tab(ui),
                    Tab::LineCleanup => self.line_cleanup_tab(ui),
                    Tab::General => self.general_tab(ui),
                    Tab::Log => {}
                });
        });

        if self.confirm_close {
            self.close_dialog(&ctx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Widths of the text fields drawn by `text_field` in this thread.
    thread_local! {
        pub static FIELD_WIDTHS: std::cell::RefCell<Vec<f32>> = const { std::cell::RefCell::new(Vec::new()) };
        // Whether each table drawn by `table` fit without scrolling sideways.
        pub static TABLE_FITS: std::cell::RefCell<Vec<bool>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    /// Render a few frames without a window, at the default window size.
    /// Catches panics in the layout code. Returns the widths of the text
    /// fields in the last frame.
    fn render(app: &mut SettingsApp) -> Vec<f32> {
        render_at(app, WINDOW_SIZE.into())
    }

    fn render_at(app: &mut SettingsApp, size: egui::Vec2) -> Vec<f32> {
        let ctx = egui::Context::default();
        // Measure with the same Japanese font as the app, when available.
        install_japanese_font(&ctx);
        for _ in 0..3 {
            FIELD_WIDTHS.with(|w| w.borrow_mut().clear());
            TABLE_FITS.with(|t| t.borrow_mut().clear());
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| app.draw(ui));
            output.textures_delta.clear();
        }
        FIELD_WIDTHS.with(|w| w.borrow().clone())
    }

    fn field_widths(tab: Tab) -> Vec<f32> {
        let mut app = app();
        app.open_tab(tab);
        render(&mut app)
    }

    #[test]
    fn rule_text_fields_are_wide() {
        let widths = field_widths(Tab::Rules);
        assert!(!widths.is_empty());
        assert!(widths.iter().all(|&w| w >= 120.0), "{widths:?}");
    }

    #[test]
    fn duplicate_line_text_fields_are_wide() {
        let widths = field_widths(Tab::DuplicateLines);
        assert!(!widths.is_empty());
        assert!(widths.iter().all(|&w| w >= 120.0), "{widths:?}");
    }

    fn app() -> SettingsApp {
        SettingsApp::new(PathBuf::from("/nonexistent/config.toml"), Config::default())
    }

    #[test]
    fn tabs_follow_processing_order() {
        assert_eq!(
            Tab::ALL,
            [
                Tab::DuplicateLines,
                Tab::Rules,
                Tab::Halfwidth,
                Tab::LineCleanup,
                Tab::General,
                Tab::Log,
            ]
        );
        assert_eq!(Tab::LineCleanup.label(), "行の整理");
    }

    #[test]
    fn tables_fit_the_default_window() {
        for tab in [Tab::Rules, Tab::DuplicateLines] {
            let mut app = app();
            app.open_tab(tab);
            render(&mut app);
            let fits = TABLE_FITS.with(|t| t.borrow().clone());
            assert!(!fits.is_empty() && fits.iter().all(|&f| f), "{tab:?}");
        }
    }

    #[test]
    fn opens_on_the_first_tab() {
        assert!(app().tab == Tab::ALL[0]);
    }

    #[test]
    fn field_widths_do_not_depend_on_window_width() {
        for tab in [Tab::Rules, Tab::DuplicateLines] {
            let mut app = app();
            app.open_tab(tab);
            let wide = render_at(&mut app, WINDOW_SIZE.into());
            let narrow = render_at(&mut app, MIN_WINDOW_SIZE.into());
            assert!(!wide.is_empty());
            assert_eq!(wide, narrow, "{tab:?}");
        }
    }

    #[test]
    fn renders_every_tab() {
        let mut app = app();
        app.draft.format.halfwidth_exclusions.push('\t');
        for tab in Tab::ALL {
            app.open_tab(tab);
            render(&mut app);
        }
    }

    fn key(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    fn raw_input(events: Vec<egui::Event>) -> egui::RawInput {
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                WINDOW_SIZE.into(),
            )),
            events,
            ..Default::default()
        }
    }

    /// Run one frame the way eframe does: hook first, then the UI.
    fn frame_in(ctx: &egui::Context, app: &mut SettingsApp, events: Vec<egui::Event>) {
        let mut raw = raw_input(events);
        eframe::App::raw_input_hook(app, ctx, &mut raw);
        let mut output = ctx.run_ui(raw, |ui| app.draw(ui));
        output.textures_delta.clear();
    }

    /// Run one frame of the app with these input events.
    fn frame_with(app: &mut SettingsApp, events: Vec<egui::Event>) {
        frame_in(&egui::Context::default(), app, events);
    }

    fn capturing_app() -> SettingsApp {
        let mut app = app();
        app.open_tab(Tab::General);
        app.capturing = true;
        app
    }

    #[test]
    fn captured_key_sets_hotkey() {
        let mut app = capturing_app();
        let m = egui::Modifiers {
            ctrl: true,
            alt: true,
            ..egui::Modifiers::NONE
        };
        frame_with(&mut app, vec![key(egui::Key::J, m)]);
        assert_eq!(app.draft.hotkey, "Ctrl+Alt+J");
        assert!(!app.capturing);
    }

    #[test]
    fn escape_cancels_capture() {
        let mut app = capturing_app();
        frame_with(
            &mut app,
            vec![key(egui::Key::Escape, egui::Modifiers::NONE)],
        );
        assert_eq!(app.draft.hotkey, Config::default().hotkey);
        assert!(!app.capturing);
    }

    #[test]
    fn rejected_key_keeps_waiting_with_hint() {
        let mut app = capturing_app();
        frame_with(&mut app, vec![key(egui::Key::A, egui::Modifiers::NONE)]);
        assert!(app.capturing);
        assert_eq!(
            app.capture_hint,
            Some("Ctrl / Shift / Alt と組み合わせてください")
        );
        assert_eq!(app.draft.hotkey, Config::default().hotkey);
    }

    #[test]
    fn ignores_repeat_and_release_events() {
        let mut app = app();
        app.open_tab(Tab::General);
        let ctx = egui::Context::default();
        // Press while not capturing: the key is now held.
        frame_in(
            &ctx,
            &mut app,
            vec![key(egui::Key::J, egui::Modifiers::CTRL)],
        );
        app.capturing = true;
        // Auto-repeat whose raw `repeat` flag is false (egui sets it later).
        frame_in(
            &ctx,
            &mut app,
            vec![key(egui::Key::J, egui::Modifiers::CTRL)],
        );
        assert!(app.capturing);
        let release = egui::Event::Key {
            key: egui::Key::J,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: egui::Modifiers::CTRL,
        };
        frame_in(&ctx, &mut app, vec![release]);
        assert!(app.capturing);
        assert_eq!(app.draft.hotkey, Config::default().hotkey);
        // After the release, a new press is captured.
        frame_in(
            &ctx,
            &mut app,
            vec![key(egui::Key::J, egui::Modifiers::CTRL)],
        );
        assert_eq!(app.draft.hotkey, "Ctrl+J");
    }

    #[test]
    fn release_during_capture_reaches_egui() {
        let mut app = app();
        app.open_tab(Tab::General);
        let ctx = egui::Context::default();
        frame_in(
            &ctx,
            &mut app,
            vec![key(egui::Key::J, egui::Modifiers::NONE)],
        );
        assert!(ctx.input(|i| i.key_down(egui::Key::J)));
        app.capturing = true;
        let release = egui::Event::Key {
            key: egui::Key::J,
            physical_key: Some(egui::Key::J),
            pressed: false,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        frame_in(&ctx, &mut app, vec![release]);
        app.capturing = false;
        frame_in(&ctx, &mut app, vec![]);
        assert!(!ctx.input(|i| i.key_down(egui::Key::J)));
    }

    #[test]
    fn escape_after_rejected_key_in_same_frame_cancels() {
        let mut app = capturing_app();
        frame_with(
            &mut app,
            vec![
                key(egui::Key::A, egui::Modifiers::NONE),
                key(egui::Key::Escape, egui::Modifiers::NONE),
            ],
        );
        assert!(!app.capturing);
    }

    #[test]
    fn focus_loss_forgets_held_keys() {
        let mut app = app();
        app.open_tab(Tab::General);
        let ctx = egui::Context::default();
        frame_in(
            &ctx,
            &mut app,
            vec![key(egui::Key::J, egui::Modifiers::CTRL)],
        );
        frame_in(&ctx, &mut app, vec![egui::Event::WindowFocused(false)]);
        app.capturing = true;
        frame_in(
            &ctx,
            &mut app,
            vec![key(egui::Key::J, egui::Modifiers::CTRL)],
        );
        assert_eq!(app.draft.hotkey, "Ctrl+J");
    }

    #[test]
    fn capture_consumes_input_events() {
        let mut app = capturing_app();
        let mut raw = raw_input(vec![
            key(egui::Key::A, egui::Modifiers::NONE),
            egui::Event::Text("a".to_string()),
            egui::Event::Copy,
            egui::Event::Paste("x".to_string()),
            egui::Event::PointerGone,
        ]);
        eframe::App::raw_input_hook(&mut app, &egui::Context::default(), &mut raw);
        assert!(matches!(raw.events.as_slice(), [egui::Event::PointerGone]));
    }

    fn focus(ctx: &egui::Context, id: &str) {
        ctx.memory_mut(|m| m.request_focus(egui::Id::unique(id)));
    }

    #[test]
    fn enter_in_preview_is_not_delivered_while_capturing() {
        let mut app = capturing_app();
        let ctx = egui::Context::default();
        frame_in(&ctx, &mut app, vec![]);
        focus(&ctx, PREVIEW_FIELD_ID);
        frame_in(&ctx, &mut app, vec![]);
        let before = app.preview_input.clone();
        frame_in(
            &ctx,
            &mut app,
            vec![
                key(egui::Key::Enter, egui::Modifiers::NONE),
                egui::Event::Text("\n".to_string()),
            ],
        );
        assert_eq!(app.preview_input, before);
        assert!(app.capturing);
    }

    #[test]
    fn text_is_not_typed_into_hotkey_field_while_capturing() {
        let mut app = capturing_app();
        let ctx = egui::Context::default();
        frame_in(&ctx, &mut app, vec![]);
        focus(&ctx, HOTKEY_FIELD_ID);
        frame_in(&ctx, &mut app, vec![]);
        frame_in(
            &ctx,
            &mut app,
            vec![
                key(egui::Key::A, egui::Modifiers::NONE),
                egui::Event::Text("a".to_string()),
            ],
        );
        assert_eq!(app.draft.hotkey, Config::default().hotkey);
        assert!(app.capturing);
        assert!(app.capture_hint.is_some());
    }

    #[test]
    fn text_after_captured_key_does_not_change_hotkey() {
        let mut app = capturing_app();
        let ctx = egui::Context::default();
        frame_in(&ctx, &mut app, vec![]);
        focus(&ctx, HOTKEY_FIELD_ID);
        frame_in(&ctx, &mut app, vec![]);
        frame_in(
            &ctx,
            &mut app,
            vec![
                key(egui::Key::J, egui::Modifiers::CTRL),
                egui::Event::Text("j".to_string()),
            ],
        );
        assert_eq!(app.draft.hotkey, "Ctrl+J");
        assert!(!app.capturing);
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

    #[test]
    fn renders_capture_state() {
        let mut app = capturing_app();
        app.capture_hint = Some("このキーは使えません");
        render(&mut app);
    }

    #[test]
    fn row_action_moves_and_removes() {
        let mut v = vec![1, 2, 3];
        RowAction::Up(2).apply(&mut v);
        assert_eq!(v, [1, 3, 2]);
        RowAction::Down(0).apply(&mut v);
        assert_eq!(v, [3, 1, 2]);
        RowAction::Remove(1).apply(&mut v);
        assert_eq!(v, [3, 2]);
    }

    #[test]
    fn char_labels() {
        assert_eq!(char_label('\u{3000}'), "全角スペース");
        assert_eq!(char_label('\t'), "U+0009");
        assert_eq!(char_label('！'), "！");
    }

    #[test]
    fn renders_invalid_and_dirty_state() {
        let mut app = app();
        app.draft.hotkey = "Ctrl+Nope".to_string();
        app.rows.push(RuleRow::from_rule(&Rule::regex("(", "")));
        app.confirm_close = true;
        render(&mut app);
        assert!(SettingsApp::validate(&app.built()).is_err());
    }

    #[test]
    fn invalid_duplicate_regex_is_reported() {
        let mut app = app();
        let rule = &mut app.draft.format.duplicate_lines[0];
        rule.regex = true;
        rule.text = "(".to_string();
        app.open_tab(Tab::DuplicateLines);
        render(&mut app);
        let err = SettingsApp::validate(&app.built()).err().unwrap();
        assert!(err.contains("重複行の削除1"), "{err}");
    }

    #[test]
    fn save_rejects_invalid_config() {
        let mut app = app();
        app.rows.push(RuleRow::from_rule(&Rule::regex("(", "")));
        assert!(!app.save());
        assert!(app.status.as_ref().is_some_and(|(_, err)| *err));
    }

    #[test]
    fn save_and_revert() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let mut app = SettingsApp::new(path.clone(), Config::default());
        // The user types the escape sequence; a real newline is saved.
        app.rows.push(RuleRow {
            from: r"\n\n".to_string(),
            to: r"\n".to_string(),
            regex: false,
            enabled: true,
        });
        assert!(app.save());
        let saved = config::load_or_init(&path).unwrap();
        assert_eq!(
            saved.format.rules.last().unwrap(),
            &Rule::literal("\n\n", "\n")
        );
        assert_eq!(saved, app.saved);

        app.draft.hotkey = "F9".to_string();
        app.revert();
        assert_eq!(app.built(), app.saved);
    }

    #[test]
    fn escape_roundtrip() {
        for s in ["a\nb", "\\n", "tab\there", "\r\n", "普通の文字", "\\", ""] {
            assert_eq!(unescape(&escape(s)), s, "{s:?}");
        }
    }

    #[test]
    fn escape_shows_control_characters() {
        assert_eq!(escape("a\nb\\c"), r"a\nb\\c");
    }

    #[test]
    fn unescape_keeps_unknown_sequences() {
        assert_eq!(unescape(r"\d\n"), "\\d\n");
        assert_eq!(unescape("end\\"), "end\\");
    }

    #[test]
    fn regex_rule_pattern_is_not_escaped() {
        let rule = Rule::regex(r"(\d+)\s*mm", "${1}mm");
        let row = RuleRow::from_rule(&rule);
        assert_eq!(row.from, r"(\d+)\s*mm");
        assert_eq!(row.to_rule(), rule);
    }

    #[test]
    fn literal_rule_roundtrip_through_row() {
        let rule = Rule::literal("\n\n", "\n");
        let row = RuleRow::from_rule(&rule);
        assert_eq!(row.from, r"\n\n");
        assert_eq!(row.to_rule(), rule);
    }
}
