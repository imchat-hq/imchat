import { useEffect, useState } from 'react';
import { Link } from 'react-router-dom';
import {
  api,
  createModule,
  deleteModule,
  listRoles,
  reorderModules,
  updateModule,
  type ModuleView,
  type Role,
} from '../api';
import Modal from '../components/Modal';
import Icon, { MENU_ICON_NAMES } from '../components/Icons';

type ModalState = { kind: 'create' } | { kind: 'edit'; m: ModuleView } | null;

interface Draft {
  id: string;
  label: string;
  icon: string;
  route: string;
  description: string;
  enabled: boolean;
  ready: boolean;
  roles: string[];
}

const EMPTY: Draft = {
  id: '',
  label: '',
  icon: 'file',
  route: '',
  description: '',
  enabled: false,
  ready: false,
  roles: [],
};

/**
 * 菜单管理（数据驱动）：新增/编辑/删除菜单、拖拽排序、图标选择、
 * 启停开关。持久化到 data/modules.json，员工端导航即时生效，无需重启服务。
 * 可见范围由 RBAC 角色库决定（到「角色管理」调整）；此处只读展示授权角色。
 */
export default function ModulesPage() {
  const [modules, setModules] = useState<ModuleView[] | null>(null);
  const [roles, setRoles] = useState<Role[]>([]);
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [modal, setModal] = useState<ModalState>(null);
  const [draft, setDraft] = useState<Draft>(EMPTY);
  const [emojiInput, setEmojiInput] = useState('');
  // 拖拽排序状态：dragId = 被拖行；overId = 当前悬停的目标行
  const [dragId, setDragId] = useState<string | null>(null);
  const [overId, setOverId] = useState<string | null>(null);

  function reload() {
    Promise.all([
      api<{ modules: ModuleView[] }>('/api/v1/admin/modules'),
      listRoles().catch(() => ({ roles: [] as Role[] })),
    ])
      .then(([m, r]) => {
        setModules(m.modules);
        setRoles(r.roles);
      })
      .catch((e) => setError(e instanceof Error ? e.message : '加载失败'));
  }
  useEffect(reload, []);

  async function apply(p: Promise<{ modules: ModuleView[] }>, msg: string) {
    setError('');
    setNotice('');
    try {
      const v = await p;
      setModules(v.modules);
      setNotice(msg);
    } catch (e) {
      setError(e instanceof Error ? e.message : '保存失败');
    }
  }

  function toggleEnabled(m: ModuleView) {
    apply(updateModule(m.id, { enabled: !m.enabled }), m.enabled ? `已停用「${m.label}」` : `已启用「${m.label}」`);
  }

  /** 拖拽排序：把 srcId 移动到 targetId 的位置（立即持久化） */
  function reorderTo(srcId: string, targetId: string) {
    if (!modules || srcId === targetId) return;
    const ids = modules.map((m) => m.id);
    const from = ids.indexOf(srcId);
    const to = ids.indexOf(targetId);
    if (from < 0 || to < 0) return;
    ids.splice(to, 0, ...ids.splice(from, 1));
    apply(reorderModules(ids), '导航顺序已更新');
  }

  function onDragStart(e: React.DragEvent, id: string) {
    setDragId(id);
    e.dataTransfer.effectAllowed = 'move';
    // Firefox 要求 setData 才会触发拖拽
    e.dataTransfer.setData('text/plain', id);
  }

  function onDragOver(e: React.DragEvent, id: string) {
    if (!dragId) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = 'move';
    if (id !== overId) setOverId(id);
  }

  function onDrop(e: React.DragEvent, targetId: string) {
    e.preventDefault();
    const srcId = dragId ?? e.dataTransfer.getData('text/plain');
    setDragId(null);
    setOverId(null);
    if (srcId) reorderTo(srcId, targetId);
  }

  function onDragEnd() {
    setDragId(null);
    setOverId(null);
  }

  function openCreate() {
    setDraft(EMPTY);
    setEmojiInput('');
    setError('');
    setModal({ kind: 'create' });
  }

  function openEdit(m: ModuleView) {
    setDraft({
      id: m.id,
      label: m.label,
      icon: m.icon,
      route: m.route,
      description: m.description,
      enabled: m.enabled,
      ready: m.ready,
      roles: [...m.roles],
    });
    setEmojiInput('');
    setError('');
    setModal({ kind: 'edit', m });
  }

  function useEmoji() {
    const e = emojiInput.trim();
    if (!e) return;
    setDraft((d) => ({ ...d, icon: [...e][0] ?? e }));
    setEmojiInput('');
  }

  function submit() {
    const id = draft.id.trim();
    if (!/^[A-Za-z0-9_-]{1,32}$/.test(id)) {
      setError('菜单 ID 需 1~32 字符，仅限字母、数字、_ -');
      return;
    }
    const label = draft.label.trim();
    if (!label || [...label].length > 16) {
      setError('名称不能为空且不超过 16 字');
      return;
    }
    const route = draft.route.trim();
    if (!route.startsWith('/') || route === '/' || !/^\/[A-Za-z0-9_-]*$/.test(route)) {
      setError('路由需以 / 开头，仅限字母、数字、_ -');
      return;
    }
    if (modal?.kind === 'create') {
      apply(
        createModule({
          id,
          label,
          icon: draft.icon.trim(),
          route,
          description: draft.description.trim(),
          enabled: draft.enabled,
          roles: draft.roles,
        }),
        `已创建菜单「${label}」`,
      ).then(() => setModal(null));
    } else if (modal?.kind === 'edit') {
      apply(
        updateModule(modal.m.id, {
          label,
          icon: draft.icon.trim(),
          route,
          description: draft.description.trim(),
          enabled: draft.enabled,
          ready: draft.ready,
          roles: draft.roles,
        }),
        `菜单「${label}」已更新`,
      ).then(() => setModal(null));
    }
  }

  function remove(m: ModuleView) {
    if (!window.confirm(`确定删除菜单「${m.label}」？角色中对该菜单的引用将一并清理。`)) {
      return;
    }
    apply(deleteModule(m.id), `已删除菜单「${m.label}」`);
  }

  /** 授予该模块可见性的角色（all_menus 或 menu_ids 含该模块） */
  function grantingRoles(m: ModuleView): Role[] {
    return roles.filter((r) => r.all_menus || r.menu_ids.includes(m.id));
  }

  if (error && !modules) return <div className="page-error">{error}</div>;
  if (!modules) return <div className="page-center">加载中…</div>;

  return (
    <div>
      <h2 className="page-title">菜单管理</h2>
      <p className="page-desc">
        员工端导航完全数据驱动：可新增/编辑/删除菜单、调整顺序、选择图标，保存后员工端
        刷新即生效（无需重启服务）。「可见范围」由
        <Link to="/roles"> 角色管理</Link>
        中的菜单权限决定（RBAC）；拥有「全部菜单」权限的角色（如系统管理员）自动可见所有启用模块。
        新菜单默认「开发中」，员工端显示占位页；前端实现对应路由后可在编辑中勾选「已实现」。
      </p>
      {notice && <div className="form-notice">{notice}</div>}
      {error && !modal && <div className="form-error">{error}</div>}

      <div className="page-toolbar">
        <div className="cell-sub">共 {modules.length} 个菜单，顺序即员工端导航顺序（按住行拖拽可调整）</div>
        <button className="btn btn-primary" onClick={openCreate}>
          ＋ 新增菜单
        </button>
      </div>

      <div className="card">
        <table className="table modules-table">
          <thead>
            <tr>
              <th style={{ width: 64 }}>排序</th>
              <th style={{ width: 240 }}>菜单</th>
              <th style={{ width: 110 }}>ID</th>
              <th style={{ width: 130 }}>路由</th>
              <th style={{ width: 96 }}>状态</th>
              <th>可见范围（授权角色）</th>
              <th style={{ width: 120 }}>操作</th>
            </tr>
          </thead>
          <tbody>
            {modules.map((m, idx) => {
              const grants = grantingRoles(m);
              const dragging = dragId === m.id;
              const dropTarget = overId === m.id && dragId !== null && dragId !== m.id;
              return (
                <tr
                  key={m.id}
                  draggable
                  onDragStart={(e) => onDragStart(e, m.id)}
                  onDragOver={(e) => onDragOver(e, m.id)}
                  onDragLeave={() => {
                    if (overId === m.id) setOverId(null);
                  }}
                  onDrop={(e) => onDrop(e, m.id)}
                  onDragEnd={onDragEnd}
                  className={`${dragging ? 'drag-src' : ''}${dropTarget ? ' drop-target' : ''}`}
                >
                  <td>
                    <div className="drag-handle" title="按住拖动排序">
                      <span className="drag-grip">⠿</span>
                      <span className="cell-sub">{idx + 1}</span>
                    </div>
                  </td>
                  <td>
                    <div className="cell-title" style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                      <Icon name={m.icon} />
                      {m.label}
                      {!m.ready && <span className="tag tag-warn">开发中</span>}
                    </div>
                    {m.description && <div className="cell-sub">{m.description}</div>}
                  </td>
                  <td className="mono cell-sub">{m.id}</td>
                  <td className="mono cell-sub">{m.route}</td>
                  <td>
                    <button
                      className={`switch${m.enabled ? ' on' : ''}`}
                      onClick={() => toggleEnabled(m)}
                      title={m.enabled ? '点击停用' : '点击启用'}
                    >
                      <span className="switch-knob" />
                    </button>
                    <div className="cell-sub" style={{ marginTop: 6 }}>
                      {m.enabled ? '已启用' : '已停用'}
                    </div>
                  </td>
                  <td>
                    <div className="role-chips">
                      {grants.length === 0 && <span className="cell-sub">未授权任何角色</span>}
                      {grants.map((r) => (
                        <span
                          key={r.id}
                          className={`tag${r.all_menus ? ' tag-ok' : ''}`}
                          title={
                            r.all_menus
                              ? `${r.name}：全部菜单权限`
                              : `${r.name}（${r.id}）：菜单权限含此模块`
                          }
                        >
                          {r.name}
                          {r.all_menus && ' · 全部'}
                        </span>
                      ))}
                    </div>
                    {m.roles.length > 0 && (
                      <div className="cell-sub" style={{ marginTop: 6 }}>
                        配置级角色限制：{m.roles.join('、')}
                      </div>
                    )}
                  </td>
                  <td>
                    <div className="row-actions">
                      <button className="btn btn-ghost btn-sm" onClick={() => openEdit(m)}>
                        编辑
                      </button>
                      <button className="btn btn-ghost btn-sm" onClick={() => remove(m)}>
                        删除
                      </button>
                    </div>
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>

      {/* ==================== 新增/编辑菜单 ==================== */}
      {modal && draft && (
        <Modal
          title={modal.kind === 'create' ? '新增菜单' : `编辑菜单 · ${modal.m.id}`}
          onClose={() => setModal(null)}
          width={560}
          footer={
            <>
              <button className="btn btn-ghost" onClick={() => setModal(null)}>
                取消
              </button>
              <button className="btn btn-primary" onClick={submit}>
                {modal.kind === 'create' ? '创建' : '保存'}
              </button>
            </>
          }
        >
          {error && <div className="form-error">{error}</div>}
          <div className="form-grid" style={{ gridTemplateColumns: '1fr 1fr' }}>
            <label className="form-field">
              <span className="form-label">菜单 ID *</span>
              <input
                className="input"
                placeholder="如 crm（创建后不可改）"
                value={draft.id}
                disabled={modal.kind === 'edit'}
                onChange={(e) => setDraft({ ...draft, id: e.target.value })}
              />
            </label>
            <label className="form-field">
              <span className="form-label">名称 *（≤16 字）</span>
              <input
                className="input"
                placeholder="如 客户管理"
                value={draft.label}
                onChange={(e) => setDraft({ ...draft, label: e.target.value })}
              />
            </label>
            <label className="form-field">
              <span className="form-label">前端路由 *</span>
              <input
                className="input mono"
                placeholder="如 /crm"
                value={draft.route}
                onChange={(e) => setDraft({ ...draft, route: e.target.value })}
              />
            </label>
            <label className="form-field">
              <span className="form-label">描述</span>
              <input
                className="input"
                placeholder="菜单用途说明（可选）"
                value={draft.description}
                onChange={(e) => setDraft({ ...draft, description: e.target.value })}
              />
            </label>
          </div>

          <div className="form-field">
            <span className="form-label">图标（点选内置图标，或输入 emoji）</span>
            <div style={{ display: 'flex', gap: 12, alignItems: 'flex-start' }}>
              <span className="icon-preview" title="当前图标">
                <Icon name={draft.icon} size="lg" />
              </span>
              <div style={{ flex: 1, minWidth: 0 }}>
                <div className="icon-picker">
                  {MENU_ICON_NAMES.map((n) => (
                    <button
                      key={n}
                      type="button"
                      title={n}
                      className={`icon-opt${draft.icon === n ? ' on' : ''}`}
                      onClick={() => setDraft({ ...draft, icon: n })}
                    >
                      <Icon name={n} />
                    </button>
                  ))}
                </div>
                <div style={{ display: 'flex', gap: 6, marginTop: 6 }}>
                  <input
                    className="input input-sm"
                    placeholder="或输入 emoji，如 📊 🗓️ 🔧"
                    value={emojiInput}
                    onChange={(e) => setEmojiInput(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === 'Enter') {
                        e.preventDefault();
                        useEmoji();
                      }
                    }}
                  />
                  <button className="btn btn-ghost btn-sm" onClick={useEmoji}>
                    使用
                  </button>
                </div>
              </div>
            </div>
          </div>

          <div className="form-field">
            <span className="form-label">配置级角色限制（可选；留空 = 不受限，实际可见性由角色库菜单权限决定）</span>
            <div className="role-pick">
              {roles.map((r) => (
                <label key={r.id} className={`chip-pick${draft.roles.includes(r.id) ? ' on' : ''}`}>
                  <input
                    type="checkbox"
                    checked={draft.roles.includes(r.id)}
                    onChange={() =>
                      setDraft({
                        ...draft,
                        roles: draft.roles.includes(r.id)
                          ? draft.roles.filter((x) => x !== r.id)
                          : [...draft.roles, r.id],
                      })
                    }
                  />
                  {r.name}
                  <span className="chip-id mono">{r.id}</span>
                </label>
              ))}
              {roles.length === 0 && <span className="cell-sub">角色库为空</span>}
            </div>
          </div>

          <div style={{ display: 'flex', gap: 24 }}>
            <label className="chip-pick" style={{ alignSelf: 'flex-start' }}>
              <input
                type="checkbox"
                checked={draft.enabled}
                onChange={(e) => setDraft({ ...draft, enabled: e.target.checked })}
              />
              启用（在员工端导航显示）
            </label>
            {modal.kind === 'edit' && (
              <label className="chip-pick" style={{ alignSelf: 'flex-start' }}>
                <input
                  type="checkbox"
                  checked={draft.ready}
                  onChange={(e) => setDraft({ ...draft, ready: e.target.checked })}
                />
                已实现（去掉「开发中」标记）
              </label>
            )}
          </div>
        </Modal>
      )}
    </div>
  );
}