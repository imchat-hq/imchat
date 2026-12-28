//! 桌面客户端设置持久化（系统配置目录下 JSON，跨重启存活）

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// 客户端设置
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct DesktopSettings {
    /// 每次切换网关或 WS 时轮换，旧页面不能把会话推送给新环境。
    #[serde(default)]
    pub session_scope: String,
    /// 网关地址（如 http://127.0.0.1:8080）；空 = 未配置（显示设置页）
    pub server_url: String,
    /// IM WebSocket 地址（如 ws://127.0.0.1:8080/ws，经网关代理）；空 = 按网关地址推导
    pub ws_url: String,
}

/// 由网关地址推导 IM WS 地址：与 Web 端一致，走网关同源 `/ws`
/// （网关代理到 im-service 并按注册表轮询，多副本部署时客户端无需知道各节点地址）。
/// 非常规部署（例如网关不代理 WS）可在设置页手工覆盖。
pub fn derive_ws_url(server_url: &str) -> String {
    let s = server_url.trim_end_matches('/');
    let (scheme, rest) = match s.split_once("://") {
        Some(v) => v,
        None => return String::new(),
    };
    let ws_scheme = match scheme {
        "https" => "wss",
        _ => "ws",
    };
    // rest = host:port（忽略可能存在的路径）
    let host_port = rest.split('/').next().unwrap_or(rest);
    if host_port.is_empty() {
        String::new()
    } else {
        format!("{ws_scheme}://{host_port}/ws")
    }
}

/// 生产允许的服务器 Origin 白名单（`EIM_ALLOWED_SERVER_ORIGINS`，逗号分隔）。
/// 未配置时仅允许 https（本地调试允许 http://127.0.0.1 / localhost）。
pub fn allowed_origins() -> Vec<String> {
    std::env::var("EIM_ALLOWED_SERVER_ORIGINS")
        .unwrap_or_default()
        .split(',')
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Compare origins including Tauri's platform-specific local application scheme.
pub fn same_webview_origin(expected: &tauri::Url, destination: &tauri::Url) -> bool {
    destination.username().is_empty()
        && destination.password().is_none()
        && destination.scheme() == expected.scheme()
        && destination.host_str() == expected.host_str()
        && destination.port_or_known_default() == expected.port_or_known_default()
}

pub fn is_gateway_origin_allowed(server: &str, destination: &tauri::Url) -> bool {
    let Ok(server) = gateway_url(server) else {
        return false;
    };
    same_webview_origin(&server, destination)
}

pub fn gateway_url(server: &str) -> Result<tauri::Url, String> {
    validate_server_url(server)
        .and_then(|url| tauri::Url::parse(&url).map_err(|error| error.to_string()))
}

/// 校验并规范化服务器地址（审计 S-04）：
/// - 仅 https；本机调试允许 http；
/// - 禁止 URL 内嵌账号密码；
/// - 配置白名单后必须命中。
pub fn validate_server_url(raw: &str) -> Result<String, String> {
    let text = raw.trim().trim_end_matches('/').to_string();
    if text.is_empty() {
        return Err("服务器地址不能为空".into());
    }
    let url = tauri::Url::parse(&text).map_err(|_| "服务器地址格式不正确".to_string())?;
    let host = url
        .host_str()
        .ok_or_else(|| "服务器地址缺少主机名".to_string())?;
    let is_local = matches!(host, "localhost" | "127.0.0.1" | "[::1]");
    match url.scheme() {
        "https" => {}
        "http" if is_local => {}
        _ => {
            return Err(
                "仅允许 https:// 服务器地址（本地调试可用 http://127.0.0.1 或 http://localhost）"
                    .into(),
            )
        }
    };
    if !url.username().is_empty() || url.password().is_some() {
        return Err("服务器地址不能包含账号密码".into());
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err("服务器地址不能包含查询参数或片段".into());
    }
    let allowed = allowed_origins();
    if !allowed.is_empty() && !is_local {
        let origin = url.origin().ascii_serialization();
        if !allowed.iter().any(|a| a == &origin) {
            return Err(format!("服务器地址不在白名单内（{origin}）"));
        }
    }
    Ok(text)
}

/// 设置存储：路径 + 内存镜像（互斥保护）
pub struct SettingsStore {
    path: PathBuf,
    data: Mutex<DesktopSettings>,
}

impl SettingsStore {
    /// 从 path 加载（文件不存在/损坏 → 默认空设置）
    pub fn load(path: PathBuf) -> Self {
        let data = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str::<DesktopSettings>(&t).ok())
            .unwrap_or_default();
        Self {
            path,
            data: Mutex::new(data),
        }
    }

    pub fn get(&self) -> DesktopSettings {
        self.data.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// 更新服务器地址并持久化；ws_url 为空时按网关地址推导
    pub fn set_server(
        &self,
        server_url: String,
        ws_url: Option<String>,
    ) -> std::io::Result<DesktopSettings> {
        let derived = ws_url
            .map(|w| w.trim().to_string())
            .filter(|w| !w.is_empty())
            .unwrap_or_else(|| derive_ws_url(&server_url));
        let mut guard = self.data.lock().unwrap_or_else(|e| e.into_inner());
        let server_url = server_url.trim().to_string();
        if guard.server_url == server_url
            && guard.ws_url == derived
            && uuid::Uuid::parse_str(&guard.session_scope).is_ok()
        {
            return Ok(guard.clone());
        }
        let next = DesktopSettings {
            server_url,
            ws_url: derived,
            session_scope: uuid::Uuid::new_v4().to_string(),
        };
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(&next)?)?;
        std::fs::rename(tmp, &self.path)?;
        *guard = next.clone();
        Ok(next)
    }

    /// 默认设置文件路径（由调用方传入应用配置目录）
    pub fn default_path(config_dir: &Path) -> PathBuf {
        config_dir.join("settings.json")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derive_ws_url_rules() {
        assert_eq!(
            derive_ws_url("http://127.0.0.1:8080"),
            "ws://127.0.0.1:8080/ws"
        );
        assert_eq!(
            derive_ws_url("http://127.0.0.1:8180"),
            "ws://127.0.0.1:8180/ws"
        );
        assert_eq!(derive_ws_url("https://im.corp.com"), "wss://im.corp.com/ws");
        assert_eq!(
            derive_ws_url("http://10.0.0.5:8080/"),
            "ws://10.0.0.5:8080/ws"
        );
        assert_eq!(derive_ws_url("not-a-url"), "");
    }

    #[test]
    fn settings_roundtrip() {
        let dir = std::env::temp_dir().join(format!(
            "eim-desktop-settings-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = SettingsStore::default_path(&dir);

        let store = SettingsStore::load(path.clone());
        assert_eq!(store.get(), DesktopSettings::default());

        let next = store
            .set_server("http://127.0.0.1:8080".into(), None)
            .unwrap();
        assert_eq!(next.server_url, "http://127.0.0.1:8080");
        assert_eq!(next.ws_url, "ws://127.0.0.1:8080/ws");

        // 重新加载：持久化存活
        let store2 = SettingsStore::load(path.clone());
        assert_eq!(store2.get(), next);

        // 显式 ws_url 覆盖推导
        let next2 = store2
            .set_server(
                "http://127.0.0.1:8080".into(),
                Some("ws://custom:9000/ws".into()),
            )
            .unwrap();
        assert_ne!(next.session_scope, next2.session_scope);
        let again = store2
            .set_server(next2.server_url.clone(), Some(next2.ws_url.clone()))
            .unwrap();
        assert_eq!(again, next2);
        let other = store2
            .set_server("https://other.example".into(), None)
            .unwrap();
        assert_ne!(other.session_scope, next2.session_scope);
        let back = store2.set_server(next.server_url.clone(), None).unwrap();
        assert_ne!(back.session_scope, next.session_scope);
        assert_eq!(next2.ws_url, "ws://custom:9000/ws");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_switch_preserves_previous_settings() {
        let path = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir(&path).unwrap();
        let store = SettingsStore::load(path.clone());
        let before = store.get();
        assert!(store
            .set_server("https://other.example".into(), None)
            .is_err());
        assert_eq!(store.get(), before);
        std::fs::remove_file(path.with_extension("json.tmp")).unwrap();
        std::fs::remove_dir(path).unwrap();
    }

    #[test]
    fn server_url_validation_rejects_unsafe_origins() {
        assert!(validate_server_url("https://im.corp.com").is_ok());
        assert!(validate_server_url("http://127.0.0.1:8080").is_ok());
        assert!(validate_server_url("http://localhost:8080").is_ok());
        assert!(validate_server_url("http://evil.example.com").is_err());
        assert!(validate_server_url("javascript:alert(1)").is_err());
        assert!(validate_server_url("https://user:pass@im.corp.com").is_err());
    }

    #[test]
    fn corrupt_file_falls_back_to_default() {
        let dir = std::env::temp_dir().join(format!(
            "eim-desktop-bad-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        std::fs::write(&path, "{{{bad").unwrap();
        let store = SettingsStore::load(path);
        assert_eq!(store.get(), DesktopSettings::default());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod meeting_origin_tests {
    use super::{is_gateway_origin_allowed, same_webview_origin};
    use tauri::Url;

    #[test]
    fn local_shell_origin_is_checked_by_scheme_and_host() {
        let shell = Url::parse("tauri://localhost/index.html").unwrap();
        for (target, allowed) in [
            ("tauri://localhost/sticky.html", true),
            ("tauri://another-host/index.html", false),
            ("https://localhost/index.html", false),
            ("tauri://guest@localhost/index.html", false),
            ("tauri://localhost:3819/index.html", false),
        ] {
            assert_eq!(
                same_webview_origin(&shell, &Url::parse(target).unwrap()),
                allowed,
                "{target}"
            );
        }
    }

    #[test]
    fn meeting_navigation_requires_configured_origin() {
        let server = "http://127.0.0.1:8080";
        for (destination, expected) in [
            ("http://127.0.0.1:8080/meetings/room/1", true),
            ("http://127.0.0.1:8081/meetings/room/1", false),
            ("https://127.0.0.1:8080/meetings/room/1", false),
            ("http://user@127.0.0.1:8080/meetings/room/1", false),
        ] {
            assert_eq!(
                is_gateway_origin_allowed(server, &Url::parse(destination).unwrap()),
                expected
            );
        }
    }
}
