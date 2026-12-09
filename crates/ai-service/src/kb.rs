//! 知识库存储与混合检索（FR-AI-01/02/04）。
//!
//! 开发形态：本地磁盘（docs/ 原文副本 + chunks/ 分块与向量 sidecar），
//! 内存索引启动时加载、摄取时增量更新。生产形态：PG（原文块）+ Qdrant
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
use std::collections::HashMap;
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
            dir: dir.clone(),
            embedder,
            cfg,
            docs: RwLock::new(HashMap::new()),
            chunks: RwLock::new(HashMap::new()),
        };
        store.load_existing().await?;
        Ok(store)
    }

    async fn load_existing(&self) -> anyhow::Result<()> {
        let mut entry = tokio::fs::read_dir(self.dir.join("docs")).await?;
        let mut loaded = 0;
        while let Some(ent) = entry.next_entry().await? {
            let path = ent.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let Ok(bytes) = tokio::fs::read(&path).await else {
                continue;
            };
            let Ok(meta) = serde_json::from_slice::<DocMeta>(&bytes) else {
                tracing::warn!(path = %path.display(), "文档元数据损坏，跳过");
                continue;
            };
            let chunk_path = self
                .dir
                .join("chunks")
                .join(format!("{}.json", meta.doc_id));
            let chunks: Vec<ChunkRec> = match tokio::fs::read(&chunk_path).await {
                Ok(b) => serde_json::from_slice(&b).unwrap_or_default(),
                Err(_) => Vec::new(),
            };
            let mut docs = self.docs.write().await;
            let mut chunk_map = self.chunks.write().await;
            docs.insert(meta.doc_id, meta.clone());
            for c in chunks {
                chunk_map.insert(c.chunk_id, c);
            }
            loaded += 1;
        }
        tracing::info!(loaded, dir = %self.dir.display(), "知识库索引加载完成");
        Ok(())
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

        // 落盘（先写 sidecar 再入内存，崩溃一致性好）
        let meta_bytes = serde_json::to_vec_pretty(&meta).unwrap_or_default();
        let chunk_bytes = serde_json::to_vec(&recs).unwrap_or_default();
        tokio::fs::write(self.doc_sidecar(doc_id), meta_bytes)
            .await
            .map_err(|_| ErrorCode::Internal)?;
        tokio::fs::write(self.chunk_sidecar(doc_id), chunk_bytes)
            .await
            .map_err(|_| ErrorCode::Internal)?;
        // 原文副本（审计/重建索引用）
        let _ = tokio::fs::write(
            self.dir.join("docs").join(format!("{doc_id}.txt")),
            text.as_bytes(),
        )
        .await;

        self.docs.write().await.insert(doc_id, meta.clone());
        {
            let mut map = self.chunks.write().await;
            for r in recs {
                map.insert(r.chunk_id, r);
            }
        }
        tracing::info!(doc_id = %doc_id, name = %meta.name, chunks = meta.chunk_count, "知识库文档摄取完成");
        Ok(meta)
    }

    /// 删除文档（sidecar + 内存索引）；返回是否存在
    pub async fn delete(&self, doc_id: Uuid) -> bool {
        let existed = {
            let mut docs = self.docs.write().await;
            docs.remove(&doc_id).is_some()
        };
        if !existed {
            return false;
        }
        {
            let mut chunks = self.chunks.write().await;
            chunks.retain(|_, c| c.doc_id != doc_id);
        }
        let _ = tokio::fs::remove_file(self.doc_sidecar(doc_id)).await;
        let _ = tokio::fs::remove_file(self.chunk_sidecar(doc_id)).await;
        let _ = tokio::fs::remove_file(self.dir.join("docs").join(format!("{doc_id}.txt"))).await;
        true
    }

    /// 文档列表（按时间倒序）
    pub async fn list(&self) -> Vec<DocMeta> {
        let mut v: Vec<DocMeta> = self.docs.read().await.values().cloned().collect();
        v.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        v
    }

    pub async fn get_doc(&self, doc_id: Uuid) -> Option<DocMeta> {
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

        hits.into_iter()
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
