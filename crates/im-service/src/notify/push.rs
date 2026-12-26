//! 推送适配器与渠道矩阵（docs/23 7.5 / R-4）
//!
//! 本期交付站内通知 + Web/桌面本地通知；WebPush / APNs / FCM / 国内厂商保留
//! 统一 `PushProvider` 接口与设备结构。凭据未配置时适配器返回 `Skipped`，
//! 由 Outbox relay 视为成功（不产生重试风暴/死信）。

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

/// 待推送消息（由 Outbox `channel=push` 任务/通知内容构造）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PushMessage {
    pub user_id: Uuid,
    pub notification_id: Uuid,
    pub seq: u64,
    pub title: Option<String>,
    pub body: Option<String>,
    pub payload: Value,
}

/// 推送回执
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushReceipt {
    /// 是否真实投递到推送通道
    pub delivered: bool,
    /// 渠道未配置/无设备等跳过原因
    pub skipped_reason: Option<String>,
}

/// 推送渠道适配器接口
#[async_trait]
pub trait PushProvider: Send + Sync {
    /// 渠道名（与 `user_devices.provider` 对齐）
    fn provider(&self) -> &'static str;
    /// 当前部署是否已配置该渠道凭据
    fn is_configured(&self) -> bool {
        true
    }
    async fn send(&self, msg: &PushMessage) -> anyhow::Result<PushReceipt>;
}

/// 未配置/预留渠道适配器：结构就绪，不发送真实请求
pub struct DisabledProvider {
    name: &'static str,
}

impl DisabledProvider {
    pub fn new(name: &'static str) -> Self {
        Self { name }
    }
}

#[async_trait]
impl PushProvider for DisabledProvider {
    fn provider(&self) -> &'static str {
        self.name
    }

    fn is_configured(&self) -> bool {
        false
    }

    async fn send(&self, _msg: &PushMessage) -> anyhow::Result<PushReceipt> {
        Ok(PushReceipt {
            delivered: false,
            skipped_reason: Some(format!("provider {} not configured", self.name)),
        })
    }
}

/// WebPush 适配器骨架：VAPID 凭据通过部署配置注入（`EIM_WEBPUSH_VAPID_PUBLIC` /
/// `EIM_WEBPUSH_VAPID_PRIVATE`），本期未启用真实加密发送，配置齐备前统一跳过。
pub struct WebPushProvider {
    configured: bool,
}

impl WebPushProvider {
    pub fn from_env() -> Self {
        let configured = common::security::env_nonempty("EIM_WEBPUSH_VAPID_PUBLIC").is_some()
            && common::security::env_nonempty("EIM_WEBPUSH_VAPID_PRIVATE").is_some();
        Self { configured }
    }

    pub fn new(configured: bool) -> Self {
        Self { configured }
    }
}

#[async_trait]
impl PushProvider for WebPushProvider {
    fn provider(&self) -> &'static str {
        "webpush"
    }

    fn is_configured(&self) -> bool {
        self.configured
    }

    async fn send(&self, _msg: &PushMessage) -> anyhow::Result<PushReceipt> {
        if !self.configured {
            return Ok(PushReceipt {
                delivered: false,
                skipped_reason: Some("webpush: VAPID 凭据未配置".into()),
            });
        }
        anyhow::bail!("webpush: 发送实现未启用（等待 VAPID 凭据与 Service Worker 就绪）")
    }
}

/// 按设备 provider 获取适配器；未知渠道退化为禁用适配器
pub fn provider_for(name: &str) -> Box<dyn PushProvider> {
    match name {
        "webpush" => Box::new(WebPushProvider::from_env()),
        "apns" => Box::new(DisabledProvider::new("apns")),
        "fcm" => Box::new(DisabledProvider::new("fcm")),
        "huawei" => Box::new(DisabledProvider::new("huawei")),
        "xiaomi" => Box::new(DisabledProvider::new("xiaomi")),
        "oppo" => Box::new(DisabledProvider::new("oppo")),
        "vivo" => Box::new(DisabledProvider::new("vivo")),
        _ => Box::new(DisabledProvider::new("unknown")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> PushMessage {
        PushMessage {
            user_id: Uuid::new_v4(),
            notification_id: Uuid::new_v4(),
            seq: 1,
            title: Some("t".into()),
            body: Some("b".into()),
            payload: serde_json::json!({}),
        }
    }

    #[tokio::test]
    async fn disabled_provider_skips_without_error() {
        let p = provider_for("apns");
        assert_eq!(p.provider(), "apns");
        assert!(!p.is_configured());
        let receipt = p.send(&sample()).await.unwrap();
        assert!(!receipt.delivered);
        assert!(receipt.skipped_reason.unwrap().contains("apns"));
    }

    #[tokio::test]
    async fn unconfigured_webpush_skips() {
        let p = WebPushProvider::new(false);
        assert_eq!(p.provider(), "webpush");
        assert!(!p.is_configured());
        let receipt = p.send(&sample()).await.unwrap();
        assert!(!receipt.delivered);
        assert!(receipt.skipped_reason.is_some());
    }
}
