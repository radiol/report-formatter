//! Configuration file handling.
//!
//! The file is looked up in this order:
//! 1. `report-formatter.toml` next to the executable (portable mode).
//! 2. `<config dir>/report-formatter/config.toml`, where the config dir is
//!    `$XDG_CONFIG_HOME` if set, otherwise the OS default (%APPDATA% etc.).
//!
//! Configs written by v0.2 or earlier (with `[replacements]` / `[exclusions]`)
//! are migrated automatically; the old file is kept as `config.toml.bak`.
//! On first start, the config of the predecessor tool (clipboard-formatter)
//! is copied from its own directory, which is left untouched.

use crate::format::{FormatSettings, Rule};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

pub const APP_NAME: &str = "report-formatter";
/// Name of the predecessor tool. Its config is imported on first start.
const OLD_APP_NAME: &str = "clipboard-formatter";
const CONFIG_FILE_NAME: &str = "config.toml";
/// Config file name used next to the executable (portable mode).
/// A distinct name avoids picking up an unrelated config.toml, e.g. when
/// the executable sits in the Downloads folder.
pub const PORTABLE_FILE_NAME: &str = "report-formatter.toml";
const LOG_FILE_NAME: &str = "report-formatter.log";

const HEADER: &str = "\
# report-formatter settings
# This file can also be edited from the tray menu (設定...).
";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Global hotkey, e.g. "Ctrl+Shift+F".
    pub hotkey: String,
    /// Put the previous clipboard text back after pasting.
    pub restore_clipboard: bool,
    /// Wait between simulated key operations (ms).
    pub key_delay_ms: u64,
    /// How long to wait for the copied text to appear in the clipboard (ms).
    pub copy_timeout_ms: u64,
    pub format: FormatSettings,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            hotkey: "Ctrl+Shift+F".to_string(),
            restore_clipboard: false,
            key_delay_ms: 50,
            copy_timeout_ms: 1000,
            format: FormatSettings::default(),
        }
    }
}

/// Result of parsing a config file.
#[derive(Debug, PartialEq, Eq)]
pub struct Parsed {
    pub config: Config,
    /// True if the text was in the legacy (v0.2) format.
    pub migrated: bool,
}

/// Path of the config file in use. See the module docs for the order.
pub fn config_path() -> Result<PathBuf> {
    let exe_dir = env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    let base = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(dirs::config_dir);
    resolve_config_path(exe_dir.as_deref(), base).context("設定ディレクトリが見つかりません")
}

fn resolve_config_path(exe_dir: Option<&Path>, base: Option<PathBuf>) -> Option<PathBuf> {
    if let Some(portable) = exe_dir.map(|d| d.join(PORTABLE_FILE_NAME)) {
        if portable.is_file() {
            return Some(portable);
        }
    }
    Some(base?.join(APP_NAME).join(CONFIG_FILE_NAME))
}

/// True if `path` is a config next to the executable.
pub fn is_portable(path: &Path) -> bool {
    path.file_name().is_some_and(|n| n == PORTABLE_FILE_NAME)
}

/// The log file sits next to the config file.
pub fn log_path() -> Result<PathBuf> {
    Ok(config_path()?.with_file_name(LOG_FILE_NAME))
}

/// Parse config text, accepting both the current and the legacy format.
pub fn parse(text: &str) -> Result<Parsed> {
    let table: toml::Table = toml::from_str(text).context("config.toml の書式が不正です")?;
    if is_legacy(&table) {
        return Ok(Parsed {
            config: migrate_legacy(&table)?,
            migrated: true,
        });
    }
    let config: Config = toml::from_str(text).context("config.toml の内容が不正です")?;
    Ok(Parsed {
        config,
        migrated: false,
    })
}

fn is_legacy(table: &toml::Table) -> bool {
    table.contains_key("replacements") || table.contains_key("exclusions")
}

fn migrate_legacy(table: &toml::Table) -> Result<Config> {
    let mut config = Config::default();
    let format = &mut config.format;

    // v0.2 had a single on/off switch for the "前回" line removal.
    let dedup = table
        .get("app")
        .and_then(|app| app.get("remove_duplicate_previous_lines"))
        .and_then(toml::Value::as_bool)
        .unwrap_or(false);
    // The old app only knew the literal rules.
    for rule in format.duplicate_lines.iter_mut().filter(|r| !r.regex) {
        rule.enabled = dedup;
    }

    // Keep the order written in the file (toml is built with preserve_order).
    format.rules = match table.get("replacements") {
        Some(toml::Value::Table(replacements)) => replacements
            .iter()
            .map(|(from, to)| {
                let to = to.as_str().with_context(|| {
                    format!("[replacements] \"{from}\" の値が文字列ではありません")
                })?;
                Ok(Rule::literal(from, to))
            })
            .collect::<Result<Vec<_>>>()?,
        _ => Vec::new(),
    };

    if let Some(list) = table
        .get("exclusions")
        .and_then(|e| e.get("exclusions"))
        .and_then(toml::Value::as_array)
    {
        format.halfwidth_exclusions = list.iter().filter_map(toml::Value::as_str).collect();
    }
    Ok(config)
}

pub fn to_toml(config: &Config) -> Result<String> {
    let body = toml::to_string_pretty(config).context("設定の書き出しに失敗しました")?;
    Ok(format!("{HEADER}\n{body}"))
}

/// Write the config atomically (temp file + rename).
pub fn save(path: &Path, config: &Config) -> Result<()> {
    let dir = path.parent().context("設定ファイルのパスが不正です")?;
    fs::create_dir_all(dir).context("設定ディレクトリを作成できません")?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(to_toml(config)?.as_bytes())?;
    tmp.persist(path)
        .with_context(|| format!("{} に保存できません", path.display()))?;
    Ok(())
}

/// `<config dir>/clipboard-formatter/config.toml` next to our own directory.
fn old_app_config(path: &Path) -> Option<PathBuf> {
    let old = path
        .parent()?
        .parent()?
        .join(OLD_APP_NAME)
        .join(CONFIG_FILE_NAME);
    old.is_file().then_some(old)
}

/// Load the config, creating the default file or migrating a legacy one.
pub fn load_or_init(path: &Path) -> Result<Config> {
    if !path.exists() {
        if let Some(old) = old_app_config(path) {
            let dir = path.parent().context("設定ファイルのパスが不正です")?;
            fs::create_dir_all(dir).context("設定ディレクトリを作成できません")?;
            fs::copy(&old, path).with_context(|| format!("{} を引き継げません", old.display()))?;
            log::info!("{} の設定を引き継ぎました", old.display());
            return load_or_init(path);
        }

        let config = Config::default();
        save(path, &config)?;
        log::info!("既定の設定ファイルを作成しました: {}", path.display());
        return Ok(config);
    }
    let text =
        fs::read_to_string(path).with_context(|| format!("{} を読み込めません", path.display()))?;
    let parsed = parse(&text)?;
    if parsed.migrated {
        let backup = path.with_extension("toml.bak");
        fs::copy(path, &backup).context("旧設定ファイルのバックアップに失敗しました")?;
        save(path, &parsed.config)?;
        log::info!(
            "旧形式の設定を移行しました (バックアップ: {})",
            backup.display()
        );
    }
    Ok(parsed.config)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    const LEGACY: &str = r#"
[app]
clipboard_poll_interval = 300
config_reload_interval = 5000
remove_duplicate_previous_lines = true

[replacements]
"，" = ", "
"．" = ". "
"CRLF" = "。"
"頚" = "頸"
"zz" = "aa"

[exclusions]
exclusions = ["　", "！", "？"]
"#;

    #[test]
    fn default_roundtrip() {
        let config = Config::default();
        let text = to_toml(&config).unwrap();
        let parsed = parse(&text).unwrap();
        assert_eq!(parsed.config, config);
        assert!(!parsed.migrated);
    }

    #[test]
    fn roundtrip_with_special_characters() {
        let mut config = Config::default();
        config.format.rules = vec![
            Rule::literal("\n\n", "\n"),
            Rule::regex(r"(\d+)\s*mm", "${1}mm"),
            Rule::literal("\"quoted\"", "back\\slash"),
        ];
        let parsed = parse(&to_toml(&config).unwrap()).unwrap();
        assert_eq!(parsed.config, config);
    }

    #[test]
    fn missing_fields_use_defaults() {
        let parsed = parse("hotkey = \"F9\"\n").unwrap();
        assert_eq!(parsed.config.hotkey, "F9");
        assert_eq!(parsed.config.format, FormatSettings::default());
    }

    #[test]
    fn legacy_is_migrated_in_file_order() {
        let parsed = parse(LEGACY).unwrap();
        assert!(parsed.migrated);
        let f = &parsed.config.format;
        assert!(!f.duplicate_lines.is_empty());
        // The old app only had the literal rules; the date regex stays off.
        assert!(f.duplicate_lines.iter().all(|r| r.enabled != r.regex));
        assert!(f.halfwidth);
        assert_eq!(f.halfwidth_exclusions, "　！？");
        let froms: Vec<&str> = f.rules.iter().map(|r| r.from.as_str()).collect();
        assert_eq!(froms, ["，", "．", "CRLF", "頚", "zz"]);
        assert!(f.rules.iter().all(|r| r.enabled && !r.regex));
        assert_eq!(parsed.config.hotkey, Config::default().hotkey);
    }

    #[test]
    fn legacy_without_dedup_disables_duplicate_rules() {
        let text = LEGACY.replace(
            "remove_duplicate_previous_lines = true",
            "remove_duplicate_previous_lines = false",
        );
        let parsed = parse(&text).unwrap();
        assert!(parsed
            .config
            .format
            .duplicate_lines
            .iter()
            .all(|r| !r.enabled));
    }

    #[test]
    fn imports_config_of_old_app() {
        let dir = tempdir().unwrap();
        let old = dir.path().join(OLD_APP_NAME).join("config.toml");
        fs::create_dir_all(old.parent().unwrap()).unwrap();
        fs::write(&old, LEGACY).unwrap();

        let path = dir.path().join(APP_NAME).join("config.toml");
        let config = load_or_init(&path).unwrap();
        assert_eq!(config.format.rules.len(), 5);
        // Converted in our own directory; the old file is left as it was.
        assert!(!parse(&fs::read_to_string(&path).unwrap()).unwrap().migrated);
        assert_eq!(fs::read_to_string(&old).unwrap(), LEGACY);
    }

    #[test]
    fn portable_config_has_priority() {
        let exe = tempdir().unwrap();
        let base = tempdir().unwrap();
        let standard = base.path().join(APP_NAME).join(CONFIG_FILE_NAME);

        // No file next to the exe: the standard location is used.
        let path = resolve_config_path(Some(exe.path()), Some(base.path().into()));
        assert_eq!(path.unwrap(), standard);

        // An unrelated config.toml next to the exe is ignored.
        fs::write(exe.path().join("config.toml"), "").unwrap();
        let path = resolve_config_path(Some(exe.path()), Some(base.path().into()));
        assert_eq!(path.unwrap(), standard);

        let portable = exe.path().join(PORTABLE_FILE_NAME);
        fs::write(&portable, "").unwrap();
        let path = resolve_config_path(Some(exe.path()), Some(base.path().into())).unwrap();
        assert_eq!(path, portable);
        assert!(is_portable(&path));
        assert!(!is_portable(&standard));
    }

    #[test]
    fn empty_portable_file_loads_defaults_and_is_filled_on_save() {
        let dir = tempdir().unwrap();
        let path = dir.path().join(PORTABLE_FILE_NAME);
        fs::write(&path, "").unwrap();
        let config = load_or_init(&path).unwrap();
        assert_eq!(config, Config::default());
        save(&path, &config).unwrap();
        assert_eq!(
            parse(&fs::read_to_string(&path).unwrap()).unwrap().config,
            config
        );
    }

    #[test]
    fn invalid_toml_is_error() {
        assert!(parse("hotkey = ").is_err());
    }

    #[test]
    fn load_or_init_creates_default() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("sub").join("config.toml");
        let config = load_or_init(&path).unwrap();
        assert_eq!(config, Config::default());
        assert!(path.exists());
    }

    #[test]
    fn load_or_init_migrates_and_backs_up() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, LEGACY).unwrap();

        let config = load_or_init(&path).unwrap();
        assert_eq!(config.format.rules.len(), 5);

        let backup = fs::read_to_string(dir.path().join("config.toml.bak")).unwrap();
        assert_eq!(backup, LEGACY);
        // The rewritten file is in the new format.
        let parsed = parse(&fs::read_to_string(&path).unwrap()).unwrap();
        assert!(!parsed.migrated);
        assert_eq!(parsed.config, config);
    }

    #[test]
    fn line_cleanup_defaults_when_missing() {
        let parsed = parse("[format]\nhalfwidth = true\n").unwrap();
        let f = parsed.config.format;
        assert!(f.swap_heading && f.trim_line_start && f.trim_line_end && f.collapse_blank_lines);
        assert_eq!(f.swap_heading_text, "と比較しました");
    }
}
