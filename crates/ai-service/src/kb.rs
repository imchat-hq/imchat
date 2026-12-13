//! 知识库存储与混合检索（FR-AI-01/02/04）。
//!
//! 开发形态：本地磁盘（docs/ 原文副本 + chunks/ 分块与向量 sidecar），
//! 共享目录中的元数据是发布标记，读取时按不可变文档 ID 增量同步。生产形态：PG（原文块）+ Qdrant
//! （向量，payload 带 dept_ids）+ PG FTS（BM25），接口保持不变。
//!
//! 权限过滤在检索层（FR-AI-04）：文档带可见范围（全部 / 指定部门），
//! 检索时按查询者部门与角色过滤，杜绝越权。

use crate::bm25::Bm25;
use crate::chunk::chunk_text;
use crate::embed::Embedder;
use crate::parse::parse_document;
use crate::text::cosine;
use common::config::KbConfig;
use protocol::error::ErrorCode;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use tokio::sync::RwLock;
use uuid::Uuid;

/// 文档可见范围（FR-AI-04）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case", tag = "mode", content = "dept_ids")]
pub enum Visibility {
    All,
    Depts(Vec<String>),
}

impl Default for Visibility {
    fn default() -> Self {
        Self::All
    }
}

impl Visibility {
    /// 解析 "产品部,人事部" 形式；空 → All
    pub fn parse_csv(s: &str) -> Self {
        let depts: Vec<String> = s
            .split([',', '，'])
            .map(|x| x.trim().to_string())
            .filter(|x| !x.is_empty())
            .collect();
        if depts.is_empty() {
            Visibility::All
        } else {
            Visibility::Depts(depts)
        }
    }

    pub fn is_visible_to(&self, dept: &str, roles: &[String]) -> bool {
        if roles.iter().any(|r| r == "admin") {
            return true; // 管理员可见全部（知识库管理语义）
        }
        match self {
            Visibility::All => true,
            Visibility::Depts(list) => list.iter().any(|d| d == dept),
        }
    }
}

/// 文档元数据
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocMeta {
    pub doc_id: Uuid,
    pub name: String,
    pub uploader: Uuid,
    pub created_at: i64,
    pub size: u64,
    pub chunk_count: usize,
    pub visibility: Visibility,
}

/// 块记录（含向量；sidecar 持久化 + 内存索引）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChunkRec {
    pub chunk_id: Uuid,
    pub doc_id: Uuid,
    pub idx: usize,
    pub text: String,
    pub embedding: Vec<f32>,
}

/// 检索命中
#[derive(Debug, Clone)]
pub struct SearchHit {
    pub chunk_id: Uuid,
    pub doc_id: Uuid,
    pub doc_name: String,
    pub idx: usize,
    pub text: String,
    /// 融合得分（RRF）
    pub score: f64,
    /// 向量余弦相似度（无向量命中为 0；用于置信度）
    pub similarity: f64,
    /// 命中来源
    pub source: &'static str, // "vector" | "bm25" | "hybrid"
}

pub struct KbStore {
    sync: tokio::sync::Mutex<()>,
    dir: PathBuf,
    embedder: std::sync::Arc<dyn Embedder>,
    cfg: KbConfig,
    docs: RwLock<HashMap<Uuid, DocMeta>>,
    chunks: RwLock<HashMap<Uuid, ChunkRec>>,
}

impl KbStore {
    /// 加载存储目录（不存在则创建）；sidecar 损坏的文档跳过并告警
    pub async fn new(
        dir: impl AsRef<Path>,
        embedder: std::sync::Arc<dyn Embedder>,
        cfg: KbConfig,
    ) -> anyhow::Result<Self> {
        let dir = dir.as_ref().to_path_buf();
        tokio::fs::create_dir_all(dir.join("docs")).await?;
        tokio::fs::create_dir_all(dir.join("chunks")).await?;
        let store = Self {
            sync: tokio::sync::Mutex::new(()),
            dir: dir.clone(),
            embedder,
            cfg,
            docs: RwLock::new(HashMap::new()),
            chunks: RwLock::new(HashMap::new()),
        };
        store.load_existing().await?;
        Ok(store)
    }

    // 每份文档只发布一次。共享卷必须支持同目录原子 rename 和一致的目录读取。
    async fn load_existing(&self) -> anyhow::Result<()> {
        let _guard = self.sync.lock().await;
        let mut entries = tokio::fs::read_dir(self.dir.join("docs")).await?;
        let mut live = HashSet::new();
        let mut additions = Vec::new();
        while let Some(ent) = entries.next_entry().await? {
            let path = ent.path();
            let Some(id) = path
                .file_stem()
                .and_then(|s| s.to_str())
                .and_then(|s| Uuid::parse_str(s).ok())
            else {
                continue;
            };
            if path.extension().is_some_and(|s| s == "deleting") {
                if let Err(e) = self.finish_delete(id).await {
                    tracing::warn!(%id,error=%e,"知识库清理待重试");
                }
                continue;
            }
            if path != self.doc_sidecar(id) {
                continue;
            }
            live.insert(id);
            if self.docs.read().await.contains_key(&id) {
                continue;
            }
            let load = async {
                let meta: DocMeta = serde_json::from_slice(&tokio::fs::read(&path).await?)?;
                let chunks: Vec<ChunkRec> =
                    serde_json::from_slice(&tokio::fs::read(self.chunk_sidecar(id)).await?)?;
                anyhow::ensure!(
                    meta.doc_id == id
                        && chunks.len() == meta.chunk_count
                        && chunks.iter().all(|c| c.doc_id == id),
                    "文档与分块不一致"
                );
                Ok::<_, anyhow::Error>((meta, chunks))
            }
            .await;
            match load {
                Ok(pair) => additions.push(pair),
                Err(e) => tracing::warn!(%id,error=%e,"跳过不可用文档，下一次读取重试"),
            }
        }
        let mut docs = self.docs.write().await;
        let mut chunks = self.chunks.write().await;
        docs.retain(|id, _| live.contains(id));
        chunks.retain(|_, c| live.contains(&c.doc_id));
        for (meta, recs) in additions {
            docs.insert(meta.doc_id, meta);
            chunks.extend(recs.into_iter().map(|c| (c.chunk_id, c)));
        }
        Ok(())
    }

    async fn ready(&self) -> bool {
        if let Err(e) = self.load_existing().await {
            tracing::error!(error=%e,"知识库共享目录不可用，拒绝使用旧索引");
            return false;
        }
        true
    }

    fn doc_sidecar(&self, id: Uuid) -> PathBuf {
        self.dir.join("docs").join(format!("{id}.json"))
    }
    fn chunk_sidecar(&self, id: Uuid) -> PathBuf {
        self.dir.join("chunks").join(format!("{id}.json"))
    }

    /// 摄取管线（FR-AI-01）：解析 → 切块 → 向量化 → 落盘 → 入内存索引
    pub async fn ingest(
        &self,
        name: &str,
        bytes: &[u8],
        uploader: Uuid,
        visibility: Visibility,
    ) -> Result<DocMeta, ErrorCode> {
        // 大小限制
        let max = self.cfg.max_doc_mb.saturating_mul(1024 * 1024);
        if bytes.len() as u64 > max {
            return Err(ErrorCode::FileTooLarge);
        }
        let name = scan_name(name);
        let text = parse_document(&name, bytes)?;
        let pieces = chunk_text(&text, self.cfg.chunk_size, self.cfg.chunk_overlap);
        if pieces.is_empty() {
            return Err(ErrorCode::BadRequest);
        }
        let embeddings = self.embedder.embed(&pieces).await?;

        let doc_id = Uuid::new_v4();
        let meta = DocMeta {
            doc_id,
            name,
            uploader,
            created_at: chrono::Utc::now().timestamp_millis(),
            size: bytes.len() as u64,
            chunk_count: pieces.len(),
            visibility,
        };
        let recs: Vec<ChunkRec> = pieces
            .iter()
            .zip(embeddings.iter())
            .enumerate()
            .map(|(i, (t, e))| ChunkRec {
                chunk_id: Uuid::new_v4(),
                doc_id,
                idx: i,
                text: t.clone(),
                embedding: e.clone(),
            })
            .collect();

        if recs.len() != pieces.len() {
            return Err(ErrorCode::Internal);
        }
        let _guard = self.sync.lock().await;
        let meta_bytes = serde_json::to_vec_pretty(&meta).map_err(|_| ErrorCode::Internal)?;
        let chunk_bytes = serde_json::to_vec(&recs).map_err(|_| ErrorCode::Internal)?;
        // 先写不可变数据，最后原子发布 .json，其他副本不会看到半份文档。
        let path = self.doc_sidecar(doc_id);
        let tmp = path.with_extension("publishing");
        let publish = async {
            tokio::fs::write(self.chunk_sidecar(doc_id), chunk_bytes).await?;
            tokio::fs::write(path.with_extension("txt"), text.as_bytes()).await?;
            tokio::fs::write(&tmp, meta_bytes).await?;
            tokio::fs::rename(&tmp, &path).await
        }
        .await;
        if let Err(e) = publish {
            tracing::error!(%doc_id,error=%e,"知识库文档发布失败");
            for file in [tmp, path.with_extension("txt"), self.chunk_sidecar(doc_id)] {
                let _ = tokio::fs::remove_file(file).await;
            }
            return Err(ErrorCode::Internal);
        }
        let mut docs = self.docs.write().await;
        let mut chunks = self.chunks.write().await;
        docs.insert(doc_id, meta.clone());
        chunks.extend(recs.into_iter().map(|c| (c.chunk_id, c)));
        Ok(meta)
    }

    async fn finish_delete(&self, id: Uuid) -> std::io::Result<()> {
        let path = self.doc_sidecar(id);
        for file in [
            self.chunk_sidecar(id),
            path.with_extension("txt"),
            path.with_extension("deleting"),
        ] {
            match tokio::fs::remove_file(file).await {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        Ok(())
    }

    /// 先撤销发布标记，最后清除待删除记录。崩溃后其他副本也能继续清理。
    pub async fn delete(&self, doc_id: Uuid) -> std::io::Result<bool> {
        let _guard = self.sync.lock().await;
        let path = self.doc_sidecar(doc_id);
        let tomb = path.with_extension("deleting");
        if let Err(e) = tokio::fs::rename(&path, &tomb).await {
            if e.kind() != std::io::ErrorKind::NotFound {
                return Err(e);
            }
            if !tokio::fs::try_exists(tomb).await? {
                return Ok(false);
            }
        }
        self.docs.write().await.remove(&doc_id);
        self.chunks.write().await.retain(|_, c| c.doc_id != doc_id);
        self.finish_delete(doc_id).await?;
        Ok(true)
    }

    /// 文档列表（按时间倒序）
    pub async fn list(&self) -> Vec<DocMeta> {
        if !self.ready().await {
            return Vec::new();
        }
        let mut v: Vec<DocMeta> = self.docs.read().await.values().cloned().collect();
        v.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        v
    }

    pub async fn get_doc(&self, doc_id: Uuid) -> Option<DocMeta> {
        if !self.ready().await {
            return None;
        }
        self.docs.read().await.get(&doc_id).cloned()
    }

    /// 混合检索（FR-AI-02）：向量余弦 + BM25 → RRF 融合，权限过滤在检索层（FR-AI-04）
    pub async fn search(
        &self,
        query: &str,
        dept: &str,
        roles: &[String],
        top_k: usize,
    ) -> Vec<SearchHit> {
        if !self.ready().await {
            return Vec::new();
        }
        let top_k = top_k.clamp(1, self.cfg.top_k.max(1));
        // 权限过滤后的可见块
        let visible: Vec<ChunkRec> = {
            let docs = self.docs.read().await;
            let chunks = self.chunks.read().await;
            chunks
                .values()
                .filter(|c| {
                    docs.get(&c.doc_id)
                        .map(|m| m.visibility.is_visible_to(dept, roles))
                        .unwrap_or(false)
                })
                .cloned()
                .collect()
        };
        if visible.is_empty() || query.trim().is_empty() {
            return Vec::new();
        }

        let k = (top_k * 2).min(visible.len());
        // 向量检索
        let q_emb = match self.embedder.embed(&[query.to_string()]).await {
            Ok(v) => v.into_iter().next(),
            Err(_) => None, // 向量化失败降级为纯 BM25
        };
        let mut vec_rank: Vec<(usize, f64)> = Vec::new();
        if let Some(q) = &q_emb {
            // 最小相似度门槛：开发态哈希向量存在特征碰撞噪声（无词面重叠的
            // 查询可能因哈希碰撞得到微弱余弦值），0.15 可滤除碰撞、保留真实
            // 部分匹配；生产态真实 embedding 下 0.15 亦是合理的最低相关度。
            let min_sim = 0.15;
            let mut scored: Vec<(usize, f64)> = visible
                .iter()
                .enumerate()
                .map(|(i, c)| (i, cosine(q, &c.embedding)))
                .filter(|(_, s)| *s > min_sim)
                .collect();
            scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
            scored.truncate(k);
            vec_rank = scored;
        }
        // BM25 检索
        let texts: Vec<String> = visible.iter().map(|c| c.text.clone()).collect();
        let bm = Bm25::build(&texts);
        let bm_rank = bm.search(query, k);

        // RRF 融合（k=60 惯例）
        let mut fused: HashMap<usize, (f64, bool, bool)> = HashMap::new(); // idx → (score, in_vec, in_bm)
        for (rank, (i, _)) in vec_rank.iter().enumerate() {
            let e = fused.entry(*i).or_insert((0.0, false, false));
            e.0 += 1.0 / (60.0 + rank as f64);
            e.1 = true;
        }
        for (rank, (i, _)) in bm_rank.iter().enumerate() {
            let e = fused.entry(*i).or_insert((0.0, false, false));
            e.0 += 1.0 / (60.0 + rank as f64);
            e.2 = true;
        }
        let sim_map: HashMap<usize, f64> = vec_rank.into_iter().collect();
        let mut hits: Vec<(usize, f64)> = fused.into_iter().map(|(i, (s, _, _))| (i, s)).collect();
        hits.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        hits.truncate(top_k);

        // 文档名映射（一次性读取，避免逐命中加锁）
        let doc_names: HashMap<Uuid, String> = self
            .docs
            .read()
            .await
            .values()
            .map(|m| (m.doc_id, m.name.clone()))
            .collect();

        // 向量化期间可能已被其他实例删除，返回前再次检查命中项。
        let mut confirmed = HashSet::new();
        for (i, _) in &hits {
            let id = visible[*i].doc_id;
            if doc_names.contains_key(&id)
                && tokio::fs::try_exists(self.doc_sidecar(id))
                    .await
                    .unwrap_or(false)
            {
                confirmed.insert(id);
            }
        }
        hits.into_iter()
            .filter(|(i, _)| confirmed.contains(&visible[*i].doc_id))
            .map(|(i, score)| {
                let c = &visible[i];
                SearchHit {
                    chunk_id: c.chunk_id,
                    doc_id: c.doc_id,
                    doc_name: doc_names.get(&c.doc_id).cloned().unwrap_or_default(),
                    idx: c.idx,
                    text: c.text.clone(),
                    score,
                    similarity: sim_map.get(&i).copied().unwrap_or(0.0),
                    source: match (
                        sim_map.contains_key(&i),
                        bm_rank.iter().any(|(bi, _)| *bi == i),
                    ) {
                        (true, true) => "hybrid",
                        (true, false) => "vector",
                        (false, _) => "bm25",
                    },
                }
            })
            .collect()
    }
}

/// 文档名清洗（与 file-service 同语义：去路径、去控制字符）
pub(crate) fn scan_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let cleaned: String = base.chars().filter(|c| !c.is_control()).collect();
    if cleaned.trim().is_empty() {
        "document".into()
    } else {
        cleaned
    }
}
