//! 桌面客户端入口：插件装配 / 托盘 / 窗口行为 / IPC 命令
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eim_desktop_lib::notifier::Notifier;
use eim_desktop_lib::settings::{
    gateway_url, is_gateway_origin_allowed, same_webview_origin, validate_server_url, SettingsStore,
};
use serde::Serialize;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};
use tauri_plugin_notification::NotificationExt;

/// 注册应用通知身份：否则未安装/绿色版 Windows 会把 Toast 归属为
/// “Windows PowerShell”，标题也显示成 PowerShell。
#[cfg(windows)]
fn ensure_notification_identity() {
    use std::os::windows::ffi::OsStrExt;
    const AUMID: &str = "com.enterpriseim.desktop";

    let wide: Vec<u16> = std::ffi::OsStr::new(AUMID)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(wide.as_ptr());
    }

    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if let Ok((key, _)) = hkcu.create_subkey(format!(r"Software\Classes\AppUserModelId\{AUMID}")) {
        let _ = key.set_value("DisplayName", &"企业通讯助手");
        if let Ok(exe) = std::env::current_exe() {
            let _ = key.set_value("IconUri", &exe.display().to_string());
        }
    }
}
/// 托盘图标（编译期嵌入，dev/prod 一致）
const TRAY_ICON: &[u8] = include_bytes!("../icons/tray-32.png");

/// 最小 IPC 桥（审计 S-04）：关闭 withGlobalTauri 后，仅向页面暴露白名单命令。
const TAURI_BRIDGE: &str = r#"
(function () {
  if (window.__TAURI__) return;
  var internals = window.__TAURI_INTERNALS__;
  if (!internals) return;
  var allowed = {
    get_server_state: 1, probe_server: 1, set_server_urls: 1, open_server_setup: 1, set_session: 1, clear_session: 1,
    capture_screen: 1, open_meeting_window: 1, close_meeting_window: 1,
    download_url: 1, download_status: 1, download_pause: 1, download_cancel: 1,
    open_file: 1, reveal_file: 1, locate_local_file: 1, set_main_fullscreen: 1,
    open_shot_overlay: 1, show_shot_window: 1, get_shot_payload: 1, get_shot_conv: 1, get_shot_token: 1, finish_shot: 1, cancel_shot: 1, take_shot_result: 1,
    window_minimize: 1, window_toggle_maximize: 1, window_close: 1, window_start_drag: 1,
    window_move_by: 1,
    window_set_auth_mode: 1,
    show_todo_sticky: 1, get_todo_sticky: 1, close_todo_sticky: 1, open_todo_page: 1,
    show_notification: 1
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
    session_lock: tokio::sync::Mutex<()>,
    settings: Arc<SettingsStore>,
    notifier: Notifier,
    /// 托盘「服务器设置…」置位：启动页下次读取后清零，并停留在配置表单
    open_setup: std::sync::atomic::AtomicBool,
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
    session_scope: String,
    server_url: String,
    ws_url: String,
    has_url: bool,
    open_setup: bool,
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
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            None,
        ))
        .setup(move |app| {
            #[cfg(windows)]
            ensure_notification_identity();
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
                                settings.set_server(valid, None)?;
                            }
                            Err(e) => tracing::warn!(err = %e, "EIM_SERVER_URL 未通过校验，忽略"),
                        }
                    }
                }
            }
            let saved = settings.get();
            if !saved.server_url.is_empty() && uuid::Uuid::parse_str(&saved.session_scope).is_err()
            {
                settings.set_server(saved.server_url, Some(saved.ws_url))?;
            }
            let settings = Arc::new(settings);
            if let Ok(gateway) = gateway_url(&settings.get().server_url) {
                bind_gateway_capabilities(app.handle(), &gateway)?;
            }
            let notifier = Notifier::new(settings.clone());
            app.manage(DesktopState {
                session_lock: tokio::sync::Mutex::new(()),
                settings: settings.clone(),
                notifier: notifier.clone(),
                open_setup: std::sync::atomic::AtomicBool::new(false),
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
            // 未配置服务器时首屏就是兜底/登录页：直接以登录窗尺寸出现，
            // 避免先弹出主窗口大小（1280×800）再被页面缩小的突兀跳动
            let has_server = !settings.get().server_url.trim().is_empty();
            let (start_w, start_h, min_w, min_h) = if has_server {
                (1280.0, 800.0, 1024.0, 680.0)
            } else {
                (980.0, 640.0, 760.0, 520.0)
            };
            let navigation_settings = settings.clone();
            let shell = shell_base_url(app.handle());
            let mut builder =
                WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                    .on_navigation(move |target| {
                        same_webview_origin(&shell, target)
                            || is_gateway_origin_allowed(
                                &navigation_settings.get().server_url,
                                target,
                            )
                    })
                    .on_new_window(|url, _| open_external_popup(url))
                    .title(title)
                    .inner_size(start_w, start_h)
                    .min_inner_size(min_w, min_h)
                    // 先隐藏：等页面确定是登录窗还是主窗口并按对应尺寸调用
                    // window_set_auth_mode 后再显示，避免"先弹大窗再缩小"
                    .visible(false)
                    .center();
            // 自定义标题栏：macOS / Windows 去掉系统装饰并透明化，由 Web 端自绘并裁圆角
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            {
                builder = builder.decorations(false).transparent(true);
            }
            #[cfg(target_os = "windows")]
            {
                // WebView2 下 Tauri 的原生文件拖放接管后，页面内的 HTML5 拖放（通讯录区块排序等）
                // 会被立即取消（dragstart 后直接 dragend）。关闭原生接管，文件拖发与排序都走 HTML5。
                builder = builder.disable_drag_drop_handler();
            }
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

            // 兜底显示：页面异常（加载失败 / 未调用 window_set_auth_mode）时也要能看到窗口
            {
                let w = main_win.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_secs(10));
                    if !w.is_visible().unwrap_or(true) {
                        let _ = w.show();
                    }
                });
            }

            // 通知权限（best-effort；macOS 首次弹系统授权框）
            if let Err(e) = app.notification().request_permission() {
                tracing::debug!("通知权限请求跳过: {e}");
            }

            // ---- 托盘 ----
            let show_item = MenuItem::with_id(app, "show", "显示主窗口", true, None::<&str>)?;
            let settings_item =
                MenuItem::with_id(app, "settings", "服务器设置…", true, None::<&str>)?;
            // 开机自启仅由 default profile 管理，避免多开时互相覆盖
            let autostart_on = is_default && app.autolaunch().is_enabled().unwrap_or(false);
            let autostart_item = CheckMenuItem::with_id(
                app,
                "autostart",
                "开机自启",
                true,
                autostart_on,
                None::<&str>,
            )?;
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

            let tray_icon = tauri::image::Image::from_bytes(TRAY_ICON)
                .map_err(|e| format!("托盘图标解析失败: {e}"))?;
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
                            if let Err(e) = show_server_setup(app) {
                                tracing::warn!("服务器设置页打开失败: {e}");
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
            probe_server,
            set_server_urls,
            open_server_setup,
            set_session,
            clear_session,
            capture_screen,
            open_meeting_window,
            close_meeting_window,
            download_url,
            download_status,
            download_pause,
            download_cancel,
            open_file,
            reveal_file,
            locate_local_file,
            set_main_fullscreen,
            window_minimize,
            window_toggle_maximize,
            window_close,
            window_start_drag,
            window_move_by,
            window_set_auth_mode,
            show_todo_sticky,
            get_todo_sticky,
            close_todo_sticky,
            open_todo_page,
            open_shot_overlay,
            show_shot_window,
            get_shot_payload,
            get_shot_conv,
            get_shot_token,
            finish_shot,
            cancel_shot,
            take_shot_result,
            show_notification
        ])
        .run(desktop_context())
        .expect("桌面客户端启动失败");
}

mod profile;
use profile::parse_profile;
#[cfg(any(target_os = "macos", target_os = "windows"))]
use profile::profile_store_id;

// ==================== 窗口辅助 ====================

fn show_main(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
    }
}

fn desktop_context<R: tauri::Runtime>() -> tauri::Context<R> {
    tauri::generate_context!()
}

fn bind_gateway_capabilities<R: tauri::Runtime>(
    app: &AppHandle<R>,
    gateway: &tauri::Url,
) -> anyhow::Result<()> {
    let origin = gateway.origin().ascii_serialization();
    for (identifier, template) in [
        (
            "configured-gateway-main",
            include_str!("../capabilities/default.json"),
        ),
        (
            "configured-gateway-meeting",
            include_str!("../capabilities/meeting.json"),
        ),
    ] {
        let mut capability: serde_json::Value = serde_json::from_str(template)?;
        capability["identifier"] = identifier.into();
        capability["local"] = false.into();
        capability["remote"] = serde_json::json!({"urls": [format!("{origin}/*")]});
        app.add_capability(serde_json::to_string(&capability)?)?;
    }
    Ok(())
}

#[cfg(test)]
mod gateway_capability_tests {
    use super::{bind_gateway_capabilities, desktop_context};
    use tauri::ipc::{CallbackFn, InvokeBody};
    use tauri::test::{get_ipc_response, mock_builder, MockRuntime, INVOKE_KEY};
    use tauri::webview::InvokeRequest;
    use tauri::{Url, WebviewWindow, WebviewWindowBuilder};

    #[tauri::command]
    fn get_server_state() -> bool {
        true
    }

    #[tauri::command]
    fn probe_server() -> bool {
        true
    }

    #[tauri::command]
    fn get_shot_token() -> bool {
        true
    }

    #[tauri::command]
    fn close_meeting_window() -> bool {
        true
    }

    fn invoke(window: &WebviewWindow<MockRuntime>, origin: &str, command: &str) -> bool {
        get_ipc_response(
            window,
            InvokeRequest {
                cmd: command.into(),
                callback: CallbackFn(0),
                error: CallbackFn(1),
                url: origin.parse().unwrap(),
                body: InvokeBody::default(),
                headers: Default::default(),
                invoke_key: INVOKE_KEY.into(),
            },
        )
        .is_ok()
    }

    #[test]
    fn ipc_permissions_require_both_the_authorized_gateway_and_window() {
        let app = mock_builder()
            .invoke_handler(tauri::generate_handler![
                get_server_state,
                probe_server,
                get_shot_token,
                close_meeting_window
            ])
            .build(desktop_context())
            .unwrap();
        let main = WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .unwrap();
        let meeting = WebviewWindowBuilder::new(&app, "meeting", Default::default())
            .build()
            .unwrap();
        let shot = WebviewWindowBuilder::new(&app, "shot", Default::default())
            .build()
            .unwrap();
        let gateway = Url::parse("https://gateway.example.test:18443/team").unwrap();
        let remote = "https://gateway.example.test:18443/login?client=desktop";
        let local = if cfg!(windows) {
            "http://tauri.localhost/index.html"
        } else {
            "tauri://localhost/index.html"
        };

        assert!(!invoke(&main, remote, "get_server_state"));
        bind_gateway_capabilities(app.handle(), &gateway).unwrap();
        assert!(invoke(&main, remote, "get_server_state"));
        assert!(!invoke(
            &main,
            "https://gateway.example.test/login",
            "get_server_state"
        ));
        assert!(!invoke(
            &main,
            "https://gateway.example.test:18444/login",
            "get_server_state"
        ));
        assert!(!invoke(
            &main,
            "https://external.example.test:18443/login",
            "get_server_state"
        ));
        assert!(!invoke(&main, remote, "probe_server"));
        assert!(invoke(&main, local, "probe_server"));
        assert!(invoke(&meeting, remote, "close_meeting_window"));
        assert!(!invoke(&meeting, remote, "get_server_state"));
        assert!(!invoke(&shot, remote, "get_shot_token"));
        assert!(!invoke(&main, local, "get_shot_token"));
        assert!(invoke(&shot, local, "get_shot_token"));
    }
}

/// 服务器设置：与登录页同一个主窗口，只是切换到配置页（不新建窗口）。
///
/// 启动页 `shell/index.html` 本身就是服务器设置页：置一次性标记后把主窗口
/// 导航回启动页，页面读到标记便跳过自动进入登录页，直接停留/回显在配置表单上。
fn show_server_setup(app: &AppHandle) -> tauri::Result<()> {
    let Some(win) = app.get_webview_window("main") else {
        return Ok(());
    };
    let _ = win.show();
    let _ = win.unminimize();
    let _ = win.set_focus();
    if let Some(state) = app.try_state::<DesktopState>() {
        state
            .open_setup
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }
    let mut url = shell_base_url(app);
    url.set_fragment(None);
    let result = win.navigate(url.clone());
    if let Err(e) = &result {
        tracing::warn!(url = %url, err = %e, "切换到服务器设置页失败");
        if let Some(state) = app.try_state::<DesktopState>() {
            state
                .open_setup
                .store(false, std::sync::atomic::Ordering::SeqCst);
        }
    }
    result
}

/// 本地兜底页地址：必须与主窗口启动时加载的地址同源，不能写死。
///
/// - `tauri dev`：由 CLI 自带的静态服务提供（`devUrl`，如 http://127.0.0.1:1430/），
///   此时不打包内置资源，写死 `tauri://localhost/` 会得到 `asset not found`
/// - 打包版本：内置资源经 `tauri://` 协议提供
fn shell_base_url(app: &AppHandle) -> tauri::Url {
    if let Some(dev) = &app.config().build.dev_url {
        return dev.clone();
    }
    #[cfg(target_os = "windows")]
    let raw = "http://tauri.localhost/";
    #[cfg(not(target_os = "windows"))]
    let raw = "tauri://localhost/";
    tauri::Url::parse(raw).expect("内置协议地址恒定有效")
}

fn open_external_popup(url: tauri::Url) -> tauri::webview::NewWindowResponse<tauri::Wry> {
    if matches!(url.scheme(), "https" | "http")
        && url.username().is_empty()
        && url.password().is_none()
    {
        #[cfg(target_os = "windows")]
        let result = shell_execute(url.as_str(), "");
        #[cfg(target_os = "macos")]
        let result = std::process::Command::new("open")
            .arg(url.as_str())
            .spawn()
            .map(|_| ())
            .map_err(|e| e.to_string());
        #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
        let result = std::process::Command::new("xdg-open")
            .arg(url.as_str())
            .spawn()
            .map(|_| ())
            .map_err(|e| e.to_string());
        if result.is_err() {
            tracing::warn!("无法用系统浏览器打开外部链接");
        }
    }
    tauri::webview::NewWindowResponse::Deny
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

// ==================== 待办提醒：系统级便利贴窗口 ====================

static STICKY_PAYLOADS: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();

fn sticky_payloads() -> &'static Mutex<HashMap<String, String>> {
    STICKY_PAYLOADS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 在屏幕右侧弹出系统级便利贴：独立置顶小窗，不抢焦点，切到其他应用也可见。
///
/// - `kind`：start（即将开始，默认 30 秒）/ end（已到期，默认 60 秒）
/// - `page`：`mail` 时为新邮件便利贴（点击打开邮件页），缺省为待办
/// - `sender`：仅邮件便利贴使用，显示发件人
/// - `slot`：同屏最多 3 张，按序号纵向堆叠；缺省时接在现有便利贴下面
/// 注意：创建窗口的命令必须是 async——同步命令在主线程的 IPC 回调里执行，
/// 其中 `build()` 在 Windows 上不会返回，会连带卡死整个 UI 线程。
#[tauri::command]
async fn show_todo_sticky(
    app: AppHandle,
    kind: String,
    title: String,
    time: String,
    seconds: Option<u32>,
    slot: Option<u32>,
    page: Option<String>,
    sender: Option<String>,
) -> Result<(), String> {
    let seconds = seconds.unwrap_or(30).clamp(5, 600);
    let is_mail = page.as_deref() == Some("mail");
    let slot = slot
        .unwrap_or_else(|| {
            u32::try_from(
                app.webview_windows()
                    .keys()
                    .filter(|label| label.starts_with("todo-sticky-"))
                    .count(),
            )
            .unwrap_or(0)
        })
        .min(2);
    let label = format!("todo-sticky-{}", uuid::Uuid::new_v4());
    let payload = serde_json::json!({
        "kind": kind,
        "title": title,
        "time": time,
        "seconds": seconds,
        "page": if is_mail { "mail" } else { "todo" },
        "sender": sender.unwrap_or_default(),
    })
    .to_string();
    if let Ok(mut map) = sticky_payloads().lock() {
        map.insert(label.clone(), payload);
    }

    let shell = shell_base_url(&app);
    let mut builder =
        WebviewWindowBuilder::new(&app, &label, WebviewUrl::App("sticky.html".into()))
            .on_navigation(move |target| same_webview_origin(&shell, target))
            .on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny)
            .title(if is_mail {
                "新邮件提醒"
            } else {
                "待办提醒"
            })
            .inner_size(320.0, 112.0)
            .resizable(false)
            .decorations(false)
            .transparent(true)
            .always_on_top(true)
            .skip_taskbar(true)
            .shadow(false)
            .focused(false)
            .visible(false)
            .initialization_script(TAURI_BRIDGE);
    #[cfg(target_os = "macos")]
    {
        // 首次点击即生效，避免为了点便利贴先激活整个应用
        builder = builder.accept_first_mouse(true);
    }
    let win = builder
        .build()
        .map_err(|e| format!("打开待办提醒失败：{e}"))?;

    // 贴在主窗口所在显示器右侧（距顶 72px，间隔 122px 向下堆叠）
    let anchor = app
        .get_webview_window("main")
        .and_then(|w| w.current_monitor().ok().flatten())
        .or_else(|| win.primary_monitor().ok().flatten());
    if let Some(monitor) = anchor {
        let scale = monitor.scale_factor();
        let pos = monitor.position();
        let size = monitor.size();
        let x = pos.x as f64 + size.width as f64 - (320.0 + 18.0) * scale;
        let y = pos.y as f64 + (72.0 + slot as f64 * 122.0) * scale;
        let _ = win.set_position(tauri::PhysicalPosition::new(
            x.round() as i32,
            y.round() as i32,
        ));
        let _ = win.set_size(tauri::PhysicalSize::new(
            (320.0 * scale).round() as u32,
            (112.0 * scale).round() as u32,
        ));
    }
    win.show().map_err(|e| e.to_string())?;
    tracing::info!(
        "便利贴已弹出 label={label} page={} seconds={seconds}",
        if is_mail { "mail" } else { "todo" }
    );

    // 兜底：页面脚本异常时也按时关闭，避免便利贴常驻
    let app2 = app.clone();
    let label2 = label.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(u64::from(seconds) + 3));
        if let Some(w) = app2.get_webview_window(&label2) {
            let _ = w.close();
        }
        if let Ok(mut map) = sticky_payloads().lock() {
            map.remove(&label2);
        }
    });
    Ok(())
}

/// 便利贴页面读取自己的展示数据（JSON 字符串）
#[tauri::command]
fn get_todo_sticky(win: tauri::WebviewWindow) -> Option<String> {
    sticky_payloads()
        .lock()
        .ok()
        .and_then(|map| map.get(win.label()).cloned())
}

/// 便利贴自行关闭
#[tauri::command]
fn close_todo_sticky(win: tauri::WebviewWindow) {
    if let Ok(mut map) = sticky_payloads().lock() {
        map.remove(win.label());
    }
    let _ = win.close();
}

/// 点击便利贴：关闭它并唤起主窗口，跳转到对应页面（待办 / 邮件）
#[tauri::command]
fn open_todo_page(app: AppHandle, win: tauri::WebviewWindow) {
    let is_mail = sticky_payloads()
        .lock()
        .ok()
        .and_then(|map| map.get(win.label()).cloned())
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
        .and_then(|v| v.get("page").and_then(|p| p.as_str()).map(str::to_owned))
        .is_some_and(|page| page == "mail");
    if let Ok(mut map) = sticky_payloads().lock() {
        map.remove(win.label());
    }
    let _ = win.close();
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.show();
        let _ = main.unminimize();
        let _ = main.set_focus();
        // 主窗口隐藏期间 WebView 定时器可能被节流，用事件立即通知路由跳转
        let event = if is_mail {
            "eim-mail-open"
        } else {
            "eim-todo-open"
        };
        let _ = main.eval(&format!("window.dispatchEvent(new Event('{event}'))"));
    }
}

// ==================== IPC 命令 ====================

/// 在独立窗口打开会议页面（主窗口保持可用）
///
/// 新建、复用和导航统一限制到配置好的网关来源。
#[tauri::command]
async fn open_meeting_window(
    app: AppHandle,
    url: String,
    title: Option<String>,
) -> Result<(), String> {
    let parsed = url
        .parse::<tauri::Url>()
        .map_err(|_| "无效的会议地址".to_string())?;
    let settings = &app.state::<DesktopState>().settings;
    if !is_gateway_origin_allowed(&settings.get().server_url, &parsed) {
        return Err("会议地址必须与当前网关同源".into());
    }
    let settings = settings.clone();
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
        .on_navigation(move |destination| {
            is_gateway_origin_allowed(&settings.get().server_url, destination)
        })
        .on_new_window(|url, _| open_external_popup(url))
        .title(title)
        .inner_size(1200.0, 800.0)
        .min_inner_size(900.0, 600.0)
        .center();
    // 自定义标题栏：去掉系统装饰并透明化，由会议页自绘红绿灯并裁圆角
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        builder = builder.decorations(false).transparent(true);
    }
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

/// 桌面原生流式下载：边收边写盘，避免大文件被读进 WebView 内存导致失败。
/// 返回实际保存路径（默认 ~/Downloads，重名自动加序号）。
#[derive(Clone, Serialize)]
struct DownloadProgress {
    received: u64,
    total: u64,
    pct: f64,
    status: String,
    path: Option<String>,
    error: Option<String>,
}

static DOWNLOAD_PROGRESS: std::sync::OnceLock<
    std::sync::Mutex<std::collections::HashMap<String, DownloadProgress>>,
> = std::sync::OnceLock::new();

fn progress_map() -> &'static std::sync::Mutex<std::collections::HashMap<String, DownloadProgress>>
{
    DOWNLOAD_PROGRESS.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// 查询某个文件的下载进度（前端轮询；桌面壳未暴露 event API）
#[tauri::command]
fn download_status(file_id: String) -> Option<DownloadProgress> {
    progress_map()
        .lock()
        .ok()
        .and_then(|map| map.get(&file_id).cloned())
}

static DOWNLOAD_PARTIALS: std::sync::OnceLock<
    std::sync::Mutex<std::collections::HashMap<String, String>>,
> = std::sync::OnceLock::new();

fn partial_map() -> &'static std::sync::Mutex<std::collections::HashMap<String, String>> {
    DOWNLOAD_PARTIALS.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// 下载控制：0=进行中，1=暂停，2=取消
static DOWNLOAD_CONTROLS: std::sync::OnceLock<
    std::sync::Mutex<
        std::collections::HashMap<String, std::sync::Arc<std::sync::atomic::AtomicU8>>,
    >,
> = std::sync::OnceLock::new();

fn control_for(key: &str) -> std::sync::Arc<std::sync::atomic::AtomicU8> {
    let map =
        DOWNLOAD_CONTROLS.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()));
    let mut guard = map.lock().expect("download control lock");
    guard
        .entry(key.to_string())
        .or_insert_with(|| std::sync::Arc::new(std::sync::atomic::AtomicU8::new(0)))
        .clone()
}

#[tauri::command]
fn download_pause(file_id: String) -> bool {
    if file_id.is_empty() {
        return false;
    }
    control_for(&file_id).store(1, std::sync::atomic::Ordering::SeqCst);
    true
}

#[tauri::command]
fn download_cancel(file_id: String) -> bool {
    if file_id.is_empty() {
        return false;
    }
    control_for(&file_id).store(2, std::sync::atomic::Ordering::SeqCst);
    // 无进行中的下载循环时（如暂停后取消），直接清掉部分文件；有循环时删除会失败并由循环清理
    if let Ok(mut map) = partial_map().lock() {
        if let Some(path) = map.remove(&file_id) {
            let _ = std::fs::remove_file(path);
        }
    }
    true
}

fn unique_download_path(dir: &std::path::Path, name: &str) -> std::path::PathBuf {
    let mut path = dir.join(sanitize_file_name(name));
    if path.exists() {
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("download")
            .to_string();
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        for i in 1..10_000 {
            let candidate = if ext.is_empty() {
                dir.join(format!("{stem} ({i})"))
            } else {
                dir.join(format!("{stem} ({i}).{ext}"))
            };
            if !candidate.exists() {
                path = candidate;
                break;
            }
        }
    }
    path
}

#[tauri::command]
async fn download_url(
    app: tauri::AppHandle,
    url: String,
    name: String,
    file_id: Option<String>,
    resume: Option<bool>,
) -> Result<String, String> {
    use futures_util::StreamExt;
    use std::sync::atomic::Ordering;
    use tokio::io::AsyncWriteExt;

    let key = file_id.clone().unwrap_or_default();
    let resume = resume.unwrap_or(false);
    let control = control_for(&key);
    control.store(0, Ordering::SeqCst);

    let emit =
        |received: u64, total: u64, status: &str, path: Option<&str>, error: Option<&str>| {
            let pct = if total > 0 {
                ((received as f64 / total as f64) * 100.0).min(100.0)
            } else {
                0.0
            };
            if !key.is_empty() {
                if let Ok(mut map) = progress_map().lock() {
                    map.insert(
                        key.clone(),
                        DownloadProgress {
                            received,
                            total,
                            pct,
                            status: status.to_string(),
                            path: path.map(|s| s.to_string()),
                            error: error.map(|s| s.to_string()),
                        },
                    );
                }
            }
            let _ = app.emit(
                "download-progress",
                serde_json::json!({
                    "file_id": key,
                    "received": received,
                    "total": total,
                    "pct": pct,
                    "status": status,
                    "path": path,
                    "error": error,
                }),
            );
        };

    let target = tauri::Url::parse(&url).map_err(|_| "无效的下载地址")?;
    let server = app.state::<DesktopState>().settings.get().server_url;
    let id = target
        .path()
        .strip_prefix("/api/v1/files/")
        .and_then(|id| uuid::Uuid::parse_str(id).ok());
    if !is_gateway_origin_allowed(&server, &target)
        || !id.is_some_and(|id| {
            file_id
                .as_ref()
                .is_none_or(|value| uuid::Uuid::parse_str(value).ok() == Some(id))
        })
        || !target
            .query_pairs()
            .any(|(name, value)| name == "ticket" && !value.is_empty())
    {
        return Err("下载地址必须是当前网关签发的文件下载票据".into());
    }
    let gateway = target.clone();
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::custom(move |attempt| {
            let next = attempt.url();
            let same_origin = same_webview_origin(&gateway, next);
            let object_storage = attempt.previous().len() == 1
                && next.scheme() == "https"
                && next.username().is_empty()
                && next.password().is_none()
                && next
                    .query_pairs()
                    .any(|(key, value)| key == "X-Amz-Signature" && !value.is_empty());
            if attempt.previous().len() <= 3 && (same_origin || object_storage) {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .connect_timeout(std::time::Duration::from_secs(15))
        .timeout(std::time::Duration::from_secs(3600))
        .build()
        .map_err(|e| e.to_string())?;

    let dir = managed_download_dir(&app)?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建下载目录失败：{e}"))?;
    reject_symlink_directory(&dir)?;

    // 续传：只在上次失败/暂停留下的部分文件存在时使用
    let mut path = std::path::PathBuf::new();
    let mut start_offset: u64 = 0;
    if resume && !key.is_empty() {
        if let Some(partial) = partial_map().lock().ok().and_then(|m| m.get(&key).cloned()) {
            if let Ok(candidate) = managed_file(&dir, std::path::Path::new(&partial)) {
                if let Ok(meta) = std::fs::metadata(&candidate) {
                    if meta.len() > 0 {
                        path = candidate;
                        start_offset = meta.len();
                    }
                }
            }
        }
    }
    if start_offset == 0 {
        path = unique_download_path(&dir, &name);
        if !key.is_empty() {
            if let Ok(mut map) = partial_map().lock() {
                map.remove(&key);
            }
        }
    }

    let resume_existing = start_offset > 0;
    let mut request = client.get(target);
    if start_offset > 0 {
        request = request.header(reqwest::header::RANGE, format!("bytes={start_offset}-"));
    }
    let resp = request
        .send()
        .await
        .map_err(|e| format!("下载请求失败：{}", e.without_url()))?;
    let status = resp.status();
    if !status.is_success() {
        let msg = format!("下载失败：HTTP {status}");
        emit(
            start_offset,
            start_offset,
            "error",
            Some(&path.to_string_lossy()),
            Some(&msg),
        );
        return Err(msg);
    }
    let remaining = resp.content_length().unwrap_or(0);
    let mut total = if start_offset > 0 && status == reqwest::StatusCode::PARTIAL_CONTENT {
        start_offset + remaining
    } else {
        if start_offset > 0 {
            // 服务端不支持 Range：从头覆盖
            start_offset = 0;
        }
        remaining
    };
    if total == 0 {
        total = remaining;
    }

    let path_text = path.to_string_lossy().to_string();
    emit(start_offset, total, "downloading", Some(&path_text), None);

    let mut file = if start_offset > 0 {
        tokio::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .await
            .map_err(|e| format!("打开文件失败：{e}"))?
    } else {
        tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(!resume_existing)
            .truncate(resume_existing)
            .open(&path)
            .await
            .map_err(|e| format!("创建文件失败：{e}"))?
    };

    let mut received: u64 = start_offset;
    let mut last_emit = std::time::Instant::now();
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        match control.load(Ordering::SeqCst) {
            1 => {
                file.flush().await.ok();
                if !key.is_empty() {
                    if let Ok(mut map) = partial_map().lock() {
                        map.insert(key.clone(), path_text.clone());
                    }
                }
                emit(received, total, "paused", Some(&path_text), None);
                return Ok(path_text);
            }
            2 => {
                drop(file);
                let _ = tokio::fs::remove_file(&path).await;
                if !key.is_empty() {
                    if let Ok(mut map) = partial_map().lock() {
                        map.remove(&key);
                    }
                }
                emit(
                    received,
                    total,
                    "cancelled",
                    Some(&path_text),
                    Some("已取消下载"),
                );
                return Ok(path_text);
            }
            _ => {}
        }
        let chunk = match chunk {
            Ok(c) => c,
            Err(e) => {
                let msg = format!("下载中断：{}", e.without_url());
                if !key.is_empty() {
                    if let Ok(mut map) = partial_map().lock() {
                        map.insert(key.clone(), path_text.clone());
                    }
                }
                emit(received, total, "error", Some(&path_text), Some(&msg));
                return Err(msg);
            }
        };
        file.write_all(&chunk)
            .await
            .map_err(|e| format!("写入文件失败：{e}"))?;
        received += chunk.len() as u64;
        if last_emit.elapsed() >= std::time::Duration::from_millis(200) {
            emit(received, total, "downloading", Some(&path_text), None);
            last_emit = std::time::Instant::now();
        }
    }
    file.flush().await.map_err(|e| e.to_string())?;
    if !key.is_empty() {
        if let Ok(mut map) = partial_map().lock() {
            map.remove(&key);
        }
    }
    emit(
        received,
        total.max(received),
        "done",
        Some(&path_text),
        None,
    );
    Ok(path_text)
}

/// Locate a matching artifact previously downloaded by this desktop profile.
#[tauri::command]
async fn locate_local_file(app: AppHandle, name: String, size: u64) -> Option<String> {
    let dir = managed_download_dir(&app).ok()?;
    let candidate = dir.join(sanitize_file_name(&name));
    let candidate = managed_file(&dir, &candidate).ok()?;
    let meta = tokio::fs::metadata(&candidate).await.ok()?;
    (meta.len() == size).then(|| candidate.to_string_lossy().into_owned())
}

#[cfg(target_os = "windows")]
fn shell_execute(file: &str, params: &str) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    let wide = |s: &str| -> Vec<u16> {
        std::ffi::OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    };
    let op = wide("open");
    let f = wide(file);
    let p = wide(params);
    let r = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            op.as_ptr(),
            f.as_ptr(),
            p.as_ptr(),
            std::ptr::null(),
            1,
        )
    };
    if (r as isize) <= 32 {
        Err(format!("打开失败（ShellExecute={}）", r as isize))
    } else {
        Ok(())
    }
}

#[tauri::command]
fn open_file(app: AppHandle, path: String) -> Result<(), String> {
    let p = managed_file(&managed_download_dir(&app)?, std::path::Path::new(&path))?;
    if !can_open_attachment(&p) {
        return Err("此文件类型请在文件管理器中打开".into());
    }
    #[cfg(target_os = "windows")]
    {
        let absolute = p.to_string_lossy();
        shell_execute(&absolute, "")
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(&p)
            .spawn()
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(&p)
            .spawn()
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

/// 在文件管理器中定位文件（选中）
#[tauri::command]
fn reveal_file(app: AppHandle, path: String) -> Result<(), String> {
    let p = managed_file(&managed_download_dir(&app)?, std::path::Path::new(&path))?;
    #[cfg(target_os = "windows")]
    {
        let absolute = p.to_string_lossy();
        // 用 ShellExecuteW 传原始参数，避免 Rust 参数转义把引号破坏导致 explorer 打开默认目录
        shell_execute("explorer.exe", &format!("/select,\"{absolute}\""))
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg("-R")
            .arg(&p)
            .spawn()
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let dir = p.parent().unwrap_or(std::path::Path::new("."));
        std::process::Command::new("xdg-open")
            .arg(dir)
            .spawn()
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

fn managed_download_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let scope = app.state::<DesktopState>().settings.get().session_scope;
    let scope = uuid::Uuid::parse_str(&scope).map_err(|_| "请先配置服务器")?;
    let downloads = app.path().download_dir().map_err(|e| e.to_string())?;
    Ok(downloads.join("IM-Chat").join(scope.to_string()))
}

fn reject_symlink_directory(dir: &std::path::Path) -> Result<(), String> {
    for path in [dir, dir.parent().ok_or("下载目录无效")?] {
        let metadata = std::fs::symlink_metadata(path).map_err(|_| "下载目录不可用")?;
        if !metadata.file_type().is_dir() {
            return Err("下载目录无效".into());
        }
    }
    Ok(())
}

fn managed_file(dir: &std::path::Path, path: &std::path::Path) -> Result<PathBuf, String> {
    reject_symlink_directory(dir)?;
    let root = dir.canonicalize().map_err(|_| "下载目录不可用")?;
    if !path.is_absolute()
        || (path.parent() != Some(dir) && path.parent() != Some(root.as_path()))
        || path
            .file_name()
            .and_then(|name| name.to_str())
            .is_none_or(|name| name.contains(':'))
    {
        return Err("只能打开此服务器下载目录中的文件".into());
    }
    let candidate_metadata = std::fs::symlink_metadata(path).map_err(|_| "文件不存在")?;
    if !candidate_metadata.file_type().is_file() {
        return Err("只能打开普通文件".into());
    }
    let resolved = path.canonicalize().map_err(|_| "文件不存在")?;
    if resolved.parent() != Some(root.as_path()) {
        return Err("只能打开此服务器下载目录中的文件".into());
    }
    Ok(resolved)
}

#[cfg(test)]
mod managed_attachment_tests {
    use super::{can_open_attachment, managed_file};
    use std::path::{Path, PathBuf};

    struct TrialDir(PathBuf);

    impl Drop for TrialDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn only_regular_files_within_the_managed_directory_are_available() {
        let trial = TrialDir(
            std::env::temp_dir().join(format!("imchat-file-policy-{}", uuid::Uuid::new_v4())),
        );
        let managed = trial.0.join("managed");
        std::fs::create_dir_all(&managed).unwrap();
        let within = managed.join("sample.pdf");
        let outside = trial.0.join("sample.pdf");
        std::fs::write(&within, b"test").unwrap();
        std::fs::write(&outside, b"test").unwrap();
        assert_eq!(
            managed_file(&managed, &within).unwrap(),
            within.canonicalize().unwrap()
        );
        assert!(managed_file(&managed, &outside).is_err());
        assert!(managed_file(&managed, &managed).is_err());
        #[cfg(unix)]
        {
            let alias = managed.join("alias.pdf");
            std::os::unix::fs::symlink(&outside, &alias).unwrap();
            assert!(managed_file(&managed, &alias).is_err());
        }
        assert!(can_open_attachment(Path::new("REPORT.PDF")));
        assert!(!can_open_attachment(Path::new("report.pdf.exe")));
        assert!(!can_open_attachment(Path::new("shortcut.url")));
    }
}

fn can_open_attachment(path: &std::path::Path) -> bool {
    let extension = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default();
    matches!(
        extension.to_ascii_lowercase().as_str(),
        "pdf"
            | "txt"
            | "md"
            | "csv"
            | "doc"
            | "docx"
            | "xls"
            | "xlsx"
            | "ppt"
            | "pptx"
            | "odt"
            | "ods"
            | "odp"
            | "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "webp"
            | "bmp"
            | "tiff"
            | "heic"
            | "mp3"
            | "wav"
            | "m4a"
            | "mp4"
            | "mov"
            | "webm"
            | "zip"
            | "7z"
            | "rar"
    )
}

fn sanitize_file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        "download".into()
    } else {
        trimmed.to_string()
    }
}
#[tauri::command]
fn get_server_state(state: tauri::State<'_, DesktopState>) -> ServerState {
    let cfg = state.settings.get();
    ServerState {
        has_url: !cfg.server_url.trim().is_empty(),
        session_scope: cfg.session_scope,
        server_url: cfg.server_url,
        ws_url: cfg.ws_url,
        open_setup: state
            .open_setup
            .swap(false, std::sync::atomic::Ordering::SeqCst),
    }
}

/// 探测网关是否可达（GET /healthz，3s 超时）。
/// 客户端启动时先用它判断能否进入登录页：不可达时停留在服务端配置页，
/// 避免直接导航到坏地址后窗口一片空白（透明窗口下等于"没启动"）。
#[tauri::command]
async fn probe_server(
    app: AppHandle,
    window: tauri::WebviewWindow,
    url: String,
) -> Result<bool, String> {
    require_setup_window(&app, &window)?;
    let base = validate_server_url(&url)?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(3))
        .build()
        .map_err(|e| e.to_string())?;
    match client.get(format!("{base}/healthz")).send().await {
        Ok(resp) => {
            let ok = resp.status().is_success();
            tracing::debug!(url = %base, status = %resp.status(), ok, "服务端连通性探测");
            if ok {
                Ok(true)
            } else {
                Err(format!(
                    "服务器无响应（/healthz 返回 HTTP {}）",
                    resp.status().as_u16()
                ))
            }
        }
        Err(e) => {
            tracing::warn!(url = %base, err = %e, "服务端连通性探测失败");
            Err(format!("无法连接服务器：{e}"))
        }
    }
}

fn require_setup_window(app: &AppHandle, window: &tauri::WebviewWindow) -> Result<(), String> {
    if window.label() == "main"
        && window
            .url()
            .is_ok_and(|url| same_webview_origin(&shell_base_url(app), &url))
    {
        Ok(())
    } else {
        Err("请在客户端内置的服务器设置页操作".into())
    }
}

#[tauri::command]
fn open_server_setup(app: AppHandle) -> Result<(), String> {
    show_server_setup(&app).map_err(|error| error.to_string())
}

/// 地址同源时复用窗口，切换网关来源时重启并重新绑定权限。
#[tauri::command]
async fn set_server_urls(
    app: AppHandle,
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    server_url: String,
    ws_url: Option<String>,
) -> Result<ServerState, String> {
    require_setup_window(&app, &window)?;
    let url = validate_server_url(&server_url)?;
    let gateway = gateway_url(&url)?;
    let _guard = state.session_lock.lock().await;
    let origin_changed = gateway_url(&state.settings.get().server_url)
        .map_or(true, |current| !same_webview_origin(&current, &gateway));
    let cfg = state
        .settings
        .set_server(url, ws_url)
        .map_err(|e| format!("保存服务器设置失败：{e}"))?;
    state.notifier.clear_session().await;
    for slot in [&SHOT_TOKEN, &SHOT_CONV] {
        if let Some(value) = slot.get() {
            *value.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
    }
    for label in ["meeting", "shot"] {
        if let Some(other) = app.get_webview_window(label) {
            let _ = other.close();
        }
    }
    if origin_changed {
        // Tauri 的动态权限在当前进程内只能添加。重启使旧网关权限随进程退出。
        app.request_restart();
        return Ok(ServerState {
            has_url: true,
            session_scope: cfg.session_scope,
            server_url: cfg.server_url,
            ws_url: cfg.ws_url,
            open_setup: false,
        });
    }
    let win = app.get_webview_window("main").ok_or("主窗口不存在")?;
    let target = tauri::Url::parse(&format!("{}/login", cfg.server_url.trim_end_matches('/')))
        .map_err(|e| e.to_string())?;
    win.navigate(target).map_err(|e| e.to_string())?;
    let _ = win.show();
    let _ = win.set_focus();
    // 广播给其他窗口（设置窗口自行关闭）
    let _ = app.emit("server-changed", &cfg);

    Ok(ServerState {
        has_url: true,
        session_scope: cfg.session_scope,
        server_url: cfg.server_url,
        ws_url: cfg.ws_url,
        open_setup: false,
    })
}

/// Web 端登录态推送：启动后台消息监听（需调用方二次确认）
#[tauri::command]
async fn set_session(
    session_scope: Option<String>,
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
    let _guard = state.session_lock.lock().await;
    if session_scope.unwrap_or_default() != state.settings.get().session_scope {
        return Err("服务器已切换，请重新登录".into());
    }
    state.notifier.set_session(app, token, uid);
    Ok(())
}

/// Web 端登出：停止后台监听
#[tauri::command]
async fn clear_session(
    state: tauri::State<'_, DesktopState>,
    session_scope: Option<String>,
) -> Result<(), String> {
    let _guard = state.session_lock.lock().await;
    if session_scope.unwrap_or_default() == state.settings.get().session_scope {
        state.notifier.clear_session().await;
    }
    Ok(())
}

/// Web 端检测到新邮件：弹系统原生通知（标题与正文由页面传入，长度已限制）
#[tauri::command]
fn show_notification(app: AppHandle, title: String, body: Option<String>) {
    let title: String = title.chars().take(60).collect();
    let body: String = body.unwrap_or_default().chars().take(300).collect();
    eim_desktop_lib::notifier::notify_mail(&app, &title, &body);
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
/// - macOS / Windows：截取整屏返回 PNG，由应用内覆盖窗口统一框选和编辑。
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
            // 与 Windows 保持一致：先抓整屏，框选交给应用内覆盖窗口
            std::process::Command::new("/usr/sbin/screencapture")
                .args(["-x", "-t", "png"])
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

/// Windows 原生截图：调用系统「屏幕截图」框选层，用户直接在桌面上拖拽选区，
/// 选完自动进剪贴板；这里读取剪贴板图片返回 PNG（base64）。
#[cfg(target_os = "windows")]
async fn capture_screen_windows(wait_for_hide: bool) -> Result<String, String> {
    use base64::Engine;
    let output = tauri::async_runtime::spawn_blocking(move || {
        if wait_for_hide {
            std::thread::sleep(std::time::Duration::from_millis(220));
        }
        // 微信式：调起系统截图覆盖层，整个屏幕变暗，直接框选区域；选完进剪贴板
        let script = r#"
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @"
using System.Runtime.InteropServices;
public class EimDpi {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
}
"@
[EimDpi]::SetProcessDPIAware() | Out-Null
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
        let path = std::env::temp_dir().join(format!("eim-shot-{}.ps1", uuid::Uuid::new_v4()));
        if let Err(e) = std::fs::write(&path, script) {
            return Err(format!("写入截图脚本失败：{e}"));
        }
        use std::os::windows::process::CommandExt;
        let output = std::process::Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-STA",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(&path)
            .creation_flags(0x0800_0000)
            .output();
        let _ = std::fs::remove_file(&path);
        output.map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("截图进程启动失败：{e}"))?
    .map_err(|e| format!("截图失败：{e}"))?;

    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if err.is_empty() {
            "截图失败".into()
        } else {
            format!("截图失败：{err}")
        });
    }
    let b64 = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if b64.is_empty() {
        return Err("截图失败：未获取到画面".into());
    }
    Ok(format!("data:image/png;base64,{b64}"))
}

/// 主窗口全屏切换：供前端全屏截图编辑层使用
#[tauri::command]
fn set_main_fullscreen(app: AppHandle, fullscreen: bool) -> bool {
    if let Some(win) = app.get_webview_window("main") {
        if fullscreen {
            enter_overlay(&win);
        } else {
            exit_overlay(&win);
        }
        true
    } else {
        false
    }
}

/// 自定义标题栏：最小化
#[tauri::command]
fn window_minimize(win: tauri::WebviewWindow) {
    let _ = win.minimize();
}

/// 自定义标题栏：最大化 / 还原（macOS 为 zoom）
#[tauri::command]
fn window_toggle_maximize(win: tauri::WebviewWindow) -> bool {
    if win.is_maximized().unwrap_or(false) {
        let _ = win.unmaximize();
        false
    } else {
        let _ = win.maximize();
        true
    }
}

/// 自定义标题栏：关闭
#[tauri::command]
fn window_close(win: tauri::WebviewWindow) {
    let _ = win.close();
}

/// 自定义标题栏：按增量移动窗口（dx/dy 为页面逻辑像素）
///
/// macOS 的 `start_dragging` 依赖“调用时系统正在派发鼠标按下事件”，首次拖动后
/// 内部状态失效，后续调用返回成功却不再移动窗口。拖动改由页面跟踪鼠标位移并调用
/// 本命令，不依赖系统拖动的内部状态。
#[tauri::command]
fn window_move_by(win: tauri::WebviewWindow, dx: f64, dy: f64) {
    // Windows：左键已松开时不再移动窗口。页面在窗口外抬起鼠标会漏掉 mouseup，
    // 残留的位移请求会让窗口“粘”在鼠标上（不按左键也跟着走）。
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
        let down = unsafe { GetAsyncKeyState(VK_LBUTTON as i32) } as u16 & 0x8000 != 0;
        if !down {
            return;
        }
    }
    if let (Ok(pos), Ok(scale)) = (win.outer_position(), win.scale_factor()) {
        let target =
            tauri::PhysicalPosition::new(pos.x as f64 + dx * scale, pos.y as f64 + dy * scale);
        let _ = win.set_position(target);
    }
}

/// 自定义标题栏：拖动窗口（页面头部 / 侧栏拖拽区调用）
///
/// Windows 下不走 `start_dragging()`（内部是 PostMessage(WM_NCLBUTTONDOWN)，在 WebView2
/// 透明无边框窗口上不生效），改为在 UI 主线程 `ReleaseCapture` 后同步发送
/// `WM_SYSCOMMAND(SC_MOVE | HTCAPTION)`，交给系统移动循环处理。
#[tauri::command]
fn window_start_drag(app: AppHandle, win: tauri::WebviewWindow) {
    #[cfg(not(windows))]
    {
        let _ = app;
        let result = win.start_dragging();
        tracing::info!(
            page = ?win.url().map(|u| u.path().to_string()),
            ok = result.is_ok(),
            "窗口拖动请求"
        );
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
        use windows_sys::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_SYSCOMMAND};
        const SC_MOVE: usize = 0xF010;
        const HTCAPTION: usize = 0x0002;
        let _ = app.run_on_main_thread(move || {
            let Ok(hwnd) = win.hwnd() else { return };
            unsafe {
                ReleaseCapture();
                SendMessageW(
                    hwnd.0 as *mut core::ffi::c_void,
                    WM_SYSCOMMAND,
                    SC_MOVE | HTCAPTION,
                    0,
                );
            }
        });
    }
}

/// 登录页 / 主界面窗口尺寸切换：登录页用小窗（微信风格），登录后恢复主窗口尺寸。
#[tauri::command]
fn window_set_auth_mode(win: tauri::WebviewWindow, login: bool) {
    /// 按目标逻辑尺寸在所在显示器上居中（显式定位，避免 center() 早于尺寸生效）
    fn place_centered(win: &tauri::WebviewWindow, w: f64, h: f64) {
        let scale = win.scale_factor().unwrap_or(1.0);
        if let Ok(Some(monitor)) = win.current_monitor() {
            let mp = monitor.position();
            let ms = monitor.size();
            let x = mp.x as f64 + (ms.width as f64 - w * scale) / 2.0;
            let y = mp.y as f64 + (ms.height as f64 - h * scale) / 2.0;
            let _ = win.set_position(tauri::PhysicalPosition::new(
                x.round() as i32,
                y.round() as i32,
            ));
        }
    }

    if login {
        // 进入登录窗前记录主窗口尺寸（只记非登录窗尺寸），登录后原样还原
        if let Ok(s) = win.inner_size() {
            let scale = win.scale_factor().unwrap_or(1.0);
            let (w, h) = (s.width as f64 / scale, s.height as f64 / scale);
            if w >= LOGIN_MAX_WIDTH {
                if let Ok(mut slot) = PRE_LOGIN_SIZE.lock() {
                    *slot = Some((w, h));
                }
            }
        }
        // 登录窗：左侧品牌 + 右侧登录/注册/设置的两栏布局
        let _ = win.set_min_size(Some(tauri::LogicalSize::new(760.0, 520.0)));
        let _ = win.set_size(tauri::LogicalSize::new(980.0, 640.0));
        place_centered(&win, 980.0, 640.0);
    } else {
        let _ = win.set_min_size(Some(tauri::LogicalSize::new(1024.0, 680.0)));
        // 优先还原进入登录窗前的主窗口尺寸；没有记录时（如冷启动已登录）才按登录窗尺寸判断
        let saved = PRE_LOGIN_SIZE.lock().ok().and_then(|mut slot| slot.take());
        let (w, h) = match saved {
            Some(size) => size,
            None => {
                let current = win
                    .inner_size()
                    .map(|s| {
                        let scale = win.scale_factor().unwrap_or(1.0);
                        s.width as f64 / scale
                    })
                    .unwrap_or(f64::MAX);
                if current < LOGIN_MAX_WIDTH {
                    (1280.0, 800.0)
                } else {
                    return;
                }
            }
        };
        let _ = win.set_size(tauri::LogicalSize::new(w, h));
        place_centered(&win, w, h);
    }
    // 尺寸定好后再显示：主窗口创建时是隐藏的，首帧就是最终尺寸，不出现"先大后小"
    let _ = win.show();
    let _ = win.set_focus();
}

/// 登录窗宽度（980）与主窗口宽度的分界：≥ 该值视为主窗口尺寸
const LOGIN_MAX_WIDTH: f64 = 1000.0;

/// 进入登录窗前的主窗口逻辑尺寸，登录成功后据此还原
static PRE_LOGIN_SIZE: std::sync::Mutex<Option<(f64, f64)>> = std::sync::Mutex::new(None);

static PRE_OVERLAY: std::sync::OnceLock<std::sync::Mutex<Option<(i32, i32, u32, u32)>>> =
    std::sync::OnceLock::new();

// ==================== 独立截图覆盖窗口 ====================

static SHOT_PAYLOAD: std::sync::OnceLock<std::sync::Mutex<Option<String>>> =
    std::sync::OnceLock::new();
static SHOT_RESULT: std::sync::OnceLock<std::sync::Mutex<Option<(String, String)>>> =
    std::sync::OnceLock::new();
static SHOT_CONV: std::sync::OnceLock<std::sync::Mutex<Option<String>>> =
    std::sync::OnceLock::new();
static SHOT_TOKEN: std::sync::OnceLock<std::sync::Mutex<Option<String>>> =
    std::sync::OnceLock::new();

fn shot_payload() -> &'static std::sync::Mutex<Option<String>> {
    SHOT_PAYLOAD.get_or_init(|| std::sync::Mutex::new(None))
}

fn shot_result() -> &'static std::sync::Mutex<Option<(String, String)>> {
    SHOT_RESULT.get_or_init(|| std::sync::Mutex::new(None))
}

/// 抓整屏并打开独立截图窗口（框选、编辑都在覆盖窗口内完成）
#[tauri::command]
async fn open_shot_overlay(
    app: AppHandle,
    conv_id: Option<String>,
    token: Option<String>,
    hide_main: Option<bool>,
) -> Result<(), String> {
    if let Ok(mut t) = SHOT_TOKEN
        .get_or_init(|| std::sync::Mutex::new(None))
        .lock()
    {
        *t = token;
    }
    if let Ok(mut c) = SHOT_CONV.get_or_init(|| std::sync::Mutex::new(None)).lock() {
        *c = conv_id;
    }
    let hide = hide_main.unwrap_or(true);
    if hide {
        if let Some(main) = app.get_webview_window("main") {
            let _ = main.hide();
        }
        tokio::time::sleep(std::time::Duration::from_millis(260)).await;
    }
    let payload = match capture_screen_platform(false).await {
        Ok(p) => p,
        Err(e) => {
            // 抓屏失败（如未授权）时恢复主窗口，避免客户端看起来“消失”
            if hide {
                if let Some(main) = app.get_webview_window("main") {
                    let _ = main.show();
                    let _ = main.set_focus();
                }
            }
            return Err(e);
        }
    };
    if let Ok(mut p) = shot_payload().lock() {
        *p = Some(payload);
    }
    if let Ok(mut r) = shot_result().lock() {
        *r = None;
    }
    if let Some(old) = app.get_webview_window("shot") {
        let _ = old.close();
    }
    let bridge = format!("{TAURI_BRIDGE}\nwindow.__EIM_SHOT__ = true;");
    let shell = shell_base_url(&app);
    let win = WebviewWindowBuilder::new(&app, "shot", WebviewUrl::App("index.html".into()))
        .on_navigation(move |target| same_webview_origin(&shell, target))
        .on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny)
        .title("截图")
        .decorations(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .visible(false)
        .shadow(false)
        .initialization_script(bridge)
        .build()
        .map_err(|e| format!("打开截图窗口失败：{e}"))?;
    if let Ok(Some(monitor)) = win.current_monitor() {
        let pos = monitor.position();
        let size = monitor.size();
        let _ = win.set_position(tauri::PhysicalPosition::new(pos.x, pos.y));
        let _ = win.set_size(tauri::PhysicalSize::new(size.width, size.height));
    }
    let _ = win.set_focus();
    Ok(())
}

#[tauri::command]
fn get_shot_token(window: tauri::WebviewWindow) -> Option<String> {
    if window.label() != "shot" {
        return None;
    }
    SHOT_TOKEN
        .get_or_init(|| std::sync::Mutex::new(None))
        .lock()
        .ok()
        .and_then(|t| t.clone())
}

#[tauri::command]
fn get_shot_conv() -> Option<String> {
    SHOT_CONV
        .get_or_init(|| std::sync::Mutex::new(None))
        .lock()
        .ok()
        .and_then(|c| c.clone())
}

#[tauri::command]
fn show_shot_window(app: AppHandle) {
    if let Some(win) = app.get_webview_window("shot") {
        let _ = win.show();
        let _ = win.set_focus();
    }
}

#[tauri::command]
fn get_shot_payload() -> Option<String> {
    shot_payload().lock().ok().and_then(|p| p.clone())
}

#[tauri::command]
fn finish_shot(app: AppHandle, data_url: Option<String>) {
    if let Ok(mut r) = shot_result().lock() {
        *r = Some((
            if data_url.is_some() {
                "done"
            } else {
                "cancelled"
            }
            .to_string(),
            data_url.unwrap_or_default(),
        ));
    }
    if let Some(win) = app.get_webview_window("shot") {
        let _ = win.close();
    }
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.show();
        let _ = main.set_focus();
        // 主窗口在隐藏期间定时器会被 Chromium 节流；用事件立即通知它取结果
        let _ = main.eval("window.dispatchEvent(new Event('eim-shot-done'))");
    }
}

#[tauri::command]
fn cancel_shot(app: AppHandle) {
    finish_shot(app, None);
}

#[tauri::command]
fn take_shot_result() -> Option<serde_json::Value> {
    let out = shot_result().lock().ok().and_then(|mut r| {
        r.take()
            .map(|(status, data)| serde_json::json!({ "status": status, "dataUrl": data }))
    });
    if out.is_some() {}
    out
}

fn overlay_state() -> &'static std::sync::Mutex<Option<(i32, i32, u32, u32)>> {
    PRE_OVERLAY.get_or_init(|| std::sync::Mutex::new(None))
}

/// 按当前显示器分辨率铺满窗口（去边框、置顶），不使用系统全屏，避免 DPI 缩放导致页面放大/底部裁切。
fn enter_overlay(win: &tauri::WebviewWindow) {
    if let (Ok(pos), Ok(size)) = (win.outer_position(), win.outer_size()) {
        if let Ok(mut state) = overlay_state().lock() {
            if state.is_none() {
                *state = Some((pos.x, pos.y, size.width, size.height));
            }
        }
    }
    let _ = win.set_decorations(false);
    let _ = win.set_always_on_top(true);
    if let Ok(Some(monitor)) = win.current_monitor() {
        let pos = monitor.position();
        let target = monitor.size();
        let _ = win.set_position(tauri::PhysicalPosition::new(pos.x, pos.y));
        let _ = win.set_size(tauri::PhysicalSize::new(target.width, target.height));
        // set_size 是客户区尺寸；减去边框差值，保证外框不超出屏幕
        if let (Ok(inner), Ok(outer)) = (win.inner_size(), win.outer_size()) {
            let dw = outer.width.saturating_sub(inner.width);
            let dh = outer.height.saturating_sub(inner.height);
            if dw > 0 || dh > 0 {
                let _ = win.set_size(tauri::PhysicalSize::new(
                    target.width.saturating_sub(dw),
                    target.height.saturating_sub(dh),
                ));
            }
        }
        let _ = win.set_position(tauri::PhysicalPosition::new(pos.x, pos.y));
    }
}

fn exit_overlay(win: &tauri::WebviewWindow) {
    let _ = win.set_always_on_top(false);
    let _ = win.set_decorations(true);
    if let Ok(mut state) = overlay_state().lock() {
        if let Some((x, y, w, h)) = state.take() {
            let _ = win.set_size(tauri::PhysicalSize::new(w, h));
            let _ = win.set_position(tauri::PhysicalPosition::new(x, y));
        }
    }
}
