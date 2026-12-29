/**
 * 通讯录页（企业微信风格三栏）：
 *
 * - 左栏：搜索框 + 部门树 + 我的分组（同一滚动容器）
 *   · 组织架构：部门树（展开/收起、名称与人数），点击节点查看成员，
 *     默认直属，可切换「包含子部门」；树为空或加载失败时回退字母视图
 *   · 我的分组：个人可见的成员分组，支持新建 / 重命名 / 删除
 *   · 字母索引：按拼音首字母分组 + 右侧 A-Z 快速索引（点击滚动到分组）
 * - 搜索时统一按姓名 / 账号 / 部门（含 department_path）过滤
 * - 中栏：部门成员 / 全部同事 / 选中分组成员
 * - 右栏：选中的同事资料卡——公开字段（账号/部门/职务）始终可见；
 *   同事联系卡片经 GET /users/{id}/card 获取（手机号/生日掩码，座机/邮箱可见）；
 *   本人或 admin 经 GET /users/{id}/profile 获取完整资料（含未掩码隐私字段）。
 * - 单击选中看资料，双击（或卡片「发消息」）发起私聊：createDm → 跳转会话
 */
import { useEffect, useMemo, useRef, useState } from 'react';
import type { DragEvent, MouseEvent as ReactMouseEvent, ReactNode } from 'react';
import { useNavigate } from 'react-router-dom';
import { pinyin } from 'pinyin-pro';
import {
  getDepartmentMembers,
  getDepartmentTree,
  getProfile,
  getUserCard,
  listUsers,
} from '../api/users';
import type { DepartmentNode } from '../api/users';
import {
  createContactGroup,
  deleteContactGroup,
  getContactGroupMembers,
  listContactGroups,
  setContactGroupMembers,
  updateContactGroup,
} from '../api/contactGroups';
import type { ContactGroup } from '../api/contactGroups';
import { createDm, listConversations } from '../api/im';
import {
  CONTACTS_SECTION_ORDER_EVENT,
  CONTACTS_SECTION_ORDER_KEY,
  DEFAULT_CONTACTS_SECTION_ORDER,
  getPreferences,
  normalizeContactsSectionOrder,
  readLocalContactsSectionOrder,
  savePreference,
  writeLocalContactsSectionOrder,
} from '../api/preferences';
import type { ContactsSectionId } from '../api/preferences';
import { useAuth } from '../auth/AuthContext';
import Icon from '../components/Icons';
import { avColor } from '../components/Shell';
import { usePresence } from '../components/PresenceProvider';
import { presenceLabel } from '../api/presence';
import Avatar from '../components/Avatar';
import GroupAvatar from '../components/GroupAvatar';
import { Button, ContextMenu, copyText, Dialog, useContextMenu } from '../ui';
import type { ContextMenuItem } from '../ui';
import { useI18n, type MessageKey, type TranslateParams } from '../i18n';
import type { Conversation, ProfileView, UserSummary } from '../types';

type Translate = (key: MessageKey, params?: TranslateParams) => string;

const INDEX_LETTERS = [...'ABCDEFGHIJKLMNOPQRSTUVWXYZ', '#'];
const DEPT_MEMBER_LIMIT = 200;

/** 姓名首字母分组键：中文取拼音首字母，英文取字母，数字/符号归 # */
function initialOf(name: string): string {
  const ch = (name || '').trim().charAt(0);
  if (!ch) return '#';
  if (/[a-zA-Z]/.test(ch)) return ch.toUpperCase();
  if (ch >= '0' && ch <= '9') return '#';
  try {
    const first = pinyin(ch, { pattern: 'first', toneType: 'none' });
    const c = first.charAt(0).toUpperCase();
    return c >= 'A' && c <= 'Z' ? c : '#';
  } catch {
    return '#';
  }
}

function genderLabel(g: string, t: Translate): string {
  return g === 'male'
    ? t('contacts.gender.male')
    : g === 'female'
      ? t('contacts.gender.female')
      : t('shell.notSet');
}

/** 资料卡部门展示：优先完整路径，路径层级以 " / " 分隔 */
function departmentLabel(u: UserSummary): string {
  const raw = (u.department_path || u.department || '').trim();
  if (!raw) return '';
  return raw
    .split('/')
    .map((s) => s.trim())
    .filter(Boolean)
    .join(' / ');
}

/** 群聊名称：空标题回退为「未命名群聊」 */
function convTitle(c: Conversation, t: Translate): string {
  return (c.title || '').trim() || t('contacts.unnamedGroup');
}

/** 时间戳 → YYYY-MM-DD */
function convDate(ts: number): string {
  const d = new Date(ts);
  if (Number.isNaN(d.getTime())) return '';
  const m = String(d.getMonth() + 1).padStart(2, '0');
  const day = String(d.getDate()).padStart(2, '0');
  return `${d.getFullYear()}-${m}-${day}`;
}

type ContactsView = 'org' | 'alpha';

type DetailState = 'idle' | 'loading' | 'ok' | 'card' | 'forbidden';

/** 部门树节点行（递归渲染，展开态由父级 Set 维护） */
function DepartmentTree({
  nodes,
  depth,
  expanded,
  selectedId,
  onToggle,
  onSelect,
}: {
  nodes: DepartmentNode[];
  depth: number;
  expanded: Set<string>;
  selectedId: string | null;
  onToggle: (id: string) => void;
  onSelect: (node: DepartmentNode) => void;
}) {
  const { t } = useI18n();
  return (
    <>
      {nodes.map((node) => {
        const children = node.children ?? [];
        const hasChildren = children.length > 0;
        const isOpen = expanded.has(node.id);
        return (
          <div key={node.id}>
            <div
              className={`ct-dept-row${selectedId === node.id ? ' on' : ''}`}
              style={{ paddingLeft: 10 + depth * 14 + (hasChildren ? 0 : 22) }}
              title={t('contacts.deptCountTooltip', {
                direct: node.member_count,
                total: node.total_member_count,
              })}
              onClick={() => onSelect(node)}
            >
              {hasChildren && (
                <button
                  type="button"
                  className="ct-dept-toggle"
                  aria-label={isOpen ? t('contacts.deptCollapse') : t('contacts.deptExpand')}
                  aria-expanded={isOpen}
                  onClick={(e) => {
                    e.stopPropagation();
                    onToggle(node.id);
                  }}
                >
                  <Icon name={isOpen ? 'chevron-down' : 'chevron-right'} size="xs" />
                </button>
              )}
              <Icon name="building" size="sm" className="ct-dept-icon" />
              <span className="ct-dept-name">{node.name}</span>
              <span className="ct-dept-count">{node.total_member_count}</span>
            </div>
            {hasChildren && isOpen && (
              <DepartmentTree
                nodes={children}
                depth={depth + 1}
                expanded={expanded}
                selectedId={selectedId}
                onToggle={onToggle}
                onSelect={onSelect}
              />
            )}
          </div>
        );
      })}
    </>
  );
}

export default function ContactsPage() {
  const { me } = useAuth();
  const { t } = useI18n();
  const navigate = useNavigate();
  const { statuses, isOnline } = usePresence();
  const [users, setUsers] = useState<UserSummary[]>([]);
  const [query, setQuery] = useState('');
  const [notice, setNotice] = useState<string | null>(null);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [selected, setSelected] = useState<UserSummary | null>(null);
  const [profile, setProfile] = useState<ProfileView | null>(null);
  const [detailState, setDetailState] = useState<DetailState>('idle');

  // 组织架构视图
  const [view, setView] = useState<ContactsView>('org');
  const [tree, setTree] = useState<DepartmentNode[]>([]);
  const [treeLoading, setTreeLoading] = useState(true);
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const [selectedDept, setSelectedDept] = useState<DepartmentNode | null>(null);
  const [recursive, setRecursive] = useState(false);
  const [deptMembers, setDeptMembers] = useState<UserSummary[]>([]);
  const [deptMembersTotal, setDeptMembersTotal] = useState(0);
  const [deptMembersLoading, setDeptMembersLoading] = useState(false);
  const [deptMembersLoadingMore, setDeptMembersLoadingMore] = useState(false);
  // 已加载成员 + 加载中标记的同步副本（滚动事件里避免闭包取到旧值）
  const deptMembersRef = useRef<UserSummary[]>([]);
  const deptLoadingMoreRef = useRef(false);
  // 部门请求序号：切换部门/递归后自增，用于丢弃过期的加载更多响应
  const deptReqSeq = useRef(0);

  // 我的分组（仅本人可见）
  const [contactGroups, setContactGroups] = useState<ContactGroup[]>([]);
  const [groupsLoading, setGroupsLoading] = useState(true);
  const [groupsError, setGroupsError] = useState(false);
  const [selectedGroup, setSelectedGroup] = useState<ContactGroup | null>(null);
  const [groupMembers, setGroupMembers] = useState<UserSummary[]>([]);
  const [groupMembersTotal, setGroupMembersTotal] = useState(0);
  const [groupMembersLoading, setGroupMembersLoading] = useState(false);
  const [groupMemberBusy, setGroupMemberBusy] = useState(false);
  const [groupFormOpen, setGroupFormOpen] = useState<'create' | 'rename' | null>(null);
  const [groupFormTarget, setGroupFormTarget] = useState<ContactGroup | null>(null);
  const [groupFormName, setGroupFormName] = useState('');
  const [groupFormErr, setGroupFormErr] = useState('');
  const [groupSaving, setGroupSaving] = useState(false);
  const [deleteTarget, setDeleteTarget] = useState<ContactGroup | null>(null);
  const [deleting, setDeleting] = useState(false);
  const [memberModalOpen, setMemberModalOpen] = useState(false);
  const [memberOptions, setMemberOptions] = useState<UserSummary[]>([]);
  const [memberSel, setMemberSel] = useState<Set<string>>(new Set());
  const [memberQuery, setMemberQuery] = useState('');
  const [memberErr, setMemberErr] = useState('');
  const [memberLoading, setMemberLoading] = useState(false);
  const [memberSaving, setMemberSaving] = useState(false);
  const [toast, setToast] = useState<string | null>(null);
  /** 联系人 / 资料卡右键菜单（只挂具体元素，不拦截全局 contextmenu） */
  const { menu, openMenu, closeMenu } = useContextMenu();

  // 群聊（我所在的群会话，仅前端读取）
  const [groupChats, setGroupChats] = useState<Conversation[]>([]);
  const [groupChatsLoading, setGroupChatsLoading] = useState(true);
  const [groupChatsError, setGroupChatsError] = useState(false);
  const [selectedChat, setSelectedChat] = useState<Conversation | null>(null);

  // 左栏区块顺序（组织架构 / 我的分组 / 群聊），按用户持久化
  const [sectionOrder, setSectionOrder] = useState<ContactsSectionId[]>(
    () =>
      (me?.user_id && readLocalContactsSectionOrder(me.user_id)) ||
      DEFAULT_CONTACTS_SECTION_ORDER,
  );
  const [dragSectionId, setDragSectionId] = useState<ContactsSectionId | null>(null);
  const [dropTargetId, setDropTargetId] = useState<ContactsSectionId | null>(null);
  /** 拖拽开始前的顺序，保存失败时用于回滚 */
  const orderBeforeDrag = useRef<ContactsSectionId[] | null>(null);

  const isAdmin = useMemo(() => (me?.roles ?? []).includes('admin'), [me]);

  useEffect(() => {
    let alive = true;
    listUsers()
      .then((us) => {
        if (alive) setUsers(us);
      })
      .catch((e) => {
        if (alive) setNotice(e instanceof Error ? e.message : t('contacts.loadFailed'));
      });
    let last = 0;
    const syncUsers = () => {
      if (document.visibilityState === 'hidden') return;
      const now = Date.now();
      if (now - last < 5000) return;
      last = now;
      void listUsers()
        .then((us) => {
          if (alive) setUsers(us);
        })
        .catch(() => {});
    };
    window.addEventListener('focus', syncUsers);
    document.addEventListener('visibilitychange', syncUsers);
    return () => {
      alive = false;
      window.removeEventListener('focus', syncUsers);
      document.removeEventListener('visibilitychange', syncUsers);
    };
  }, []);

  // 部门树：为空或加载失败时自动回退字母视图，不阻塞通讯录使用
  useEffect(() => {
    let alive = true;
    getDepartmentTree()
      .then((res) => {
        if (!alive) return;
        const nodes = res?.nodes ?? [];
        setTree(nodes);
        setExpanded(new Set());
        // 默认选中第一个部门，中栏直接展示成员（企业微信/钉钉式）
        if (nodes.length > 0) setSelectedDept((cur) => cur ?? nodes[0]);
        if (nodes.length === 0) {
          setView('alpha');
          setNotice(t('contacts.orgEmptySwitched'));
        }
      })
      .catch(() => {
        if (!alive) return;
        setTree([]);
        setView('alpha');
        setNotice(t('contacts.orgLoadFailedSwitched'));
      })
      .finally(() => {
        if (alive) setTreeLoading(false);
      });
    return () => {
      alive = false;
    };
  }, []);

  // 选中部门 / 切换「包含子部门」时拉取成员首页（之后滚动加载更多）
  useEffect(() => {
    const seq = ++deptReqSeq.current;
    if (!selectedDept) {
      deptMembersRef.current = [];
      setDeptMembers([]);
      setDeptMembersTotal(0);
      return;
    }
    let alive = true;
    deptMembersRef.current = [];
    setDeptMembers([]);
    setDeptMembersTotal(0);
    setDeptMembersLoading(true);
    getDepartmentMembers(selectedDept.id, { recursive, limit: DEPT_MEMBER_LIMIT, offset: 0 })
      .then((res) => {
        if (!alive || seq !== deptReqSeq.current) return;
        const users = res?.users ?? [];
        deptMembersRef.current = users;
        setDeptMembers(users);
        setDeptMembersTotal(res?.total ?? 0);
      })
      .catch(() => {
        if (!alive) return;
        deptMembersRef.current = [];
        setDeptMembers([]);
        setDeptMembersTotal(0);
        setNotice(t('contacts.deptMembersLoadFailed'));
      })
      .finally(() => {
        if (alive) setDeptMembersLoading(false);
      });
    return () => {
      alive = false;
    };
  }, [selectedDept, recursive]);

  /** 滚动到底部时追加下一页部门成员（按 offset 分页，去重合并） */
  function loadMoreDeptMembers() {
    if (!selectedDept || deptLoadingMoreRef.current) return;
    const loaded = deptMembersRef.current;
    if (loaded.length >= deptMembersTotal) return;
    deptLoadingMoreRef.current = true;
    setDeptMembersLoadingMore(true);
    const seq = deptReqSeq.current;
    getDepartmentMembers(selectedDept.id, {
      recursive,
      limit: DEPT_MEMBER_LIMIT,
      offset: loaded.length,
    })
      .then((res) => {
        // 期间切换了部门/递归则丢弃结果
        if (seq !== deptReqSeq.current) return;
        const next = res?.users ?? [];
        const seen = new Set(deptMembersRef.current.map((u) => u.id));
        const merged = [...deptMembersRef.current, ...next.filter((u) => !seen.has(u.id))];
        deptMembersRef.current = merged;
        setDeptMembers(merged);
        setDeptMembersTotal(res?.total ?? deptMembersTotal);
      })
      .catch(() => setNotice(t('contacts.deptMembersLoadFailed')))
      .finally(() => {
        deptLoadingMoreRef.current = false;
        setDeptMembersLoadingMore(false);
      });
  }

  // 我的分组列表（后端未就绪时保持空态，不阻塞通讯录）
  useEffect(() => {
    let alive = true;
    listContactGroups()
      .then((res) => {
        if (!alive) return;
        setContactGroups(res?.groups ?? []);
        setGroupsError(false);
      })
      .catch(() => {
        if (alive) {
          setContactGroups([]);
          setGroupsError(true);
        }
      })
      .finally(() => {
        if (alive) setGroupsLoading(false);
      });
    return () => {
      alive = false;
    };
  }, []);

  // 群聊列表：失败时仅提示，不影响部门与个人分组
  useEffect(() => {
    let alive = true;
    listConversations()
      .then((list) => {
        if (!alive) return;
        setGroupChats((list ?? []).filter((c) => c.kind === 'group'));
        setGroupChatsError(false);
      })
      .catch(() => {
        if (alive) {
          setGroupChats([]);
          setGroupChatsError(true);
        }
      })
      .finally(() => {
        if (alive) setGroupChatsLoading(false);
      });
    return () => {
      alive = false;
    };
  }, []);

  // 左栏区块顺序：先用 localStorage 即时渲染，再用服务端偏好覆盖
  useEffect(() => {
    const uid = me?.user_id;
    if (!uid) return;
    let alive = true;
    const local = readLocalContactsSectionOrder(uid);
    if (local) setSectionOrder(local);
    getPreferences([CONTACTS_SECTION_ORDER_KEY])
      .then((values) => {
        if (!alive) return;
        if (values[CONTACTS_SECTION_ORDER_KEY] === undefined) return;
        const remote = normalizeContactsSectionOrder(values[CONTACTS_SECTION_ORDER_KEY]);
        setSectionOrder(remote);
        writeLocalContactsSectionOrder(uid, remote);
      })
      .catch(() => {
        /* 读取失败时保留本地/默认顺序 */
      });
    return () => {
      alive = false;
    };
  }, [me?.user_id]);

  // 个人中心「恢复默认」等其它入口修改顺序后即时同步
  useEffect(() => {
    const onOrderChange = (event: Event) => {
      const detail = (event as CustomEvent<unknown>).detail;
      setSectionOrder(normalizeContactsSectionOrder(detail));
    };
    window.addEventListener(CONTACTS_SECTION_ORDER_EVENT, onOrderChange);
    return () => window.removeEventListener(CONTACTS_SECTION_ORDER_EVENT, onOrderChange);
  }, []);

  // 搜索时退出群聊视图，保持原有搜索结果交互
  useEffect(() => {
    if (query.trim()) setSelectedChat((cur) => (cur ? null : cur));
  }, [query]);

  // 选中分组 → 拉取分组成员
  const selectedGroupId = selectedGroup?.id ?? null;
  useEffect(() => {
    if (!selectedGroupId) {
      setGroupMembers([]);
      setGroupMembersTotal(0);
      setGroupMembersLoading(false);
      return;
    }
    let alive = true;
    setGroupMembersLoading(true);
    getContactGroupMembers(selectedGroupId)
      .then((res) => {
        if (!alive) return;
        setGroupMembers(res?.users ?? []);
        setGroupMembersTotal(res?.total ?? 0);
      })
      .catch(() => {
        if (!alive) return;
        setGroupMembers([]);
        setGroupMembersTotal(0);
        setNotice(t('contacts.groupMembersLoadFailed'));
      })
      .finally(() => {
        if (alive) setGroupMembersLoading(false);
      });
    return () => {
      alive = false;
    };
  }, [selectedGroupId]);

  useEffect(() => {
    if (!toast) return;
    const t = window.setTimeout(() => setToast(null), 4000);
    return () => window.clearTimeout(t);
  }, [toast]);

  useEffect(() => {
    if (!notice) return;
    const t = window.setTimeout(() => setNotice(null), 6000);
    return () => window.clearTimeout(t);
  }, [notice]);

  // 选中变更 → 拉取完整资料（仅 admin/本人有权；普通用户停留在公开字段）
  useEffect(() => {
    if (!selected) {
      setProfile(null);
      setDetailState('idle');
      return;
    }
    if (!isAdmin && selected.id !== me?.user_id) {
      // 同事可见联系卡片：手机号/生日由服务端掩码，座机/邮箱保留
      let alive = true;
      setDetailState('loading');
      getUserCard(selected.id)
        .then((p) => {
          if (!alive) return;
          setProfile(p);
          setDetailState('card');
        })
        .catch(() => {
          if (!alive) return;
          setProfile(null);
          setDetailState('forbidden');
        });
      return () => {
        alive = false;
      };
    }
    let alive = true;
    setDetailState('loading');
    getProfile(selected.id)
      .then((p) => {
        if (!alive) return;
        setProfile(p);
        setDetailState('ok');
      })
      .catch(() => {
        if (!alive) return;
        setProfile(null);
        setDetailState('forbidden');
      });
    return () => {
      alive = false;
    };
  }, [selected, isAdmin, me?.user_id]);

  /** 搜索过滤（排除自己）+ 拼音首字母分组 */
  const groups = useMemo(() => {
    const q = query.trim().toLowerCase();
    const list = users.filter((u) => {
      if (u.id === me?.user_id) return false;
      if (!q) return true;
      const dept = `${u.department || ''} ${u.department_path || ''}`.toLowerCase();
      return (
        u.username.toLowerCase().includes(q) ||
        u.display_name.toLowerCase().includes(q) ||
        dept.includes(q) ||
        u.title.toLowerCase().includes(q)
      );
    });
    const collator = new Intl.Collator('zh-CN', { sensitivity: 'base' });
    const map = new Map<string, UserSummary[]>();
    for (const u of list) {
      const l = initialOf(u.display_name);
      const arr = map.get(l);
      if (arr) arr.push(u);
      else map.set(l, [u]);
    }
    return [...map.entries()]
      .map(([letter, arr]) => [
        letter,
        [...arr].sort((a, b) => collator.compare(a.display_name, b.display_name)),
      ] as const)
      .sort((a, b) =>
        a[0] === '#' ? 1 : b[0] === '#' ? -1 : a[0].localeCompare(b[0]),
      );
  }, [users, query, me]);

  const presentLetters = useMemo(
    () => new Set(groups.map(([l]) => l)),
    [groups],
  );

  const userMap = useMemo(() => new Map(users.map((u) => [u.id, u])), [users]);
  const groupAvatarMembers = (members: string[]) =>
    members.map((id) => {
      const u = userMap.get(id);
      return u
        ? {
            id,
            name: u.display_name,
            avatar: u.avatar,
            color: u.avatar_color || avColor(u.username),
          }
        : { id, name: '?', avatar: '', color: avColor(id) };
    });
  // 群成员：按 UUID 映射到用户，未知用户跳过
  const chatMembers = useMemo(() => {
    if (!selectedChat) return [] as UserSummary[];
    return selectedChat.members
      .map((id) => userMap.get(id))
      .filter((u): u is UserSummary => Boolean(u));
  }, [selectedChat, userMap]);
  // 群聊列表：按搜索词过滤群名
  const visibleChats = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return groupChats;
    return groupChats.filter((c) => (c.title || '').toLowerCase().includes(q));
  }, [groupChats, query]);

  const searching = query.trim().length > 0;
  const groupView = selectedGroup !== null;
  const chatView = selectedChat !== null;
  const searchTotal = groups.reduce((n, [, list]) => n + list.length, 0);
  const middleTitle = searching
    ? t('contacts.searchResults')
    : selectedChat
      ? convTitle(selectedChat, t)
      : selectedGroup
        ? selectedGroup.name
        : view === 'alpha'
          ? t('contacts.allColleagues')
          : selectedDept?.name ?? t('nav.contacts');
  const middleCount = searching
    ? t('contacts.peopleCount', { count: searchTotal })
    : selectedChat
      ? t('contacts.peopleCount', { count: selectedChat.members.length })
      : selectedGroup
        ? t('contacts.peopleCount', { count: groupMembersTotal })
        : view === 'alpha'
          ? t('contacts.peopleCount', { count: searchTotal })
          : selectedDept
            ? t('contacts.peopleCount', { count: deptMembersTotal })
            : '';
  const selectedDeptText = selected ? departmentLabel(selected) : '';
  const visibleDeptMembers = useMemo(
    () => deptMembers.filter((u) => u.id !== me?.user_id),
    [deptMembers, me?.user_id],
  );
  const memberFiltered = useMemo(() => {
    const q = memberQuery.trim().toLowerCase();
    if (!q) return memberOptions;
    return memberOptions.filter((u) => {
      const dept = `${u.department || ''} ${u.department_path || ''}`.toLowerCase();
      return (
        u.username.toLowerCase().includes(q) ||
        u.display_name.toLowerCase().includes(q) ||
        dept.includes(q) ||
        u.title.toLowerCase().includes(q)
      );
    });
  }, [memberOptions, memberQuery]);

  const scrollToGroup = (letter: string) => {
    document
      .getElementById(`ct-g-${letter}`)
      ?.scrollIntoView({ behavior: 'smooth', block: 'start' });
  };

  const toggleDept = (id: string) => {
    setExpanded((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const showToast = (msg: string) => setToast(msg);

  /** 保存区块顺序：先写 localStorage，PUT 失败回滚并提示 */
  const persistSectionOrder = async (
    next: ContactsSectionId[],
    previous: ContactsSectionId[],
  ) => {
    const uid = me?.user_id;
    if (uid) writeLocalContactsSectionOrder(uid, next);
    if (!uid) return;
    try {
      await savePreference(CONTACTS_SECTION_ORDER_KEY, next);
    } catch {
      setSectionOrder(previous);
      writeLocalContactsSectionOrder(uid, previous);
      showToast(t('contacts.sectionOrderSaveFailed'));
    }
  };

  const endSectionDrag = () => {
    setDragSectionId(null);
    setDropTargetId(null);
    orderBeforeDrag.current = null;
  };

  const startSectionDrag = (e: DragEvent<HTMLElement>, id: ContactsSectionId) => {
    orderBeforeDrag.current = sectionOrder;
    setDragSectionId(id);
    setDropTargetId(null);
    e.dataTransfer.effectAllowed = 'move';
    e.dataTransfer.setData('text/plain', id);
  };

  const dropSection = (e: DragEvent<HTMLElement>, targetId: ContactsSectionId) => {
    e.preventDefault();
    const fromId = dragSectionId;
    const previous = orderBeforeDrag.current ?? sectionOrder;
    endSectionDrag();
    if (!fromId || fromId === targetId) return;
    const fromIndex = sectionOrder.indexOf(fromId);
    const toIndex = sectionOrder.indexOf(targetId);
    if (fromIndex < 0 || toIndex < 0) return;
    const next = sectionOrder.filter((id) => id !== fromId);
    // 向下拖放插到目标之后，向上拖放插到目标之前
    const insertAt = next.indexOf(targetId) + (fromIndex < toIndex ? 1 : 0);
    next.splice(insertAt, 0, fromId);
    if (next.every((id, i) => id === sectionOrder[i])) return;
    setSectionOrder(next);
    void persistSectionOrder(next, previous);
  };

  /** 区块容器：仅 header 可拖动，拖动经过其它区块时整块高亮 */
  const renderSection = (
    id: ContactsSectionId,
    title: string,
    tools: ReactNode,
    body: ReactNode,
  ) => (
    <section
      key={id}
      className={[
        'ct-section',
        dragSectionId === id ? 'dragging' : '',
        dragSectionId && dragSectionId !== id && dropTargetId === id ? 'drop-target' : '',
      ]
        .filter(Boolean)
        .join(' ')}
      onDragOver={(e) => {
        if (!dragSectionId) return;
        if (dragSectionId === id) {
          // 回到被拖区块本身时取消其它区块的插入高亮
          if (dropTargetId !== null) setDropTargetId(null);
          return;
        }
        e.preventDefault();
        e.dataTransfer.dropEffect = 'move';
        if (dropTargetId !== id) setDropTargetId(id);
      }}
      onDragLeave={(e) => {
        if (e.currentTarget.contains(e.relatedTarget as Node | null)) return;
        setDropTargetId((cur) => (cur === id ? null : cur));
      }}
      onDrop={(e) => dropSection(e, id)}
    >
      <div
        className="ct-section-head"
        draggable
        title={t('contacts.dragSectionHint')}
        onDragStart={(e) => startSectionDrag(e, id)}
        onDragEnd={endSectionDrag}
      >
        <span className="ct-section-title">{title}</span>
        <span className="ct-section-tools">
          {tools}
          <Icon name="grip" size="sm" className="ct-drag-handle" />
        </span>
      </div>
      {body}
    </section>
  );


  /** 重新拉取分组列表，并同步已选中分组（被删除时自动退出分组视图） */
  const refreshGroups = async () => {
    try {
      const res = await listContactGroups();
      const list = res?.groups ?? [];
      setContactGroups(list);
      setGroupsError(false);
      setSelectedGroup((cur) => (cur ? list.find((g) => g.id === cur.id) ?? null : null));
      return list;
    } catch {
      return null;
    }
  };

  const selectGroup = (g: ContactGroup) => {
    setSelectedChat(null);
    setSelectedGroup(g);
    setView('org');
    setQuery('');
    setGroupMembers([]);
    setGroupMembersTotal(g.member_count ?? 0);
  };

  /** 选中群聊：清空部门 / 个人分组 / 人员的选中态 */
  const selectChat = (c: Conversation) => {
    setSelectedChat(c);
    setSelectedDept(null);
    setSelectedGroup(null);
    setSelected(null);
    setView('org');
    setQuery('');
  };

  const openCreateGroup = () => {
    setGroupFormTarget(null);
    setGroupFormName('');
    setGroupFormErr('');
    setGroupFormOpen('create');
  };

  const openRenameGroup = (g: ContactGroup) => {
    setGroupFormTarget(g);
    setGroupFormName(g.name);
    setGroupFormErr('');
    setGroupFormOpen('rename');
  };

  const closeGroupForm = () => {
    if (groupSaving) return;
    setGroupFormOpen(null);
    setGroupFormTarget(null);
    setGroupFormErr('');
  };

  const submitGroupForm = async () => {
    if (!groupFormOpen || groupSaving) return;
    const name = groupFormName.trim();
    if (!name) {
      setGroupFormErr(t('contacts.groupNameRequired'));
      return;
    }
    if ([...name].length > 20) {
      setGroupFormErr(t('contacts.groupNameTooLong'));
      return;
    }
    setGroupSaving(true);
    setGroupFormErr('');
    try {
      if (groupFormOpen === 'rename' && groupFormTarget) {
        const updated = await updateContactGroup(groupFormTarget.id, { name });
        setContactGroups((prev) =>
          prev.map((g) => (g.id === updated.id ? { ...g, ...updated } : g)),
        );
        setSelectedGroup((cur) => (cur && cur.id === updated.id ? { ...cur, ...updated } : cur));
      } else {
        await createContactGroup(name);
        await refreshGroups();
      }
      setGroupFormOpen(null);
      setGroupFormTarget(null);
    } catch (e) {
      const errMsg = e instanceof Error ? e.message : t('contacts.groupSaveFailed');
      setGroupFormErr(errMsg);
      showToast(errMsg);
    } finally {
      setGroupSaving(false);
    }
  };

  const confirmDeleteGroup = async () => {
    if (!deleteTarget || deleting) return;
    setDeleting(true);
    try {
      await deleteContactGroup(deleteTarget.id);
      setContactGroups((prev) => prev.filter((g) => g.id !== deleteTarget.id));
      setSelectedGroup((cur) => (cur?.id === deleteTarget.id ? null : cur));
      setDeleteTarget(null);
      void refreshGroups();
    } catch (e) {
      showToast(e instanceof Error ? e.message : t('contacts.deleteGroupFailed'));
    } finally {
      setDeleting(false);
    }
  };

  const openMemberModal = async () => {
    if (!selectedGroup) return;
    setMemberModalOpen(true);
    setMemberQuery('');
    setMemberErr('');
    setMemberOptions(users);
    setMemberSel(new Set(groupMembers.map((u) => u.id)));
    setMemberLoading(true);
    try {
      const [members, all] = await Promise.all([
        getContactGroupMembers(selectedGroup.id),
        users.length > 0
          ? Promise.resolve(users)
          : listUsers().catch(() => [] as UserSummary[]),
      ]);
      setMemberSel(new Set((members?.users ?? []).map((u) => u.id)));
      if (all.length > 0) {
        setMemberOptions(all);
        if (users.length === 0) setUsers(all);
      }
    } catch (e) {
      const errMsg = e instanceof Error ? e.message : t('contacts.membersLoadFailed');
      setMemberErr(errMsg);
      showToast(errMsg);
    } finally {
      setMemberLoading(false);
    }
  };

  const toggleMember = (id: string) => {
    setMemberSel((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const saveGroupMembers = async () => {
    if (!selectedGroup || memberSaving || memberLoading) return;
    setMemberSaving(true);
    setMemberErr('');
    try {
      await setContactGroupMembers(selectedGroup.id, [...memberSel]);
      setGroupMembers(memberOptions.filter((u) => memberSel.has(u.id)));
      setGroupMembersTotal(memberSel.size);
      setMemberModalOpen(false);
      setMemberQuery('');
      void refreshGroups();
    } catch (e) {
      const errMsg = e instanceof Error ? e.message : t('contacts.membersSaveFailed');
      setMemberErr(errMsg);
      showToast(errMsg);
    } finally {
      setMemberSaving(false);
    }
  };

  const removeGroupMember = async (u: UserSummary) => {
    if (!selectedGroup || groupMemberBusy) return;
    const ids = groupMembers.filter((m) => m.id !== u.id).map((m) => m.id);
    setGroupMemberBusy(true);
    try {
      await setContactGroupMembers(selectedGroup.id, ids);
      setGroupMembers((prev) => prev.filter((m) => m.id !== u.id));
      setGroupMembersTotal((prev) => Math.max(0, prev - 1));
      void refreshGroups();
    } catch (e) {
      showToast(e instanceof Error ? e.message : t('contacts.memberRemoveFailed'));
    } finally {
      setGroupMemberBusy(false);
    }
  };

  /** 发起私聊 → 创建/复用会话 → 跳转聊天页并打开 */
  const startDm = async (peer: UserSummary) => {
    if (peer.id === me?.user_id) {
      setNotice(t('contacts.cannotMessageSelf'));
      return;
    }
    setBusyId(peer.id);
    try {
      const conv = await createDm(peer.id);
      navigate(`/chat?conv=${conv.id}`);
    } catch (e) {
      setNotice(e instanceof Error ? e.message : t('contacts.createConversationFailed'));
    } finally {
      setBusyId(null);
    }
  };

  /**
   * 联系人右键菜单：发消息复用双击私聊的 startDm，复制粘贴现有账号 / 邮箱字段，
   * 不新增后端调用；邮箱只在资料卡已加载出该同事的资料时出现。
   */
  const openUserMenu = (event: ReactMouseEvent, u: UserSummary) => {
    const self = u.id === me?.user_id;
    const email = selected?.id === u.id ? profile?.email : undefined;
    const items: ContextMenuItem[] = [
      {
        id: 'dm',
        label: t('contacts.sendMessage'),
        disabled: self || busyId === u.id,
        onSelect: () => void startDm(u),
      },
      {
        id: 'copy-username',
        label: t('contacts.copyAccount'),
        onSelect: () =>
          void copyText(u.username).then((ok) =>
            showToast(ok ? t('contacts.accountCopied') : t('contacts.copyFailed')),
          ),
      },
    ];
    if (email) {
      items.push({
        id: 'copy-email',
        label: t('contacts.copyEmail'),
        onSelect: () =>
          void copyText(email).then((ok) =>
            showToast(ok ? t('contacts.emailCopied') : t('contacts.copyFailed')),
          ),
      });
    }
    openMenu(event, items);
  };

  /** 成员行：字母视图、部门成员与分组成员共用（头像/在线状态/选中/双击私聊） */
  const renderUserRow = (
    u: UserSummary,
    opts?: { showDept?: boolean; onRemove?: () => void },
  ) => {
    const sub = u.title || (opts?.showDept ? departmentLabel(u) : '');
    return (
      <div
        key={u.id}
        className={`ct-row${selected?.id === u.id ? ' on' : ''}`}
        title={t('contacts.doubleClickToChat')}
        onClick={() => setSelected(u)}
        onDoubleClick={() => startDm(u)}
        onContextMenu={(e) => openUserMenu(e, u)}
      >
        <Avatar
          name={u.display_name}
          avatar={u.avatar || ''}
          color={u.avatar_color || avColor(u.username)}
          size={38}
          className="ct-av"
          status={statuses[u.id] ?? 'offline'}
        />
        <div className="ct-row-text">
          <span className="ct-row-name">{u.display_name}</span>
          {sub && <span className="ct-row-sub">{sub}</span>}
        </div>
        {opts?.onRemove && (
          <button
            type="button"
            className="ct-row-remove"
            title={t('contacts.removeFromGroup')}
            disabled={groupMemberBusy}
            onClick={(e) => {
              e.stopPropagation();
              opts.onRemove?.();
            }}
            onDoubleClick={(e) => e.stopPropagation()}
          >
            {t('ui.remove')}
          </button>
        )}
      </div>
    );
  };

  const groupList = groups.map(([letter, list]) => (
    <div key={letter}>
      <div className="ct-group-head" id={`ct-g-${letter}`}>
        {letter}
      </div>
      {list.map((u) => renderUserRow(u, { showDept: true }))}
    </div>
  ));

  return (
    <div className="contacts-page">
      {/* ---- 左栏：组织架构树 ---- */}
      <aside className="ct-left">
        <div className="ct-left-head">
          <div className="ct-search">
            <Icon name="search" size="sm" />
            <input
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder={t('contacts.searchPlaceholder')}
            />
          </div>
        </div>
        <div className="ct-tree-scroll">
          {sectionOrder.map((id) => {
            // 组织架构：部门树（加载中 / 空态 / 树）
            if (id === 'departments') {
              return renderSection(
                id,
                t('contacts.sections.departments'),
                null,
                <>
                  {treeLoading && (
                    <div className="ct-dept-empty">{t('contacts.orgLoading')}</div>
                  )}
                  {!treeLoading && tree.length === 0 && (
                    <div className="ct-dept-empty">{t('contacts.orgEmpty')}</div>
                  )}
                  {tree.length > 0 && (
                    <div className="ct-tree">
                      <DepartmentTree
                        nodes={tree}
                        depth={0}
                        expanded={expanded}
                        selectedId={
                          selectedGroup || selectedChat ? null : selectedDept?.id ?? null
                        }
                        onToggle={toggleDept}
                        onSelect={(node) => {
                          setSelectedChat(null);
                          setSelectedGroup(null);
                          setSelectedDept(node);
                          setView('org');
                        }}
                      />
                    </div>
                  )}
                </>,
              );
            }

            // 我的分组：个人可见分组，支持新建 / 重命名 / 删除
            if (id === 'groups') {
              return renderSection(
                id,
                t('contacts.sections.groups'),
                <button
                  type="button"
                  className="ct-section-add"
                  title={t('contacts.newGroup')}
                  aria-label={t('contacts.newGroup')}
                  onClick={openCreateGroup}
                >
                  <Icon name="plus" size="xs" />
                </button>,
                <>
                  {groupsLoading && (
                    <div className="ct-dept-empty">{t('contacts.groupsLoading')}</div>
                  )}
                  {!groupsLoading && groupsError && (
                    <div className="ct-group-empty">{t('contacts.groupsLoadFailed')}</div>
                  )}
                  {!groupsLoading && !groupsError && contactGroups.length === 0 && (
                    <div className="ct-group-empty">{t('contacts.groupsEmpty')}</div>
                  )}
                  {contactGroups.map((g) => (
                    <div
                      key={g.id}
                      className={`ct-group-row${selectedGroup?.id === g.id ? ' on' : ''}`}
                      title={t('contacts.rowMemberCount', {
                        name: g.name,
                        count: g.member_count ?? 0,
                      })}
                      onClick={() => selectGroup(g)}
                    >
                      <Icon name="tag" size="sm" className="ct-group-icon" />
                      <span className="ct-group-name">{g.name}</span>
                      <span className="ct-group-count">{g.member_count ?? 0}</span>
                      <div className="ct-group-actions">
                        <button
                          type="button"
                          title={t('contacts.rename')}
                          aria-label={t('contacts.renameGroupAria', { name: g.name })}
                          onClick={(e) => {
                            e.stopPropagation();
                            openRenameGroup(g);
                          }}
                        >
                          <Icon name="pencil" size="xs" />
                        </button>
                        <button
                          type="button"
                          className="danger"
                          title={t('ui.delete')}
                          aria-label={t('contacts.deleteGroupAria', { name: g.name })}
                          onClick={(e) => {
                            e.stopPropagation();
                            setDeleteTarget(g);
                          }}
                        >
                          <Icon name="trash" size="xs" />
                        </button>
                      </div>
                    </div>
                  ))}
                </>,
              );
            }

            // 群聊：我所在的群，失败仅提示，不影响其它区块
            return renderSection(
              id,
              t('contacts.sections.chats'),
              <span className="ct-section-count">{groupChats.length}</span>,
              <>
                {groupChatsLoading && (
                  <div className="ct-dept-empty">{t('contacts.chatsLoading')}</div>
                )}
                {!groupChatsLoading && groupChatsError && (
                  <div className="ct-group-empty">{t('contacts.chatsLoadFailed')}</div>
                )}
                {!groupChatsLoading && !groupChatsError && groupChats.length === 0 && (
                  <div className="ct-group-empty">{t('contacts.chatsEmpty')}</div>
                )}
                {!groupChatsLoading &&
                  !groupChatsError &&
                  groupChats.length > 0 &&
                  visibleChats.length === 0 && (
                    <div className="ct-group-empty">{t('contacts.chatsNoMatch')}</div>
                  )}
                {!groupChatsLoading &&
                  !groupChatsError &&
                  visibleChats.map((c) => (
                    <div
                      key={c.id}
                      className={`ct-group-row ct-chat-row${
                        selectedChat?.id === c.id ? ' on' : ''
                      }`}
                      title={t('contacts.rowMemberCount', {
                        name: convTitle(c, t),
                        count: c.members.length,
                      })}
                      onClick={() => selectChat(c)}
                    >
                      <GroupAvatar members={groupAvatarMembers(c.members)} size={20} />
                      <span className="ct-group-name">{convTitle(c, t)}</span>
                      <span className="ct-group-count">{c.members.length}</span>
                    </div>
                  ))}
              </>,
            );
          })}
        </div>
      </aside>

      {/* ---- 中栏：部门成员 / 全部同事 / 分组成员 ---- */}
      <section className="ct-mid">
        <header className="ct-mid-head">
          <div className="ct-mid-title-wrap">
            <span className="ct-mid-title">{middleTitle}</span>
            <span className="ct-mid-count">{middleCount}</span>
          </div>
          <div className="ct-view-switch" role="tablist" aria-label={t('contacts.viewSwitchAria')}>
            <button
              type="button"
              role="tab"
              aria-selected={!groupView && !chatView && view === 'org'}
              className={!groupView && !chatView && view === 'org' ? 'on' : ''}
              onClick={() => {
                setSelectedGroup(null);
                setSelectedChat(null);
                setView('org');
              }}
            >
              {t('contacts.tabDepartments')}
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={!groupView && !chatView && view === 'alpha'}
              className={!groupView && !chatView && view === 'alpha' ? 'on' : ''}
              onClick={() => {
                setSelectedGroup(null);
                setSelectedChat(null);
                setView('alpha');
              }}
            >
              {t('contacts.tabAll')}
            </button>
          </div>
        </header>
        {selectedChat && !searching && (
          <div className="ct-mid-sub">
            <span>
              {t('contacts.chatMeta', {
                count: selectedChat.members.length,
                date: convDate(selectedChat.created_at),
              })}
            </span>
          </div>
        )}
        {groupView && !searching && (
          <div className="ct-mid-sub">
            <span>{t('contacts.groupMeta')}</span>
            <button
              type="button"
              className="btn sm ct-add-member"
              onClick={() => void openMemberModal()}
            >
              <Icon name="plus" size="xs" />
              {t('contacts.addMembers')}
            </button>
          </div>
        )}
        {!groupView && view === 'org' && !searching && selectedDept && (
          <div className="ct-mid-sub">
            <span>
              {t('contacts.withSubDeptsCount', { count: selectedDept.total_member_count })}
            </span>
            <label className="ct-dept-recursive">
              <input
                type="checkbox"
                checked={recursive}
                onChange={(e) => setRecursive(e.target.checked)}
              />
              {t('contacts.includeSubDepts')}
            </label>
          </div>
        )}
        {notice && <div className="ct-notice">{notice}</div>}
        <div
          className="ct-list"
          onScroll={(e) => {
            // 仅部门成员视图滚动到底部时自动加载下一页
            if (view !== 'org' || groupView || selectedChat || !selectedDept) return;
            const el = e.currentTarget;
            if (el.scrollHeight - el.scrollTop - el.clientHeight < 200) loadMoreDeptMembers();
          }}
        >
          {searching ? (
            <>
              {groups.length === 0 && (
                <div className="modal-empty">{t('contacts.noMatchingColleague')}</div>
              )}
              {groupList}
            </>
          ) : selectedChat ? (
            chatMembers.length === 0 ? (
              <div className="ct-dept-empty">{t('contacts.chatNoVisibleMembers')}</div>
            ) : (
              chatMembers.map((u) => renderUserRow(u))
            )
          ) : groupView ? (
            groupMembersLoading ? (
              <div className="ct-dept-empty">{t('contacts.membersLoading')}</div>
            ) : groupMembers.length === 0 ? (
              <div className="ct-dept-empty">{t('contacts.groupEmptyHint')}</div>
            ) : (
              groupMembers.map((u) =>
                renderUserRow(u, { onRemove: () => void removeGroupMember(u) }),
              )
            )
          ) : view === 'alpha' ? (
            <>
              {groups.length === 0 && (
                <div className="modal-empty">{t('contacts.noMatchingColleague')}</div>
              )}
              {groupList}
            </>
          ) : !selectedDept ? (
            <div className="modal-empty">{t('contacts.selectDeptHint')}</div>
          ) : deptMembersLoading ? (
            <div className="ct-dept-empty">{t('contacts.membersLoading')}</div>
          ) : visibleDeptMembers.length === 0 ? (
            <div className="ct-dept-empty">{t('contacts.deptNoMembers')}</div>
          ) : (
            <>
              {visibleDeptMembers.map((u) => renderUserRow(u))}
              {deptMembers.length < deptMembersTotal && (
                <div className="ct-dept-empty">
                  {deptMembersLoadingMore ? (
                    t('common.loading')
                  ) : (
                    <button
                      type="button"
                      className="btn sm"
                      onClick={() => loadMoreDeptMembers()}
                    >
                      {t('contacts.loadMore', {
                        loaded: deptMembers.length,
                        total: deptMembersTotal,
                      })}
                    </button>
                  )}
                </div>
              )}
            </>
          )}
        </div>
        {!groupView && !chatView && view === 'alpha' && !searching && (
          <div className="ct-index" aria-label={t('contacts.quickIndexAria')}>
            {INDEX_LETTERS.map((l) => (
              <button
                key={l}
                className={`ct-index-l${presentLetters.has(l) ? '' : ' off'}`}
                disabled={!presentLetters.has(l)}
                onClick={() => {
                  setSelectedChat(null);
                  scrollToGroup(l);
                }}
              >
                {l}
              </button>
            ))}
          </div>
        )}
      </section>

      {/* ---- 右栏：资料卡 ---- */}
      <div className="ct-detail">
        {selectedChat ? (
          <div className="ct-card ct-group-card">
            <div className="ct-card-head ct-group-card-head">
              <GroupAvatar
                members={chatMembers.map((u) => ({
                  id: u.id,
                  name: u.display_name,
                  avatar: u.avatar,
                  color: u.avatar_color || avColor(u.username),
                }))}
                size={72}
                className="ct-card-av"
              />
              <div className="ct-card-id">
                <div className="ct-card-name">{convTitle(selectedChat, t)}</div>
                <div className="ct-card-line">
                  {t('contacts.chatMemberLine', { count: selectedChat.members.length })}
                </div>
                <div className="ct-card-line">
                  {t('contacts.createdAt', { date: convDate(selectedChat.created_at) })}
                </div>
              </div>
            </div>

            <div className="pcard ct-info">
              <div className="ct-info-row">
                <span>{t('contacts.members')}</span>
                <b>
                  {t('contacts.peopleCount', { count: selectedChat.members.length })}
                </b>
              </div>
              <div className="ct-info-row">
                <span>{t('contacts.createdTime')}</span>
                <b>
                  {convDate(selectedChat.created_at) || t('contacts.unknown')}
                </b>
              </div>
              <div className="ct-group-members">
                <span>{t('contacts.members')}</span>
                <div className="ct-group-avs">
                  {chatMembers.length === 0 && (
                    <b className="ct-group-members-empty">
                      {t('contacts.noVisibleMembers')}
                    </b>
                  )}
                  {chatMembers.slice(0, 8).map((u) => (
                    <span key={u.id} className="ct-group-av-item" title={u.display_name}>
                      <Avatar
                        name={u.display_name}
                        avatar={u.avatar || ''}
                        color={u.avatar_color || avColor(u.username)}
                        size={28}
                      />
                    </span>
                  ))}
                </div>
              </div>
            </div>

            <div className="ct-card-actions">
              <button
                className="btn"
                onClick={() => navigate(`/chat?conv=${selectedChat.id}`)}
              >
                <Icon name="msg" size="sm" />
                {t('contacts.sendMessage')}
              </button>
            </div>
          </div>
        ) : !selected ? (
          <div className="ct-detail-empty">
            <Icon name="users" size="lg" />
            <p>{t('contacts.selectColleagueHint')}</p>
            <span>{t('contacts.doubleClickHint')}</span>
          </div>
        ) : (
          <div className="ct-card" onContextMenu={(e) => openUserMenu(e, selected)}>
            {/* 头部：头像居左，右侧姓名 / 账号 / 性别 */}
            <div className="ct-card-head">
              <Avatar
                name={selected.display_name}
                avatar={selected.avatar || ''}
                color={selected.avatar_color || avColor(selected.username)}
                size={72}
                className="ct-card-av"
                status={statuses[selected.id] ?? 'offline'}
              />
              <div className="ct-card-id">
                <div className="ct-card-name">{selected.display_name}</div>
                <div className="ct-card-line">
                  {t('contacts.accountLine', { account: selected.username })}
                </div>
                <div className={`ct-status${isOnline(selected.id) ? ' on' : ''}`}>
                  <i />
                  {presenceLabel(statuses[selected.id])}
                </div>
                {(detailState === 'ok' || detailState === 'card') && profile && (
                  <div className="ct-card-line">
                    {t('contacts.genderLine', { gender: genderLabel(profile.gender, t) })}
                  </div>
                )}
              </div>
            </div>

            <div className="pcard ct-info">
              <div className="ct-info-row">
                <span>{t('shell.account')}</span>
                <b>{selected.username}</b>
              </div>
              {selectedDeptText && (
                <div className="ct-info-row">
                  <span>{t('shell.department')}</span>
                  <b>{selectedDeptText}</b>
                </div>
              )}
              {selected.title && (
                <div className="ct-info-row">
                  <span>{t('contacts.jobTitle')}</span>
                  <b>{selected.title}</b>
                </div>
              )}
              {(detailState === 'ok' || detailState === 'card') && profile && (
                <>
                  <div className="ct-info-row">
                    <span>{t('contacts.gender')}</span>
                    <b>{genderLabel(profile.gender, t)}</b>
                  </div>
                  <div className="ct-info-row">
                    <span>{t('contacts.birthday')}</span>
                    <b>{profile.birthday || t('shell.notSet')}</b>
                  </div>
                  <div className="ct-info-row">
                    <span>{t('contacts.mobilePhone')}</span>
                    <b>{profile.phone || t('shell.notSet')}</b>
                  </div>
                  <div className="ct-info-row">
                    <span>{t('contacts.landlineNumber')}</span>
                    <b>{profile.landline || t('shell.notSet')}</b>
                  </div>
                  <div className="ct-info-row">
                    <span>{t('shell.email')}</span>
                    <b>{profile.email || t('shell.notSet')}</b>
                  </div>
                </>
              )}
              {(detailState === 'ok' || detailState === 'card') && profile?.bio ? (
                <div className="ct-info-row ct-info-bio">
                  <span>{t('shell.bio')}</span>
                  <b>{profile.bio}</b>
                </div>
              ) : null}
              {detailState === 'card' && (
                <div className="ct-info-note">{t('contacts.cardMaskNote')}</div>
              )}
              {detailState === 'loading' && (
                <div className="ct-info-note">{t('contacts.profileLoading')}</div>
              )}
              {detailState === 'forbidden' && (
                <div className="ct-info-note">{t('contacts.profileLoadFailed')}</div>
              )}
            </div>

            {/* 表格下方操作区：消息 / 语音通话 / 视频通话 */}
            <div className="ct-card-actions">
              <button
                className="btn"
                onClick={() => startDm(selected)}
                disabled={busyId === selected.id}
              >
                <Icon name="msg" size="sm" />
                {busyId === selected.id ? t('contacts.creating') : t('nav.chat')}
              </button>
              <button
                className="btn ghost"
                disabled
                title={t('contacts.voiceCallLocked')}
              >
                <Icon name="phone" size="sm" /> {t('contacts.voiceCall')}
              </button>
              <button
                className="btn ghost"
                disabled
                title={t('contacts.videoCallLocked')}
              >
                <Icon name="video" size="sm" /> {t('contacts.videoCall')}
              </button>
            </div>
          </div>
        )}
      </div>

      {/* ---- 新建 / 重命名分组 ---- */}
      <Dialog
        open={groupFormOpen !== null}
        onOpenChange={(open) => {
          if (!open) closeGroupForm();
        }}
        title={
          groupFormOpen === 'rename' ? t('contacts.renameGroup') : t('contacts.newGroup')
        }
        className="ct-group-dialog"
        footer={
          <>
            <Button variant="secondary" size="sm" onClick={closeGroupForm} disabled={groupSaving}>
              {t('ui.cancel')}
            </Button>
            <Button
              variant="primary"
              size="sm"
              onClick={() => void submitGroupForm()}
              loading={groupSaving}
            >
              {t('ui.confirm')}
            </Button>
          </>
        }
      >
        <label className="ct-form-label" htmlFor="ct-group-name">
          {t('contacts.groupName')}
        </label>
        <input
          id="ct-group-name"
          className="ct-form-input"
          value={groupFormName}
          maxLength={20}
          placeholder={t('contacts.groupNamePlaceholder')}
          autoFocus
          onChange={(e) => {
            setGroupFormName(e.target.value);
            if (groupFormErr) setGroupFormErr('');
          }}
          onKeyDown={(e) => {
            if (e.key === 'Enter') void submitGroupForm();
          }}
        />
        {groupFormErr && <div className="ct-form-err">{groupFormErr}</div>}
      </Dialog>

      {/* ---- 删除分组确认 ---- */}
      <Dialog
        open={deleteTarget !== null}
        onOpenChange={(open) => {
          if (!open && !deleting) setDeleteTarget(null);
        }}
        title={t('contacts.deleteGroup')}
        className="ct-group-dialog"
        footer={
          <>
            <Button
              variant="secondary"
              size="sm"
              onClick={() => setDeleteTarget(null)}
              disabled={deleting}
            >
              {t('ui.cancel')}
            </Button>
            <Button
              variant="danger"
              size="sm"
              onClick={() => void confirmDeleteGroup()}
              loading={deleting}
            >
              {t('ui.delete')}
            </Button>
          </>
        }
      >
        <p className="ct-confirm-text">
          {t('contacts.deleteGroupConfirm', { name: deleteTarget?.name ?? '' })}
        </p>
      </Dialog>

      {/* ---- 添加分组成员 ---- */}
      <Dialog
        open={memberModalOpen}
        onOpenChange={(open) => {
          if (!open && !memberSaving) {
            setMemberModalOpen(false);
            setMemberQuery('');
            setMemberErr('');
          }
        }}
        title={t('contacts.addMembers')}
        className="ct-member-dialog"
        footer={
          <>
            <span className="ct-member-count">
              {t('contacts.selectedCount', { count: memberSel.size })}
            </span>
            <Button
              variant="secondary"
              size="sm"
              onClick={() => setMemberModalOpen(false)}
              disabled={memberSaving}
            >
              {t('ui.cancel')}
            </Button>
            <Button
              variant="primary"
              size="sm"
              onClick={() => void saveGroupMembers()}
              loading={memberSaving}
              disabled={memberLoading}
            >
              {t('ui.save')}
            </Button>
          </>
        }
      >
        <input
          className="modal-search ct-member-search"
          value={memberQuery}
          placeholder={t('contacts.searchPlaceholder')}
          disabled={memberLoading}
          onChange={(e) => setMemberQuery(e.target.value)}
        />
        {memberErr && <div className="ct-form-err">{memberErr}</div>}
        <div className="modal-list ct-member-list">
          {memberLoading ? (
            <div className="modal-empty">{t('contacts.membersLoading')}</div>
          ) : memberFiltered.length === 0 ? (
            <div className="modal-empty">{t('contacts.noMatchingColleague')}</div>
          ) : (
            memberFiltered.map((u) => {
              const on = memberSel.has(u.id);
              return (
                <button
                  key={u.id}
                  type="button"
                  className={`ct-member-item${on ? ' sel' : ''}`}
                  onClick={() => toggleMember(u.id)}
                >
                  <Avatar
                    name={u.display_name}
                    avatar={u.avatar || ''}
                    color={u.avatar_color || avColor(u.username)}
                    size={28}
                  />
                  <div className="ct-member-info">
                    <div className="ct-member-name">{u.display_name}</div>
                    <div className="ct-member-sub">
                      {u.username}
                      {u.department ? ` · ${departmentLabel(u)}` : ''}
                    </div>
                  </div>
                  <span className={`ct-member-check${on ? ' on' : ''}`}>
                    {on ? '✓' : ''}
                  </span>
                </button>
              );
            })
          )}
        </div>
      </Dialog>

      {menu && <ContextMenu x={menu.x} y={menu.y} items={menu.items} onClose={closeMenu} />}

      {toast && (
        <div className="ct-toast" role="alert">
          {toast}
        </div>
      )}
    </div>
  );
}
