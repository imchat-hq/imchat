//! config-client（SDK 逻辑层）：拉取中心快照 → 合并 → 热更句柄。
//!
//! 降级保证：
//! - 启动：中心不可达 → 本地 last-known-good 缓存→ TOML 基线，绝不阻断启动；
//!   启动阶段回落属于正常降级，以 INFO 提示（避免服务启动顺序造成的误报）
//! - 运行：值常驻内存（ConfigCenter.get 无 IO）；轮询失败指数退避（5s→60s），
//!   连续失败达到阈值后才升级为 WARN，恢复时输出 INFO
//! - 校验失败：保留旧值并上报 applied_ok=false
//! - restart 类 key：只进 pending_restart，重启后才生效
//!
//! 未设置 EIM_CONFIG_URL 时 CenterOptions::from_env 返回 None，服务行为与接入前完全一致。

pub mod cache;
pub mod merge;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

#[derive(Clone)]
pub struct CenterOptions {
    pub url: String,
    pub app_id: String,
    pub env: String,
    pub internal_token: String,
    pub instance_id: String,
    pub cache_dir: PathBuf,
    pub poll_secs: u64,
}

impl CenterOptions {
    /// EIM_CONFIG_URL + EIM_APP_ID 任一缺失 → None（不接入中心）
    pub fn from_env() -> Option<Self> {
        let url = crate::security::env_nonempty("EIM_CONFIG_URL")?;
        let app_id = crate::security::env_nonempty("EIM_APP_ID")?;
        let env = crate::security::env_mode();
        let env = match env.as_str() {
            "production" => "prod".to_string(),
            "development" => "dev".to_string(),
            other => other.to_string(),
        };
        let instance_id = crate::security::env_nonempty("EIM_INSTANCE_ID")
            .unwrap_or_else(|| format!("{}-{}", app_id, uuid::Uuid::new_v4()));
        let cache_dir = crate::security::env_nonempty("EIM_CONFIG_CACHE_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("data/.config-cache"));
        let poll_secs = crate::security::env_nonempty("EIM_CONFIG_POLL_SECS")
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(5)
            .clamp(1, 60);
        Some(Self {
            url: url.trim_end_matches('/').to_string(),
            app_id,
            env,
            internal_token: crate::security::env_nonempty("EIM_INTERNAL_TOKEN").unwrap_or_default(),
            instance_id,
            cache_dir,
            poll_secs,
        })
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct RuntimeStatus {
    pub source: &'static str,
    pub connection: &'static str,
    pub revision: i64,
    pub backup_revision: i64,
    pub backup_at: i64,
    pub backup_failed: bool,
    pub apply_failed: bool,
    pub pending_restart: usize,
}
impl Default for RuntimeStatus {
    fn default() -> Self {
        Self {
            source: "DEFAULT",
            connection: "DISCONNECTED",
            revision: 0,
            backup_revision: 0,
            backup_at: 0,
            backup_failed: false,
            apply_failed: false,
            pending_restart: 0,
        }
    }
}

// 每个进程只有一个服务主配置。监控只读内存，不依赖配置中心的心跳链路。
static ACTIVE: Mutex<Option<std::sync::Weak<ConfigCenter>>> = Mutex::new(None);
static BASE: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
pub fn register_baseline(path: &str) {
    let _ = BASE.set(if std::path::Path::new(path).is_file() {
        "TOML"
    } else {
        "BUILTIN"
    });
}
pub(crate) fn append_stats(details: &mut BTreeMap<String, String>) {
    let center = ACTIVE
        .lock()
        .unwrap()
        .as_ref()
        .and_then(std::sync::Weak::upgrade);
    let base = BASE.get().copied().unwrap_or("BUILTIN");
    details.insert("config_base".into(), base.into());
    static INSTANCE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let id = INSTANCE.get_or_init(|| {
        crate::security::env_nonempty("EIM_INSTANCE_ID")
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string())
    });
    details.insert(
        "config_instance_id".into(),
        center.as_ref().map_or(id, |c| &c.opts.instance_id).clone(),
    );
    let status = if let Some(center) = center {
        details.insert("config_env".into(), center.opts.env.clone());
        center.status()
    } else {
        RuntimeStatus {
            source: if base == "TOML" { "LOCAL" } else { "DEFAULT" },
            connection: "DISABLED",
            ..Default::default()
        }
    };
    for (key, value) in serde_json::to_value(status).unwrap().as_object().unwrap() {
        details.insert(
            format!("config_{key}"),
            value
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| value.to_string()),
        );
    }
}

#[derive(Clone, Deserialize, PartialEq)]
struct SnapshotResp {
    revision: i64,
    values: BTreeMap<String, Value>,
    #[serde(default)]
    reload: BTreeMap<String, String>,
}

type Validator = Box<dyn Fn(&Value) -> bool + Send + Sync>;

struct Delivery {
    from_cache: bool,
    snap: SnapshotResp,
    overlay: BTreeMap<String, Value>,
    pending: BTreeMap<String, Value>,
    merged: Arc<Value>,
    valid: bool,
}

pub struct ConfigCenter {
    delivery: tokio::sync::watch::Sender<Option<Arc<Delivery>>>,
    boot_restart: Mutex<BTreeMap<String, Value>>,
    opts: CenterOptions,
    http: reqwest::Client,
    local: Arc<Value>,
    effective: RwLock<Option<Arc<Delivery>>>,
    backup: Mutex<Option<cache::CacheFile>>,
    etag: Mutex<Option<String>>,
    status: Mutex<RuntimeStatus>,
    report_failed: AtomicBool,
    validate: Validator,
}

impl ConfigCenter {
    /// 启动接入（无类型校验）。local 为 TOML 基线序列化后的 JSON 对象。
    pub async fn start(opts: CenterOptions, local: Value) -> Arc<Self> {
        Self::start_with(opts, local, Box::new(|_| true)).await
    }

    /// 启动接入 + 类型校验：合并结果无法反序列化为 T 时保留旧值
    pub async fn start_typed<T: DeserializeOwned + 'static>(
        opts: CenterOptions,
        local: Value,
    ) -> Arc<Self> {
        Self::start_with(
            opts,
            local,
            Box::new(|v| serde_json::from_value::<T>(v.clone()).is_ok()),
        )
        .await
    }

    async fn start_with(opts: CenterOptions, local: Value, validate: Validator) -> Arc<Self> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            .build()
            .expect("reqwest client");
        let center = Arc::new(Self {
            delivery: tokio::sync::watch::channel(None).0,
            boot_restart: Mutex::new(BTreeMap::new()),
            opts,
            http,
            local: Arc::new(local),
            effective: RwLock::new(None),
            backup: Mutex::new(None),
            etag: Mutex::new(None),
            status: Mutex::new(RuntimeStatus::default()),
            report_failed: AtomicBool::new(false),
            validate,
        });
        // 只有冷启动允许从磁盘恢复。404 表示尚未发布，不能复活已撤销的配置。
        let recover = match center.fetch_snapshot().await {
            Ok(Some(snap)) => !center.apply(snap, true, false),
            Ok(None) => false,
            Err(e) => {
                tracing::info!(app=%center.opts.app_id,error=%e,"启动时配置中心暂不可用，先使用本地备份/默认配置");
                true
            }
        };
        // 启动时核验备份以便后续轮换；只有中心异常时才将备份作为运行配置。
        for c in cache::candidates(
            &center.opts.cache_dir,
            &center.opts.app_id,
            &center.opts.env,
        ) {
            if recover {
                let snap = SnapshotResp {
                    revision: c.revision,
                    values: c.values.clone(),
                    reload: c.reload.clone(),
                };
                if !center.apply(snap, true, true) {
                    continue;
                }
                tracing::info!(app=%center.opts.app_id,revision=c.revision,"已加载本地配置备份");
            }
            let mut st = center.status.lock().unwrap();
            st.backup_at = c.saved_at;
            st.backup_revision = c.revision;
            *center.backup.lock().unwrap() = Some(c);
            break;
        }
        if recover {
            if center.revision() == 0 {
                tracing::info!(app=%center.opts.app_id,"无有效备份，使用本地默认配置");
            }
            *center.etag.lock().unwrap() = None;
        }
        center
    }

    pub fn status(&self) -> RuntimeStatus {
        self.status.lock().unwrap().clone()
    }

    /// 当前生效值（内存读取，无 IO）
    pub fn get(&self) -> Arc<Value> {
        self.effective
            .read()
            .unwrap()
            .as_ref()
            .map(|d| d.merged.clone())
            .unwrap_or_else(|| self.local.clone())
    }

    pub fn typed<T: DeserializeOwned>(&self) -> Option<T> {
        serde_json::from_value(self.get().as_ref().clone()).ok()
    }

    pub fn revision(&self) -> i64 {
        self.effective
            .read()
            .unwrap()
            .as_ref()
            .map_or(0, |d| d.snap.revision)
    }

    /// 最近一次成功应用的中心快照原始 key（点路径 → 值），不含本地基线字段。
    /// 服务据此只覆盖中心真正下发的项，避免把本地基线误当作中心值回写。
    pub fn overlay(&self) -> BTreeMap<String, Value> {
        self.effective
            .read()
            .unwrap()
            .as_ref()
            .map(|d| d.overlay.clone())
            .unwrap_or_default()
    }

    /// 首次同步应用，后续由单个任务按序确认。失败时保留候选，即使 HTTP 304 也会重试。
    pub fn spawn_apply<F>(self: &Arc<Self>, mut apply: F) -> tokio::task::JoinHandle<()>
    where
        F: FnMut(BTreeMap<String, Value>) -> anyhow::Result<()> + Send + 'static,
    {
        *ACTIVE.lock().unwrap() = Some(Arc::downgrade(self));
        let mut rx = self.delivery.subscribe();
        let center = self.clone();
        let mut running = 0;
        let mut applied: Option<Arc<Delivery>> = None;
        let mut dirty = false;
        let mut process = move |item: Option<Arc<Delivery>>| {
            let Some(d) = item else {
                return (0, 0, Vec::new(), None);
            };
            let rev = d.snap.revision;
            let error = if !d.valid {
                Some("配置校验失败，保留旧值")
            } else if applied.as_ref().is_some_and(|old| old.snap == d.snap) {
                // 从冷备恢复后，中心确认同一版本时仅更新来源，避免二次执行业务回调。
                if !d.from_cache {
                    center.status.lock().unwrap().source = "CENTER";
                }
                None
            } else {
                match apply(d.overlay.clone()) {
                    Ok(()) => {
                        *center.effective.write().unwrap() = Some(d.clone());
                        running = rev;
                        applied = Some(d.clone());
                        dirty = !d.from_cache;
                        let mut st = center.status.lock().unwrap();
                        st.source = if d.from_cache { "BACKUP" } else { "CENTER" };
                        st.revision = rev;
                        st.pending_restart = d.pending.len();
                        None
                    }
                    Err(e) => {
                        *center.effective.write().unwrap() = applied.clone();
                        tracing::warn!(revision=rev,error=%e,"业务配置应用失败，将重试");
                        Some("业务配置应用失败，等待重试")
                    }
                }
            };
            center.status.lock().unwrap().apply_failed = error.is_some();
            // 写入失败只重试已经确认的快照，不能用本次失败的候选值覆盖备份。
            if dirty {
                if let Some(current) = &applied {
                    dirty = !center.save_cache(&current.snap);
                }
            }
            (rev, running, d.pending.keys().cloned().collect(), error)
        };
        let first = rx.borrow_and_update().clone();
        let mut report = process(first);
        let center = self.clone();
        tokio::spawn(async move {
            loop {
                center
                    .report_applied(report.0, report.1, &report.2, report.3)
                    .await;
                let delay = if report.3.is_some() || center.status().backup_failed {
                    5
                } else {
                    15
                };
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(delay)) => {},
                    res = rx.changed() => if res.is_err() {break},
                }
                let next = rx.borrow_and_update().clone();
                report = process(next);
            }
        })
    }

    /// restart 类 key 的待生效值（重启后由新进程按启动快照应用）
    pub fn pending_restart(&self) -> BTreeMap<String, Value> {
        self.effective
            .read()
            .unwrap()
            .as_ref()
            .map(|d| d.pending.clone())
            .unwrap_or_default()
    }

    /// 后台轮询（5s，失败退避至 60s）。返回的 JoinHandle 可随进程生命周期忽略。
    pub fn spawn_poll(self: &Arc<Self>) -> tokio::task::JoinHandle<()> {
        let center = Arc::clone(self);
        tokio::spawn(async move {
            let mut interval = center.opts.poll_secs;
            let mut failures = 0u32;
            loop {
                tokio::time::sleep(Duration::from_secs(interval)).await;
                match center.fetch_snapshot().await {
                    Ok(Some(snap)) => {
                        if failures >= 3 {
                            tracing::info!("配置中心连接已恢复");
                        }
                        failures = 0;
                        center.apply(snap, false, false);
                        interval = center.opts.poll_secs;
                    }
                    Ok(None) => {
                        if failures >= 3 {
                            tracing::info!("配置中心连接已恢复");
                        }
                        failures = 0;
                        interval = center.opts.poll_secs;
                    }
                    Err(e) => {
                        interval = (interval * 2).min(60);
                        failures = failures.saturating_add(1);
                        if center.opts.env == "prod" {
                            // 启动/重启瞬间配置中心可能尚未就绪，连续失败达到阈值才升级为 WARN
                            if failures == 3 || failures % 10 == 0 {
                                tracing::warn!(
                                    "配置中心轮询连续失败 {failures} 次（{e}），退避 {interval}s（当前使用内存/缓存值）"
                                );
                            } else {
                                tracing::debug!(
                                    "配置中心轮询暂时失败（{e}），退避 {interval}s"
                                );
                            }
                        } else {
                            tracing::debug!("配置轮询失败（{e}），退避 {interval}s");
                        }
                    }
                }
            }
        })
    }

    /// Ok(None) = 304 未变化或中心无版本
    async fn fetch_snapshot(&self) -> anyhow::Result<Option<SnapshotResp>> {
        let result = self.request_snapshot().await;
        self.status.lock().unwrap().connection = if result.is_ok() {
            "CONNECTED"
        } else {
            "DISCONNECTED"
        };
        result
    }

    async fn request_snapshot(&self) -> anyhow::Result<Option<SnapshotResp>> {
        let mut req = self
            .http
            .get(format!("{}/internal/v1/snapshot", self.opts.url))
            .query(&[("app", &self.opts.app_id), ("env", &self.opts.env)])
            .header("x-internal-token", &self.opts.internal_token);
        if let Some(etag) = self.etag.lock().unwrap().clone() {
            req = req.header(reqwest::header::IF_NONE_MATCH, etag);
        }
        let resp = req.send().await?;
        match resp.status() {
            reqwest::StatusCode::NOT_MODIFIED => Ok(None),
            reqwest::StatusCode::NOT_FOUND => Ok(None),
            s if s.is_success() => {
                let etag = resp
                    .headers()
                    .get(reqwest::header::ETAG)
                    .and_then(|v| v.to_str().ok())
                    .map(|s| s.to_string());
                let body: Value = resp.json().await?;
                anyhow::ensure!(
                    body.get("app_id").is_none_or(|v| v == &self.opts.app_id)
                        && body.get("env").is_none_or(|v| v == &self.opts.env),
                    "配置归属不符"
                );
                let snap: SnapshotResp = serde_json::from_value(body)?;
                anyhow::ensure!(snap.revision > 0, "无效配置版本");
                *self.etag.lock().unwrap() = etag;
                Ok(Some(snap))
            }
            s => anyhow::bail!("配置中心返回 {s}"),
        }
    }

    /// 应用快照：startup 时全部 key 生效；轮询时 restart key 只进 pending。
    /// 校验失败保留旧值并上报 applied_ok=false。
    fn apply(&self, snap: SnapshotResp, startup: bool, from_cache: bool) -> bool {
        let mut live = BTreeMap::new();
        let mut pending = BTreeMap::new();
        let mut boot = self.boot_restart.lock().unwrap();
        for (k, v) in &snap.values {
            if snap.reload.get(k).is_some_and(|s| s == "restart") {
                if !startup && boot.get(k) != Some(v) {
                    let ptr = format!("/{}", k.replace('.', "/"));
                    if boot.contains_key(k) || self.local.pointer(&ptr) != Some(v) {
                        pending.insert(k.clone(), v.clone());
                    }
                }
                if startup {
                    live.insert(k.clone(), v.clone());
                }
            } else {
                live.insert(k.clone(), v.clone());
            }
        }
        if !startup {
            for (k, v) in boot.iter() {
                if !snap.values.contains_key(k) {
                    let ptr = format!("/{}", k.replace('.', "/"));
                    let fallback = self.local.pointer(&ptr).cloned().unwrap_or(Value::Null);
                    if fallback != *v {
                        pending.insert(k.clone(), fallback);
                    }
                }
            }
            live.extend(boot.clone());
        }
        let overlay = live.clone();
        let merged = merge::deep_merge(
            self.local.as_ref(),
            &merge::expand_dot_paths(&Value::Object(live.into_iter().collect())),
        );
        let ok = (self.validate)(&merged);
        if ok {
            if startup {
                *boot = snap
                    .values
                    .iter()
                    .filter(|(k, _)| snap.reload.get(*k).is_some_and(|s| s == "restart"))
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
            }
        } else {
            tracing::error!(app = %self.opts.app_id, revision = snap.revision, "配置快照校验失败，保留旧值");
        }
        if self
            .delivery
            .borrow()
            .as_ref()
            .is_some_and(|d| d.snap == snap && d.valid == ok && d.from_cache == from_cache)
        {
            return ok;
        }
        let candidate = Arc::new(Delivery {
            from_cache,
            snap,
            overlay,
            pending,
            merged: Arc::new(merged),
            valid: ok,
        });
        // 未注册回调的纯读取服务直接应用；热更订阅者必须先通过业务确认。
        if ok && (startup || self.delivery.receiver_count() == 0) {
            *self.effective.write().unwrap() = Some(candidate.clone());
        }
        self.delivery.send_replace(Some(candidate));
        ok
    }

    fn save_cache(&self, snap: &SnapshotResp) -> bool {
        let saved_at = chrono::Utc::now().timestamp();
        let c = cache::CacheFile {
            app_id: self.opts.app_id.clone(),
            env: self.opts.env.clone(),
            revision: snap.revision,
            saved_at,
            values: snap.values.clone(),
            reload: snap.reload.clone(),
        };
        let mut backup = self.backup.lock().unwrap();
        let result = cache::write_backup(&self.opts.cache_dir, &c, backup.as_ref());
        let mut st = self.status.lock().unwrap();
        st.backup_failed = result.is_err();
        if let Err(e) = result {
            tracing::warn!(error=%e,revision=snap.revision,"配置备份失败，稍后重试");
            return false;
        }
        *backup = Some(c);
        st.backup_at = saved_at;
        st.backup_revision = snap.revision;
        true
    }

    async fn report_applied(
        &self,
        received: i64,
        running: i64,
        pending: &[String],
        error: Option<&str>,
    ) {
        let body = serde_json::json!({
            "instance_id": self.opts.instance_id,
            "app_id": self.opts.app_id,
            "env": self.opts.env,
            "revision": running.to_string(),
            "applied_ok": error.is_none() && pending.is_empty() && running>0,
            "last_error": error,
            "delivery": {"received": received.to_string(), "pending_restart":pending,"runtime":self.status()},
        });
        let r = self
            .http
            .post(format!("{}/internal/v1/instances/applied", self.opts.url))
            .header("x-internal-token", &self.opts.internal_token)
            .json(&body)
            .send()
            .await
            .and_then(|r| r.error_for_status());
        match r {
            Ok(_) => {
                if self.report_failed.swap(false, Ordering::Relaxed) {
                    tracing::info!("实例应用状态上报已恢复");
                }
            }
            Err(e) => {
                if !self.report_failed.swap(true, Ordering::Relaxed) {
                    tracing::warn!("实例应用状态上报失败: {e}（将在后续重试）");
                } else {
                    tracing::debug!("实例应用状态上报仍失败: {e}");
                }
            }
        }
    }
}
