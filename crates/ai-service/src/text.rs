//! 中英混合分词（embedding 与 BM25 共用）：
//! - ASCII 词：连续字母数字，转小写
//! - CJK：单字 + 相邻二元组（bigram），无需词典即可覆盖中文检索

/// 是否 CJK 表意文字（基本区）
fn is_cjk(ch: char) -> bool {
    matches!(ch as u32,
        0x4E00..=0x9FFF |  // CJK 统一表意文字
        0x3400..=0x4DBF |  // 扩展 A
        0xF900..=0xFAFF)   // 兼容表意文字
}

/// 分词：返回 ASCII 词 + CJK 单字 + CJK bigram
pub fn tokenize(s: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut word = String::new();
    let mut cjk_run: Vec<char> = Vec::new();

    for ch in s.chars() {
        if ch.is_ascii_alphanumeric() {
            flush_cjk(&mut cjk_run, &mut out);
            word.push(ch.to_ascii_lowercase());
        } else {
            if !word.is_empty() {
                out.push(std::mem::take(&mut word));
            }
            if is_cjk(ch) {
                cjk_run.push(ch);
            } else {
                flush_cjk(&mut cjk_run, &mut out);
            }
        }
    }
    if !word.is_empty() {
        out.push(word);
    }
    flush_cjk(&mut cjk_run, &mut out);
    out
}

fn flush_cjk(run: &mut Vec<char>, out: &mut Vec<String>) {
    if run.is_empty() {
        return;
    }
    // 单字
    for ch in run.iter() {
        out.push(ch.to_string());
    }
    // bigram
    if run.len() >= 2 {
        for w in run.windows(2) {
            out.push(format!("{}{}", w[0], w[1]));
        }
    }
    run.clear();
}

/// 余弦相似度（向量需已归一化或任意长度均可）
pub fn cosine(a: &[f32], b: &[f32]) -> f64 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let mut dot = 0f64;
    let mut na = 0f64;
    let mut nb = 0f64;
    for i in 0..a.len() {
        let (x, y) = (a[i] as f64, b[i] as f64);
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    if na == 0.0 || nb == 0.0 {
        return 0.0;
    }
    dot / (na.sqrt() * nb.sqrt())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_words_lowercased() {
        let t = tokenize("Hello World, RAG-2024!");
        assert!(t.contains(&"hello".to_string()));
        assert!(t.contains(&"world".to_string()));
        assert!(t.contains(&"rag".to_string()));
        assert!(t.contains(&"2024".to_string()));
    }

    #[test]
    fn cjk_unigrams_and_bigrams() {
        let t = tokenize("知识库");
        assert!(t.contains(&"知".to_string()));
        assert!(t.contains(&"识".to_string()));
        assert!(t.contains(&"知能".to_string()) == false);
        assert!(t.contains(&"知识".to_string()));
        assert!(t.contains(&"识库".to_string()));
    }

    #[test]
    fn mixed_text() {
        let t = tokenize("使用RAG检索知识库");
        assert!(t.contains(&"rag".to_string()));
        assert!(t.contains(&"知识".to_string()));
        assert!(t.contains(&"检索".to_string()));
    }

    #[test]
    fn cosine_sanity() {
        let a = vec![1.0, 0.0];
        let b = vec![1.0, 0.0];
        let c = vec![0.0, 1.0];
        assert!((cosine(&a, &b) - 1.0).abs() < 1e-6);
        assert!(cosine(&a, &c).abs() < 1e-6);
        assert_eq!(cosine(&a, &[1.0, 2.0, 3.0]), 0.0); // 维度不齐
    }
}