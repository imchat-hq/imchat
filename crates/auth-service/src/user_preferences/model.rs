//! 用户偏好存储模型、校验与错误定义。
//!
//! 通用 KV：`user_id + pref_key → pref_value(JSON)`，仅本人可读写。
//! 当前内置 `contacts.section_order` 的结构校验（恰好包含三个分区各一次）。

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};

/// 单用户偏好读取上限。
pub const MAX_PREFERENCES: usize = 100;
/// 偏好值序列化后的最大字节数（8KB）。
pub const MAX_VALUE_BYTES: usize = 8 * 1024;
/// 联系人分区排序偏好的键名。
pub const CONTACTS_SECTION_ORDER_KEY: &str = "contacts.section_order";
/// `contacts.section_order` 必须恰好包含的分区。
pub const CONTACT_SECTIONS: [&str; 3] = ["departments", "groups", "chats"];

/// 写入单条偏好请求。
#[derive(Debug, Clone, Deserialize)]
pub struct SetPreferenceRequest {
    pub key: String,
    pub value: Value,
}

/// 偏好读取响应：{"values": {key: value}}。
#[derive(Debug, Clone, Serialize)]
pub struct PreferencesResponse {
    pub values: BTreeMap<String, Value>,
}

/// 用户偏好错误（映射 HTTP 400/401/500）。
#[derive(Debug, thiserror::Error)]
pub enum PreferenceError {
    #[error("invalid preference key")]
    InvalidKey,
    #[error("preference value too large")]
    ValueTooLarge,
    #[error("invalid contacts.section_order")]
    InvalidSectionOrder,
    #[error("unauthorized")]
    Unauthorized,
    #[error("{0}")]
    InvalidInput(String),
    #[error("backend error: {0}")]
    Backend(String),
}

impl PreferenceError {
    pub fn http_status(&self) -> u16 {
        match self {
            Self::Unauthorized => 401,
            Self::Backend(_) => 500,
            Self::InvalidKey
            | Self::ValueTooLarge
            | Self::InvalidSectionOrder
            | Self::InvalidInput(_) => 400,
        }
    }

    /// 响应 message（面向用户的中文提示）。
    pub fn message(&self) -> String {
        match self {
            Self::InvalidKey => "偏好键格式非法".into(),
            Self::ValueTooLarge => format!("偏好值超过大小限制（最大 {} 字节）", MAX_VALUE_BYTES),
            Self::InvalidSectionOrder => {
                "contacts.section_order 必须恰好包含 departments、groups、chats 各一次".into()
            }
            Self::Unauthorized => "unauthorized".into(),
            Self::InvalidInput(msg) => msg.clone(),
            Self::Backend(msg) => format!("internal error: {msg}"),
        }
    }

    pub fn error_code(&self) -> protocol::error::ErrorCode {
        use protocol::error::ErrorCode as E;
        match self {
            Self::Unauthorized => E::Unauthorized,
            Self::Backend(_) => E::Internal,
            Self::InvalidKey
            | Self::ValueTooLarge
            | Self::InvalidSectionOrder
            | Self::InvalidInput(_) => E::BadRequest,
        }
    }
}

/// 偏好键规范：`^[a-z][a-z0-9._-]{0,63}$`。
pub fn validate_key(key: &str) -> Result<(), PreferenceError> {
    let mut chars = key.chars();
    let Some(first) = chars.next() else {
        return Err(PreferenceError::InvalidKey);
    };
    if !first.is_ascii_lowercase()
        || !chars
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
        || key.chars().count() > 64
    {
        return Err(PreferenceError::InvalidKey);
    }
    Ok(())
}

/// 偏好值规范：序列化后 ≤ 8KB；已知键追加结构校验。
pub fn validate_value(key: &str, value: &Value) -> Result<(), PreferenceError> {
    let bytes = serde_json::to_vec(value)
        .map_err(|e| PreferenceError::InvalidInput(format!("偏好值无法序列化：{e}")))?;
    if bytes.len() > MAX_VALUE_BYTES {
        return Err(PreferenceError::ValueTooLarge);
    }
    if key == CONTACTS_SECTION_ORDER_KEY {
        validate_section_order(value)?;
    }
    Ok(())
}

/// 联系人分区排序：字符串数组，且恰好包含三个分区各一次。
fn validate_section_order(value: &Value) -> Result<(), PreferenceError> {
    let Some(items) = value.as_array() else {
        return Err(PreferenceError::InvalidSectionOrder);
    };
    if items.len() != CONTACT_SECTIONS.len() {
        return Err(PreferenceError::InvalidSectionOrder);
    }
    let mut seen = HashSet::new();
    for item in items {
        let Some(section) = item.as_str() else {
            return Err(PreferenceError::InvalidSectionOrder);
        };
        if !CONTACT_SECTIONS.contains(&section) || !seen.insert(section) {
            return Err(PreferenceError::InvalidSectionOrder);
        }
    }
    Ok(())
}
