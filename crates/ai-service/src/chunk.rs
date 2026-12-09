//! 切块（FR-AI-01）：按段落聚合至 chunk_size 字符，相邻块保留 chunk_overlap
//! 字符重叠以保持语义连贯；超长段落按字符硬切。

/// 将文本切为块。空文本 → 空数组。
pub fn chunk_text(text: &str, size: usize, overlap: usize) -> Vec<String> {
    let size = size.max(50);
    let overlap = overlap.min(size / 2);
    let paras: Vec<String> = text
        .split('\n')
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    if paras.is_empty() {
        return Vec::new();
    }

    // 第一遍：聚合为不超过 size 的基础块
    let mut base: Vec<String> = Vec::new();
    let mut cur = String::new();
    for p in &paras {
        if p.chars().count() > size {
            // 超长段落：先落当前块，再硬切
            if !cur.trim().is_empty() {
                base.push(std::mem::take(&mut cur));
            }
            base.extend(chars_split(p, size).into_iter().map(str::to_string));
            continue;
        }
        let candidate = if cur.is_empty() {
            p.clone()
        } else {
            format!("{cur}\n{p}")
        };
        if candidate.chars().count() > size {
            base.push(std::mem::take(&mut cur));
            cur = p.clone();
        } else {
            cur = candidate;
        }
    }
    if !cur.trim().is_empty() {
        base.push(cur);
    }

    // 第二遍：下一块前置上一块尾部 overlap 字符
    if overlap == 0 || base.len() <= 1 {
        return base;
    }
    let mut out = vec![base[0].clone()];
    for i in 1..base.len() {
        let tail: String = base[i - 1]
            .chars()
            .rev()
            .take(overlap)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        out.push(format!("{tail}\n{}", base[i]));
    }
    out
}

/// 按字符数硬切（UTF-8 安全）
fn chars_split(s: &str, size: usize) -> Vec<&str> {
    let marks: Vec<usize> = s.char_indices().map(|(i, _)| i).collect();
    if marks.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut i = 0;
    while i < marks.len() {
        let end = (i + size).min(marks.len());
        // 切片边界：第 end 个字符的起点（若 end == len 则到末尾）
        let stop = if end < marks.len() {
            marks[end]
        } else {
            s.len()
        };
        out.push(&s[marks[i]..stop]);
        i = end;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_text_no_chunks() {
        assert!(chunk_text("", 500, 80).is_empty());
        assert!(chunk_text("\n\n  \n", 500, 80).is_empty());
    }

    #[test]
    fn short_text_single_chunk() {
        let chunks = chunk_text("第一段\n第二段", 500, 80);
        assert_eq!(chunks.len(), 1);
        assert!(chunks[0].contains("第一段"));
        assert!(chunks[0].contains("第二段"));
    }

    #[test]
    fn long_text_splits_and_preserves_content() {
        // 20 个段落，每段 40 字
        let text: String = (0..20)
            .map(|i| {
                format!(
                    "这是第{}个段落，内容足够长以便触发切块逻辑，确实足够长。",
                    i
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let chunks = chunk_text(&text, 100, 20);
        assert!(chunks.len() >= 3, "应切成多块，实际 {}", chunks.len());
        for c in &chunks {
            assert!(
                c.chars().count() <= 100 + 20 + 1,
                "块超限: {} 字",
                c.chars().count()
            );
        }
        // 内容不丢：每个段落至少出现在某一块中
        for i in 0..20 {
            let marker = format!("第{}个段落", i);
            assert!(
                chunks.iter().any(|c| c.contains(&marker)),
                "段落丢失: {marker}"
            );
        }
    }

    #[test]
    fn overlap_present_between_chunks() {
        let text = (0..30)
            .map(|i| format!("段落内容编号{i}，重复填充字符填充。"))
            .collect::<Vec<_>>()
            .join("\n");
        let chunks = chunk_text(&text, 80, 30);
        assert!(chunks.len() >= 2);
        // 第二块应以第一块尾部字符开头（重叠）
        let tail: String = chunks[0]
            .chars()
            .rev()
            .take(30)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        assert!(chunks[1].starts_with(&tail), "重叠缺失");
    }

    #[test]
    fn oversized_paragraph_hard_split() {
        let long: String = "密".repeat(300);
        let chunks = chunk_text(&long, 100, 0);
        assert_eq!(chunks.len(), 3);
        assert!(chunks
            .iter()
            .all(|c| c.chars().count() == 100 || c.chars().count() <= 100));
    }
}
