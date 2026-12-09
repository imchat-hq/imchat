// 部门树共享工具：扁平列表 → 树 / 路径索引（组织架构页与用户部门选择共用）。

import type { Department } from '../api';

export interface DeptNode extends Department {
  children: DeptNode[];
}

/** 按 parent_id 组装森林；同级按 sort_order、name 排序（孤儿节点视为根） */
export function buildDeptTree(list: Department[]): DeptNode[] {
  const nodes = new Map<string, DeptNode>();
  for (const d of list) nodes.set(d.id, { ...d, children: [] });
  const roots: DeptNode[] = [];
  for (const node of nodes.values()) {
    const parent = node.parent_id ? nodes.get(node.parent_id) : undefined;
    if (parent) parent.children.push(node);
    else roots.push(node);
  }
  const sort = (arr: DeptNode[]) => {
    arr.sort((a, b) => a.sort_order - b.sort_order || a.name.localeCompare(b.name, 'zh-Hans-CN'));
    arr.forEach((n) => sort(n.children));
  };
  sort(roots);
  return roots;
}

/** id → 完整路径（「技术部 / 后端组」） */
export function deptPathIndex(list: Department[]): Map<string, string> {
  const byId = new Map(list.map((d) => [d.id, d]));
  const paths = new Map<string, string>();
  const resolve = (id: string): string => {
    const cached = paths.get(id);
    if (cached !== undefined) return cached;
    const dept = byId.get(id);
    if (!dept) return '';
    const parent = dept.parent_id ? byId.get(dept.parent_id) : undefined;
    const path = parent ? `${resolve(parent.id)} / ${dept.name}` : dept.name;
    paths.set(id, path);
    return path;
  };
  list.forEach((d) => resolve(d.id));
  return paths;
}

/** 节点 key 集合（含全部子孙） */
export function collectDeptKeys(nodes: DeptNode[]): string[] {
  const keys: string[] = [];
  const walk = (list: DeptNode[]) => {
    for (const n of list) {
      keys.push(n.id);
      walk(n.children);
    }
  };
  walk(nodes);
  return keys;
}

/** 排除指定 id 及其子树（移动/合并的目标部门选择用） */
export function excludeDeptSubtree(nodes: DeptNode[], excludeIds: Set<string>): DeptNode[] {
  return nodes
    .filter((n) => !excludeIds.has(n.id))
    .map((n) => ({ ...n, children: excludeDeptSubtree(n.children, excludeIds) }));
}
