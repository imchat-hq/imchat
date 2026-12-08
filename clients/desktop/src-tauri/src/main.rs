//! 桌面客户端入口：插件装配 / 托盘 / 窗口行为 / IPC 命令
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eim_desktop_lib::notifier::Notifier;
use eim_desktop_lib::settings::{validate_server_url, SettingsStore};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::Arc;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};
use tauri_plugin_notification::NotificationExt;

/// 托盘图标（编译期嵌入，dev/prod 一致）
const TRAY_ICON: &[u8] = include_bytes!("../icons/tray-32.png");

/// 最小 IPC 桥（审计 S-04）：关闭 withGlobalTauri 后，仅向页面暴露白名单命令。
const TAURI_BRIDGE: &str = r#"
(function () {
  if (window.__TAURI__) return;
  var internals = window.__TAURI_INTERNALS__;
  if (!internals) return;
  var allowed = {
    get_server_state: 1, set_server_urls: 1, set_session: 1, clear_session: 1,
    capture_screen: 1, open_meeting_window: 1, close_meeting_window: 1
  };
  window.__TAURI__ = {
    core: {
      invoke: function (cmd, args) {
        if (!allowed[cmd]) return Promise.reject(new Error('command not allowed'));
        return internals.invoke(cmd, args || {});
      }
    }
  };
})();
"#;

/// 应用托管状态
struct DesktopState {
    settings: Arc<SettingsStore>,
    notifier: Notifier,
}

/// 当前 profile 信息：会议等子窗口需复用同一 WebView 数据存储，避免重复登录
struct ProfileContext {
    profile: String,
    /// 仅 Linux 等其他平台使用；macOS/Windows 走 profile_identifier
    #[cfg_attr(any(target_os = "macos", target_os = "windows"), allow(dead_code))]
    dir: PathBuf,
}

/// get_server_state 返回结构
#[derive(Serialize)]
struct ServerState {
    server_url: String,
    ws_url: String,
    has_url: bool,
}

fn main() {
    // macOS 窗口状态恢复会与自建主窗口冲突（系统弹“重新打开”后闪退），
    // 启动时关闭持久化状态恢复；仅影响本 bundle id，可重复执行。
    #[cfg(target_os = "macos")]
    {
        for (key, value) in [
            ("ApplePersistenceIgnoreState", "YES"),
            ("NSQuitAlwaysKeepsWindows", "false"),
        ] {
            let _ = std::process::Command::new("defaults")
                .args(["write", "com.enterpriseim.desktop", key, "-bool", value])
                .status();
        }
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,eim_desktop=debug".into()),
        )
        .init();

    // 多开：--profile alice / --profile=alice / EIM_PROFILE=alice
    // 不同 profile 使用独立的设置文件与 WebView 数据，可同时登录不同账号。
    let profile = parse_profile();
    let is_default = profile == "default";

    tauri::Builder::default()
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, None))
        .setup(move |app| {
            // ---- 设置存储（按 profile 隔离；default 保持旧路径兼容）----
            let config_dir = app
                .path()
                .app_config_dir()
                .map_err(|e| format!("配置目录不可用: {e}"))?;
            let profile_dir = if is_default {
                config_dir.clone()
            } else {
                config_dir.join("profiles").join(&profile)
            };
            std::fs::create_dir_all(&profile_dir)?;
            let settings = SettingsStore::load(SettingsStore::default_path(&profile_dir));
            // 测试便利：首次启动可用 EIM_SERVER_URL 预置网关，避免每个 profile 手工填写
            if settings.get().server_url.trim().is_empty() {
                if let Ok(url) = std::env::var("EIM_SERVER_URL") {
                    if !url.trim().is_empty() {
                        match validate_server_url(&url) {
                            Ok(valid) => {
                                settings.set_server(valid, None);
                            }
                            Err(e) => tracing::warn!(err = %e, "EIM_SERVER_URL 未通过校验，忽略"),
                        }
                    }
                }
            }
            let settings = Arc::new(settings);
            let notifier = Notifier::new(settings.clone());
            app.manage(DesktopState {
                settings: settings.clone(),
                notifier: notifier.clone(),
            });
            app.manage(ProfileContext {
                profile: profile.clone(),
                dir: profile_dir.clone(),
            });

            // ---- 主窗口（按 profile 隔离 WebView 数据）----
            let title = if is_default {
                "企业通讯助手".to_string()
            } else {
                format!("企业通讯助手 · {profile}")
            };
            let mut builder =
                WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                    .title(title)
                    .inner_size(1280.0, 800.0)
                    .min_inner_size(1024.0, 680.0)
                    .center();
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            {
                // macOS 14+/Windows WebView2 101+：按 profile 隔离 cookie/localStorage
                builder = builder.profile_identifier(profile_store_id(&profile));
            }
            #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
            {
                builder = builder.data_directory(profile_dir.join("webview"));
            }
            builder = builder.initialization_script(TAURI_BRIDGE);
            let main_win = builder.build()?;

            // 通知权限（best-effort；macOS 首次弹系统授权框）
            if let Err(e) = app.notification().request_permission() {
                tracing::debug!("通知权限请求跳过: {e}");
            }

            // ---- 托盘 ----
            let show_item = MenuItem::with_id(app, "show", "显示主窗口", true, None::<&str>)?;
            let settings_item = MenuItem::with_id(app, "settings", "服务器设置…", true, None::<&str>)?;
            // 开机自启仅由 default profile 管理，避免多开时互相覆盖
            let autostart_on = is_default && app.autolaunch().is_enabled().unwrap_or(false);
            let autostart_item =
                CheckMenuItem::with_id(app, "autostart", "开机自启", true, autostart_on, None::<&str>)?;
            let quit_item = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;

            let menu = Menu::with_items(
                app,
                &[
                    &show_item,
                    &settings_item,
                    &autostart_item,
                    &PredefinedMenuItem::separator(app)?,
                    &quit_item,
                ],
            )?;

            let tray_icon =
                tauri::image::Image::from_bytes(TRAY_ICON).map_err(|e| format!("托盘图标解析失败: {e}"))?;
            let tooltip = if is_default {
                "企业通讯助手".to_string()
            } else {
                format!("企业通讯助手 · {profile}")
            };
            let _tray = TrayIconBuilder::new()
                .icon(tray_icon)
                .tooltip(&tooltip)
                .menu(&menu)
                .on_menu_event({
                    let autostart_item = autostart_item.clone();
                    move |app: &AppHandle, event| match event.id.as_ref() {
                        "show" => show_main(app),
                        "settings" => {
                            if let Err(e) = open_settings_window(app) {
                                tracing::warn!("设置窗口打开失败: {e}");
                            }
                        }
                        "autostart" => {
                            if !is_default {
                                let _ = autostart_item.set_checked(false);
                                return;
                            }
                            if let Err(e) = toggle_autostart(app, &autostart_item) {
                                tracing::warn!("开机自启切换失败: {e}");
                            }
                        }
                        "quit" => app.exit(0),
                        _ => {}
                    }
                })
                .on_tray_icon_event(|tray, event| {
                    // 左键单击托盘：显示/隐藏主窗口切换
                    if let TrayIconEvent::Click {
                        button: tauri::tray::MouseButton::Left,
                        ..
                    } = event
                    {
                        let app = tray.app_handle();
                        if let Some(win) = app.get_webview_window("main") {
                            if win.is_visible().unwrap_or(false) {
                                let _ = win.hide();
                            } else {
                                show_main(app);
                            }
                        }
                    }
                })
                .build(app)?;

            // ---- 主窗口行为：关闭 → 隐藏到托盘（IM 客户端惯例，保持后台收消息）----
            let win2 = main_win.clone();
            main_win.on_window_event(move |event| {
                if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    let _ = win2.hide();
                }
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_server_state,
            set_server_urls,
            set_session,
            clear_session,
            capture_screen,
            open_meeting_window,
            close_meeting_window
        ])
        .run(tauri::generate_context!())
        .expect("桌面客户端启动失败");
}

// ==================== 多开 profile ====================

/// 解析启动参数：--profile alice / --profile=alice / EIM_PROFILE=alice
fn parse_profile() -> String {
    let args: Vec<String> = std::env::args().collect();
    let mut raw: Option<String> = None;
    let mut i = 1;
    while i < args.len() {
        if let Some(v) = args[i].strip_prefix("--profile=") {
            raw = Some(v.to_string());
            i += 1;
        } else if args[i] == "--profile" {
            if i + 1 < args.len() {
                raw = Some(args[i + 1].clone());
                i += 2;
            } else {
                i += 1;
            }
        } else {
            i += 1;
        }
    }
    let raw = raw
        .or_else(|| std::env::var("EIM_PROFILE").ok())
        .unwrap_or_default();
    let cleaned = sanitize_profile(&raw);
    if cleaned.is_empty() {
        "default".into()
    } else {
        cleaned
    }
}

/// 只允许字母/数字/-/_，最长 32，统一小写（避免大小写目录分裂）
fn sanitize_profile(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(32)
        .collect::<String>()
        .to_ascii_lowercase()
}

/// 由 profile 名派生稳定 16 字节标识（macOS WKWebView data store）
fn profile_store_id(profile: &str) -> [u8; 16] {
    fn fnv1a(seed: u64, bytes: &[u8]) -> u64 {
        let mut h = 0xcbf2_9ce4_8422_2325u64 ^ seed;
        for b in bytes {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        h
    }
    let a = fnv1a(0, profile.as_bytes());
    let b = fnv1a(0x9e37_79b9_7f4a_7c15, profile.as_bytes());
    let mut out = [0u8; 16];
    out[..8].copy_from_slice(&a.to_be_bytes());
    out[8..].copy_from_slice(&b.to_be_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_name_is_sanitized() {
        assert_eq!(sanitize_profile("Alice"), "alice");
        assert_eq!(sanitize_profile("a b/c"), "abc");
        assert_eq!(sanitize_profile("--"), "--");
        assert_eq!(sanitize_profile(""), "");
        assert_eq!(sanitize_profile(&"x".repeat(40)).len(), 32);
    }

    #[test]
    fn store_id_is_stable_and_distinct() {
        assert_eq!(profile_store_id("alice"), profile_store_id("alice"));
        assert_ne!(profile_store_id("alice"), profile_store_id("bob"));
        assert_eq!(profile_store_id("default").len(), 16);
    }
}

// ==================== 窗口辅助 ====================

fn show_main(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
    }
}

/// 打开服务器设置窗口（已开则聚焦）
fn open_settings_window(app: &AppHandle) -> tauri::Result<()> {
    if let Some(win) = app.get_webview_window("settings") {
        let _ = win.show();
        let _ = win.set_focus();
        return Ok(());
    }
    let win = WebviewWindowBuilder::new(app, "settings", WebviewUrl::App("settings.html".into()))
        .title("服务器设置")
        .inner_size(440.0, 380.0)
        .resizable(false)
        .initialization_script(TAURI_BRIDGE)
        .center()
        .build()?;
    let _ = win;
    Ok(())
}

fn toggle_autostart(app: &AppHandle, item: &CheckMenuItem<tauri::Wry>) -> anyhow::Result<()> {
    let mgr = app.autolaunch();
    let enabled = mgr.is_enabled().unwrap_or(false);
    if enabled {
        mgr.disable()?;
        item.set_checked(false)?;
    } else {
        mgr.enable()?;
        item.set_checked(true)?;
    }
    Ok(())
}

// ==================== IPC 命令 ====================

/// 在独立窗口打开会议页面（主窗口保持可用）
///
/// 已存在会议窗口时复用并导航到新会议；URL 仅允许 http/https。
#[tauri::command]
async fn open_meeting_window(app: AppHandle, url: String, title: Option<String>) -> Result<(), String> {
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err("仅支持 http/https 会议地址".into());
    }
    let parsed = url.parse::<tauri::Url>().map_err(|_| "无效的会议地址".to_string())?;
    let title = title.unwrap_or_else(|| "会议".into());

    if let Some(win) = app.get_webview_window("meeting") {
        let _ = win.set_title(&title);
        win.navigate(parsed).map_err(|e| e.to_string())?;
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
        return Ok(());
    }

    let ctx = app.state::<ProfileContext>();
    let mut builder = WebviewWindowBuilder::new(&app, "meeting", WebviewUrl::External(parsed))
        .title(title)
        .inner_size(1200.0, 800.0)
        .min_inner_size(900.0, 600.0)
        .center();
    // 与主窗口共用同一 profile 的 cookie/localStorage，会议窗口无需重新登录
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        builder = builder.profile_identifier(profile_store_id(&ctx.profile));
    }
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        builder = builder.data_directory(ctx.dir.join("webview"));
    }
    builder = builder.initialization_script(TAURI_BRIDGE);
    builder.build().map_err(|e| e.to_string())?;
    Ok(())
}

/// 关闭独立会议窗口（离开会议时调用）。
/// 返回 true 表示确实存在并关闭了独立会议窗口；false 表示当前是主窗口内开会，
/// 调用方应自行导航回会议列表。
#[tauri::command]
fn close_meeting_window(app: AppHandle) -> Result<bool, String> {
    if let Some(win) = app.get_webview_window("meeting") {
        win.close().map_err(|e| e.to_string())?;
        return Ok(true);
    }
    Ok(false)
}

/// 查询服务器配置状态（加载页据此决定跳转或显示设置表单）
#[tauri::command]
fn get_server_state(state: tauri::State<'_, DesktopState>) -> ServerState {
    let cfg = state.settings.get();
    ServerState {
        has_url: !cfg.server_url.trim().is_empty(),
        server_url: cfg.server_url,
        ws_url: cfg.ws_url,
    }
}

/// 保存服务器配置：持久化 + 通知后台监听重连 + 主窗口跳转新地址
#[tauri::command]
async fn set_server_urls(
    app: AppHandle,
    state: tauri::State<'_, DesktopState>,
    server_url: String,
    ws_url: Option<String>,
) -> Result<ServerState, String> {
    let url = server_url.trim().to_string();
    let url = validate_server_url(&url)?;
    let cfg = state.settings.set_server(url, ws_url);

    // 已有登录态 → 用新地址重启后台监听
    let token = state.notifier.current_token();
    let user_id = state.notifier.current_user_id();
    if let Some(t) = token {
        state.notifier.set_session(app.clone(), t, user_id);
    }

    // 主窗口跳转新网关（SPA 路由兜底 /chat）
    if let Some(win) = app.get_webview_window("main") {
        if let Ok(url) = tauri::Url::parse(&format!(
            "{}/chat",
            cfg.server_url.trim_end_matches('/')
        )) {
            let _ = win.navigate(url);
        }
        let _ = win.show();
        let _ = win.set_focus();
    }
    // 广播给其他窗口（设置窗口自行关闭）
    let _ = app.emit("server-changed", &cfg);

    Ok(ServerState {
        has_url: true,
        server_url: cfg.server_url,
        ws_url: cfg.ws_url,
    })
}

/// Web 端登录态推送：启动后台消息监听（需调用方二次确认）
#[tauri::command]
fn set_session(
    app: AppHandle,
    state: tauri::State<'_, DesktopState>,
    token: String,
    user_id: Option<String>,
    confirmed: Option<bool>,
) -> Result<(), String> {
    if confirmed != Some(true) {
        return Err("set_session 需要用户二次确认".into());
    }
    let uid = user_id.and_then(|s| uuid::Uuid::parse_str(&s).ok());
    state.notifier.set_session(app, token, uid);
    Ok(())
}

/// Web 端登出：停止后台监听
#[tauri::command]
fn clear_session(state: tauri::State<'_, DesktopState>) {
    state.notifier.clear_session();
}

#[cfg(target_os = "macos")]
#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    /// 是否已获得屏幕录制权限（不弹窗）
    fn CGPreflightScreenCaptureAccess() -> bool;
    /// 申请屏幕录制权限（首次调用会弹系统授权框）
    fn CGRequestScreenCaptureAccess() -> bool;
}

/// 原生截图。
///
/// - macOS：调用系统 `screencapture -i` 直接框选区域，返回裁剪后的 PNG。
/// - Windows：用系统绘制 API 截取整个虚拟桌面，返回整屏 PNG，由前端框选区域。
///
/// `hide_window` 为 true 时先隐藏主窗口（避免截到自己），截图结束后自动恢复。
/// 用户按 Esc 取消时返回 Err("截图已取消")，前端静默处理。
#[tauri::command]
async fn capture_screen(
    app: AppHandle,
    hide_window: Option<bool>,
    confirmed: Option<bool>,
) -> Result<String, String> {
    if confirmed != Some(true) {
        return Err("截图需要用户二次确认".into());
    }
    let win = app.get_webview_window("main");
    let hide = hide_window.unwrap_or(false);
    if hide {
        if let Some(w) = &win {
            let _ = w.hide();
        }
    }
    let result = capture_screen_platform(hide).await;
    if hide {
        if let Some(w) = &win {
            let _ = w.show();
            let _ = w.set_focus();
        }
    }
    result
}

#[cfg(target_os = "macos")]
async fn capture_screen_platform(wait_for_hide: bool) -> Result<String, String> {
    // 先检查「屏幕录制」授权：未授权时 screencapture 只会返回
    // “could not create image from rect”，用户无法判断原因。
    if !unsafe { CGPreflightScreenCaptureAccess() } {
        let _ = unsafe { CGRequestScreenCaptureAccess() };
        return Err("尚未获得「屏幕录制」权限：请在系统设置 → 隐私与安全性 → 屏幕录制中勾选本应用，然后退出并重启客户端".into());
    }
    capture_screen_macos(wait_for_hide).await
}

#[cfg(target_os = "windows")]
async fn capture_screen_platform(wait_for_hide: bool) -> Result<String, String> {
    capture_screen_windows(wait_for_hide).await
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
async fn capture_screen_platform(_wait_for_hide: bool) -> Result<String, String> {
    Err("当前平台不支持原生截图".into())
}

#[cfg(target_os = "macos")]
async fn capture_screen_macos(wait_for_hide: bool) -> Result<String, String> {
    {
        use base64::Engine;
        let path = std::env::temp_dir().join(format!("eim-shot-{}.png", uuid::Uuid::new_v4()));
        let target = path.clone();
        let output = tauri::async_runtime::spawn_blocking(move || {
            if wait_for_hide {
                std::thread::sleep(std::time::Duration::from_millis(220));
            }
            std::process::Command::new("/usr/sbin/screencapture")
                .args(["-i", "-x", "-t", "png"])
                .arg(&target)
                .output()
        })
        .await
        .map_err(|e| format!("截图进程启动失败：{e}"))?
        .map_err(|e| format!("截图失败：{e}"))?;

        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
            // 取消框选时系统也会报 could not create image from rect，按取消处理
            if err.contains("could not create image from rect") {
                return Err("截图已取消".into());
            }
            return Err(if err.is_empty() {
                "系统截图失败（可能未授予「屏幕录制」权限）".into()
            } else {
                format!("系统截图失败：{err}")
            });
        }
        if !path.exists() {
            return Err("截图已取消".into());
        }
        let bytes = std::fs::read(&path).map_err(|_| "截图已取消".to_string())?;
        let _ = std::fs::remove_file(&path);
        if bytes.is_empty() {
            return Err("截图已取消".into());
        }
        Ok(format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        ))
    }
}

/// Windows 原生截图：截取整个虚拟桌面，交给前端框选。
///
/// 使用系统自带的 PowerShell + System.Drawing，避免引入额外原生依赖；
/// 多显示器按虚拟桌面范围截取。失败时前端会回退到 getDisplayMedia。
#[cfg(target_os = "windows")]
async fn capture_screen_windows(wait_for_hide: bool) -> Result<String, String> {
    use base64::Engine;
    let output = tauri::async_runtime::spawn_blocking(move || {
        if wait_for_hide {
            std::thread::sleep(std::time::Duration::from_millis(220));
        }
        let script = r#"
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
$b = [System.Windows.Forms.SystemInformation]::VirtualScreen
$bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.CopyFromScreen($b.Left, $b.Top, 0, 0, $bmp.Size)
$ms = New-Object System.IO.MemoryStream
$bmp.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png)
[Console]::Out.Write([Convert]::ToBase64String($ms.ToArray()))
$g.Dispose()
$bmp.Dispose()
$ms.Dispose()
"#;
        std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-STA", "-Command", script])
            .output()
    })
    .await
    .map_err(|e| format!("截图进程启动失败：{e}"))?
    .map_err(|e| format!("截图失败：{e}"))?;

    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if err.is_empty() {
            "系统截图失败".into()
        } else {
            format!("系统截图失败：{err}")
        });
    }
    let b64 = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if b64.is_empty() {
        return Err("截图失败：未获取到画面".into());
    }
    Ok(format!("data:image/png;base64,{b64}"))
}