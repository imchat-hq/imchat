//! 桌面客户端入口：插件装配 / 托盘 / 窗口行为 / IPC 命令
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eim_desktop_lib::notifier::Notifier;
use eim_desktop_lib::settings::SettingsStore;
use serde::Serialize;
use std::sync::Arc;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};
use tauri_plugin_notification::NotificationExt;

/// 托盘图标（编译期嵌入，dev/prod 一致）
const TRAY_ICON: &[u8] = include_bytes!("../icons/tray-32.png");

/// 应用托管状态
struct DesktopState {
    settings: Arc<SettingsStore>,
    notifier: Notifier,
}

/// get_server_state 返回结构
#[derive(Serialize)]
struct ServerState {
    server_url: String,
    ws_url: String,
    has_url: bool,
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,eim_desktop=debug".into()),
        )
        .init();

    tauri::Builder::default()
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, None))
        .setup(|app| {
            // ---- 设置存储（系统配置目录）----
            let config_dir = app
                .path()
                .app_config_dir()
                .map_err(|e| format!("配置目录不可用: {e}"))?;
            let settings = Arc::new(SettingsStore::load(SettingsStore::default_path(
                &config_dir,
            )));
            let notifier = Notifier::new(settings.clone());
            app.manage(DesktopState {
                settings: settings.clone(),
                notifier: notifier.clone(),
            });

            // 通知权限（best-effort；macOS 首次弹系统授权框）
            if let Err(e) = app.notification().request_permission() {
                tracing::debug!("通知权限请求跳过: {e}");
            }

            // ---- 托盘 ----
            let show_item = MenuItem::with_id(app, "show", "显示主窗口", true, None::<&str>)?;
            let settings_item = MenuItem::with_id(app, "settings", "服务器设置…", true, None::<&str>)?;
            // 开机自启初始勾选状态
            let autostart_on = app
                .autolaunch()
                .is_enabled()
                .unwrap_or(false);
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
            let _tray = TrayIconBuilder::new()
                .icon(tray_icon)
                .tooltip("企业通讯助手")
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
            if let Some(win) = app.get_webview_window("main") {
                let win2 = win.clone();
                win.on_window_event(move |event| {
                    if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                        api.prevent_close();
                        let _ = win2.hide();
                    }
                });
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_server_state,
            set_server_urls,
            set_session,
            clear_session
        ])
        .run(tauri::generate_context!())
        .expect("桌面客户端启动失败");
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
    if !(url.starts_with("http://") || url.starts_with("https://")) || url.len() < 12 {
        return Err("服务器地址需为 http(s):// 开头，例如 http://127.0.0.1:8080".into());
    }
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

/// Web 端登录态推送：启动后台消息监听（SPA 在登录成功/会话恢复时调用）
#[tauri::command]
fn set_session(
    app: AppHandle,
    state: tauri::State<'_, DesktopState>,
    token: String,
    user_id: Option<String>,
) {
    let uid = user_id.and_then(|s| uuid::Uuid::parse_str(&s).ok());
    state.notifier.set_session(app, token, uid);
}

/// Web 端登出：停止后台监听
#[tauri::command]
fn clear_session(state: tauri::State<'_, DesktopState>) {
    state.notifier.clear_session();
}