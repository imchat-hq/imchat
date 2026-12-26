//! BM25 关键词检索（混合检索的词汇分量，FR-AI-02）。
//! 纯 Rust 实现（k1=1.5, b=0.75），开发规模（千级块）性能足够；
//! 生产可替换为 PG FTS / tantivy（接口不变）。

use crate::text::tokenize;
use std::collections::HashMap;

pub struct Bm25 {
    k1: f64,
    b: f64,
    /// 每文档 token 数
    doc_lens: Vec<usize>,
    avg_len: f64,
    /// 文档频率（含该词的文档数）
    df: HashMap<String, usize>,
    /// 每文档词频
    tfs: Vec<HashMap<String, usize>>,
    n: usize,
}

impl Bm25 {
    pub fn build(texts: &[String]) -> Self {
        let k1 = 1.5;
        let b = 0.75;
        let mut df: HashMap<String, usize> = HashMap::new();
        let mut tfs: Vec<HashMap<String, usize>> = Vec::with_capacity(texts.len());
        let mut doc_lens = Vec::with_capacity(texts.len());
        for t in texts {
            let mut tf: HashMap<String, usize> = HashMap::new();
            for tok in tokenize(t) {
                *tf.entry(tok).or_insert(0) += 1;
            }
            doc_lens.push(tf.values().sum::<usize>());
            for term in tf.keys() {
                *df.entry(term.clone()).or_insert(0) += 1;
            }
            tfs.push(tf);
        }
        let n = texts.len();
        let avg_len = if n == 0 {
            0.0
        } else {
            doc_lens.iter().sum::<usize>() as f64 / n as f64
        };
        Self {
            k1,
            b,
            doc_lens,
            avg_len,
            df,
            tfs,
            n,
        }
    }

    /// 检索：返回 (文档下标, 分数)，按分数降序，最多 top_k 条
    pub fn search(&self, query: &str, top_k: usize) -> Vec<(usize, f64)> {
        if self.n == 0 || top_k == 0 {
            return Vec::new();
        }
        let q_toks = tokenize(query);
        if q_toks.is_empty() || self.avg_len == 0.0 {
            return Vec::new();
        }
        let mut scores: Vec<(usize, f64)> = (0..self.n)
            .map(|i| {
                let mut s = 0.0f64;
                let dl = self.doc_lens[i] as f64;
                for term in &q_toks {
                    let Some(&f) = self.tfs[i].get(term) else {
                        continue;
                    };
                    let Some(&n_t) = self.df.get(term) else {
                        continue;
                    };
                    let idf =
                        (((self.n as f64 - n_t as f64 + 0.5) / (n_t as f64 + 0.5)) + 1.0).ln();
                    s += idf * (f as f64 * (self.k1 + 1.0))
                        / (f as f64 + self.k1 * (1.0 - self.b + self.b * dl / self.avg_len));
                }
                (i, s)
            })
            .filter(|(_, s)| *s > 0.0)
            .collect();
        scores.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        scores.truncate(top_k);
        scores
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn docs() -> Vec<String> {
        vec![
            "年假申请需要在 OA 系统提交，审批人为部门经理".to_string(),
            "公司班车时刻表调整，早班车改为七点十五分".to_string(),
            "OA 系统的年假申请审批流程由部门经理负责".to_string(),
        ]
    }

    #[test]
    fn relevant_doc_ranks_first() {
        let texts = docs();
        let idx = Bm25::build(&texts);
        let hits = idx.search("OA 年假申请审批", 3);
        assert!(!hits.is_empty());
        // 文档 0 与 2 都相关（词密度不同排名可变），文档 1 不应出现
        assert!(hits.iter().all(|(i, _)| *i != 1));
        assert!(hits[0].0 == 0 || hits[0].0 == 2);
    }

    #[test]
    fn english_query() {
        let texts = vec![
            "please submit leave request in the OA system".to_string(),
            "the shuttle bus schedule changed".to_string(),
        ];
        let idx = Bm25::build(&texts);
        let hits = idx.search("leave request", 2);
        assert_eq!(hits[0].0, 0);
    }

    #[test]
    fn empty_query_and_corpus() {
        let idx = Bm25::build(&[]);
        assert!(idx.search("anything", 5).is_empty());
        let idx2 = Bm25::build(&docs());
        assert!(idx2.search("", 5).is_empty());
        assert!(idx2.search("！！！？？？", 5).is_empty());
    }
}
