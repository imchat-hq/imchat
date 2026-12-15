// ==================== 多开 profile ====================

/// 解析启动参数：--profile alice / --profile=alice / EIM_PROFILE=alice
pub(super) fn parse_profile() -> String {
    let args: Vec<String> = std::env::args().collect();
    let mut raw: Option<String> = None;
    let mut i = 1;
    while i < args.len() {
        if let Some(v) = args[i].strip_prefix("--profile=") {
            raw = Some(v.to_string());
            i += 1;
        } else if args[i] == "--profile" {
            if i + 1 < args.len() {
                raw = Some(args[i + 1].clone());
                i += 2;
            } else {
                i += 1;
            }
        } else {
            i += 1;
        }
    }
    let raw = raw
        .or_else(|| std::env::var("EIM_PROFILE").ok())
        .unwrap_or_default();
    let cleaned = sanitize_profile(&raw);
    if cleaned.is_empty() {
        "default".into()
    } else {
        cleaned
    }
}

/// 只允许字母/数字/-/_，最长 32，统一小写（避免大小写目录分裂）
fn sanitize_profile(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(32)
        .collect::<String>()
        .to_ascii_lowercase()
}

/// 由 profile 名派生稳定 16 字节标识（macOS WKWebView data store）
pub(super) fn profile_store_id(profile: &str) -> [u8; 16] {
    fn fnv1a(seed: u64, bytes: &[u8]) -> u64 {
        let mut h = 0xcbf2_9ce4_8422_2325u64 ^ seed;
        for b in bytes {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        h
    }
    let a = fnv1a(0, profile.as_bytes());
    let b = fnv1a(0x9e37_79b9_7f4a_7c15, profile.as_bytes());
    let mut out = [0u8; 16];
    out[..8].copy_from_slice(&a.to_be_bytes());
    out[8..].copy_from_slice(&b.to_be_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_name_is_sanitized() {
        assert_eq!(sanitize_profile("Alice"), "alice");
        assert_eq!(sanitize_profile("a b/c"), "abc");
        assert_eq!(sanitize_profile("--"), "--");
        assert_eq!(sanitize_profile(""), "");
        assert_eq!(sanitize_profile(&"x".repeat(40)).len(), 32);
    }

    #[test]
    fn store_id_is_stable_and_distinct() {
        assert_eq!(profile_store_id("alice"), profile_store_id("alice"));
        assert_ne!(profile_store_id("alice"), profile_store_id("bob"));
        assert_eq!(profile_store_id("default").len(), 16);
    }
}
