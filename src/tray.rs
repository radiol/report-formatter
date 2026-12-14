//! Tray resident process (Windows only).
//!
//! The main thread runs a plain Win32 message loop, which tray-icon and
//! global-hotkey need. Background threads (config watcher, hotkey action)
//! set a flag and post a thread message to wake the loop up.

use crate::action::{self, ActionError, Outcome, Timing};
use crate::config::{self, Config};
use crate::format::Formatter;
use crate::win;
use anyhow::{Context, Result};
use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use notify::{RecursiveMode, Watcher};
use std::path::Path;
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIconBuilder, TrayIconEvent};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, PostThreadMessageW, TranslateMessage, MSG, WM_APP,
};

const WM_WAKE: u32 = WM_APP + 1;

/// Flags set by background threads and handled on the main thread.
#[derive(Default)]
struct Signals {
    reload: AtomicBool,
    busy: AtomicBool,
    last_result: Mutex<Option<String>>,
}

fn wake(thread_id: u32) {
    // SAFETY: plain message post, no pointers.
    unsafe {
        PostThreadMessageW(thread_id, WM_WAKE, 0, 0);
    }
}

pub fn run() -> Result<()> {
    let Some(_guard) = win::single_instance() else {
        win::info_box(
            "report-formatter は既に起動しています。\nタスクトレイのアイコンから操作してください。",
        );
        return Ok(());
    };

    let path = config::config_path()?;
    let mut config = load_config_or_default(&path);
    // SAFETY: no pointers involved.
    let main_thread = unsafe { GetCurrentThreadId() };
    let signals = Arc::new(Signals::default());
    let _watcher = watch_config(&path, signals.clone(), main_thread)?;

    let hotkeys = GlobalHotKeyManager::new().context("ホットキーを初期化できません")?;
    let mut hotkey = register_hotkey(&hotkeys, &config.hotkey);

    let item_settings = MenuItem::new("設定...", true, None);
    let item_log = MenuItem::new("ログを見る", true, None);
    let item_quit = MenuItem::new("終了", true, None);
    let menu = Menu::new();
    menu.append_items(&[
        &item_settings,
        &item_log,
        &PredefinedMenuItem::separator(),
        &item_quit,
    ])?;
    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_icon(tray_icon_image())
        .with_tooltip(tooltip(&config, hotkey.is_some(), None))
        .build()
        .context("タスクトレイにアイコンを置けません")?;

    let mut settings_child: Option<Child> = None;
    let mut last_result: Option<String> = None;
    log::info!("起動しました (ホットキー: {})", config.hotkey);

    loop {
        // SAFETY: msg is a valid out pointer; null hwnd means "any window
        // of this thread plus thread messages".
        let mut msg: MSG = unsafe { std::mem::zeroed() };
        let r = unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) };
        if r == 0 || r == -1 {
            break;
        }
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        if signals.reload.swap(false, Ordering::SeqCst) {
            reload(&path, &mut config, &hotkeys, &mut hotkey);
            let _ = tray.set_tooltip(Some(tooltip(
                &config,
                hotkey.is_some(),
                last_result.as_deref(),
            )));
        }

        for event in GlobalHotKeyEvent::receiver().try_iter() {
            let ours = hotkey.is_some_and(|h| h.id() == event.id);
            if ours && event.state == HotKeyState::Pressed {
                start_action(&config, signals.clone(), main_thread);
            }
        }

        if let Some(result) = signals.last_result.lock().unwrap().take() {
            let _ = tray.set_tooltip(Some(tooltip(&config, hotkey.is_some(), Some(&result))));
            last_result = Some(result);
        }

        for event in TrayIconEvent::receiver().try_iter() {
            if let TrayIconEvent::DoubleClick { .. } = event {
                open_settings(&mut settings_child, false);
            }
        }

        let mut quit = false;
        for event in MenuEvent::receiver().try_iter() {
            if event.id == item_settings.id() {
                open_settings(&mut settings_child, false);
            } else if event.id == item_log.id() {
                open_settings(&mut settings_child, true);
            } else if event.id == item_quit.id() {
                quit = true;
            }
        }
        if quit {
            break;
        }
    }

    log::info!("終了します");
    Ok(())
}

fn load_config_or_default(path: &Path) -> Config {
    match config::load_or_init(path).and_then(|c| {
        Formatter::new(&c.format)?;
        Ok(c)
    }) {
        Ok(config) => config,
        Err(e) => {
            log::error!("設定を読み込めません: {e:#}");
            win::error_box(&format!(
                "設定を読み込めませんでした。既定の設定で起動します。\n設定画面から修正してください。\n\n{e:#}"
            ));
            Config::default()
        }
    }
}

fn register_hotkey(manager: &GlobalHotKeyManager, text: &str) -> Option<HotKey> {
    let result = text
        .parse::<HotKey>()
        .map_err(|e| e.to_string())
        .and_then(|h| manager.register(h).map(|_| h).map_err(|e| e.to_string()));
    match result {
        Ok(h) => Some(h),
        Err(e) => {
            log::error!("ホットキー {text} を登録できません: {e}");
            win::error_box(&format!(
                "ホットキー「{text}」を登録できません。\n他のアプリが使っている可能性があります。設定画面で変更してください。\n\n{e}"
            ));
            None
        }
    }
}

fn reload(
    path: &Path,
    config: &mut Config,
    manager: &GlobalHotKeyManager,
    hotkey: &mut Option<HotKey>,
) {
    let new = match config::load_or_init(path).and_then(|c| {
        Formatter::new(&c.format)?;
        Ok(c)
    }) {
        Ok(c) => c,
        Err(e) => {
            // Keep running with the previous config.
            log::warn!("設定の再読み込みに失敗しました: {e:#}");
            return;
        }
    };
    if new == *config {
        return;
    }
    if new.hotkey != config.hotkey || hotkey.is_none() {
        if let Some(old) = hotkey.take() {
            let _ = manager.unregister(old);
        }
        *hotkey = register_hotkey(manager, &new.hotkey);
    }
    *config = new;
    log::info!("設定を再読み込みしました");
}

fn watch_config(
    path: &Path,
    signals: Arc<Signals>,
    main_thread: u32,
) -> Result<notify::RecommendedWatcher> {
    let file_name = path.file_name().map(|n| n.to_os_string());
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        let Ok(event) = event else { return };
        let ours = event
            .paths
            .iter()
            .any(|p| p.file_name().map(|n| n.to_os_string()) == file_name);
        if ours && !event.kind.is_access() {
            signals.reload.store(true, Ordering::SeqCst);
            wake(main_thread);
        }
    })
    .context("設定ファイルの監視を開始できません")?;
    // Watch the directory: saving replaces the file by rename.
    let dir = path.parent().context("設定ファイルのパスが不正です")?;
    watcher.watch(dir, RecursiveMode::NonRecursive)?;
    Ok(watcher)
}

fn start_action(config: &Config, signals: Arc<Signals>, main_thread: u32) {
    if signals.busy.swap(true, Ordering::SeqCst) {
        return;
    }
    let config = config.clone();
    thread::spawn(move || {
        let result = run_action(&config);
        let text = match &result {
            Ok(Outcome::Pasted) => "整形して貼り付けました".to_string(),
            Ok(Outcome::Unchanged) => "変更はありませんでした".to_string(),
            Err(e) => {
                win::beep();
                format!("失敗: {e}")
            }
        };
        log::info!("ホットキー実行: {text}");
        *signals.last_result.lock().unwrap() = Some(text);
        signals.busy.store(false, Ordering::SeqCst);
        wake(main_thread);
    });
}

fn run_action(config: &Config) -> Result<Outcome, ActionError> {
    // Validated on load, so this does not fail in practice.
    let formatter =
        Formatter::new(&config.format).map_err(|e| ActionError::Clipboard(e.to_string()))?;
    let mut clip =
        WinClipboard(arboard::Clipboard::new().map_err(|e| ActionError::Clipboard(e.to_string()))?);
    let key_delay = Duration::from_millis(config.key_delay_ms);
    let timing = Timing {
        key_delay,
        copy_timeout: Duration::from_millis(config.copy_timeout_ms),
        restore_delay: (key_delay * 6).max(Duration::from_millis(500)),
    };
    action::run(
        &mut WinKeyboard,
        &mut clip,
        &formatter,
        timing,
        config.restore_clipboard,
    )
}

struct WinKeyboard;

impl action::Keyboard for WinKeyboard {
    fn wait_modifiers_released(&mut self, timeout: Duration) -> bool {
        win::wait_modifiers_released(timeout)
    }
    fn select_all(&mut self) -> bool {
        win::send_ctrl(win::VK_A)
    }
    fn copy(&mut self) -> bool {
        win::send_ctrl(win::VK_C)
    }
    fn paste(&mut self) -> bool {
        win::send_ctrl(win::VK_V)
    }
    fn move_to_start(&mut self) -> bool {
        win::send_ctrl(win::VK_HOME)
    }
}

struct WinClipboard(arboard::Clipboard);

impl action::Clipboard for WinClipboard {
    fn get_text(&mut self) -> Option<String> {
        self.0.get_text().ok()
    }
    fn set_text(&mut self, text: &str) -> Result<(), String> {
        self.0.set_text(text).map_err(|e| e.to_string())
    }
    fn clear(&mut self) -> Result<(), String> {
        self.0.clear().map_err(|e| e.to_string())
    }
}

fn tooltip(config: &Config, hotkey_ok: bool, last: Option<&str>) -> String {
    let hotkey = if hotkey_ok {
        config.hotkey.clone()
    } else {
        format!("{} (未登録)", config.hotkey)
    };
    // Windows truncates tray tooltips at 127 characters.
    let text = match last {
        Some(last) => format!("report-formatter\nホットキー: {hotkey}\n前回: {last}"),
        None => format!("report-formatter\nホットキー: {hotkey}"),
    };
    text.chars().take(127).collect()
}

/// Open the settings window, optionally on the log tab.
fn open_settings(child: &mut Option<Child>, show_log: bool) {
    if let Some(c) = child {
        if matches!(c.try_wait(), Ok(None)) {
            if show_log {
                win::info_box("設定画面が開いています。画面上部の「ログ」タブを選んでください。");
            }
            return;
        }
    }
    let mut args = vec!["settings"];
    if show_log {
        args.push("--log");
    }
    let result = std::env::current_exe().and_then(|exe| Command::new(exe).args(&args).spawn());
    match result {
        Ok(c) => *child = Some(c),
        Err(e) => win::error_box(&format!("設定画面を開けません: {e}")),
    }
}

/// 32x32 icon drawn in code: a blue sheet with white text lines.
fn tray_icon_image() -> Icon {
    const N: u32 = 32;
    let mut rgba = Vec::with_capacity((N * N * 4) as usize);
    for y in 0..N {
        for x in 0..N {
            let inside = (3..29).contains(&x) && (2..30).contains(&y);
            let line = match y {
                9 | 10 | 15 | 16 => (8..24).contains(&x),
                21 | 22 => (8..18).contains(&x),
                _ => false,
            };
            let px: [u8; 4] = if !inside {
                [0, 0, 0, 0]
            } else if line {
                [255, 255, 255, 255]
            } else {
                [37, 99, 235, 255]
            };
            rgba.extend_from_slice(&px);
        }
    }
    Icon::from_rgba(rgba, N, N).expect("valid icon size")
}
