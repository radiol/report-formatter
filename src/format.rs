//! Text formatting pipeline.
//!
//! The pipeline is:
//! 1. Normalize CRLF to LF (restored at the end if the input used CRLF).
//! 2. Remove duplicated lines near the top of the report (e.g. a second line
//!    starting with "前回"), as configured by `DuplicateLineRule`s.
//! 3. Apply the user rules once each, from top to bottom. A rule sees the
//!    output of the rules above it, but never re-scans its own output.
//! 4. Convert full-width ASCII to half-width. Rules therefore have to be
//!    written against the original (possibly full-width) text.
//! 5. Swap the heading: if the first line contains the configured text, move
//!    the first following non-blank line to the top.
//! 6. Trim spaces (U+0020 and U+3000) at the start of each line.
//! 7. Trim spaces (U+0020 and U+3000) at the end of each line.
//! 8. Collapse runs of blank lines into a single blank line.

use regex::Regex;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use thiserror::Error;

/// A single replacement rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rule {
    /// Text (or regex pattern) to search for.
    pub from: String,
    /// Replacement text. In regex mode `$1` etc. refer to capture groups.
    pub to: String,
    /// Treat `from` as a regular expression.
    pub regex: bool,
    /// Disabled rules are kept in the config but not applied.
    pub enabled: bool,
}

impl Default for Rule {
    fn default() -> Self {
        Self {
            from: String::new(),
            to: String::new(),
            regex: false,
            enabled: true,
        }
    }
}

impl Rule {
    pub fn literal(from: &str, to: &str) -> Self {
        Self {
            from: from.to_string(),
            to: to.to_string(),
            ..Self::default()
        }
    }

    pub fn regex(from: &str, to: &str) -> Self {
        Self {
            regex: true,
            ..Self::literal(from, to)
        }
    }
}

/// Where a duplicate line rule looks for its text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MatchPosition {
    /// The line starts with the text.
    #[default]
    Start,
    /// The line ends with the text.
    End,
    /// The line contains the text anywhere.
    Contains,
}

impl MatchPosition {
    pub const ALL: [MatchPosition; 3] = [Self::Start, Self::End, Self::Contains];

    pub fn label(self) -> &'static str {
        match self {
            Self::Start => "で始まる",
            Self::End => "で終わる",
            Self::Contains => "を含む",
        }
    }

    /// Anchor a regex pattern so that it matches like this position.
    fn anchor(self, pattern: &str) -> String {
        match self {
            Self::Start => format!("^(?:{pattern})"),
            Self::End => format!("(?:{pattern})$"),
            Self::Contains => pattern.to_string(),
        }
    }
}

/// Among the first `lines` lines, keep the first line that matches and
/// remove the other matching lines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DuplicateLineRule {
    pub text: String,
    pub position: MatchPosition,
    /// Number of lines from the top to inspect. 0 means every line.
    pub lines: usize,
    pub enabled: bool,
    /// Treat `text` as a regular expression.
    pub regex: bool,
}

/// Lines from the top inspected by the default duplicate line rules.
const DEFAULT_DUPLICATE_LINES: usize = 4;

impl Default for DuplicateLineRule {
    fn default() -> Self {
        Self {
            text: String::new(),
            position: MatchPosition::Start,
            lines: DEFAULT_DUPLICATE_LINES,
            enabled: true,
            regex: false,
        }
    }
}

impl DuplicateLineRule {
    pub fn new(text: &str, position: MatchPosition, lines: usize) -> Self {
        Self {
            text: text.to_string(),
            position,
            lines,
            enabled: true,
            regex: false,
        }
    }

    /// Compile the rule. `number` is its 1-based position, used in errors.
    /// Returns `None` for a disabled rule or an empty text.
    fn compile(&self, number: usize) -> Result<Option<CompiledDuplicateRule>, FormatError> {
        if !self.enabled || self.text.is_empty() {
            return Ok(None);
        }
        let matcher = if self.regex {
            let invalid = |e| FormatError::InvalidDuplicateRegex {
                number,
                source: Box::new(e),
            };
            let raw = Regex::new(&self.text).map_err(invalid)?;
            if raw.is_match("") {
                return Err(FormatError::DuplicateRegexMatchesEmpty { number });
            }
            let anchored = match self.position {
                MatchPosition::Contains => raw,
                // A trailing (?x) comment would swallow the closing paren of
                // the anchor group; such patterns are rejected here.
                _ => Regex::new(&self.position.anchor(&self.text)).map_err(invalid)?,
            };
            LineMatcher::Regex(anchored)
        } else {
            LineMatcher::Literal(self.text.clone(), self.position)
        };
        Ok(Some(CompiledDuplicateRule {
            matcher,
            lines: self.lines,
        }))
    }

    /// Apply the rule. A trailing newline is kept. A rule that does not
    /// compile (an invalid regex) leaves the text as is.
    pub fn apply(&self, text: &str) -> String {
        match self.compile(0) {
            Ok(Some(rule)) => rule.apply(text),
            _ => text.to_string(),
        }
    }
}

enum LineMatcher {
    Literal(String, MatchPosition),
    /// Already anchored for its position.
    Regex(Regex),
}

impl LineMatcher {
    fn matches(&self, line: &str) -> bool {
        // Surrounding spaces are ignored, e.g. "前回..." indented by a space.
        let line = line.trim();
        match self {
            Self::Literal(text, MatchPosition::Start) => line.starts_with(text.as_str()),
            Self::Literal(text, MatchPosition::End) => line.ends_with(text.as_str()),
            Self::Literal(text, MatchPosition::Contains) => line.contains(text.as_str()),
            Self::Regex(re) => re.is_match(line),
        }
    }
}

struct CompiledDuplicateRule {
    matcher: LineMatcher,
    lines: usize,
}

impl CompiledDuplicateRule {
    fn apply(&self, text: &str) -> String {
        let (body, trailing) = match text.strip_suffix('\n') {
            Some(body) => (body, "\n"),
            None => (text, ""),
        };
        let lines: Vec<&str> = body.split('\n').collect();
        let limit = if self.lines == 0 {
            lines.len()
        } else {
            self.lines.min(lines.len())
        };
        let mut seen = false;
        let kept: Vec<&str> = lines
            .iter()
            .enumerate()
            .filter(|&(i, line)| {
                if i >= limit || !self.matcher.matches(line) {
                    return true;
                }
                let keep = !seen;
                seen = true;
                keep
            })
            .map(|(_, line)| *line)
            .collect();
        if kept.len() == lines.len() {
            return text.to_string();
        }
        format!("{}{}", kept.join("\n"), trailing)
    }
}

/// User facing settings of the formatter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FormatSettings {
    /// Duplicate line removal, applied from top to bottom before the rules.
    pub duplicate_lines: Vec<DuplicateLineRule>,
    /// Convert full-width ASCII characters (U+FF01..U+FF5E) and the
    /// ideographic space (U+3000) to their half-width forms.
    pub halfwidth: bool,
    /// Characters that are kept as is by the half-width conversion.
    pub halfwidth_exclusions: String,
    /// Replacement rules, applied from top to bottom.
    pub rules: Vec<Rule>,
    /// Move the first heading line above the first line when the first line
    /// contains `swap_heading_text`.
    pub swap_heading: bool,
    /// Text that the first line must contain for the swap to happen.
    pub swap_heading_text: String,
    /// Remove spaces (U+0020 and U+3000) at the start of each line.
    pub trim_line_start: bool,
    /// Remove spaces (U+0020 and U+3000) at the end of each line.
    pub trim_line_end: bool,
    /// Turn two or more consecutive empty lines into one empty line.
    pub collapse_blank_lines: bool,
}

impl Default for FormatSettings {
    fn default() -> Self {
        Self {
            duplicate_lines: vec![
                DuplicateLineRule::new("前回", MatchPosition::Start, DEFAULT_DUPLICATE_LINES),
                DuplicateLineRule::new(
                    "と比較しました。",
                    MatchPosition::End,
                    DEFAULT_DUPLICATE_LINES,
                ),
                // A date anywhere, e.g. a hand-written "前回CT:2026/10/10".
                // Off by default because it may also match a date in findings.
                DuplicateLineRule {
                    enabled: false,
                    regex: true,
                    ..DuplicateLineRule::new(
                        r"\d{4}/\d{1,2}/\d{1,2}",
                        MatchPosition::Contains,
                        DEFAULT_DUPLICATE_LINES,
                    )
                },
            ],
            halfwidth: true,
            halfwidth_exclusions: "　！？〜～".to_string(),
            rules: vec![
                Rule::literal("，", ", "),
                Rule::literal("．", ". "),
                Rule::literal("CRLF", "\n"),
                Rule::literal("頚", "頸"),
            ],
            swap_heading: true,
            swap_heading_text: "と比較しました".to_string(),
            trim_line_start: true,
            trim_line_end: true,
            collapse_blank_lines: true,
        }
    }
}

#[derive(Debug, Error)]
pub enum FormatError {
    #[error("ルール{number}: 正規表現が不正です: {source}")]
    InvalidRegex {
        number: usize,
        #[source]
        source: Box<regex::Error>,
    },
    #[error("ルール{number}: 空文字列に一致する正規表現は使えません")]
    RegexMatchesEmpty { number: usize },
    #[error("重複行の削除{number}: 正規表現が不正です: {source}")]
    InvalidDuplicateRegex {
        number: usize,
        #[source]
        source: Box<regex::Error>,
    },
    #[error("重複行の削除{number}: 空文字列に一致する正規表現は使えません")]
    DuplicateRegexMatchesEmpty { number: usize },
}

enum Matcher {
    Literal(String),
    Regex(Regex),
}

struct CompiledRule {
    matcher: Matcher,
    to: String,
}

impl CompiledRule {
    fn apply<'a>(&self, text: &'a str) -> Cow<'a, str> {
        match &self.matcher {
            Matcher::Literal(from) => {
                if text.contains(from.as_str()) {
                    Cow::Owned(text.replace(from.as_str(), &self.to))
                } else {
                    Cow::Borrowed(text)
                }
            }
            Matcher::Regex(re) => re.replace_all(text, self.to.as_str()),
        }
    }
}

/// A validated, ready to run formatter.
pub struct Formatter {
    rules: Vec<CompiledRule>,
    halfwidth: bool,
    exclusions: Vec<char>,
    duplicate_lines: Vec<CompiledDuplicateRule>,
    swap_heading: bool,
    swap_heading_text: String,
    trim_line_start: bool,
    trim_line_end: bool,
    collapse_blank_lines: bool,
}

impl Formatter {
    /// Compile the settings. Fails if a regex rule is invalid.
    pub fn new(settings: &FormatSettings) -> Result<Self, FormatError> {
        let mut duplicate_lines = Vec::new();
        for (i, rule) in settings.duplicate_lines.iter().enumerate() {
            duplicate_lines.extend(rule.compile(i + 1)?);
        }
        let mut rules = Vec::new();
        for (i, rule) in settings.rules.iter().enumerate() {
            let number = i + 1;
            if !rule.enabled || rule.from.is_empty() {
                continue;
            }
            let matcher = if rule.regex {
                let re = Regex::new(&rule.from).map_err(|e| FormatError::InvalidRegex {
                    number,
                    source: Box::new(e),
                })?;
                if re.is_match("") {
                    return Err(FormatError::RegexMatchesEmpty { number });
                }
                Matcher::Regex(re)
            } else {
                Matcher::Literal(rule.from.clone())
            };
            rules.push(CompiledRule {
                matcher,
                to: rule.to.clone(),
            });
        }
        Ok(Self {
            rules,
            halfwidth: settings.halfwidth,
            exclusions: settings.halfwidth_exclusions.chars().collect(),
            duplicate_lines,
            swap_heading: settings.swap_heading,
            swap_heading_text: settings.swap_heading_text.clone(),
            trim_line_start: settings.trim_line_start,
            trim_line_end: settings.trim_line_end,
            collapse_blank_lines: settings.collapse_blank_lines,
        })
    }

    /// Format `text`. Line endings of the input (LF or CRLF) are preserved.
    pub fn format(&self, text: &str) -> String {
        let crlf = text.contains("\r\n");
        let mut current = text.replace("\r\n", "\n");

        for rule in &self.duplicate_lines {
            current = rule.apply(&current);
        }

        for rule in &self.rules {
            if let Cow::Owned(s) = rule.apply(&current) {
                current = s;
            }
        }

        if self.halfwidth {
            current = to_halfwidth(&current, &self.exclusions);
        }

        if self.swap_heading {
            current = swap_heading(&current, &self.swap_heading_text);
        }
        if self.trim_line_start || self.trim_line_end {
            current = trim_lines(&current, self.trim_line_start, self.trim_line_end);
        }
        if self.collapse_blank_lines {
            current = collapse_blank_lines(&current);
        }

        if crlf {
            current.replace('\n', "\r\n")
        } else {
            current
        }
    }
}

fn is_space(c: char) -> bool {
    c == ' ' || c == '\u{3000}'
}

/// If the first line contains `needle`, move the first following non-blank
/// line (the heading) to the top. The blank lines between them are dropped.
/// Otherwise the text is returned unchanged.
fn swap_heading(text: &str, needle: &str) -> String {
    if needle.is_empty() {
        return text.to_string();
    }
    let lines: Vec<&str> = text.split('\n').collect();
    if !lines[0].contains(needle) {
        return text.to_string();
    }
    let Some(pos) = lines
        .iter()
        .skip(1)
        .position(|l| !l.chars().all(is_space))
        .map(|p| p + 1)
    else {
        return text.to_string();
    };
    let mut out = Vec::with_capacity(lines.len());
    out.push(lines[pos]);
    out.push(lines[0]);
    out.extend_from_slice(&lines[pos + 1..]);
    out.join("\n")
}

/// Remove spaces (U+0020 and U+3000) at the start and/or end of each line.
fn trim_lines(text: &str, start: bool, end: bool) -> String {
    text.split('\n')
        .map(|line| {
            let line = if start {
                line.trim_start_matches(is_space)
            } else {
                line
            };
            if end {
                line.trim_end_matches(is_space)
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Turn runs of two or more empty lines into one. The final newline is kept.
fn collapse_blank_lines(text: &str) -> String {
    let (body, trailing) = match text.strip_suffix('\n') {
        Some(body) => (body, "\n"),
        None => (text, ""),
    };
    let mut out: Vec<&str> = Vec::new();
    for line in body.split('\n') {
        if line.is_empty() && out.last() == Some(&"") {
            continue;
        }
        out.push(line);
    }
    format!("{}{}", out.join("\n"), trailing)
}

/// Convert full-width ASCII (U+FF01..U+FF5E) and U+3000 to half-width,
/// except for characters in `exclusions`.
pub fn to_halfwidth(text: &str, exclusions: &[char]) -> String {
    text.chars()
        .map(|c| {
            if exclusions.contains(&c) {
                return c;
            }
            halfwidth_of(c).unwrap_or(c)
        })
        .collect()
}

/// The half-width form of `c`, or `None` if `c` is not converted.
pub fn halfwidth_of(c: char) -> Option<char> {
    match c {
        '\u{3000}' => Some(' '),
        '\u{FF01}'..='\u{FF5E}' => char::from_u32(c as u32 - 0xFEE0),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(rules: Vec<Rule>, exclusions: &str) -> FormatSettings {
        FormatSettings {
            duplicate_lines: vec![],
            halfwidth: true,
            halfwidth_exclusions: exclusions.to_string(),
            rules,
            swap_heading: false,
            swap_heading_text: "と比較しました".to_string(),
            trim_line_start: false,
            trim_line_end: false,
            collapse_blank_lines: false,
        }
    }

    fn run(s: &FormatSettings, input: &str) -> String {
        Formatter::new(s).unwrap().format(input)
    }

    #[test]
    fn halfwidth_converts_fullwidth_ascii() {
        let s = settings(vec![], "");
        assert_eq!(run(&s, "ＣＴ　１２３ｍｍ！？"), "CT 123mm!?");
    }

    #[test]
    fn halfwidth_respects_exclusions() {
        let s = settings(vec![], "　！");
        assert_eq!(run(&s, "Ａ　Ｂ！？"), "A　B！?");
    }

    #[test]
    fn halfwidth_can_be_disabled() {
        let mut s = settings(vec![], "");
        s.halfwidth = false;
        assert_eq!(run(&s, "ＣＴ"), "ＣＴ");
    }

    #[test]
    fn halfwidth_keeps_japanese_text() {
        let s = settings(vec![], "");
        assert_eq!(run(&s, "肝Ｓ８に結節。"), "肝S8に結節。");
    }

    #[test]
    fn rules_are_applied_in_order() {
        // The second rule sees the output of the first one.
        let s = settings(vec![Rule::literal("a", "b"), Rule::literal("b", "c")], "");
        assert_eq!(run(&s, "a"), "c");
        // Reversed order: "b"->"c" has already run when "a" becomes "b".
        let s = settings(vec![Rule::literal("b", "c"), Rule::literal("a", "b")], "");
        assert_eq!(run(&s, "a"), "b");
    }

    #[test]
    fn rules_run_before_halfwidth() {
        let s = settings(vec![Rule::literal("，", ", ")], "");
        assert_eq!(run(&s, "右肺，左肺"), "右肺, 左肺");
    }

    #[test]
    fn rule_output_is_not_rescanned() {
        let s = settings(vec![Rule::literal("CT", "CT検査")], "");
        assert_eq!(run(&s, "CT"), "CT検査");
    }

    #[test]
    fn halfwidth_runs_after_rules() {
        // Rules see the original full-width text.
        let s = settings(vec![Rule::literal("CT", "X")], "");
        assert_eq!(run(&s, "ＣＴ"), "CT");
    }

    #[test]
    fn disabled_and_empty_rules_are_ignored() {
        let mut disabled = Rule::literal("a", "b");
        disabled.enabled = false;
        let s = settings(vec![disabled, Rule::literal("", "x")], "");
        assert_eq!(run(&s, "a"), "a");
    }

    #[test]
    fn regex_rule_with_capture_group() {
        let s = settings(vec![Rule::regex(r"(\d+)\s*mm", "${1}mm")], "");
        assert_eq!(run(&s, "径 12 mm"), "径 12mm");
    }

    #[test]
    fn invalid_regex_is_reported_with_rule_number() {
        let s = settings(vec![Rule::literal("a", "b"), Rule::regex("(", "")], "");
        let err = Formatter::new(&s).err().unwrap();
        assert!(matches!(err, FormatError::InvalidRegex { number: 2, .. }));
    }

    #[test]
    fn regex_matching_empty_string_is_rejected() {
        let s = settings(vec![Rule::regex("x*", "y")], "");
        let err = Formatter::new(&s).err().unwrap();
        assert!(matches!(err, FormatError::RegexMatchesEmpty { number: 1 }));
    }

    #[test]
    fn rule_can_match_newline() {
        let s = settings(vec![Rule::literal("\n\n", "\n")], "");
        assert_eq!(run(&s, "a\n\nb"), "a\nb");
    }

    #[test]
    fn crlf_input_keeps_crlf() {
        let s = settings(vec![Rule::literal("\n\n", "\n")], "");
        assert_eq!(run(&s, "a\r\n\r\nb\r\n"), "a\r\nb\r\n");
    }

    #[test]
    fn literal_crlf_text_rule() {
        // The remote reading system inserts the literal text "CRLF".
        let s = settings(vec![Rule::literal("CRLF", "。")], "");
        assert_eq!(run(&s, "頭痛あり CRLF精査"), "頭痛あり 。精査");
    }

    #[test]
    fn default_settings_work() {
        let s = FormatSettings::default();
        assert_eq!(
            run(&s, "頚部ＣＴ，１０ｍｍ大．所見なし！"),
            "頸部CT, 10mm大. 所見なし！"
        );
        assert_eq!(run(&s, "頭痛CRLF精査"), "頭痛\n精査");
    }

    fn previous_rule() -> DuplicateLineRule {
        DuplicateLineRule::new("前回", MatchPosition::Start, 3)
    }

    #[test]
    fn duplicate_rules_run_in_formatter() {
        let mut s = settings(vec![], "");
        s.duplicate_lines = vec![
            previous_rule(),
            DuplicateLineRule::new("と比較しました。", MatchPosition::End, 3),
        ];
        let input =
            "前回 2026/1/1\n前回 2026/1/1\n前回CTと比較しました。\n今回CTと比較しました。\n所見";
        // The first rule removes lines 2 and 3; then the "比較" lines are
        // the original 3rd (already removed) and 4th, so only one remains.
        assert_eq!(
            run(&s, input),
            "前回 2026/1/1\n今回CTと比較しました。\n所見"
        );
    }

    #[test]
    fn duplicate_rule_keeps_first_and_removes_all_others() {
        let r = previous_rule();
        assert_eq!(r.apply("前回1\n前回2\n前回3\n前回4"), "前回1\n前回4");
        assert_eq!(r.apply("前回1\n胸部CT\n前回2\n所見"), "前回1\n胸部CT\n所見");
    }

    #[test]
    fn duplicate_rule_only_looks_at_first_n_lines() {
        let r = previous_rule();
        let input = "前回1\n胸部CT\n\n前回CTで認められた";
        assert_eq!(r.apply(input), input);
        let mut r = previous_rule();
        r.lines = 4;
        assert_eq!(r.apply(input), "前回1\n胸部CT\n");
    }

    #[test]
    fn duplicate_rule_zero_lines_means_all() {
        let mut r = previous_rule();
        r.lines = 0;
        assert_eq!(r.apply("前回1\na\nb\nc\n前回2"), "前回1\na\nb\nc");
    }

    #[test]
    fn duplicate_rule_positions() {
        let input = "Aと比較しました。\nBと比較しました。\n比較しました。と比較\nX";
        let end = DuplicateLineRule::new("と比較しました。", MatchPosition::End, 3);
        assert_eq!(
            end.apply(input),
            "Aと比較しました。\n比較しました。と比較\nX"
        );
        let start = DuplicateLineRule::new("と比較", MatchPosition::Start, 3);
        assert_eq!(start.apply(input), input);
        let contains = DuplicateLineRule::new("と比較", MatchPosition::Contains, 3);
        assert_eq!(contains.apply(input), "Aと比較しました。\nX");
    }

    #[test]
    fn duplicate_rule_ignores_surrounding_spaces() {
        let end = DuplicateLineRule::new("と比較しました。", MatchPosition::End, 3);
        assert_eq!(
            end.apply("Aと比較しました。 \n Bと比較しました。"),
            "Aと比較しました。 "
        );
    }

    #[test]
    fn duplicate_rule_no_match_and_edge_cases() {
        let r = previous_rule();
        assert_eq!(r.apply(""), "");
        assert_eq!(r.apply("前回"), "前回");
        assert_eq!(r.apply("1\n前回2\n3"), "1\n前回2\n3");
        let mut disabled = previous_rule();
        disabled.enabled = false;
        assert_eq!(disabled.apply("前回1\n前回2"), "前回1\n前回2");
        let empty = DuplicateLineRule::new("", MatchPosition::Start, 3);
        assert_eq!(empty.apply("a\na"), "a\na");
    }

    #[test]
    fn duplicate_rule_keeps_trailing_newline() {
        assert_eq!(previous_rule().apply("前回1\n前回2\n3\n"), "前回1\n3\n");
    }

    fn regex_rule(pattern: &str, position: MatchPosition, lines: usize) -> DuplicateLineRule {
        DuplicateLineRule {
            regex: true,
            ..DuplicateLineRule::new(pattern, position, lines)
        }
    }

    const DATE: &str = r"\d{4}/\d{1,2}/\d{1,2}";

    #[test]
    fn default_includes_disabled_date_regex_as_third_rule() {
        let rules = FormatSettings::default().duplicate_lines;
        assert_eq!(rules.len(), 3);
        let date = &rules[2];
        assert!(date.regex && !date.enabled);
        assert_eq!(date.text, DATE);
        assert_eq!(date.position, MatchPosition::Contains);
        assert!(rules.iter().all(|r| r.lines == 4), "{rules:?}");
        assert_eq!(DuplicateLineRule::default().lines, 4);
        let mut on = date.clone();
        on.enabled = true;
        assert_eq!(
            on.apply("2026/12/12 CTと比較しました。\n前回CT:2026/10/10"),
            "2026/12/12 CTと比較しました。"
        );
    }

    #[test]
    fn regex_rule_removes_manual_comparison_line() {
        let r = regex_rule(DATE, MatchPosition::Contains, 3);
        assert_eq!(
            r.apply("2026/12/12 CTと比較しました。\n\n前回CT:2026/10/10\n所見\n"),
            "2026/12/12 CTと比較しました。\n\n所見\n"
        );
    }

    #[test]
    fn regex_rule_respects_position() {
        let input = "a 2026/1/2\n2026/3/4 b\nc 2026/5/6 d";
        // Only the second line starts with a date: a single match, nothing removed.
        assert_eq!(
            regex_rule(DATE, MatchPosition::Start, 0).apply(input),
            input
        );
        // Only the first line ends with a date.
        assert_eq!(regex_rule(DATE, MatchPosition::End, 0).apply(input), input);
        assert_eq!(
            regex_rule(DATE, MatchPosition::Contains, 0).apply(input),
            "a 2026/1/2"
        );
        let starts = "2026/1/2 a\nx\n 2026/3/4 b";
        assert_eq!(
            regex_rule(DATE, MatchPosition::Start, 0).apply(starts),
            "2026/1/2 a\nx"
        );
        let ends = "a 2026/1/2\nb 2026/3/4 ";
        assert_eq!(
            regex_rule(DATE, MatchPosition::End, 0).apply(ends),
            "a 2026/1/2"
        );
    }

    #[test]
    fn regex_rule_alternation_is_anchored_as_a_whole() {
        // "^a|b" would match "xb" at the end; the whole pattern must be anchored.
        let r = regex_rule("a|b", MatchPosition::Start, 0);
        assert_eq!(r.apply("xb\nyb"), "xb\nyb");
        assert_eq!(r.apply("a1\nb2"), "a1");
    }

    #[test]
    fn regex_metacharacters_are_literal_without_regex() {
        let r = DuplicateLineRule::new("a.c", MatchPosition::Contains, 0);
        assert_eq!(r.apply("abc\nabc"), "abc\nabc");
        assert_eq!(r.apply("a.c1\na.c2"), "a.c1");
    }

    #[test]
    fn regex_duplicate_rule_in_formatter() {
        let s = FormatSettings {
            duplicate_lines: vec![regex_rule(DATE, MatchPosition::Contains, 3)],
            ..settings(vec![], "")
        };
        assert_eq!(
            run(&s, "2026/12/12 CTと比較しました。\n前回CT:2026/10/10\n所見"),
            "2026/12/12 CTと比較しました。\n所見"
        );
    }

    #[test]
    fn invalid_duplicate_regex_is_error_with_number() {
        let s = FormatSettings {
            duplicate_lines: vec![
                DuplicateLineRule::new("前回", MatchPosition::Start, 3),
                regex_rule("(", MatchPosition::Contains, 3),
            ],
            ..settings(vec![], "")
        };
        let err = Formatter::new(&s).err().unwrap();
        assert!(
            matches!(err, FormatError::InvalidDuplicateRegex { number: 2, .. }),
            "{err:?}"
        );
        assert!(err.to_string().contains("重複行の削除2"), "{err}");
    }

    #[test]
    fn duplicate_regex_matching_empty_is_error() {
        let s = FormatSettings {
            duplicate_lines: vec![regex_rule(r"\d*", MatchPosition::Contains, 3)],
            ..settings(vec![], "")
        };
        assert!(matches!(
            Formatter::new(&s).err().unwrap(),
            FormatError::DuplicateRegexMatchesEmpty { number: 1 }
        ));
    }

    #[test]
    fn disabled_or_empty_duplicate_regex_is_not_checked() {
        let mut disabled = regex_rule("(", MatchPosition::Contains, 3);
        disabled.enabled = false;
        let empty = regex_rule("", MatchPosition::Contains, 3);
        let s = FormatSettings {
            duplicate_lines: vec![disabled, empty],
            ..settings(vec![], "")
        };
        assert!(Formatter::new(&s).is_ok());
    }

    #[test]
    fn swap_moves_heading_above_comparison_line() {
        assert_eq!(
            swap_heading(
                "2026/12/12 CTと比較しました。\n\n胸部CT\n所見\n",
                "と比較しました"
            ),
            "胸部CT\n2026/12/12 CTと比較しました。\n所見\n"
        );
    }

    #[test]
    fn swap_skips_space_only_lines() {
        assert_eq!(
            swap_heading(
                "2026/12/12 CTと比較しました。\n \n\u{3000}\n胸部CT",
                "と比較しました"
            ),
            "胸部CT\n2026/12/12 CTと比較しました。"
        );
    }

    #[test]
    fn swap_without_heading_is_noop() {
        for s in [
            "2026/12/12 CTと比較しました。",
            "2026/12/12 CTと比較しました。\n\n \n",
        ] {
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
        assert_eq!(
            collapse_blank_lines("a\n\nb\n\n\nc\n\n\n\nd"),
            "a\n\nb\n\nc\n\nd"
        );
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
        let s = FormatSettings {
            halfwidth: false,
            ..FormatSettings::default()
        };
        let input = "2026/12/12 CTと比較しました。\n\n2026/12/10 CTと比較しました。\n胸部CT \n\n\n 所見\u{ff0c}あり\n";
        assert_eq!(
            Formatter::new(&s).unwrap().format(input),
            "胸部CT\n2026/12/12 CTと比較しました。\n\n所見, あり\n"
        );
    }

    #[test]
    fn cleanup_runs_after_halfwidth_conversion() {
        let mut s = FormatSettings {
            halfwidth_exclusions: String::new(),
            swap_heading_text: "CTと比較".to_string(),
            ..FormatSettings::default()
        };
        s.duplicate_lines.clear();
        s.rules.clear();
        // Full-width "CT" in line 1 only matches the swap text after half-width
        // conversion. U+3000-only lines become " " and are empty only after trim.
        let input = "\u{ff23}\u{ff34}と比較した\n\u{3000}\n胸部\u{ff23}\u{ff34}\n\u{3000}\n\u{3000}\n所見\u{3000}あり\n";
        // halfwidth: "CTと比較した", " ", "胸部CT", " ", " ", "所見 あり", ""
        // swap:      "胸部CT", "CTと比較した", " ", " ", "所見 あり", ""
        // trim:      the two " " lines become ""; collapse leaves one blank line
        assert_eq!(
            Formatter::new(&s).unwrap().format(input),
            "胸部CT\nCTと比較した\n\n所見 あり\n"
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
            Formatter::new(&s)
                .unwrap()
                .format("aと比較しました \r\n\r\n\r\n 胸部CT\r\n"),
            "胸部CT\r\naと比較しました\r\n"
        );
    }
}
