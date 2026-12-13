//! config-client（SDK 逻辑层）：拉取中心快照 → 合并 → 热更句柄。
//!
//! 降级保证：
//! - 启动：中心不可达 → 本地 last-known-good 缓存（≤7 天）→ TOML 基线，绝不阻断启动；
//!   生产无缓存回落基线时打 ERROR 告警（监控应据此报警）
//! - 运行：值常驻内存（ConfigCenter.get 无 IO）；轮询失败指数退避（5s→60s），
//!   生产期间失败按 warn 持续可见
//! - 校验失败：保留旧值并上报 applied_ok=false
//! - restart 类 key：只进 pending_restart，重启后才生效
//!
//! 未设置 EIM_CONFIG_URL 时 CenterOptions::from_env 返回 None，服务行为与接入前完全一致。

pub mod cache;
pub mod merge;

use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, Ordering};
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

#[derive(Clone, Deserialize)]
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
    pending: Vec<String>,
    valid: bool,
}

pub struct ConfigCenter {
    delivery: tokio::sync::watch::Sender<Option<Arc<Delivery>>>,
    boot_restart: Mutex<BTreeMap<String, Value>>,
    opts: CenterOptions,
    http: reqwest::Client,
    local: Value,
    values: RwLock<Arc<Value>>,
    /// 最近一次成功应用的中心快照原始 key（点路径）；不含本地基线字段
    overlay: RwLock<BTreeMap<String, Value>>,
    revision: AtomicI64,
    etag: Mutex<Option<String>>,
    pending: RwLock<BTreeMap<String, Value>>,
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
            values: RwLock::new(Arc::new(local.clone())),
            overlay: RwLock::new(BTreeMap::new()),
            opts,
            http,
            local,
            revision: AtomicI64::new(0),
            etag: Mutex::new(None),
            pending: RwLock::new(BTreeMap::new()),
            validate,
        });
        // 启动拉取：失败 → 缓存 → 基线（逐级降级，不阻断）
        match center.fetch_snapshot().await {
            Ok(Some(snap)) => {
                center.apply(snap, true, false);
            }
            Ok(None) => {
                tracing::info!(app = %center.opts.app_id, "中心尚无发布版本，使用本地配置");
            }
            Err(e) => {
                let prod = center.opts.env == "prod";
                if let Some(c) = cache::load(
                    &center.opts.cache_dir,
                    &center.opts.app_id,
                    &center.opts.env,
                ) {
                    let snap = SnapshotResp {
                        revision: c.revision,
                        values: c.values,
                        reload: c.reload,
                    };
                    center.apply(snap, true, true);
                    if prod {
                        tracing::warn!(
                            app = %center.opts.app_id, revision = c.revision,
                            "配置中心不可达（{e}），生产以本地缓存启动（last-known-good）"
                        );
                    } else {
                        tracing::info!(
                            revision = c.revision,
                            "配置中心不可达（{e}），使用本地缓存配置启动（last-known-good）"
                        );
                    }
                } else if prod {
                    tracing::error!(
                        app = %center.opts.app_id,
                        "配置中心不可达（{e}）且无本地缓存：生产以 TOML 基线启动。\
                         请检查 config-service 与 EIM_CONFIG_URL；中心恢复后轮询会自动追平"
                    );
                } else {
                    tracing::warn!(
                        app = %center.opts.app_id,
                        "配置中心不可达（{e}）且无本地缓存，使用 TOML 基线启动"
                    );
                }
            }
        }
        center
    }

    /// 当前生效值（内存读取，无 IO）
    pub fn get(&self) -> Arc<Value> {
        self.values
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn typed<T: DeserializeOwned>(&self) -> Option<T> {
        serde_json::from_value(self.get().as_ref().clone()).ok()
    }

    pub fn revision(&self) -> i64 {
        self.revision.load(Ordering::Relaxed)
    }

    /// 最近一次成功应用的中心快照原始 key（点路径 → 值），不含本地基线字段。
    /// 服务据此只覆盖中心真正下发的项，避免把本地基线误当作中心值回写。
    pub fn overlay(&self) -> BTreeMap<String, Value> {
        self.overlay
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// 首次同步应用，后续由单个任务按序确认。失败时保留候选，即使 HTTP 304 也会重试。
    pub fn spawn_apply<F>(self: &Arc<Self>, mut apply: F) -> tokio::task::JoinHandle<()>
    where
        F: FnMut(BTreeMap<String, Value>) -> anyhow::Result<()> + Send + 'static,
    {
        let mut rx = self.delivery.subscribe();
        let center = self.clone();
        let mut running = 0;
        let mut process = move |item: Option<Arc<Delivery>>| {
            let Some(d) = item else {
                return (0, 0, Vec::new(), None);
            };
            let rev = d.snap.revision;
            let error = if !d.valid {
                Some("配置校验失败，保留旧值")
            } else if running != rev {
                match apply(d.overlay.clone()) {
                    Ok(()) => {
                        running = rev;
                        if !d.from_cache {
                            center.save_cache(&d.snap);
                        }
                        None
                    }
                    Err(e) => {
                        tracing::warn!(revision=rev,error=%e,"业务配置应用失败，将重试");
                        Some("业务配置应用失败，等待重试")
                    }
                }
            } else {
                None
            };
            (rev, running, d.pending.clone(), error)
        };
        let first = rx.borrow_and_update().clone();
        let mut report = process(first);
        let center = self.clone();
        tokio::spawn(async move {
            loop {
                center
                    .report_applied(report.0, report.1, &report.2, report.3)
                    .await;
                let delay = if report.3.is_some() { 5 } else { 15 };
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
        self.pending
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// 后台轮询（5s，失败退避至 60s）。返回的 JoinHandle 可随进程生命周期忽略。
    pub fn spawn_poll(self: &Arc<Self>) -> tokio::task::JoinHandle<()> {
        let center = Arc::clone(self);
        tokio::spawn(async move {
            let mut interval = center.opts.poll_secs;
            loop {
                tokio::time::sleep(Duration::from_secs(interval)).await;
                match center.fetch_snapshot().await {
                    Ok(Some(snap)) => {
                        center.apply(snap, false, false);
                        interval = center.opts.poll_secs;
                    }
                    Ok(None) => interval = center.opts.poll_secs,
                    Err(e) => {
                        interval = (interval * 2).min(60);
                        if center.opts.env == "prod" {
                            tracing::warn!(
                                "配置中心轮询失败（{e}），退避 {interval}s（当前使用内存/缓存值）"
                            );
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
                let snap: SnapshotResp = resp.json().await?;
                *self.etag.lock().unwrap() = etag;
                Ok(Some(snap))
            }
            s => anyhow::bail!("配置中心返回 {s}"),
        }
    }

    /// 应用快照：startup 时全部 key 生效；轮询时 restart key 只进 pending。
    /// 校验失败保留旧值并上报 applied_ok=false。
    fn apply(&self, snap: SnapshotResp, startup: bool, from_cache: bool) {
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
            &self.local,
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
            *self.values.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(merged);
            *self.overlay.write().unwrap_or_else(|e| e.into_inner()) = overlay.clone();
            *self.pending.write().unwrap_or_else(|e| e.into_inner()) = pending.clone();
            self.revision.store(snap.revision, Ordering::Release);
        } else {
            tracing::error!(app = %self.opts.app_id, revision = snap.revision, "配置快照校验失败，保留旧值");
        }
        if self
            .delivery
            .borrow()
            .as_ref()
            .is_some_and(|d| d.snap.revision == snap.revision && d.valid == ok)
        {
            return;
        }
        self.delivery.send_replace(Some(Arc::new(Delivery {
            from_cache,
            snap,
            overlay,
            pending: pending.into_keys().collect(),
            valid: ok,
        })));
    }

    fn save_cache(&self, snap: &SnapshotResp) {
        cache::save(
            &self.opts.cache_dir,
            &cache::CacheFile {
                app_id: self.opts.app_id.clone(),
                env: self.opts.env.clone(),
                revision: snap.revision,
                saved_at: chrono::Utc::now().timestamp(),
                values: snap.values.clone(),
                reload: snap.reload.clone(),
            },
        );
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
            "delivery": {"received": received.to_string(), "pending_restart":pending},
        });
        let r = self
            .http
            .post(format!("{}/internal/v1/instances/applied", self.opts.url))
            .header("x-internal-token", &self.opts.internal_token)
            .json(&body)
            .send()
            .await
            .and_then(|r| r.error_for_status());
        if let Err(e) = r {
            tracing::warn!("实例应用状态上报失败: {e}");
        }
    }
}
