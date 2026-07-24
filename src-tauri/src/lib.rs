use arboard::{Clipboard, Error as ClipboardError, ImageData};
use argon2::{
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Argon2,
};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use chrono::{Duration as ChronoDuration, Utc};
use image::{DynamicImage, GenericImageView, ImageFormat, RgbaImage};
use rand_core::OsRng;
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use std::{
    borrow::Cow,
    collections::hash_map::DefaultHasher,
    fs,
    hash::{Hash, Hasher},
    io::Cursor,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::sync_channel,
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    window::{Effect, EffectsBuilder},
    App, AppHandle, Emitter, LogicalSize, Manager, State, Theme, WebviewWindow, WindowEvent,
};
use tauri_plugin_autostart::ManagerExt as AutostartManagerExt;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};
use windows::{
    core::{Interface, HSTRING},
    ApplicationModel::{
        Activation::{ActivationKind, IStartupTaskActivatedEventArgs},
        AppInstance,
        DataTransfer::{
            Clipboard as WindowsClipboard, ClipboardHistoryItem, ClipboardHistoryItemsResultStatus,
            DataPackageView, SetHistoryItemAsContentStatus, StandardDataFormats,
        },
        Package, StartupTask, StartupTaskState,
    },
    Foundation::DateTime,
    Storage::Streams::{DataReader, RandomAccessStreamReference},
    Win32::{
        Foundation::HWND,
        System::DataExchange::GetClipboardSequenceNumber,
        UI::{
            Input::KeyboardAndMouse::{
                SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
                KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_CONTROL,
            },
            WindowsAndMessaging::{
                BringWindowToTop, GetForegroundWindow, IsIconic, IsWindow,
                SetForegroundWindow, ShowWindow, SW_RESTORE,
            },
        },
    },
};

const DATABASE_FILE_NAME: &str = "omniclip.db";
const SETTINGS_FILE_NAME: &str = "desktop-settings.json";
const MAX_PREVIEW_LENGTH: usize = 220;
const POLL_INTERVAL: Duration = Duration::from_millis(450);
const WINDOWS_TO_UNIX_EPOCH_100NS: i64 = 116_444_736_000_000_000;
const MAIN_WINDOW_LABEL: &str = "main";
const TRAY_ICON_ID: &str = "omniclip-tray";
const TRAY_MENU_OPEN_QUICK_ID: &str = "open-quick";
const TRAY_MENU_OPEN_FULL_ID: &str = "open-full";
const TRAY_MENU_HIDE_ID: &str = "hide-window";
const TRAY_MENU_QUIT_ID: &str = "quit-app";
const WINDOW_VISIBILITY_EVENT: &str = "window-visibility-changed";
const DEFAULT_SHORTCUT: &str = "Alt+Shift+V";
const DEFAULT_THEME_PRESET: &str = "win-slate";
const PACKAGED_STARTUP_TASK_ID: &str = "OmniClipStartup";
const AUTOSTART_ARG: &str = "--autostart";
const QUICK_WINDOW_WIDTH: f64 = 900.0;
const QUICK_WINDOW_HEIGHT: f64 = 620.0;
const QUICK_WINDOW_MIN_WIDTH: f64 = 900.0;
const QUICK_WINDOW_MIN_HEIGHT: f64 = 620.0;
const FULL_WINDOW_WIDTH: f64 = 1020.0;
const FULL_WINDOW_HEIGHT: f64 = 680.0;
const FULL_WINDOW_MIN_WIDTH: f64 = 900.0;
const FULL_WINDOW_MIN_HEIGHT: f64 = 620.0;

struct AppState {
    db_path: PathBuf,
    runtime: Mutex<RuntimeStatus>,
    clipboard_lock: Arc<Mutex<()>>,
    suppressed_hash: Arc<Mutex<Option<String>>>,
}

#[derive(Clone)]
struct RuntimeStatus {
    listener_mode: String,
    history_status: String,
    imported_history_items: usize,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
struct DesktopSettings {
    background_mode_enabled: bool,
    shortcut: String,
    dark_mode_enabled: bool,
    #[serde(default = "default_theme_preset")]
    theme_preset: String,
    #[serde(default = "default_launch_on_startup_enabled")]
    launch_on_startup_enabled: bool,
    #[serde(default)]
    sensitive_clips_enabled: bool,
    #[serde(default = "default_auto_lock_sensitive_clips")]
    auto_lock_sensitive_clips: bool,
    #[serde(default)]
    master_password_hash: Option<String>,
    #[serde(default)]
    clip_expiry_enabled: bool,
    #[serde(default = "default_clip_expiry_days")]
    clip_expiry_days: u32,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct DesktopSettingsPayload {
    background_mode_enabled: bool,
    shortcut: String,
    dark_mode_enabled: bool,
    theme_preset: String,
    launch_on_startup_enabled: bool,
    sensitive_clips_enabled: bool,
    auto_lock_sensitive_clips: bool,
    has_master_password: bool,
    clip_expiry_enabled: bool,
    clip_expiry_days: u32,
}

fn default_launch_on_startup_enabled() -> bool {
    true
}

fn default_theme_preset() -> String {
    DEFAULT_THEME_PRESET.to_string()
}

fn default_auto_lock_sensitive_clips() -> bool {
    true
}

fn default_clip_expiry_days() -> u32 {
    7
}

impl Default for DesktopSettings {
    fn default() -> Self {
        Self {
            background_mode_enabled: true,
            shortcut: DEFAULT_SHORTCUT.to_string(),
            dark_mode_enabled: false,
            theme_preset: default_theme_preset(),
            launch_on_startup_enabled: default_launch_on_startup_enabled(),
            sensitive_clips_enabled: false,
            auto_lock_sensitive_clips: default_auto_lock_sensitive_clips(),
            master_password_hash: None,
            clip_expiry_enabled: false,
            clip_expiry_days: default_clip_expiry_days(),
        }
    }
}

impl DesktopSettings {
    fn payload(&self) -> DesktopSettingsPayload {
        DesktopSettingsPayload {
            background_mode_enabled: self.background_mode_enabled,
            shortcut: self.shortcut.clone(),
            dark_mode_enabled: self.dark_mode_enabled,
            theme_preset: self.theme_preset.clone(),
            launch_on_startup_enabled: self.launch_on_startup_enabled,
            sensitive_clips_enabled: self.sensitive_clips_enabled,
            auto_lock_sensitive_clips: self.auto_lock_sensitive_clips,
            has_master_password: self.master_password_hash.is_some(),
            clip_expiry_enabled: self.clip_expiry_enabled,
            clip_expiry_days: self.clip_expiry_days,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WindowPresentation {
    Quick,
    Full,
}

struct DesktopRuntimeState {
    presentation: Mutex<WindowPresentation>,
    settings: Mutex<DesktopSettings>,
    active_shortcut: Mutex<Option<String>>,
    last_target_window: Mutex<Option<isize>>,
    is_quitting: AtomicBool,
}

impl Default for DesktopRuntimeState {
    fn default() -> Self {
        Self {
            presentation: Mutex::new(WindowPresentation::Full),
            settings: Mutex::new(DesktopSettings::default()),
            active_shortcut: Mutex::new(None),
            last_target_window: Mutex::new(None),
            is_quitting: AtomicBool::new(false),
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ClipSummary {
    id: i64,
    content_type: String,
    text_preview: String,
    is_favorite: bool,
    is_locked: bool,
    created_at: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ClipDetail {
    id: i64,
    source_id: Option<String>,
    content_type: String,
    text_preview: String,
    full_text: Option<String>,
    rich_text_html: Option<String>,
    image_data_url: Option<String>,
    image_width: Option<u32>,
    image_height: Option<u32>,
    is_favorite: bool,
    is_locked: bool,
    created_at: String,
    byte_size: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct BackendStatus {
    database_path: String,
    total_clips: i64,
    listener_mode: String,
    poll_interval_ms: u64,
    history_status: String,
    imported_history_items: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct HistoryRefreshResult {
    imported_count: usize,
    history_status: String,
    total_clips: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct HistoryArchiveExportResult {
    destination_path: String,
    exported_count: usize,
    message: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct HistoryArchiveImportResult {
    imported_count: usize,
    total_clips: i64,
    message: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HistoryArchiveFile {
    format_version: u32,
    exported_at: String,
    clips: Vec<ArchivedClip>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ArchivedClip {
    content_type: String,
    text_preview: String,
    raw_data_base64: String,
    #[serde(default)]
    rich_text_html: Option<String>,
    is_favorite: bool,
    is_locked: bool,
    created_at: String,
}

struct ClipRecord {
    id: i64,
    source_id: Option<String>,
    content_type: String,
    text_preview: String,
    raw_data: Vec<u8>,
    rich_text_html: Option<String>,
    is_favorite: bool,
    is_locked: bool,
    created_at: String,
    content_hash: String,
}

struct NewClip {
    source_id: Option<String>,
    content_type: &'static str,
    text_preview: String,
    raw_data: Vec<u8>,
    rich_text_html: Option<String>,
    is_locked: bool,
    created_at: Option<String>,
    content_hash: String,
}

struct HistoryImportOutcome {
    imported_count: usize,
    status: String,
    history_available: bool,
}

fn desktop_state(app: &AppHandle) -> &DesktopRuntimeState {
    app.state::<DesktopRuntimeState>().inner()
}

fn main_window(app: &AppHandle) -> Result<WebviewWindow, String> {
    app.get_webview_window(MAIN_WINDOW_LABEL)
        .ok_or_else(|| "Main window is not available.".to_string())
}

fn normalize_shortcut(shortcut: &str) -> Result<String, String> {
    let trimmed = shortcut.trim();
    if trimmed.is_empty() {
        return Err("Shortcut cannot be empty.".to_string());
    }

    trimmed
        .parse::<Shortcut>()
        .map(|shortcut| shortcut.to_string())
        .map_err(|error| format!("Invalid shortcut '{trimmed}': {error}"))
}

fn sanitize_desktop_settings(settings: DesktopSettings) -> DesktopSettings {
    DesktopSettings {
        background_mode_enabled: settings.background_mode_enabled,
        shortcut: normalize_shortcut(&settings.shortcut)
            .unwrap_or_else(|_| DEFAULT_SHORTCUT.to_string()),
        dark_mode_enabled: settings.dark_mode_enabled,
        theme_preset: normalize_theme_preset(&settings.theme_preset),
        launch_on_startup_enabled: settings.launch_on_startup_enabled,
        sensitive_clips_enabled: settings.sensitive_clips_enabled,
        auto_lock_sensitive_clips: settings.auto_lock_sensitive_clips,
        master_password_hash: settings.master_password_hash,
        clip_expiry_enabled: settings.clip_expiry_enabled,
        clip_expiry_days: settings.clip_expiry_days.clamp(1, 365),
    }
}

fn normalize_theme_preset(theme_preset: &str) -> String {
    match theme_preset.trim().to_ascii_lowercase().as_str() {
        "win-slate" => "win-slate".to_string(),
        "nordic-ink" => "nordic-ink".to_string(),
        "aurora" => "aurora".to_string(),
        "ember" => "ember".to_string(),
        "cedar" => "cedar".to_string(),
        "solar-sand" => "solar-sand".to_string(),
        _ => DEFAULT_THEME_PRESET.to_string(),
    }
}

fn settings_path(app: &AppHandle) -> Result<PathBuf, String> {
    let path = app
        .path()
        .app_config_dir()
        .map_err(|error| error.to_string())?;
    Ok(path.join(SETTINGS_FILE_NAME))
}

fn load_desktop_settings(app: &AppHandle) -> DesktopSettings {
    let path = match settings_path(app) {
        Ok(path) => path,
        Err(error) => {
            eprintln!("Failed to resolve settings path: {error}");
            return DesktopSettings::default();
        }
    };

    match fs::read_to_string(path) {
        Ok(contents) => match serde_json::from_str::<DesktopSettings>(&contents) {
            Ok(settings) => sanitize_desktop_settings(settings),
            Err(error) => {
                eprintln!("Failed to parse OmniClip settings: {error}");
                DesktopSettings::default()
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => DesktopSettings::default(),
        Err(error) => {
            eprintln!("Failed to read OmniClip settings: {error}");
            DesktopSettings::default()
        }
    }
}

fn save_desktop_settings_file(app: &AppHandle, settings: &DesktopSettings) -> Result<(), String> {
    let path = settings_path(app)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }

    let payload = serde_json::to_vec_pretty(settings).map_err(|error| error.to_string())?;
    fs::write(path, payload).map_err(|error| error.to_string())
}

fn hash_master_password(password: &str) -> Result<String, String> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|hash| hash.to_string())
        .map_err(|error| error.to_string())
}

fn verify_master_password(hash: &str, password: &str) -> bool {
    PasswordHash::new(hash)
        .ok()
        .and_then(|parsed| {
            Argon2::default()
                .verify_password(password.as_bytes(), &parsed)
                .ok()
        })
        .is_some()
}

fn masked_preview_for_content_type(content_type: &str) -> String {
    match content_type {
        "image" => "Sensitive image hidden".to_string(),
        "url" => "Sensitive link hidden".to_string(),
        _ => "Sensitive text hidden".to_string(),
    }
}

fn is_probably_sensitive_text(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return false;
    }

    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("-----begin") && lower.contains("private key") {
        return true;
    }

    let keyword_hit = [
        "password",
        "passcode",
        "otp",
        "token",
        "secret",
        "api_key",
        "apikey",
        "access_key",
        "private_key",
        "bearer ",
        "session=",
        "cookie",
    ]
    .iter()
    .any(|keyword| lower.contains(keyword));

    if keyword_hit {
        return true;
    }

    if looks_like_url(trimmed)
        || trimmed.contains('\\')
        || trimmed.contains('/') && trimmed.contains(':')
    {
        return false;
    }

    if trimmed.chars().any(char::is_whitespace) {
        return false;
    }

    let length = trimmed.chars().count();
    if !(8..=256).contains(&length) {
        return false;
    }

    let has_lower = trimmed
        .chars()
        .any(|character| character.is_ascii_lowercase());
    let has_upper = trimmed
        .chars()
        .any(|character| character.is_ascii_uppercase());
    let has_digit = trimmed.chars().any(|character| character.is_ascii_digit());
    let has_symbol = trimmed
        .chars()
        .any(|character| !character.is_ascii_alphanumeric());
    let category_count = [has_lower, has_upper, has_digit, has_symbol]
        .into_iter()
        .filter(|value| *value)
        .count();

    let known_token_prefix = [
        "sk-",
        "ghp_",
        "ghu_",
        "ghs_",
        "eyj",
        "xoxb-",
        "xoxp-",
        "xoxa-",
        "api_",
        "pk_",
        "rk_",
        "ssh-rsa",
        "ssh-ed25519",
        "ya29.",
        "akia",
        "asia",
    ]
    .iter()
    .any(|prefix| lower.starts_with(prefix));

    known_token_prefix || category_count >= 3 || (has_digit && has_symbol && length >= 12)
}

fn current_desktop_settings(app: &AppHandle) -> Result<DesktopSettings, String> {
    let mut settings = desktop_state(app)
        .settings
        .lock()
        .map_err(lock_error)?
        .clone();
    if let Ok(enabled) = current_autostart_enabled(app) {
        settings.launch_on_startup_enabled = enabled;
    }
    Ok(settings)
}

fn current_desktop_settings_payload(app: &AppHandle) -> Result<DesktopSettingsPayload, String> {
    current_desktop_settings(app).map(|settings| settings.payload())
}

fn set_desktop_settings(app: &AppHandle, settings: &DesktopSettings) -> Result<(), String> {
    *desktop_state(app).settings.lock().map_err(lock_error)? = settings.clone();
    Ok(())
}

fn is_background_mode_enabled(app: &AppHandle) -> bool {
    desktop_state(app)
        .settings
        .lock()
        .map(|settings| settings.background_mode_enabled)
        .unwrap_or(true)
}

fn apply_desktop_theme(app: &AppHandle, dark_mode_enabled: bool) -> Result<(), String> {
    let theme = if dark_mode_enabled {
        Theme::Dark
    } else {
        Theme::Light
    };

    app.set_theme(Some(theme));

    if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        window
            .set_theme(Some(theme))
            .map_err(|error| error.to_string())?;

        #[cfg(target_os = "windows")]
        {
            let window_effect = if dark_mode_enabled {
                Effect::MicaDark
            } else {
                Effect::MicaLight
            };

            let _ = window.set_effects(Option::<tauri::utils::config::WindowEffectsConfig>::None);

            if let Err(error) =
                window.set_effects(Some(EffectsBuilder::new().effect(window_effect).build()))
            {
                eprintln!("Failed to apply OmniClip window effect: {error}");
            }
        }
    }

    Ok(())
}

#[cfg(target_os = "windows")]
fn launched_from_packaged_startup_task() -> bool {
    let Ok(activated_args) = AppInstance::GetActivatedEventArgs() else {
        return false;
    };

    let Ok(kind) = activated_args.Kind() else {
        return false;
    };

    if kind != ActivationKind::StartupTask {
        return false;
    }

    let Ok(startup_args) = activated_args.cast::<IStartupTaskActivatedEventArgs>() else {
        return false;
    };

    startup_args
        .TaskId()
        .map(|task_id| {
            task_id
                .to_string()
                .eq_ignore_ascii_case(PACKAGED_STARTUP_TASK_ID)
        })
        .unwrap_or(false)
}

#[cfg(not(target_os = "windows"))]
fn launched_from_packaged_startup_task() -> bool {
    false
}

#[cfg(target_os = "windows")]
fn packaged_startup_task() -> Result<Option<StartupTask>, String> {
    if Package::Current().is_err() {
        return Ok(None);
    }

    StartupTask::GetAsync(&HSTRING::from(PACKAGED_STARTUP_TASK_ID))
        .map_err(|error| {
            format!(
                "OmniClip is running as a packaged app, but the MSIX manifest is missing startup task '{PACKAGED_STARTUP_TASK_ID}': {error}"
            )
        })?
        .get()
        .map(Some)
        .map_err(|error| {
            format!(
                "OmniClip could not open packaged startup task '{PACKAGED_STARTUP_TASK_ID}'. Add the windows.startupTask extension to the MSIX manifest: {error}"
            )
        })
}

#[cfg(not(target_os = "windows"))]
fn packaged_startup_task() -> Result<Option<()>, String> {
    Ok(None)
}

#[cfg(target_os = "windows")]
fn packaged_autostart_enabled() -> Result<Option<bool>, String> {
    let Some(startup_task) = packaged_startup_task()? else {
        return Ok(None);
    };

    let enabled = matches!(
        startup_task.State().map_err(|error| error.to_string())?,
        StartupTaskState::Enabled | StartupTaskState::EnabledByPolicy
    );

    Ok(Some(enabled))
}

#[cfg(not(target_os = "windows"))]
fn packaged_autostart_enabled() -> Result<Option<bool>, String> {
    Ok(None)
}

#[cfg(target_os = "windows")]
fn apply_packaged_autostart_setting(enabled: bool) -> Result<Option<bool>, String> {
    let Some(startup_task) = packaged_startup_task()? else {
        return Ok(None);
    };

    if enabled {
        let next_state = match startup_task.State().map_err(|error| error.to_string())? {
            StartupTaskState::Disabled => startup_task
                .RequestEnableAsync()
                .map_err(|error| error.to_string())?
                .get()
                .map_err(|error| error.to_string())?,
            state => state,
        };

        return match next_state {
            StartupTaskState::Enabled | StartupTaskState::EnabledByPolicy => Ok(Some(true)),
            StartupTaskState::DisabledByUser => Err(
                "Windows has OmniClip startup disabled for this packaged app. Re-enable it in Task Manager > Startup apps, then save the setting again."
                    .to_string(),
            ),
            StartupTaskState::DisabledByPolicy => Err(
                "Windows policy is blocking packaged startup tasks for OmniClip.".to_string(),
            ),
            StartupTaskState::Disabled => Ok(Some(false)),
            other => Err(format!(
                "Windows returned an unexpected packaged startup state for OmniClip: {}.",
                other.0
            )),
        };
    }

    startup_task.Disable().map_err(|error| error.to_string())?;
    let still_enabled = matches!(
        startup_task.State().map_err(|error| error.to_string())?,
        StartupTaskState::Enabled | StartupTaskState::EnabledByPolicy
    );
    Ok(Some(still_enabled))
}

#[cfg(not(target_os = "windows"))]
fn apply_packaged_autostart_setting(_enabled: bool) -> Result<Option<bool>, String> {
    Ok(None)
}

fn current_autostart_enabled(app: &AppHandle) -> Result<bool, String> {
    if cfg!(debug_assertions) {
        return Ok(false);
    }

    if let Some(enabled) = packaged_autostart_enabled()? {
        return Ok(enabled);
    }

    app.autolaunch()
        .is_enabled()
        .map_err(|error| error.to_string())
}

fn apply_autostart_setting(app: &AppHandle, enabled: bool) -> Result<bool, String> {
    let autostart = app.autolaunch();

    if cfg!(debug_assertions) {
        if autostart.is_enabled().unwrap_or(false) {
            let _ = autostart.disable();
        }
        return Ok(false);
    }

    if let Some(next_state) = apply_packaged_autostart_setting(enabled)? {
        return Ok(next_state);
    }

    let current = autostart.is_enabled().map_err(|error| error.to_string())?;

    if enabled && !current {
        autostart.enable().map_err(|error| error.to_string())?;
    } else if !enabled && current {
        autostart.disable().map_err(|error| error.to_string())?;
    }

    autostart.is_enabled().map_err(|error| error.to_string())
}

fn register_app_shortcut(app: &AppHandle, shortcut: &str) -> Result<String, String> {
    let normalized_shortcut = normalize_shortcut(shortcut)?;
    let parsed_shortcut = normalized_shortcut
        .parse::<Shortcut>()
        .map_err(|error| error.to_string())?;
    let desktop = desktop_state(app);
    let mut active_shortcut = desktop.active_shortcut.lock().map_err(lock_error)?;

    if active_shortcut
        .as_deref()
        .map(|registered| registered.eq_ignore_ascii_case(&normalized_shortcut))
        .unwrap_or(false)
    {
        return Ok(normalized_shortcut);
    }

    if !app.global_shortcut().is_registered(parsed_shortcut.clone()) {
        app.global_shortcut()
            .on_shortcut(parsed_shortcut, move |app, _, event| {
                if event.state == ShortcutState::Pressed {
                    if let Err(error) = toggle_quick_window(app) {
                        eprintln!("Failed to toggle OmniClip with shortcut: {error}");
                    }
                }
            })
            .map_err(|error| error.to_string())?;
    }

    if let Some(previous_shortcut) = active_shortcut.clone() {
        if previous_shortcut != normalized_shortcut {
            if let Ok(previous_parsed_shortcut) = previous_shortcut.parse::<Shortcut>() {
                if app
                    .global_shortcut()
                    .is_registered(previous_parsed_shortcut.clone())
                {
                    app.global_shortcut()
                        .unregister(previous_parsed_shortcut)
                        .map_err(|error| error.to_string())?;
                }
            }
        }
    }

    *active_shortcut = Some(normalized_shortcut.clone());
    Ok(normalized_shortcut)
}

fn set_window_presentation(
    app: &AppHandle,
    presentation: WindowPresentation,
) -> Result<(), String> {
    *desktop_state(app).presentation.lock().map_err(lock_error)? = presentation;
    Ok(())
}

#[cfg(target_os = "windows")]
fn remember_foreground_window(app: &AppHandle) {
    let handle = unsafe { GetForegroundWindow() };
    if handle.0.is_null() {
        return;
    }

    if let Ok(mut target_window) = desktop_state(app).last_target_window.lock() {
        *target_window = Some(handle.0 as isize);
    }
}

#[cfg(not(target_os = "windows"))]
fn remember_foreground_window(_app: &AppHandle) {}

fn maybe_capture_target_window(window: &WebviewWindow, app: &AppHandle) {
    let should_capture = match (window.is_visible(), window.is_minimized()) {
        (Ok(is_visible), Ok(is_minimized)) => !is_visible || is_minimized,
        _ => true,
    };

    if should_capture {
        remember_foreground_window(app);
    }
}

fn show_full_window(app: &AppHandle) -> Result<(), String> {
    let window = main_window(app)?;
    maybe_capture_target_window(&window, app);

    window
        .set_always_on_top(false)
        .map_err(|error| error.to_string())?;
    window
        .set_min_size(Some(LogicalSize::new(
            FULL_WINDOW_MIN_WIDTH,
            FULL_WINDOW_MIN_HEIGHT,
        )))
        .map_err(|error| error.to_string())?;
    window
        .set_size(LogicalSize::new(FULL_WINDOW_WIDTH, FULL_WINDOW_HEIGHT))
        .map_err(|error| error.to_string())?;
    let _ = window.unminimize();
    window.center().map_err(|error| error.to_string())?;
    window.show().map_err(|error| error.to_string())?;
    window.set_focus().map_err(|error| error.to_string())?;
    emit_window_visibility(app, true);

    set_window_presentation(app, WindowPresentation::Full)
}

fn show_quick_window(app: &AppHandle) -> Result<(), String> {
    let window = main_window(app)?;
    maybe_capture_target_window(&window, app);

    window
        .set_always_on_top(true)
        .map_err(|error| error.to_string())?;
    window
        .set_min_size(Some(LogicalSize::new(
            QUICK_WINDOW_MIN_WIDTH,
            QUICK_WINDOW_MIN_HEIGHT,
        )))
        .map_err(|error| error.to_string())?;
    window
        .set_size(LogicalSize::new(QUICK_WINDOW_WIDTH, QUICK_WINDOW_HEIGHT))
        .map_err(|error| error.to_string())?;
    let _ = window.unminimize();
    window.center().map_err(|error| error.to_string())?;
    window.show().map_err(|error| error.to_string())?;
    window.set_focus().map_err(|error| error.to_string())?;
    emit_window_visibility(app, true);

    set_window_presentation(app, WindowPresentation::Quick)
}

fn hide_main_window(app: &AppHandle) -> Result<(), String> {
    main_window(app)?.hide().map_err(|error| error.to_string())?;
    emit_window_visibility(app, false);
    Ok(())
}

fn emit_window_visibility(app: &AppHandle, is_visible: bool) {
    let _ = app.emit(WINDOW_VISIBILITY_EVENT, is_visible);
}

fn toggle_quick_window(app: &AppHandle) -> Result<(), String> {
    let window = main_window(app)?;
    let is_visible = window.is_visible().map_err(|error| error.to_string())?;
    let is_minimized = window.is_minimized().map_err(|error| error.to_string())?;

    if is_visible && !is_minimized {
        hide_main_window(app)
    } else {
        show_quick_window(app)
    }
}

fn quit_app(app: &AppHandle) {
    desktop_state(app).is_quitting.store(true, Ordering::SeqCst);
    app.exit(0);
}

fn setup_system_tray(app: &mut App) -> tauri::Result<()> {
    let open_quick_item = MenuItem::with_id(
        app,
        TRAY_MENU_OPEN_QUICK_ID,
        "Open Quick Window",
        true,
        None::<&str>,
    )?;
    let open_full_item = MenuItem::with_id(
        app,
        TRAY_MENU_OPEN_FULL_ID,
        "Open Full Window",
        true,
        None::<&str>,
    )?;
    let hide_item = MenuItem::with_id(app, TRAY_MENU_HIDE_ID, "Hide OmniClip", true, None::<&str>)?;
    let quit_item = MenuItem::with_id(app, TRAY_MENU_QUIT_ID, "Quit OmniClip", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[&open_quick_item, &open_full_item, &hide_item, &quit_item],
    )?;

    let mut tray_builder = TrayIconBuilder::with_id(TRAY_ICON_ID)
        .menu(&menu)
        .tooltip("OmniClip")
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            TRAY_MENU_OPEN_QUICK_ID => {
                if let Err(error) = show_quick_window(app) {
                    eprintln!("Failed to open the quick window: {error}");
                }
            }
            TRAY_MENU_OPEN_FULL_ID => {
                if let Err(error) = show_full_window(app) {
                    eprintln!("Failed to open the full window: {error}");
                }
            }
            TRAY_MENU_HIDE_ID => {
                if let Err(error) = hide_main_window(app) {
                    eprintln!("Failed to hide OmniClip: {error}");
                }
            }
            TRAY_MENU_QUIT_ID => quit_app(app),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let app = tray.app_handle();
                if let Err(error) = toggle_quick_window(app) {
                    eprintln!("Failed to toggle OmniClip from the tray: {error}");
                }
            }
        });

    if let Some(icon) = app.default_window_icon().cloned() {
        tray_builder = tray_builder.icon(icon);
    }

    let _tray = tray_builder.build(app)?;
    Ok(())
}

#[cfg(target_os = "windows")]
fn current_target_window(app: &AppHandle) -> Result<Option<isize>, String> {
    desktop_state(app)
        .last_target_window
        .lock()
        .map_err(lock_error)
        .map(|target| *target)
}

#[cfg(not(target_os = "windows"))]
fn current_target_window(_app: &AppHandle) -> Result<Option<isize>, String> {
    Ok(None)
}

#[cfg(target_os = "windows")]
fn validate_target_window(handle_value: isize) -> Result<HWND, String> {
    let handle = HWND(handle_value as *mut _);
    if handle.0.is_null() {
        return Err("There is no previously focused app to paste into yet.".to_string());
    }

    if unsafe { !IsWindow(Some(handle)).as_bool() } {
        return Err("The previous app window is no longer available for paste.".to_string());
    }

    Ok(handle)
}

#[cfg(target_os = "windows")]
fn keyboard_input(vk: VIRTUAL_KEY, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                dwFlags: flags,
                ..Default::default()
            },
        },
    }
}

#[cfg(target_os = "windows")]
fn send_ctrl_v() {
    let inputs = [
        keyboard_input(VK_CONTROL, KEYBD_EVENT_FLAGS(0)),
        keyboard_input(VIRTUAL_KEY(u16::from(b'V')), KEYBD_EVENT_FLAGS(0)),
        keyboard_input(VIRTUAL_KEY(u16::from(b'V')), KEYEVENTF_KEYUP),
        keyboard_input(VK_CONTROL, KEYEVENTF_KEYUP),
    ];

    unsafe {
        let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

#[cfg(target_os = "windows")]
fn paste_into_target_window(handle_value: isize) {
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(90));

        let Ok(handle) = validate_target_window(handle_value) else {
            return;
        };

        unsafe {
            if IsIconic(handle).as_bool() {
                let _ = ShowWindow(handle, SW_RESTORE);
            }
            let _ = BringWindowToTop(handle);
            let _ = SetForegroundWindow(handle);
        }

        thread::sleep(Duration::from_millis(70));
        send_ctrl_v();
    });
}

#[cfg(not(target_os = "windows"))]
fn paste_into_target_window(_handle_value: isize) {}

#[tauri::command]
fn get_backend_status(state: State<'_, AppState>) -> Result<BackendStatus, String> {
    let runtime = state.runtime.lock().map_err(lock_error)?.clone();

    Ok(BackendStatus {
        database_path: state.db_path.display().to_string(),
        total_clips: total_clip_count(&state.db_path)?,
        listener_mode: runtime.listener_mode,
        poll_interval_ms: POLL_INTERVAL.as_millis() as u64,
        history_status: runtime.history_status,
        imported_history_items: runtime.imported_history_items,
    })
}

#[tauri::command]
fn list_clips(
    state: State<'_, AppState>,
    search: Option<String>,
    limit: Option<usize>,
) -> Result<Vec<ClipSummary>, String> {
    let requested_limit = limit.map(|value| value.clamp(1, 5_000));
    fetch_clips(&state.db_path, search.as_deref(), requested_limit)
}

#[tauri::command]
fn get_clip_detail(state: State<'_, AppState>, id: i64) -> Result<ClipDetail, String> {
    let clip = fetch_clip_record(&state.db_path, id)?;
    let preview = if clip.is_locked {
        masked_preview_for_content_type(&clip.content_type)
    } else {
        clip.text_preview.clone()
    };

    if clip.content_type == "image" && !clip.is_locked {
        let image = image::load_from_memory(&clip.raw_data).map_err(|error| error.to_string())?;
        let (width, height) = image.dimensions();

        Ok(ClipDetail {
            id: clip.id,
            source_id: clip.source_id,
            content_type: clip.content_type,
            text_preview: preview,
            full_text: None,
            rich_text_html: None,
            image_data_url: Some(bytes_to_data_url(&clip.raw_data)),
            image_width: Some(width),
            image_height: Some(height),
            is_favorite: clip.is_favorite,
            is_locked: clip.is_locked,
            created_at: clip.created_at,
            byte_size: clip.raw_data.len(),
        })
    } else {
        let byte_size = clip.raw_data.len()
            + clip
                .rich_text_html
                .as_ref()
                .map(|html| html.len())
                .unwrap_or(0);
        let full_text = if clip.is_locked {
            None
        } else {
            Some(String::from_utf8(clip.raw_data).map_err(|error| error.to_string())?)
        };
        let rich_text_html = if clip.is_locked {
            None
        } else {
            clip.rich_text_html.and_then(normalize_rich_text_html)
        };

        Ok(ClipDetail {
            id: clip.id,
            source_id: clip.source_id,
            content_type: clip.content_type,
            text_preview: preview,
            full_text,
            rich_text_html,
            image_data_url: None,
            image_width: None,
            image_height: None,
            is_favorite: clip.is_favorite,
            is_locked: clip.is_locked,
            created_at: clip.created_at,
            byte_size,
        })
    }
}

fn restore_clip_record(app: &AppHandle, state: &AppState, id: i64) -> Result<ClipRecord, String> {
    let clip = fetch_clip_record(&state.db_path, id)?;
    if clip.is_locked {
        return Err("Unlock this sensitive clip before copying or pasting it.".to_string());
    }
    let clip_hash = clip.content_hash.clone();

    let restore_result = if let Some(source_id) = clip.source_id.as_deref() {
        set_suppressed_hash(&state.suppressed_hash, Some(clip_hash.clone()))?;

        match restore_windows_history_item(app, source_id) {
            Ok(()) => Ok(()),
            Err(_) => {
                set_suppressed_hash(&state.suppressed_hash, Some(clip_hash.clone()))?;
                restore_clip_with_arboard(&clip, &state.clipboard_lock)
            }
        }
    } else {
        set_suppressed_hash(&state.suppressed_hash, Some(clip_hash.clone()))?;
        restore_clip_with_arboard(&clip, &state.clipboard_lock)
    };

    if let Err(error) = restore_result {
        let _ = set_suppressed_hash(&state.suppressed_hash, None);
        return Err(error);
    }

    Ok(clip)
}

#[tauri::command]
fn activate_clip(app: AppHandle, state: State<'_, AppState>, id: i64) -> Result<String, String> {
    let clip = restore_clip_record(&app, state.inner(), id)?;

    Ok(match clip.content_type.as_str() {
        "image" => "Image copied back to the clipboard.".to_string(),
        "url" => "Link copied back to the clipboard.".to_string(),
        _ => "Text copied back to the clipboard.".to_string(),
    })
}

#[tauri::command]
fn paste_clip(app: AppHandle, state: State<'_, AppState>, id: i64) -> Result<String, String> {
    let target_window = current_target_window(&app)?.ok_or_else(|| {
        "No previous app is ready for paste yet. Open OmniClip with the shortcut from the app you want to paste into."
            .to_string()
    })?;

    #[cfg(target_os = "windows")]
    let _ = validate_target_window(target_window)?;

    let clip = restore_clip_record(&app, state.inner(), id)?;
    hide_main_window(&app)?;
    paste_into_target_window(target_window);

    Ok(match clip.content_type.as_str() {
        "image" => "Image pasted back into the previous app.".to_string(),
        "url" => "Link pasted back into the previous app.".to_string(),
        _ => "Text pasted back into the previous app.".to_string(),
    })
}

#[tauri::command]
fn copy_text_value(
    app: AppHandle,
    state: State<'_, AppState>,
    text: String,
) -> Result<String, String> {
    if text.trim().is_empty() {
        return Err("There is nothing to copy yet.".to_string());
    }

    let content_hash = compute_content_hash("text", text.as_bytes(), None);
    let clip = text_to_clip(text.clone())
        .ok_or_else(|| "There is nothing to save in OmniClip history.".to_string())?;
    set_suppressed_hash(&state.suppressed_hash, Some(content_hash))?;

    let copy_result = (|| {
        let _guard = state.clipboard_lock.lock().map_err(lock_error)?;
        let mut clipboard = Clipboard::new().map_err(|error| error.to_string())?;
        clipboard.set_text(text).map_err(|error| error.to_string())
    })();

    if let Err(error) = copy_result {
        let _ = set_suppressed_hash(&state.suppressed_hash, None);
        return Err(error);
    }

    match insert_clip_if_new(&state.db_path, clip)? {
        Some(saved_clip) => {
            let _ = app.emit("clip-added", saved_clip);
        }
        None => {
            // The listener suppression already consumed the live clipboard echo.
        }
    }

    Ok("Path copied to the clipboard and saved in OmniClip.".to_string())
}

#[tauri::command]
fn set_favorite(state: State<'_, AppState>, id: i64, is_favorite: bool) -> Result<(), String> {
    let connection = open_connection(&state.db_path)?;
    connection
        .execute(
            "UPDATE clips SET is_favorite = ?1 WHERE id = ?2",
            params![if is_favorite { 1 } else { 0 }, id],
        )
        .map_err(|error| error.to_string())?;

    Ok(())
}

#[tauri::command]
fn set_clip_lock(
    app: AppHandle,
    state: State<'_, AppState>,
    id: i64,
    is_locked: bool,
    password: Option<String>,
) -> Result<String, String> {
    let settings = current_desktop_settings(&app)?;
    let hash = settings.master_password_hash.as_deref();

    if hash.is_none() {
        return Err(
            "Set a master password in Settings before locking sensitive clips.".to_string(),
        );
    }

    if !is_locked {
        let supplied_password = password.unwrap_or_default();
        if supplied_password.trim().is_empty() {
            return Err("Enter your master password to unlock this clip.".to_string());
        }

        if !verify_master_password(hash.unwrap_or_default(), supplied_password.trim()) {
            return Err("The master password is incorrect.".to_string());
        }
    }

    let connection = open_connection(&state.db_path)?;
    let updated_rows = connection
        .execute(
            "UPDATE clips SET is_locked = ?1 WHERE id = ?2",
            params![if is_locked { 1 } else { 0 }, id],
        )
        .map_err(|error| error.to_string())?;

    if updated_rows == 0 {
        return Err("That clip no longer exists.".to_string());
    }

    Ok(if is_locked {
        "Clip locked.".to_string()
    } else {
        "Clip unlocked.".to_string()
    })
}

#[tauri::command]
fn export_clip(
    state: State<'_, AppState>,
    id: i64,
    destination_path: String,
) -> Result<String, String> {
    let clip = fetch_clip_record(&state.db_path, id)?;
    if clip.is_locked {
        return Err("Unlock this sensitive clip before saving it.".to_string());
    }
    let destination = PathBuf::from(destination_path);

    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }

    if clip.content_type == "image" {
        fs::write(&destination, &clip.raw_data).map_err(|error| error.to_string())?;
    } else {
        let text = String::from_utf8(clip.raw_data).map_err(|error| error.to_string())?;
        fs::write(&destination, text).map_err(|error| error.to_string())?;
    }

    Ok(destination.display().to_string())
}

#[tauri::command]
fn export_history_archive(
    state: State<'_, AppState>,
    destination_path: String,
) -> Result<HistoryArchiveExportResult, String> {
    let clips = fetch_all_clip_records(&state.db_path)?;
    let destination = PathBuf::from(destination_path);

    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }

    let archive = HistoryArchiveFile {
        format_version: 1,
        exported_at: Utc::now().format("%Y-%m-%d %H:%M:%S").to_string(),
        clips: clips
            .into_iter()
            .map(|clip| ArchivedClip {
                content_type: clip.content_type,
                text_preview: clip.text_preview,
                raw_data_base64: BASE64.encode(clip.raw_data),
                rich_text_html: clip.rich_text_html,
                is_favorite: clip.is_favorite,
                is_locked: clip.is_locked,
                created_at: clip.created_at,
            })
            .collect(),
    };

    let exported_count = archive.clips.len();
    let payload = serde_json::to_vec_pretty(&archive).map_err(|error| error.to_string())?;
    fs::write(&destination, payload).map_err(|error| error.to_string())?;

    Ok(HistoryArchiveExportResult {
        destination_path: destination.display().to_string(),
        exported_count,
        message: format!("Exported {exported_count} clip(s) to a backup file."),
    })
}

#[tauri::command]
fn import_history_archive(
    state: State<'_, AppState>,
    source_path: String,
) -> Result<HistoryArchiveImportResult, String> {
    let source = PathBuf::from(source_path);
    let payload = fs::read_to_string(&source).map_err(|error| error.to_string())?;
    let archive: HistoryArchiveFile = serde_json::from_str(&payload)
        .map_err(|error| format!("Invalid OmniClip backup: {error}"))?;

    if archive.format_version != 1 {
        return Err(format!(
            "Unsupported backup format version {}.",
            archive.format_version
        ));
    }

    let has_existing_history = total_clip_count(&state.db_path)? > 0;
    let mut imported_count = 0usize;

    for archived_clip in archive.clips.into_iter().rev() {
        let raw_data = BASE64
            .decode(archived_clip.raw_data_base64.as_bytes())
            .map_err(|error| format!("Backup file contains invalid clip data: {error}"))?;

        let clip = archived_clip_to_new_clip(&archived_clip, raw_data, has_existing_history)?;
        upsert_clip(&state.db_path, clip, archived_clip.is_favorite)?;
        imported_count += 1;
    }

    let total_clips = total_clip_count(&state.db_path)?;
    let message = if has_existing_history {
        format!(
            "Imported {imported_count} clip(s) from backup and moved them to the top of history."
        )
    } else {
        format!("Imported {imported_count} clip(s) from backup.")
    };

    {
        let mut runtime = state.runtime.lock().map_err(lock_error)?;
        runtime.history_status = message.clone();
    }

    Ok(HistoryArchiveImportResult {
        imported_count,
        total_clips,
        message,
    })
}

#[tauri::command]
fn delete_clip(state: State<'_, AppState>, id: i64) -> Result<String, String> {
    let connection = open_connection(&state.db_path)?;
    let deleted_rows = connection
        .execute("DELETE FROM clips WHERE id = ?1", params![id])
        .map_err(|error| error.to_string())?;

    if deleted_rows == 0 {
        return Err("That clip no longer exists.".to_string());
    }

    Ok("Clip deleted from OmniClip history.".to_string())
}

#[tauri::command]
fn clear_clip_history(app: AppHandle, state: State<'_, AppState>) -> Result<String, String> {
    clear_all_clips(&state.db_path)?;
    set_suppressed_hash(&state.suppressed_hash, None)?;

    let clipboard_cleared = match state.clipboard_lock.lock() {
        Ok(_guard) => Clipboard::new()
            .and_then(|mut clipboard| clipboard.clear())
            .is_ok(),
        Err(_) => false,
    };

    let windows_history_cleared = match clear_windows_clipboard_state(&app) {
        Ok(was_cleared) => was_cleared,
        Err(error) => {
            eprintln!("Failed to fully clear the Windows clipboard state: {error}");
            false
        }
    };

    let status_message = match (clipboard_cleared, windows_history_cleared) {
        (true, true) => {
            "OmniClip history, the current clipboard, and Windows clipboard history were cleared."
        }
        (true, false) => "OmniClip history was cleared and the current clipboard was reset.",
        (false, true) => "OmniClip history was cleared and Windows clipboard history was cleared.",
        (false, false) => "OmniClip history was cleared.",
    }
    .to_string();

    {
        let mut runtime = state.runtime.lock().map_err(lock_error)?;
        runtime.history_status = status_message.clone();
        runtime.imported_history_items = 0;
    }

    Ok(status_message)
}

#[tauri::command]
fn refresh_windows_history(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<HistoryRefreshResult, String> {
    let outcome = import_windows_history_blocking(&app, &state.db_path)?;
    let total_clips = total_clip_count(&state.db_path)?;

    {
        let mut runtime = state.runtime.lock().map_err(lock_error)?;
        runtime.history_status = outcome.status.clone();
        runtime.imported_history_items = outcome.imported_count;
        runtime.listener_mode = build_listener_mode(outcome.history_available);
    }

    Ok(HistoryRefreshResult {
        imported_count: outcome.imported_count,
        history_status: outcome.status,
        total_clips,
    })
}

#[tauri::command]
fn get_desktop_settings(app: AppHandle) -> Result<DesktopSettingsPayload, String> {
    current_desktop_settings_payload(&app)
}

#[tauri::command]
fn preview_desktop_theme(app: AppHandle, dark_mode_enabled: bool) -> Result<(), String> {
    apply_desktop_theme(&app, dark_mode_enabled)
}

#[tauri::command]
fn update_desktop_settings(
    app: AppHandle,
    background_mode_enabled: bool,
    shortcut: String,
    dark_mode_enabled: bool,
    theme_preset: String,
    launch_on_startup_enabled: bool,
    sensitive_clips_enabled: bool,
    auto_lock_sensitive_clips: bool,
    master_password: Option<String>,
    clip_expiry_enabled: bool,
    clip_expiry_days: u32,
) -> Result<DesktopSettingsPayload, String> {
    let current_settings = current_desktop_settings(&app)?;
    let normalized_shortcut = register_app_shortcut(&app, &shortcut)?;
    let autostart_enabled = apply_autostart_setting(&app, launch_on_startup_enabled)?;
    let next_master_password = master_password
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());

    if let Some(password) = next_master_password {
        if password.chars().count() < 4 {
            return Err("Use a master password with at least 4 characters.".to_string());
        }
    }

    let master_password_hash = match next_master_password {
        Some(password) => Some(hash_master_password(password)?),
        None => current_settings.master_password_hash.clone(),
    };

    if sensitive_clips_enabled && master_password_hash.is_none() {
        return Err("Set a master password before enabling sensitive clip protection.".to_string());
    }

    let settings = sanitize_desktop_settings(DesktopSettings {
        background_mode_enabled,
        shortcut: normalized_shortcut,
        dark_mode_enabled,
        theme_preset,
        launch_on_startup_enabled: autostart_enabled,
        sensitive_clips_enabled,
        auto_lock_sensitive_clips,
        master_password_hash,
        clip_expiry_enabled,
        clip_expiry_days,
    });

    set_desktop_settings(&app, &settings)?;
    save_desktop_settings_file(&app, &settings)?;
    apply_desktop_theme(&app, settings.dark_mode_enabled)?;

    if settings.clip_expiry_enabled {
        let db_path = resolve_database_path(&app).map_err(|error| error.to_string())?;
        let deleted_count = delete_expired_clips(&db_path, &settings)?;
        if deleted_count > 0 {
            let app_state = app.state::<AppState>();
            let mut runtime = app_state.runtime.lock().map_err(lock_error)?;
            runtime.history_status = format!(
                "Cleaned up {deleted_count} expired clip(s) using the current retention rule."
            );
        }
    }

    Ok(settings.payload())
}

fn resolve_database_path(app: &AppHandle) -> Result<PathBuf, std::io::Error> {
    let app_data_dir = app
        .path()
        .app_data_dir()
        .map_err(|error| std::io::Error::other(error.to_string()))?;

    fs::create_dir_all(&app_data_dir)?;
    Ok(app_data_dir.join(DATABASE_FILE_NAME))
}

fn open_connection(db_path: &Path) -> Result<Connection, String> {
    let connection = Connection::open(db_path).map_err(|error| error.to_string())?;

    connection
        .pragma_update(None, "journal_mode", "WAL")
        .map_err(|error| error.to_string())?;
    connection
        .pragma_update(None, "synchronous", "NORMAL")
        .map_err(|error| error.to_string())?;

    Ok(connection)
}

fn initialize_database(db_path: &Path) -> Result<(), String> {
    let connection = open_connection(db_path)?;

    connection
        .execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS clips (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                source_id TEXT,
                content_type TEXT NOT NULL CHECK(content_type IN ('text', 'url', 'image')),
                text_preview TEXT NOT NULL,
                raw_data BLOB NOT NULL,
                rich_text_html TEXT,
                is_favorite INTEGER NOT NULL DEFAULT 0,
                is_locked INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
                content_hash TEXT NOT NULL DEFAULT ''
            );

            CREATE INDEX IF NOT EXISTS idx_clips_created_at ON clips(created_at DESC);
            CREATE INDEX IF NOT EXISTS idx_clips_favorite_created_at ON clips(is_favorite DESC, created_at DESC);

            CREATE VIRTUAL TABLE IF NOT EXISTS clips_fts USING fts5(
                text_preview,
                content='clips',
                content_rowid='id'
            );

            CREATE TRIGGER IF NOT EXISTS clips_ai AFTER INSERT ON clips BEGIN
                INSERT INTO clips_fts(rowid, text_preview) VALUES (new.id, new.text_preview);
            END;

            CREATE TRIGGER IF NOT EXISTS clips_ad AFTER DELETE ON clips BEGIN
                INSERT INTO clips_fts(clips_fts, rowid, text_preview)
                VALUES ('delete', old.id, old.text_preview);
            END;

            CREATE TRIGGER IF NOT EXISTS clips_au AFTER UPDATE OF text_preview ON clips BEGIN
                INSERT INTO clips_fts(clips_fts, rowid, text_preview)
                VALUES ('delete', old.id, old.text_preview);
                INSERT INTO clips_fts(rowid, text_preview) VALUES (new.id, new.text_preview);
            END;
            "#,
        )
        .map_err(|error| error.to_string())?;

    ensure_column_exists(&connection, "source_id", "TEXT")?;
    ensure_column_exists(&connection, "content_hash", "TEXT NOT NULL DEFAULT ''")?;
    ensure_column_exists(&connection, "rich_text_html", "TEXT")?;
    ensure_column_exists(&connection, "is_locked", "INTEGER NOT NULL DEFAULT 0")?;
    connection
        .execute(
            "CREATE UNIQUE INDEX IF NOT EXISTS idx_clips_source_id ON clips(source_id) WHERE source_id IS NOT NULL",
            [],
        )
        .map_err(|error| error.to_string())?;
    backfill_clip_hashes(&connection)?;
    collapse_duplicate_clips(&connection)?;

    connection
        .execute("INSERT INTO clips_fts(clips_fts) VALUES ('rebuild')", [])
        .map_err(|error| error.to_string())?;

    Ok(())
}

fn clear_all_clips(db_path: &Path) -> Result<(), String> {
    let mut connection = open_connection(db_path)?;
    let transaction = connection
        .transaction()
        .map_err(|error| error.to_string())?;

    transaction
        .execute("DELETE FROM clips", [])
        .map_err(|error| error.to_string())?;
    transaction
        .execute("DELETE FROM sqlite_sequence WHERE name = 'clips'", [])
        .map_err(|error| error.to_string())?;
    transaction
        .execute("INSERT INTO clips_fts(clips_fts) VALUES ('rebuild')", [])
        .map_err(|error| error.to_string())?;

    transaction.commit().map_err(|error| error.to_string())
}

fn ensure_column_exists(
    connection: &Connection,
    column_name: &str,
    definition: &str,
) -> Result<(), String> {
    let mut statement = connection
        .prepare("PRAGMA table_info(clips)")
        .map_err(|error| error.to_string())?;

    let columns = statement
        .query_map([], |row| row.get::<_, String>("name"))
        .map_err(|error| error.to_string())?;

    for column in columns {
        if column.map_err(|error| error.to_string())? == column_name {
            return Ok(());
        }
    }

    connection
        .execute(
            &format!("ALTER TABLE clips ADD COLUMN {column_name} {definition}"),
            [],
        )
        .map_err(|error| error.to_string())?;

    Ok(())
}

fn backfill_clip_hashes(connection: &Connection) -> Result<(), String> {
    let mut statement = connection
        .prepare(
            r#"
            SELECT id, content_type, raw_data, rich_text_html
            FROM clips
            WHERE content_hash = ''
            "#,
        )
        .map_err(|error| error.to_string())?;

    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Vec<u8>>(2)?,
                row.get::<_, Option<String>>(3)?,
            ))
        })
        .map_err(|error| error.to_string())?;

    let mut pending_updates = Vec::new();
    for row in rows {
        pending_updates.push(row.map_err(|error| error.to_string())?);
    }

    for (id, content_type, raw_data, rich_text_html) in pending_updates {
        let content_hash =
            compute_content_hash(&content_type, &raw_data, rich_text_html.as_deref());
        connection
            .execute(
                "UPDATE clips SET content_hash = ?1 WHERE id = ?2",
                params![content_hash, id],
            )
            .map_err(|error| error.to_string())?;
    }

    Ok(())
}

fn collapse_duplicate_clips(connection: &Connection) -> Result<(), String> {
    let mut statement = connection
        .prepare(
            r#"
            SELECT id, content_hash, source_id
            FROM clips
            WHERE content_hash <> ''
            ORDER BY content_hash, is_favorite DESC, created_at DESC, id DESC
            "#,
        )
        .map_err(|error| error.to_string())?;

    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
            ))
        })
        .map_err(|error| error.to_string())?;

    let mut current_hash: Option<String> = None;
    let mut keeper_id = 0i64;
    let mut keeper_source_id: Option<String> = None;
    let mut preferred_source_id: Option<String> = None;
    let mut duplicate_ids = Vec::new();

    let finalize_group = |connection: &Connection,
                          keeper_id: i64,
                          keeper_source_id: &Option<String>,
                          preferred_source_id: &Option<String>,
                          duplicate_ids: &[i64]|
     -> Result<(), String> {
        if duplicate_ids.is_empty() {
            return Ok(());
        }

        for duplicate_id in duplicate_ids {
            connection
                .execute("DELETE FROM clips WHERE id = ?1", params![duplicate_id])
                .map_err(|error| error.to_string())?;
        }

        if keeper_source_id.is_none() && preferred_source_id.is_some() {
            connection
                .execute(
                    "UPDATE clips SET source_id = ?1 WHERE id = ?2",
                    params![preferred_source_id, keeper_id],
                )
                .map_err(|error| error.to_string())?;
        }

        Ok(())
    };

    for row in rows {
        let (id, content_hash, source_id) = row.map_err(|error| error.to_string())?;

        match current_hash.as_deref() {
            Some(active_hash) if active_hash == content_hash => {
                if preferred_source_id.is_none() && source_id.is_some() {
                    preferred_source_id = source_id.clone();
                }
                duplicate_ids.push(id);
            }
            Some(_) => {
                finalize_group(
                    connection,
                    keeper_id,
                    &keeper_source_id,
                    &preferred_source_id,
                    &duplicate_ids,
                )?;
                current_hash = Some(content_hash);
                keeper_id = id;
                keeper_source_id = source_id.clone();
                preferred_source_id = source_id;
                duplicate_ids.clear();
            }
            None => {
                current_hash = Some(content_hash);
                keeper_id = id;
                keeper_source_id = source_id.clone();
                preferred_source_id = source_id;
            }
        }
    }

    if current_hash.is_some() {
        finalize_group(
            connection,
            keeper_id,
            &keeper_source_id,
            &preferred_source_id,
            &duplicate_ids,
        )?;
    }

    Ok(())
}
fn total_clip_count(db_path: &Path) -> Result<i64, String> {
    let connection = open_connection(db_path)?;
    connection
        .query_row("SELECT COUNT(*) FROM clips", [], |row| row.get(0))
        .map_err(|error| error.to_string())
}

fn latest_clip_hash(db_path: &Path) -> Result<Option<String>, String> {
    let connection = open_connection(db_path)?;
    connection
        .query_row(
            r#"
            SELECT content_hash
            FROM clips
            WHERE content_hash <> ''
            ORDER BY is_favorite DESC, created_at DESC, id DESC
            LIMIT 1
            "#,
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(|error| error.to_string())
}

fn fetch_clips(
    db_path: &Path,
    search: Option<&str>,
    limit: Option<usize>,
) -> Result<Vec<ClipSummary>, String> {
    let connection = open_connection(db_path)?;
    let mut items = Vec::new();

    if let Some(search_query) = build_fts_query(search) {
        if let Some(limit) = limit {
            let mut statement = connection
                .prepare(
                    r#"
                    SELECT
                        clips.id,
                        clips.content_type,
                        clips.text_preview,
                        clips.is_favorite,
                        clips.is_locked,
                        clips.created_at
                    FROM clips
                    JOIN clips_fts ON clips_fts.rowid = clips.id
                    WHERE clips_fts MATCH ?1
                    ORDER BY clips.is_favorite DESC, clips.created_at DESC, clips.id DESC
                    LIMIT ?2
                    "#,
                )
                .map_err(|error| error.to_string())?;

            let rows = statement
                .query_map(params![search_query, limit as i64], map_clip_row)
                .map_err(|error| error.to_string())?;

            for row in rows {
                items.push(row.map_err(|error| error.to_string())?);
            }
        } else {
            let mut statement = connection
                .prepare(
                    r#"
                    SELECT
                        clips.id,
                        clips.content_type,
                        clips.text_preview,
                        clips.is_favorite,
                        clips.is_locked,
                        clips.created_at
                    FROM clips
                    JOIN clips_fts ON clips_fts.rowid = clips.id
                    WHERE clips_fts MATCH ?1
                    ORDER BY clips.is_favorite DESC, clips.created_at DESC, clips.id DESC
                    "#,
                )
                .map_err(|error| error.to_string())?;

            let rows = statement
                .query_map(params![search_query], map_clip_row)
                .map_err(|error| error.to_string())?;

            for row in rows {
                items.push(row.map_err(|error| error.to_string())?);
            }
        }
    } else {
        if let Some(limit) = limit {
            let mut statement = connection
                .prepare(
                    r#"
                    SELECT
                        id,
                        content_type,
                        text_preview,
                        is_favorite,
                        is_locked,
                        created_at
                    FROM clips
                    ORDER BY is_favorite DESC, created_at DESC, id DESC
                    LIMIT ?1
                    "#,
                )
                .map_err(|error| error.to_string())?;

            let rows = statement
                .query_map(params![limit as i64], map_clip_row)
                .map_err(|error| error.to_string())?;

            for row in rows {
                items.push(row.map_err(|error| error.to_string())?);
            }
        } else {
            let mut statement = connection
                .prepare(
                    r#"
                    SELECT
                        id,
                        content_type,
                        text_preview,
                        is_favorite,
                        is_locked,
                        created_at
                    FROM clips
                    ORDER BY is_favorite DESC, created_at DESC, id DESC
                    "#,
                )
                .map_err(|error| error.to_string())?;

            let rows = statement
                .query_map([], map_clip_row)
                .map_err(|error| error.to_string())?;

            for row in rows {
                items.push(row.map_err(|error| error.to_string())?);
            }
        }
    }

    Ok(items)
}

fn fetch_all_clip_records(db_path: &Path) -> Result<Vec<ClipRecord>, String> {
    let connection = open_connection(db_path)?;
    let mut statement = connection
        .prepare(
            r#"
            SELECT
                id,
                source_id,
                content_type,
                text_preview,
                raw_data,
                rich_text_html,
                is_favorite,
                is_locked,
                created_at,
                content_hash
            FROM clips
            ORDER BY is_favorite DESC, created_at DESC, id DESC
            "#,
        )
        .map_err(|error| error.to_string())?;

    let rows = statement
        .query_map([], |row| {
            Ok(ClipRecord {
                id: row.get("id")?,
                source_id: row.get("source_id")?,
                content_type: row.get("content_type")?,
                text_preview: row.get("text_preview")?,
                raw_data: row.get("raw_data")?,
                rich_text_html: row.get("rich_text_html")?,
                is_favorite: row.get::<_, i64>("is_favorite")? != 0,
                is_locked: row.get::<_, i64>("is_locked")? != 0,
                created_at: row.get("created_at")?,
                content_hash: row.get("content_hash")?,
            })
        })
        .map_err(|error| error.to_string())?;

    let mut clips = Vec::new();
    for row in rows {
        clips.push(row.map_err(|error| error.to_string())?);
    }

    Ok(clips)
}

fn fetch_clip_record(db_path: &Path, id: i64) -> Result<ClipRecord, String> {
    let connection = open_connection(db_path)?;
    connection
        .query_row(
            r#"
            SELECT
                id,
                source_id,
                content_type,
                text_preview,
                raw_data,
                rich_text_html,
                is_favorite,
                is_locked,
                created_at,
                content_hash
            FROM clips
            WHERE id = ?1
            "#,
            params![id],
            |row| {
                Ok(ClipRecord {
                    id: row.get("id")?,
                    source_id: row.get("source_id")?,
                    content_type: row.get("content_type")?,
                    text_preview: row.get("text_preview")?,
                    raw_data: row.get("raw_data")?,
                    rich_text_html: row.get("rich_text_html")?,
                    is_favorite: row.get::<_, i64>("is_favorite")? != 0,
                    is_locked: row.get::<_, i64>("is_locked")? != 0,
                    created_at: row.get("created_at")?,
                    content_hash: row.get("content_hash")?,
                })
            },
        )
        .map_err(|error| error.to_string())
}

fn map_clip_row(row: &Row<'_>) -> rusqlite::Result<ClipSummary> {
    let content_type = row.get::<_, String>("content_type")?;
    let is_locked = row.get::<_, i64>("is_locked")? != 0;
    Ok(ClipSummary {
        id: row.get("id")?,
        content_type: content_type.clone(),
        text_preview: if is_locked {
            masked_preview_for_content_type(&content_type)
        } else {
            row.get("text_preview")?
        },
        is_favorite: row.get::<_, i64>("is_favorite")? != 0,
        is_locked,
        created_at: row.get("created_at")?,
    })
}

fn build_fts_query(search: Option<&str>) -> Option<String> {
    let search = search?.trim();
    if search.is_empty() {
        return None;
    }

    let tokens: Vec<String> = search
        .split_whitespace()
        .filter_map(|token| {
            let cleaned = token.trim().trim_matches('"');
            (!cleaned.is_empty()).then(|| format!("{cleaned}*"))
        })
        .collect();

    (!tokens.is_empty()).then(|| tokens.join(" "))
}

fn maybe_lock_sensitive_clip(app: &AppHandle, clip: &mut NewClip) {
    let settings = match desktop_state(app).settings.lock() {
        Ok(settings) => settings.clone(),
        Err(_) => return,
    };

    if !settings.sensitive_clips_enabled
        || !settings.auto_lock_sensitive_clips
        || settings.master_password_hash.is_none()
        || clip.content_type == "image"
    {
        return;
    }

    if let Ok(text) = String::from_utf8(clip.raw_data.clone()) {
        if is_probably_sensitive_text(&text) {
            clip.is_locked = true;
        }
    }
}

fn delete_expired_clips(db_path: &Path, settings: &DesktopSettings) -> Result<usize, String> {
    if !settings.clip_expiry_enabled {
        return Ok(0);
    }

    let cutoff = (Utc::now() - ChronoDuration::days(settings.clip_expiry_days as i64))
        .format("%Y-%m-%d %H:%M:%S")
        .to_string();

    let connection = open_connection(db_path)?;
    connection
        .execute(
            "DELETE FROM clips WHERE is_favorite = 0 AND created_at < ?1",
            params![cutoff],
        )
        .map_err(|error| error.to_string())
}

fn spawn_clipboard_listener(
    app: AppHandle,
    db_path: PathBuf,
    clipboard_lock: Arc<Mutex<()>>,
    suppressed_hash: Arc<Mutex<Option<String>>>,
) {
    thread::spawn(move || {
        let mut clipboard = None::<Clipboard>;
        let mut last_hash = latest_clip_hash(&db_path).ok().flatten();
        let mut last_sequence_number = 0u32;
        let mut last_expiry_cleanup = Instant::now();

        loop {
            let sequence_number = current_clipboard_sequence_number();

            if sequence_number == 0 || sequence_number != last_sequence_number {
                let read_result = {
                    let _guard = match clipboard_lock.lock() {
                        Ok(guard) => guard,
                        Err(_) => {
                            thread::sleep(POLL_INTERVAL);
                            continue;
                        }
                    };

                    if clipboard.is_none() {
                        match Clipboard::new() {
                            Ok(new_clipboard) => clipboard = Some(new_clipboard),
                            Err(error) => {
                                eprintln!("Failed to create clipboard instance: {error}");
                                thread::sleep(POLL_INTERVAL);
                                continue;
                            }
                        }
                    }

                    if let Some(clipboard_handle) = clipboard.as_mut() {
                        read_clipboard(clipboard_handle)
                    } else {
                        Ok(ClipboardReadResult::Empty)
                    }
                };

                match read_result {
                    Ok(ClipboardReadResult::Clip(mut clip)) => {
                        maybe_lock_sensitive_clip(&app, &mut clip);
                        let clip_hash = clip.content_hash.clone();

                        match suppressed_hash.lock() {
                            Ok(mut pending_hash)
                                if pending_hash.as_deref() == Some(clip_hash.as_str()) =>
                            {
                                *pending_hash = None;
                                last_hash = Some(clip_hash);
                            }
                            Ok(_) => {
                                if last_hash.as_deref() != Some(clip_hash.as_str()) {
                                    match insert_clip_if_new(&db_path, clip) {
                                        Ok(Some(saved_clip)) => {
                                            last_hash = Some(clip_hash);
                                            let _ = app.emit("clip-added", saved_clip);
                                        }
                                        Ok(None) => {
                                            last_hash = Some(clip_hash);
                                        }
                                        Err(error) => {
                                            eprintln!("Failed to persist clipboard item: {error}");
                                        }
                                    }
                                }
                            }
                            Err(error) => eprintln!("Clipboard suppression lock failed: {error}"),
                        }

                        if sequence_number != 0 {
                            last_sequence_number = sequence_number;
                        }
                    }
                    Ok(ClipboardReadResult::Empty) => {
                        if sequence_number != 0 {
                            last_sequence_number = sequence_number;
                        }
                    }
                    Ok(ClipboardReadResult::Retry) => {}
                    Err(error) => {
                        if sequence_number != 0 {
                            last_sequence_number = sequence_number;
                        }
                        eprintln!("Clipboard read failed: {error}");
                    }
                }
            }

            if last_expiry_cleanup.elapsed() >= Duration::from_secs(300) {
                let settings = match desktop_state(&app).settings.lock() {
                    Ok(settings) => settings.clone(),
                    Err(_) => DesktopSettings::default(),
                };

                if let Err(error) = delete_expired_clips(&db_path, &settings) {
                    eprintln!("Failed to clean expired clips: {error}");
                }

                last_expiry_cleanup = Instant::now();
            }

            thread::sleep(POLL_INTERVAL);
        }
    });
}

enum ClipboardReadResult {
    Clip(NewClip),
    Empty,
    Retry,
}

fn current_clipboard_sequence_number() -> u32 {
    #[cfg(target_os = "windows")]
    unsafe {
        GetClipboardSequenceNumber()
    }

    #[cfg(not(target_os = "windows"))]
    {
        0
    }
}

fn read_clipboard(clipboard: &mut Clipboard) -> Result<ClipboardReadResult, String> {
    match clipboard.get_text() {
        Ok(text) => {
            let rich_text_html = read_clipboard_html(clipboard);
            return Ok(text_to_clip_with_html(text, rich_text_html)
                .map(ClipboardReadResult::Clip)
                .unwrap_or(ClipboardReadResult::Empty));
        }
        Err(ClipboardError::ContentNotAvailable) => {}
        Err(ClipboardError::ClipboardOccupied) => return Ok(ClipboardReadResult::Retry),
        Err(error) => return Err(error.to_string()),
    }

    match clipboard.get_image() {
        Ok(image) => image_to_clip(image).map(ClipboardReadResult::Clip),
        Err(ClipboardError::ContentNotAvailable) => Ok(ClipboardReadResult::Empty),
        Err(ClipboardError::ClipboardOccupied) => Ok(ClipboardReadResult::Retry),
        Err(error) => {
            let message = error.to_string();
            if message.contains("failed to read clipboard image data") {
                Ok(ClipboardReadResult::Empty)
            } else {
                Err(message)
            }
        }
    }
}

fn read_clipboard_html(clipboard: &mut Clipboard) -> Option<String> {
    clipboard
        .get()
        .html()
        .ok()
        .and_then(normalize_rich_text_html)
}

fn normalize_rich_text_html(html: String) -> Option<String> {
    let trimmed = html.trim();
    if trimmed.is_empty() {
        return None;
    }

    if let Some(fragment) = extract_cf_html_fragment(trimmed) {
        let cleaned = fragment.trim();
        if !cleaned.is_empty() {
            return Some(cleaned.to_string());
        }
    }

    Some(trimmed.to_string())
}

fn extract_cf_html_fragment(html: &str) -> Option<&str> {
    let start_fragment = extract_cf_html_offset(html, "StartFragment:");
    let end_fragment = extract_cf_html_offset(html, "EndFragment:");

    if let (Some(start), Some(end)) = (start_fragment, end_fragment) {
        if start < end && end <= html.len() {
            if let Some(fragment) = html.get(start..end) {
                return Some(fragment);
            }
        }
    }

    let marker_start = "<!--StartFragment-->";
    let marker_end = "<!--EndFragment-->";
    let start_index = html.find(marker_start)?;
    let after_start = start_index + marker_start.len();
    let end_index = html[after_start..].find(marker_end)? + after_start;
    html.get(after_start..end_index)
}

fn extract_cf_html_offset(html: &str, key: &str) -> Option<usize> {
    let start = html.find(key)? + key.len();
    let digits = html[start..]
        .chars()
        .take_while(|character| character.is_ascii_digit())
        .collect::<String>();

    (!digits.is_empty()).then(|| digits.parse::<usize>().ok()).flatten()
}

fn text_to_clip(text: String) -> Option<NewClip> {
    text_to_clip_with_html(text, None)
}

fn text_to_clip_with_html(text: String, rich_text_html: Option<String>) -> Option<NewClip> {
    let preview = trim_preview(&text);
    if preview.is_empty() {
        return None;
    }

    let content_type = if looks_like_url(&text) { "url" } else { "text" };
    text_to_clip_with_type(text, content_type, rich_text_html, None, None)
}

fn url_to_clip(
    url: String,
    rich_text_html: Option<String>,
    source_id: Option<String>,
    created_at: Option<String>,
) -> Option<NewClip> {
    text_to_clip_with_type(url, "url", rich_text_html, source_id, created_at)
}

fn text_to_clip_with_type(
    text: String,
    content_type: &'static str,
    rich_text_html: Option<String>,
    source_id: Option<String>,
    created_at: Option<String>,
) -> Option<NewClip> {
    let preview = trim_preview(&text);
    if preview.is_empty() {
        return None;
    }

    let raw_data = text.into_bytes();

    Some(NewClip {
        source_id,
        content_type,
        text_preview: preview,
        content_hash: compute_content_hash(content_type, &raw_data, rich_text_html.as_deref()),
        raw_data,
        rich_text_html,
        is_locked: false,
        created_at,
    })
}

fn image_to_clip(image: ImageData<'_>) -> Result<NewClip, String> {
    let width = image.width as u32;
    let height = image.height as u32;
    let rgba = RgbaImage::from_raw(width, height, image.bytes.into_owned())
        .ok_or_else(|| "Clipboard image data had an invalid size.".to_string())?;

    build_image_clip(DynamicImage::ImageRgba8(rgba), None, None)
}

fn build_image_clip(
    image: DynamicImage,
    source_id: Option<String>,
    created_at: Option<String>,
) -> Result<NewClip, String> {
    let (width, height) = image.dimensions();
    let encoded = encode_dynamic_image_as_png(&image)?;

    Ok(NewClip {
        source_id,
        content_type: "image",
        text_preview: format!("Image {width}x{height}"),
        content_hash: compute_content_hash("image", &encoded, None),
        raw_data: encoded,
        rich_text_html: None,
        is_locked: false,
        created_at,
    })
}

fn encode_dynamic_image_as_png(image: &DynamicImage) -> Result<Vec<u8>, String> {
    let mut cursor = Cursor::new(Vec::new());
    image
        .write_to(&mut cursor, ImageFormat::Png)
        .map_err(|error| error.to_string())?;
    Ok(cursor.into_inner())
}

fn trim_preview(text: &str) -> String {
    let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = normalized.trim();

    if trimmed.is_empty() {
        return String::new();
    }

    let mut preview = String::new();
    let mut char_count = 0usize;

    for character in trimmed.chars() {
        if char_count == MAX_PREVIEW_LENGTH {
            preview.push_str("...");
            break;
        }

        preview.push(character);
        char_count += 1;
    }

    preview
}

fn looks_like_url(text: &str) -> bool {
    let normalized = text.trim().to_ascii_lowercase();
    normalized.starts_with("http://")
        || normalized.starts_with("https://")
        || normalized.starts_with("ftp://")
        || normalized.starts_with("mailto:")
}

fn compute_content_hash(content_type: &str, raw_data: &[u8], rich_text_html: Option<&str>) -> String {
    let mut hasher = DefaultHasher::new();
    content_type.hash(&mut hasher);
    raw_data.hash(&mut hasher);
    rich_text_html.unwrap_or_default().hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

fn archived_clip_to_new_clip(
    archived_clip: &ArchivedClip,
    raw_data: Vec<u8>,
    merge_into_existing_history: bool,
) -> Result<NewClip, String> {
    let mut clip = match archived_clip.content_type.as_str() {
        "image" => {
            let image = image::load_from_memory(&raw_data).map_err(|error| error.to_string())?;
            build_image_clip(
                image,
                None,
                if merge_into_existing_history {
                    None
                } else {
                    Some(archived_clip.created_at.clone())
                },
            )
        }
        "text" | "url" => {
            let text = String::from_utf8(raw_data).map_err(|error| error.to_string())?;
            text_to_clip_with_type(
                text,
                if archived_clip.content_type == "url" {
                    "url"
                } else {
                    "text"
                },
                archived_clip.rich_text_html.clone(),
                None,
                if merge_into_existing_history {
                    None
                } else {
                    Some(archived_clip.created_at.clone())
                },
            )
            .ok_or_else(|| "Backup file contains an empty text clip.".to_string())
        }
        other => Err(format!(
            "Backup file contains an unsupported clip type '{other}'."
        )),
    }?;

    clip.is_locked = archived_clip.is_locked;
    Ok(clip)
}

fn insert_clip_if_new(db_path: &Path, clip: NewClip) -> Result<Option<ClipSummary>, String> {
    upsert_clip(db_path, clip, false)
}

fn upsert_clip(
    db_path: &Path,
    clip: NewClip,
    import_is_favorite: bool,
) -> Result<Option<ClipSummary>, String> {
    let connection = open_connection(db_path)?;
    let transaction = connection
        .unchecked_transaction()
        .map_err(|error| error.to_string())?;

    let existing_by_hash: Option<(i64, Option<String>, bool, bool, String)> = transaction
        .query_row(
            r#"
            SELECT id, source_id, is_favorite, is_locked, created_at
            FROM clips
            WHERE content_hash = ?1
            ORDER BY is_favorite DESC, created_at DESC, id DESC
            LIMIT 1
            "#,
            params![clip.content_hash.as_str()],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, i64>(2)? != 0,
                    row.get::<_, i64>(3)? != 0,
                    row.get::<_, String>(4)?,
                ))
            },
        )
        .optional()
        .map_err(|error| error.to_string())?;

    if let Some((
        existing_id,
        existing_source_id,
        is_favorite,
        existing_is_locked,
        existing_created_at,
    )) = existing_by_hash
    {
        let incoming_source_id = clip.source_id.clone();
        let next_created_at = match clip.created_at.as_deref() {
            Some(incoming_created_at) if incoming_created_at > existing_created_at.as_str() => {
                incoming_created_at.to_string()
            }
            Some(_) => existing_created_at.clone(),
            None => Utc::now().format("%Y-%m-%d %H:%M:%S").to_string(),
        };
        let next_favorite = is_favorite || import_is_favorite;
        let next_source_id = match (existing_source_id.clone(), incoming_source_id.clone()) {
            (Some(current_source_id), _) => Some(current_source_id),
            (None, Some(candidate_source_id)) => {
                let owner: Option<i64> = transaction
                    .query_row(
                        "SELECT id FROM clips WHERE source_id = ?1",
                        params![candidate_source_id.as_str()],
                        |row| row.get(0),
                    )
                    .optional()
                    .map_err(|error| error.to_string())?;

                if owner.is_none() || owner == Some(existing_id) {
                    Some(candidate_source_id)
                } else {
                    None
                }
            }
            (None, None) => None,
        };
        let next_locked = existing_is_locked;

        transaction
            .execute(
                r#"
                UPDATE clips
                SET
                    source_id = ?1,
                    content_type = ?2,
                    text_preview = ?3,
                    raw_data = ?4,
                    rich_text_html = ?5,
                    is_favorite = ?6,
                    is_locked = ?7,
                    created_at = COALESCE(?8, CURRENT_TIMESTAMP)
                WHERE id = ?9
                "#,
                params![
                    next_source_id,
                    clip.content_type,
                    &clip.text_preview,
                    &clip.raw_data,
                    clip.rich_text_html.as_deref(),
                    if next_favorite { 1 } else { 0 },
                    if next_locked { 1 } else { 0 },
                    next_created_at,
                    existing_id
                ],
            )
            .map_err(|error| error.to_string())?;

        let created_at: String = transaction
            .query_row(
                "SELECT created_at FROM clips WHERE id = ?1",
                params![existing_id],
                |row| row.get(0),
            )
            .map_err(|error| error.to_string())?;

        transaction.commit().map_err(|error| error.to_string())?;

        return Ok(Some(ClipSummary {
            id: existing_id,
            content_type: clip.content_type.to_string(),
            text_preview: if next_locked {
                masked_preview_for_content_type(clip.content_type)
            } else {
                clip.text_preview
            },
            is_favorite: next_favorite,
            is_locked: next_locked,
            created_at,
        }));
    }

    if let Some(source_id) = clip.source_id.as_deref() {
        let existing_id: Option<i64> = transaction
            .query_row(
                "SELECT id FROM clips WHERE source_id = ?1",
                params![source_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|error| error.to_string())?;

        if existing_id.is_some() {
            transaction.commit().map_err(|error| error.to_string())?;
            return Ok(None);
        }
    }

    let NewClip {
        source_id,
        content_type,
        text_preview,
        raw_data,
        rich_text_html,
        is_locked,
        created_at,
        content_hash,
    } = clip;

    transaction
        .execute(
            r#"
            INSERT INTO clips (
                source_id,
                content_type,
                text_preview,
                raw_data,
                rich_text_html,
                is_favorite,
                is_locked,
                created_at,
                content_hash
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, COALESCE(?8, CURRENT_TIMESTAMP), ?9)
            "#,
            params![
                source_id,
                content_type,
                &text_preview,
                raw_data,
                rich_text_html,
                if import_is_favorite { 1 } else { 0 },
                if is_locked { 1 } else { 0 },
                created_at,
                &content_hash
            ],
        )
        .map_err(|error| error.to_string())?;

    let clip_id = transaction.last_insert_rowid();
    let created_at: String = transaction
        .query_row(
            "SELECT created_at FROM clips WHERE id = ?1",
            params![clip_id],
            |row| row.get(0),
        )
        .map_err(|error| error.to_string())?;

    transaction.commit().map_err(|error| error.to_string())?;

    Ok(Some(ClipSummary {
        id: clip_id,
        content_type: content_type.to_string(),
        text_preview: if is_locked {
            masked_preview_for_content_type(content_type)
        } else {
            text_preview
        },
        is_favorite: import_is_favorite,
        is_locked,
        created_at,
    }))
}

fn bytes_to_data_url(bytes: &[u8]) -> String {
    format!("data:image/png;base64,{}", BASE64.encode(bytes))
}

fn restore_clip_with_arboard(
    clip: &ClipRecord,
    clipboard_lock: &Arc<Mutex<()>>,
) -> Result<(), String> {
    let _guard = clipboard_lock.lock().map_err(lock_error)?;
    let mut clipboard = Clipboard::new().map_err(|error| error.to_string())?;

    match clip.content_type.as_str() {
        "image" => {
            let rgba = image::load_from_memory(&clip.raw_data)
                .map_err(|error| error.to_string())?
                .to_rgba8();
            let (width, height) = rgba.dimensions();

            clipboard
                .set_image(ImageData {
                    width: width as usize,
                    height: height as usize,
                    bytes: Cow::Owned(rgba.into_raw()),
                })
                .map_err(|error| error.to_string())
        }
        _ => {
            let text =
                String::from_utf8(clip.raw_data.clone()).map_err(|error| error.to_string())?;
            if let Some(html) = clip
                .rich_text_html
                .clone()
                .and_then(normalize_rich_text_html)
            {
                clipboard
                    .set_html(html, Some(text))
                    .map_err(|error| error.to_string())
            } else {
                clipboard.set_text(text).map_err(|error| error.to_string())
            }
        }
    }
}

fn set_suppressed_hash(
    suppressed_hash: &Arc<Mutex<Option<String>>>,
    next_value: Option<String>,
) -> Result<(), String> {
    let mut pending_hash = suppressed_hash.lock().map_err(lock_error)?;
    *pending_hash = next_value;
    Ok(())
}
fn import_windows_history_blocking(
    app: &AppHandle,
    db_path: &Path,
) -> Result<HistoryImportOutcome, String> {
    let db_path = db_path.to_path_buf();
    run_on_main_thread_blocking(app, move || import_windows_history_inner(&db_path))
}

fn import_windows_history_inner(db_path: &Path) -> Result<HistoryImportOutcome, String> {
    let history_result = WindowsClipboard::GetHistoryItemsAsync()
        .map_err(|error| error.to_string())?
        .get()
        .map_err(|error| error.to_string())?;

    match history_result.Status().map_err(|error| error.to_string())? {
        ClipboardHistoryItemsResultStatus::Success => {}
        ClipboardHistoryItemsResultStatus::ClipboardHistoryDisabled => {
            return Ok(HistoryImportOutcome {
                imported_count: 0,
                status: "Windows clipboard history is disabled. Turn on Clipboard history in Windows Settings to import older items.".to_string(),
                history_available: false,
            });
        }
        ClipboardHistoryItemsResultStatus::AccessDenied => {
            return Ok(HistoryImportOutcome {
                imported_count: 0,
                status: "Windows denied clipboard history access for OmniClip.".to_string(),
                history_available: false,
            });
        }
        other => {
            return Ok(HistoryImportOutcome {
                imported_count: 0,
                status: format!(
                    "Windows clipboard history returned an unexpected status: {}.",
                    other.0
                ),
                history_available: false,
            });
        }
    }

    let items = history_result.Items().map_err(|error| error.to_string())?;
    let size = items.Size().map_err(|error| error.to_string())?;
    let mut clips = Vec::new();

    for index in 0..size {
        let item = items.GetAt(index).map_err(|error| error.to_string())?;

        match history_item_to_clip(item) {
            Ok(Some(clip)) => clips.push(clip),
            Ok(None) => {}
            Err(error) => eprintln!("Skipping clipboard history item {index}: {error}"),
        }
    }

    clips.sort_by(|left, right| left.created_at.cmp(&right.created_at));

    let mut imported_count = 0usize;
    for clip in clips {
        if insert_clip_if_new(db_path, clip)?.is_some() {
            imported_count += 1;
        }
    }

    let status = if size == 0 {
        "Windows clipboard history is enabled, but no saved items were returned.".to_string()
    } else {
        format!("Imported {imported_count} item(s) from Windows clipboard history.")
    };

    Ok(HistoryImportOutcome {
        imported_count,
        status,
        history_available: true,
    })
}

fn history_item_to_clip(item: ClipboardHistoryItem) -> Result<Option<NewClip>, String> {
    let source_id = item.Id().map_err(|error| error.to_string())?.to_string();
    let created_at = windows_datetime_to_sql(item.Timestamp().map_err(|error| error.to_string())?);
    let content = item.Content().map_err(|error| error.to_string())?;

    if content
        .Contains(&StandardDataFormats::WebLink().map_err(|error| error.to_string())?)
        .map_err(|error| error.to_string())?
    {
        return read_web_link(&content, source_id, created_at);
    }

    if content
        .Contains(&StandardDataFormats::Text().map_err(|error| error.to_string())?)
        .map_err(|error| error.to_string())?
    {
        return read_text(&content, source_id, created_at);
    }

    if content
        .Contains(&StandardDataFormats::Bitmap().map_err(|error| error.to_string())?)
        .map_err(|error| error.to_string())?
    {
        return read_image_clip(&content, source_id, created_at);
    }

    Ok(None)
}

fn read_web_link(
    content: &DataPackageView,
    source_id: String,
    created_at: String,
) -> Result<Option<NewClip>, String> {
    let uri = content
        .GetWebLinkAsync()
        .map_err(|error| error.to_string())?
        .get()
        .map_err(|error| error.to_string())?;

    let raw_uri = uri
        .RawUri()
        .or_else(|_| uri.AbsoluteUri())
        .map_err(|error| error.to_string())?
        .to_string();

    let rich_text_html = read_html_format(content)?;
    Ok(url_to_clip(
        raw_uri,
        rich_text_html,
        Some(source_id),
        Some(created_at),
    ))
}

fn read_text(
    content: &DataPackageView,
    source_id: String,
    created_at: String,
) -> Result<Option<NewClip>, String> {
    let text = content
        .GetTextAsync()
        .map_err(|error| error.to_string())?
        .get()
        .map_err(|error| error.to_string())?
        .to_string();

    let rich_text_html = read_html_format(content)?;
    Ok(text_to_clip_from_history(
        text,
        rich_text_html,
        source_id,
        created_at,
    ))
}

fn text_to_clip_from_history(
    text: String,
    rich_text_html: Option<String>,
    source_id: String,
    created_at: String,
) -> Option<NewClip> {
    if looks_like_url(&text) {
        url_to_clip(text, rich_text_html, Some(source_id), Some(created_at))
    } else {
        build_text_clip(text, rich_text_html, Some(source_id), Some(created_at))
    }
}

fn build_text_clip(
    text: String,
    rich_text_html: Option<String>,
    source_id: Option<String>,
    created_at: Option<String>,
) -> Option<NewClip> {
    let preview = trim_preview(&text);
    if preview.is_empty() {
        return None;
    }

    let raw_data = text.into_bytes();

    Some(NewClip {
        source_id,
        content_type: "text",
        text_preview: preview,
        content_hash: compute_content_hash("text", &raw_data, rich_text_html.as_deref()),
        raw_data,
        rich_text_html,
        is_locked: false,
        created_at,
    })
}

fn read_html_format(content: &DataPackageView) -> Result<Option<String>, String> {
    if !content
        .Contains(&StandardDataFormats::Html().map_err(|error| error.to_string())?)
        .map_err(|error| error.to_string())?
    {
        return Ok(None);
    }

    let html = content
        .GetHtmlFormatAsync()
        .map_err(|error| error.to_string())?
        .get()
        .map_err(|error| error.to_string())?
        .to_string();

    Ok(normalize_rich_text_html(html))
}

fn read_image_clip(
    content: &DataPackageView,
    source_id: String,
    created_at: String,
) -> Result<Option<NewClip>, String> {
    let bitmap = content
        .GetBitmapAsync()
        .map_err(|error| error.to_string())?
        .get()
        .map_err(|error| error.to_string())?;

    let bytes = read_random_access_stream_reference(&bitmap)?;
    let image = image::load_from_memory(&bytes).map_err(|error| error.to_string())?;

    build_image_clip(image, Some(source_id), Some(created_at)).map(Some)
}

fn read_random_access_stream_reference(
    reference: &RandomAccessStreamReference,
) -> Result<Vec<u8>, String> {
    let stream = reference
        .OpenReadAsync()
        .map_err(|error| error.to_string())?
        .get()
        .map_err(|error| error.to_string())?;

    let stream_size = stream.Size().map_err(|error| error.to_string())?;
    if stream_size > u32::MAX as u64 {
        return Err("Clipboard image was too large to read.".to_string());
    }

    let reader = DataReader::CreateDataReader(&stream).map_err(|error| error.to_string())?;
    reader
        .LoadAsync(stream_size as u32)
        .map_err(|error| error.to_string())?
        .get()
        .map_err(|error| error.to_string())?;

    let mut bytes = vec![0u8; stream_size as usize];
    reader
        .ReadBytes(&mut bytes)
        .map_err(|error| error.to_string())?;
    Ok(bytes)
}

fn windows_datetime_to_sql(timestamp: DateTime) -> String {
    let unix_100ns = timestamp.UniversalTime - WINDOWS_TO_UNIX_EPOCH_100NS;
    let seconds = unix_100ns.div_euclid(10_000_000);
    let nanos = (unix_100ns.rem_euclid(10_000_000) * 100) as u32;

    if let Some(datetime) = chrono::DateTime::<Utc>::from_timestamp(seconds, nanos) {
        datetime.format("%Y-%m-%d %H:%M:%S").to_string()
    } else {
        Utc::now().format("%Y-%m-%d %H:%M:%S").to_string()
    }
}

fn restore_windows_history_item(app: &AppHandle, source_id: &str) -> Result<(), String> {
    let source_id = source_id.to_string();
    run_on_main_thread_blocking(app, move || restore_windows_history_item_inner(&source_id))
}

fn restore_windows_history_item_inner(source_id: &str) -> Result<(), String> {
    let history_result = WindowsClipboard::GetHistoryItemsAsync()
        .map_err(|error| error.to_string())?
        .get()
        .map_err(|error| error.to_string())?;

    if history_result.Status().map_err(|error| error.to_string())?
        != ClipboardHistoryItemsResultStatus::Success
    {
        return Err("Windows clipboard history is currently unavailable.".to_string());
    }

    let items = history_result.Items().map_err(|error| error.to_string())?;
    let size = items.Size().map_err(|error| error.to_string())?;

    for index in 0..size {
        let item = items.GetAt(index).map_err(|error| error.to_string())?;

        if item.Id().map_err(|error| error.to_string())?.to_string() != source_id {
            continue;
        }

        return match WindowsClipboard::SetHistoryItemAsContent(&item)
            .map_err(|error| error.to_string())?
        {
            SetHistoryItemAsContentStatus::Success => Ok(()),
            SetHistoryItemAsContentStatus::AccessDenied => {
                Err("Windows denied access while restoring the clipboard item.".to_string())
            }
            SetHistoryItemAsContentStatus::ItemDeleted => {
                Err("The original Windows clipboard history item was deleted.".to_string())
            }
            other => Err(format!(
                "Windows returned an unexpected restore status: {}.",
                other.0
            )),
        };
    }

    Err("That Windows clipboard history item is no longer available.".to_string())
}

fn run_on_main_thread_blocking<T, F>(app: &AppHandle, task: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    let (sender, receiver) = sync_channel(1);
    app.run_on_main_thread(move || {
        let _ = sender.send(task());
    })
    .map_err(|error| error.to_string())?;

    receiver
        .recv()
        .map_err(|_| "The main-thread clipboard task did not return a result.".to_string())?
}

#[cfg(target_os = "windows")]
fn clear_windows_clipboard_state(app: &AppHandle) -> Result<bool, String> {
    run_on_main_thread_blocking(app, clear_windows_clipboard_state_inner)
}

#[cfg(not(target_os = "windows"))]
fn clear_windows_clipboard_state(_app: &AppHandle) -> Result<bool, String> {
    Ok(false)
}

#[cfg(target_os = "windows")]
fn clear_windows_clipboard_state_inner() -> Result<bool, String> {
    WindowsClipboard::Clear().map_err(|error| error.to_string())?;
    Ok(WindowsClipboard::ClearHistory().unwrap_or(false))
}

fn build_listener_mode(history_available: bool) -> String {
    if history_available {
        "Windows history import + live clipboard monitor".to_string()
    } else {
        "Live clipboard monitor".to_string()
    }
}

fn lock_error<T>(_: std::sync::PoisonError<T>) -> String {
    "A shared application lock was poisoned.".to_string()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(DesktopRuntimeState::default())
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            if let Err(error) = show_full_window(app) {
                eprintln!("Failed to focus the existing OmniClip window: {error}");
            }
        }))
        .plugin(
            tauri_plugin_autostart::Builder::new()
                .args([AUTOSTART_ARG])
                .build(),
        )
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let launched_from_autostart = std::env::args().any(|arg| arg == AUTOSTART_ARG)
                || launched_from_packaged_startup_task();
            let settings = load_desktop_settings(app.handle());
            let autostart_enabled =
                match apply_autostart_setting(app.handle(), settings.launch_on_startup_enabled) {
                    Ok(enabled) => enabled,
                    Err(error) => {
                        eprintln!("Failed to apply OmniClip startup setting during setup: {error}");
                        false
                    }
                };
            let settings = DesktopSettings {
                launch_on_startup_enabled: autostart_enabled,
                ..settings
            };
            set_desktop_settings(app.handle(), &settings).map_err(std::io::Error::other)?;
            save_desktop_settings_file(app.handle(), &settings).map_err(std::io::Error::other)?;
            apply_desktop_theme(app.handle(), settings.dark_mode_enabled)
                .map_err(std::io::Error::other)?;
            register_app_shortcut(app.handle(), &settings.shortcut)
                .map_err(std::io::Error::other)?;
            setup_system_tray(app).map_err(std::io::Error::other)?;

            let db_path = resolve_database_path(app.handle())?;
            initialize_database(&db_path).map_err(std::io::Error::other)?;

            let history =
                import_windows_history_blocking(app.handle(), &db_path).unwrap_or_else(|error| {
                    eprintln!("Clipboard history import failed: {error}");
                    HistoryImportOutcome {
                        imported_count: 0,
                        status: format!("Clipboard history import failed: {error}"),
                        history_available: false,
                    }
                });

            if let Err(error) = delete_expired_clips(&db_path, &settings) {
                eprintln!("Failed to apply clip expiry cleanup during startup: {error}");
            }

            let state = AppState {
                db_path: db_path.clone(),
                runtime: Mutex::new(RuntimeStatus {
                    listener_mode: build_listener_mode(history.history_available),
                    history_status: history.status,
                    imported_history_items: history.imported_count,
                }),
                clipboard_lock: Arc::new(Mutex::new(())),
                suppressed_hash: Arc::new(Mutex::new(None)),
            };

            let clipboard_lock = Arc::clone(&state.clipboard_lock);
            let suppressed_hash = Arc::clone(&state.suppressed_hash);

            app.manage(state);
            spawn_clipboard_listener(
                app.handle().clone(),
                db_path,
                clipboard_lock,
                suppressed_hash,
            );

            if !launched_from_autostart {
                show_full_window(app.handle()).map_err(std::io::Error::other)?;
            }

            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() != MAIN_WINDOW_LABEL {
                return;
            }

            if let WindowEvent::CloseRequested { api, .. } = event {
                let app = window.app_handle();
                if desktop_state(&app).is_quitting.load(Ordering::SeqCst) {
                    return;
                }

                api.prevent_close();
                if is_background_mode_enabled(&app) {
                    if let Err(error) = hide_main_window(&app) {
                        eprintln!("Failed to hide OmniClip to the tray: {error}");
                    }
                } else {
                    quit_app(&app);
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_backend_status,
            list_clips,
            get_clip_detail,
            activate_clip,
            paste_clip,
            copy_text_value,
            set_favorite,
            set_clip_lock,
            export_clip,
            export_history_archive,
            import_history_archive,
            delete_clip,
            clear_clip_history,
            refresh_windows_history,
            get_desktop_settings,
            preview_desktop_theme,
            update_desktop_settings
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
