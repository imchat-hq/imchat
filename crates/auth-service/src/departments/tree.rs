//! 部门树纯函数：索引、深度/高度、子树、路径、森林构建与人数统计。
//!
//! 约定：根节点 depth = 0；叶子 height = 1。因此约束
//! `depth(parent) + 1 + height(subtree) <= 8` 等价于最多 8 层。

use super::model::{Department, DepartmentNode};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

/// 一次性构建的树索引（parent / name / children）。
pub struct TreeIndex {
    parents: HashMap<Uuid, Option<Uuid>>,
    names: HashMap<Uuid, String>,
    children: HashMap<Option<Uuid>, Vec<Uuid>>,
}

impl TreeIndex {
    pub fn new(departments: &[Department]) -> Self {
        let mut parents = HashMap::new();
        let mut names = HashMap::new();
        let mut meta: HashMap<Uuid, (i32, String)> = HashMap::new();
        for d in departments {
            parents.insert(d.id, d.parent_id);
            names.insert(d.id, d.name.clone());
            meta.insert(d.id, (d.sort_order, d.name.clone()));
        }

        // 父节点不存在的数据视为根，避免节点在树中消失。
        let mut children: HashMap<Option<Uuid>, Vec<Uuid>> = HashMap::new();
        for d in departments {
            let effective_parent = d.parent_id.filter(|p| parents.contains_key(p));
            children.entry(effective_parent).or_default().push(d.id);
        }
        for ids in children.values_mut() {
            ids.sort_by(|a, b| {
                let ma = &meta[a];
                let mb = &meta[b];
                ma.0.cmp(&mb.0)
                    .then_with(|| ma.1.cmp(&mb.1))
                    .then_with(|| a.cmp(b))
            });
        }
        Self {
            parents,
            names,
            children,
        }
    }

    pub fn contains(&self, id: Uuid) -> bool {
        self.parents.contains_key(&id)
    }

    pub fn parent(&self, id: Uuid) -> Option<Uuid> {
        self.parents.get(&id).copied().flatten()
    }

    pub fn name(&self, id: Uuid) -> Option<&str> {
        self.names.get(&id).map(|s| s.as_str())
    }

    pub fn children_of(&self, parent: Option<Uuid>) -> &[Uuid] {
        self.children
            .get(&parent)
            .map(|v| v.as_slice())
            .unwrap_or(&[])
    }

    /// 根节点 depth = 0；遇到缺失父节点或环时返回 None。
    pub fn depth(&self, id: Uuid) -> Option<usize> {
        if !self.parents.contains_key(&id) {
            return None;
        }
        let mut depth = 0usize;
        let mut current = id;
        let mut seen = HashSet::new();
        loop {
            if !seen.insert(current) {
                return None;
            }
            match self.parents.get(&current).copied().flatten() {
                Some(p) if self.parents.contains_key(&p) => {
                    depth += 1;
                    current = p;
                }
                _ => return Some(depth),
            }
        }
    }

    /// 以 `id` 为根的子树高度（叶子 = 1）。
    pub fn height(&self, id: Uuid) -> usize {
        fn rec(idx: &TreeIndex, id: Uuid, visiting: &mut HashSet<Uuid>) -> usize {
            if !visiting.insert(id) {
                return 0;
            }
            let mut height = 0;
            for child in idx.children_of(Some(id)) {
                height = height.max(1 + rec(idx, *child, visiting));
            }
            visiting.remove(&id);
            height.max(1)
        }
        rec(self, id, &mut HashSet::new())
    }

    /// 以 `id` 为根的子树（含自身）。
    pub fn subtree(&self, id: Uuid) -> HashSet<Uuid> {
        let mut result = HashSet::new();
        if !self.parents.contains_key(&id) {
            return result;
        }
        let mut stack = vec![id];
        while let Some(current) = stack.pop() {
            if !result.insert(current) {
                continue;
            }
            stack.extend(self.children_of(Some(current)).iter().copied());
        }
        result
    }

    /// 从根到 `id` 的名称路径（含自身）。
    pub fn path_names(&self, id: Uuid) -> Vec<String> {
        let mut names = Vec::new();
        let mut current = Some(id);
        let mut seen = HashSet::new();
        while let Some(c) = current {
            if !seen.insert(c) {
                break;
            }
            let Some(name) = self.names.get(&c) else {
                break;
            };
            names.push(name.clone());
            current = self.parents.get(&c).copied().flatten();
        }
        names.reverse();
        names
    }

    /// 同一父级下是否已存在同名（忽略大小写）部门；`exclude` 用于改名时排除自身。
    pub fn has_sibling_name(
        &self,
        parent_id: Option<Uuid>,
        name: &str,
        exclude: Option<Uuid>,
    ) -> bool {
        let key = name.to_lowercase();
        self.children_of(parent_id).iter().any(|c| {
            Some(*c) != exclude
                && self
                    .names
                    .get(c)
                    .map(|n| n.to_lowercase() == key)
                    .unwrap_or(false)
        })
    }
}

/// 直属人数与含子树人数（按用户去重）。
pub fn member_counts(
    departments: &[Department],
    relations: &[(Uuid, Uuid)],
) -> (HashMap<Uuid, usize>, HashMap<Uuid, usize>) {
    let index = TreeIndex::new(departments);
    let mut direct_sets: HashMap<Uuid, HashSet<Uuid>> = HashMap::new();
    for d in departments {
        direct_sets.entry(d.id).or_default();
    }
    for (user_id, department_id) in relations {
        direct_sets
            .entry(*department_id)
            .or_default()
            .insert(*user_id);
    }

    fn rec(
        index: &TreeIndex,
        direct: &HashMap<Uuid, HashSet<Uuid>>,
        total: &mut HashMap<Uuid, usize>,
        id: Uuid,
        visiting: &mut HashSet<Uuid>,
    ) -> HashSet<Uuid> {
        if !visiting.insert(id) {
            return HashSet::new();
        }
        let mut users = direct.get(&id).cloned().unwrap_or_default();
        for child in index.children_of(Some(id)) {
            users.extend(rec(index, direct, total, *child, visiting));
        }
        visiting.remove(&id);
        total.insert(id, users.len());
        users
    }

    let mut total = HashMap::new();
    for root in index.children_of(None) {
        rec(&index, &direct_sets, &mut total, *root, &mut HashSet::new());
    }
    let direct = direct_sets
        .into_iter()
        .map(|(id, users)| (id, users.len()))
        .collect();
    (direct, total)
}

/// 组装部门森林（节点按 sort_order、name 排序）。
pub fn build_forest(
    departments: &[Department],
    direct_counts: &HashMap<Uuid, usize>,
    total_counts: &HashMap<Uuid, usize>,
) -> Vec<DepartmentNode> {
    let index = TreeIndex::new(departments);
    let by_id: HashMap<Uuid, &Department> = departments.iter().map(|d| (d.id, d)).collect();

    fn build(
        index: &TreeIndex,
        by_id: &HashMap<Uuid, &Department>,
        direct: &HashMap<Uuid, usize>,
        total: &HashMap<Uuid, usize>,
        id: Uuid,
    ) -> DepartmentNode {
        let d = by_id[&id];
        DepartmentNode {
            id: d.id,
            parent_id: d.parent_id,
            name: d.name.clone(),
            sort_order: d.sort_order,
            manager_user_id: d.manager_user_id,
            member_count: direct.get(&id).copied().unwrap_or(0),
            total_member_count: total.get(&id).copied().unwrap_or(0),
            children: index
                .children_of(Some(id))
                .iter()
                .map(|c| build(index, by_id, direct, total, *c))
                .collect(),
        }
    }

    index
        .children_of(None)
        .iter()
        .map(|root| build(&index, &by_id, direct_counts, total_counts, *root))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dept(id: u128, parent: Option<u128>, name: &str, sort: i32) -> Department {
        Department {
            id: Uuid::from_u128(id),
            parent_id: parent.map(Uuid::from_u128),
            name: name.into(),
            sort_order: sort,
            manager_user_id: None,
            source: "manual".into(),
            status: "active".into(),
            created_at: 0,
            updated_at: 0,
        }
    }

    #[test]
    fn depth_height_and_subtree() {
        // root(1) → a(2) → a1(3)；root → b(4)
        let deps = vec![
            dept(1, None, "root", 0),
            dept(2, Some(1), "a", 0),
            dept(3, Some(2), "a1", 0),
            dept(4, Some(1), "b", 0),
        ];
        let idx = TreeIndex::new(&deps);
        assert_eq!(idx.depth(Uuid::from_u128(1)), Some(0));
        assert_eq!(idx.depth(Uuid::from_u128(3)), Some(2));
        assert_eq!(idx.height(Uuid::from_u128(1)), 3);
        assert_eq!(idx.height(Uuid::from_u128(2)), 2);
        assert_eq!(idx.height(Uuid::from_u128(3)), 1);
        let subtree = idx.subtree(Uuid::from_u128(2));
        assert_eq!(subtree.len(), 2);
        assert!(!subtree.contains(&Uuid::from_u128(1)));
        assert_eq!(
            idx.path_names(Uuid::from_u128(3)),
            vec!["root".to_string(), "a".into(), "a1".into()]
        );
    }

    #[test]
    fn member_counts_dedup_across_subtree() {
        let deps = vec![
            dept(1, None, "root", 0),
            dept(2, Some(1), "a", 0),
            dept(3, Some(1), "b", 0),
        ];
        // 用户 10 同时在 a / b；用户 11 只在 b
        let relations = vec![
            (Uuid::from_u128(10), Uuid::from_u128(2)),
            (Uuid::from_u128(10), Uuid::from_u128(3)),
            (Uuid::from_u128(11), Uuid::from_u128(3)),
        ];
        let (direct, total) = member_counts(&deps, &relations);
        assert_eq!(direct[&Uuid::from_u128(1)], 0);
        assert_eq!(direct[&Uuid::from_u128(2)], 1);
        assert_eq!(direct[&Uuid::from_u128(3)], 2);
        assert_eq!(total[&Uuid::from_u128(1)], 2, "合计人数按用户去重");
        assert_eq!(total[&Uuid::from_u128(2)], 1);
        assert_eq!(total[&Uuid::from_u128(3)], 2);
    }

    #[test]
    fn forest_sorted_by_sort_order_then_name() {
        let deps = vec![
            dept(1, None, "root", 0),
            dept(2, Some(1), "z", 10),
            dept(3, Some(1), "a", 10),
            dept(4, Some(1), "b", 1),
        ];
        let direct = HashMap::new();
        let total = HashMap::new();
        let forest = build_forest(&deps, &direct, &total);
        assert_eq!(forest.len(), 1);
        let names: Vec<&str> = forest[0].children.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, vec!["b", "a", "z"]);
    }

    #[test]
    fn sibling_name_case_insensitive() {
        let deps = vec![dept(1, None, "HR", 0)];
        let idx = TreeIndex::new(&deps);
        assert!(idx.has_sibling_name(None, "hr", None));
        assert!(!idx.has_sibling_name(None, "hr", Some(Uuid::from_u128(1))));
    }
}
