//! 用户偏好存储抽象与内存实现。
//!
//! 内存实现使用进程内 `Mutex` 串行化读写，仅用于开发/演示：重启后丢失。

use super::model::{PreferenceError, MAX_PREFERENCES};
use async_trait::async_trait;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
use uuid::Uuid;

#[async_trait]
pub trait UserPreferenceStore: Send + Sync {
    /// 读取单条偏好（不存在时 None）。
    async fn get(&self, user_id: Uuid, key: &str) -> Result<Option<Value>, PreferenceError>;

    /// 读取偏好集合：`keys` 为空/None 时返回该用户全部偏好（最多 100 条）。
    async fn list(
        &self,
        user_id: Uuid,
        keys: Option<&[String]>,
    ) -> Result<BTreeMap<String, Value>, PreferenceError>;

    /// 写入（覆盖）单条偏好。
    async fn set(&self, user_id: Uuid, key: &str, value: &Value) -> Result<(), PreferenceError>;
}

// ==================== 内存实现 ====================

#[derive(Default)]
pub struct MemoryUserPreferenceStore {
    /// (user_id, pref_key) → pref_value
    values: Mutex<HashMap<(Uuid, String), Value>>,
}

impl MemoryUserPreferenceStore {
    pub fn new() -> Self {
        Self::default()
    }
}

#[async_trait]
impl UserPreferenceStore for MemoryUserPreferenceStore {
    async fn get(&self, user_id: Uuid, key: &str) -> Result<Option<Value>, PreferenceError> {
        let values = self.values.lock().unwrap();
        Ok(values.get(&(user_id, key.to_string())).cloned())
    }

    async fn list(
        &self,
        user_id: Uuid,
        keys: Option<&[String]>,
    ) -> Result<BTreeMap<String, Value>, PreferenceError> {
        let values = self.values.lock().unwrap();
        let wanted: Option<std::collections::HashSet<&str>> =
            keys.map(|ks| ks.iter().map(String::as_str).collect());
        let matched: BTreeMap<String, Value> = values
            .iter()
            .filter(|((owner, key), _)| {
                *owner == user_id
                    && wanted
                        .as_ref()
                        .map(|w| w.contains(key.as_str()))
                        .unwrap_or(true)
            })
            .map(|((_, key), value)| (key.clone(), value.clone()))
            .collect();
        Ok(matched.into_iter().take(MAX_PREFERENCES).collect())
    }

    async fn set(&self, user_id: Uuid, key: &str, value: &Value) -> Result<(), PreferenceError> {
        let mut values = self.values.lock().unwrap();
        values.insert((user_id, key.to_string()), value.clone());
        Ok(())
    }
}
