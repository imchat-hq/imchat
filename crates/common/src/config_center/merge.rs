//! 配置合并：点路径展开 + 深合并。
//! 合并链：defaults < TOML 基线 < 中心 active 快照（env 覆盖仍由各服务在合并后自行应用）。

use serde_json::{Map, Value};

/// "a.b.c" → {"a":{"b":{"c":v}}}；冲突（既有非对象值）时中心值覆盖
pub fn expand_dot_paths(flat: &serde_json::Value) -> Value {
    let mut root = Map::new();
    if let Some(obj) = flat.as_object() {
        for (key, value) in obj {
            let segs: Vec<&str> = key.split('.').collect();
            insert_path(&mut root, &segs, value.clone());
        }
    }
    Value::Object(root)
}

fn insert_path(node: &mut Map<String, Value>, segs: &[&str], value: Value) {
    let Some((head, rest)) = segs.split_first() else {
        return;
    };
    if rest.is_empty() {
        node.insert((*head).to_string(), value);
        return;
    }
    let entry = node
        .entry((*head).to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    if !entry.is_object() {
        *entry = Value::Object(Map::new());
    }
    if let Value::Object(child) = entry {
        insert_path(child, rest, value);
    }
}

/// 深合并：overlay 的对象递归合并进 base；非对象值直接覆盖
pub fn deep_merge(base: &Value, overlay: &Value) -> Value {
    match (base, overlay) {
        (Value::Object(b), Value::Object(o)) => {
            let mut out = b.clone();
            for (k, v) in o {
                let merged = match out.get(k) {
                    Some(prev) => deep_merge(prev, v),
                    None => v.clone(),
                };
                out.insert(k.clone(), merged);
            }
            Value::Object(out)
        }
        _ => overlay.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn dot_expansion() {
        let flat = json!({"security.mfa_force": true, "brand.app_name": "X"});
        let v = expand_dot_paths(&flat);
        assert_eq!(v["security"]["mfa_force"], json!(true));
        assert_eq!(v["brand"]["app_name"], json!("X"));
    }

    #[test]
    fn merge_keeps_base_fields() {
        let base = json!({"server": {"addr": "0.0.0.0:8080", "timeout": 30}});
        let overlay = json!({"server": {"addr": "0.0.0.0:9000"}});
        let v = deep_merge(&base, &overlay);
        assert_eq!(v["server"]["addr"], json!("0.0.0.0:9000"));
        assert_eq!(v["server"]["timeout"], json!(30));
    }

    #[test]
    fn scalar_overwrites_object() {
        let base = json!({"a": {"b": 1}});
        let flat = json!({"a": 5});
        let v = deep_merge(&base, &expand_dot_paths(&flat));
        assert_eq!(v["a"], json!(5));
    }
}
