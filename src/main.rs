// Release builds on Windows run without a console window.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use anyhow::Result;
use report_formatter::{config, format::Formatter, gui};
use std::io::{Read, Write};
use std::process::ExitCode;

const USAGE: &str = "\
Usage: report-formatter [COMMAND]

Commands:
  (none)     Run in the task tray (Windows). The hotkey formats the focused text field.
  settings   Open the settings window (--log: open the log tab).
  format     Format stdin with the current settings and write to stdout.
  --version  Show the version.
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        None => run_tray(),
        Some("settings") => {
            init_stderr_logger();
            let show_log = args.get(1).is_some_and(|a| a == "--log");
            config::config_path().and_then(|path| gui::run(path, show_log))
        }
        Some("format") => {
            init_stderr_logger();
            format_stdin()
        }
        Some("--version" | "-V") => {
            println!("report-formatter v{}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Some("--help" | "-h") => {
            print!("{USAGE}");
            Ok(())
        }
        Some(other) => Err(anyhow::anyhow!("不明なコマンドです: {other}\n\n{USAGE}")),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            report_error(&format!("{e:#}"));
            ExitCode::FAILURE
        }
    }
}

fn init_stderr_logger() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
}

fn format_stdin() -> Result<()> {
    let config = config::load_or_init(&config::config_path()?)?;
    let formatter = Formatter::new(&config.format)?;
    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input)?;
    std::io::stdout().write_all(formatter.format(&input).as_bytes())?;
    Ok(())
}

#[cfg(windows)]
fn run_tray() -> Result<()> {
    use report_formatter::tray;
    // No console in release builds: log to a file next to config.toml.
    let path = config::log_path()?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let file = std::fs::File::create(&path)?;
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
        .target(env_logger::Target::Pipe(Box::new(file)))
        .format(|buf, record| {
            use std::io::Write;
            let line = report_formatter::log_format::log_line(
                &report_formatter::win::local_timestamp(),
                record.level().as_str(),
                &record.args().to_string(),
            );
            buf.write_all(line.as_bytes())
        })
        .init();
    tray::run()
}

#[cfg(not(windows))]
fn run_tray() -> Result<()> {
    anyhow::bail!("タスクトレイ常駐は Windows 専用です。\n\n{USAGE}")
}

#[cfg(windows)]
fn report_error(msg: &str) {
    log::error!("{msg}");
    report_formatter::win::error_box(msg);
}

#[cfg(not(windows))]
fn report_error(msg: &str) {
    eprintln!("error: {msg}");
}
