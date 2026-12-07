/**
 * 个人中心弹窗（微信设置页风格）：居中窗口，左侧竖向菜单 + 右侧配置区。
 *
 * - 由 Shell 全局挂载；用户菜单「个人中心」或 /settings 路由（带 ?tab=）打开
 * - 左侧菜单：通用 / 聊天 / 个人信息 / 安全；右侧为对应配置内容（独立滚动）
 * - 任何组件可经 useOpenSettings().open(tab) 打开（SettingsOpenContext）
 */
import { createContext, useContext, useEffect, useRef, useState, type FormEvent } from 'react';
import { useAuth } from '../auth/AuthContext';
import { listConversations } from '../api/im';
import { getProfile, listUsers, updateProfile } from '../api/users';
import { getTheme, setTheme, type Theme } from '../theme';
import Icon from './Icons';
import Avatar from './Avatar';
import AvatarPickerModal from './AvatarPickerModal';
import SecuritySettingsPage from '../pages/SecuritySettingsPage';
import { useMyProfile, setMyProfile } from '../config/myProfile';
import type { Conversation, ProfileView, UserSummary } from '../types';

/** 打开个人中心弹窗（Shell 注入；/settings 路由入口与用户菜单共用） */
export interface SettingsOpenCtx {
  open: (tab?: string) => void;
}
export const SettingsOpenContext = createContext<SettingsOpenCtx>({
  open: () => undefined,
});
export const useOpenSettings = () => useContext(SettingsOpenContext);

const NAV = [
  { id: 'general', label: '通用', icon: 'gear' },
  { id: 'chat', label: '聊天', icon: 'msg' },
  { id: 'profile', label: '个人信息', icon: 'user' },
  { id: 'security', label: '安全', icon: 'shield' },
] as const;

interface Props {
  /** 初始标签（?tab= 深链）；非法值回退 general */
  initialTab?: string;
  onClose: () => void;
}

export default function SettingsModal({ initialTab, onClose }: Props) {
  const [tab, setTab] = useState<string>(
    NAV.some((n) => n.id === initialTab) ? (initialTab as string) : 'general',
  );

  return (
    <div className="modal-mask" onClick={onClose}>
      <div
        className="modal setm-modal"
        role="dialog"
        aria-label="个人中心"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="modal-header">
          <span>个人中心</span>
          <button onClick={onClose} title="关闭">
            <Icon name="close" size="sm" />
          </button>
        </div>
        <div className="setm-body">
          <nav className="setm-nav" aria-label="设置分类">
            {NAV.map((n) => (
              <button
                key={n.id}
                className={`setm-item${tab === n.id ? ' on' : ''}`}
                aria-selected={tab === n.id}
                onClick={() => setTab(n.id)}
              >
                <Icon name={n.icon} size="sm" /> {n.label}
              </button>
            ))}
          </nav>
          <div className="setm-pane">
            {tab === 'general' && <GeneralTab />}
            {tab === 'chat' && <ChatTab />}
            {tab === 'profile' && <ProfileTab />}
            {tab === 'security' && <SecuritySettingsPage embedded />}
          </div>
        </div>
      </div>
    </div>
  );
}

const PIN_KEY = 'eim-pinned-chats';

function loadPinnedIds(): string[] {
  try {
    const v = JSON.parse(localStorage.getItem(PIN_KEY) ?? '[]');
    return Array.isArray(v) ? v.filter((x): x is string => typeof x === 'string') : [];
  } catch {
    return [];
  }
}

/* ---------- 通用：主题 ---------- */

function GeneralTab() {
  const [theme, setThemeState] = useState<Theme>(getTheme);

  const pick = (t: Theme) => {
    setTheme(t);
    setThemeState(t);
  };

  return (
    <div className="pcard">
      <div className="h">主题</div>
      <p className="psub" style={{ marginBottom: 12 }}>
        切换界面配色，立即生效并记忆偏好。
      </p>
      <div className="theme-opt-row">
        <button
          className={`theme-opt${theme === 'light' ? ' on' : ''}`}
          onClick={() => pick('light')}
        >
          <div className="theme-swatch light" />
          浅色（默认）
        </button>
        <button
          className={`theme-opt${theme === 'dark' ? ' on' : ''}`}
          onClick={() => pick('dark')}
        >
          <div className="theme-swatch dark" />
          深色
        </button>
      </div>
    </div>
  );
}

/* ---------- 聊天：置顶管理 ---------- */

function ChatTab() {
  const { me } = useAuth();
  const [convs, setConvs] = useState<Conversation[] | null>(null);
  const [users, setUsers] = useState<UserSummary[]>([]);
  const [pinned, setPinned] = useState<string[]>(loadPinnedIds);

  useEffect(() => {
    Promise.all([listConversations(), listUsers()])
      .then(([cs, us]) => {
        setConvs(cs);
        setUsers(us);
      })
      .catch(() => setConvs([]));
  }, []);

  const unpin = (id: string) => {
    const next = pinned.filter((x) => x !== id);
    setPinned(next);
    localStorage.setItem(PIN_KEY, JSON.stringify(next));
  };

  const convName = (c: Conversation): string => {
    if (c.kind === 'group') return c.title ?? '群聊';
    const peerId = c.members.find((m) => m !== me?.user_id) ?? c.members[0];
    const peer = users.find((u) => u.id === peerId);
    return peer ? peer.display_name || peer.username : '私聊';
  };

  const pinnedConvs = (convs ?? []).filter((c) => pinned.includes(c.id));

  return (
    <div className="pcard">
      <div className="h">聊天置顶</div>
      <p className="psub" style={{ marginBottom: 12 }}>
        在消息列表中将会话图钉置顶（悬停会话行显示图钉按钮），置顶会话恒排在列表最前。
        此处可一键取消置顶。
      </p>
      {convs === null ? (
        <div className="psub">加载中…</div>
      ) : pinnedConvs.length === 0 ? (
        <div className="psub">暂无置顶会话</div>
      ) : (
        pinnedConvs.map((c) => (
          <div className="pinned-row" key={c.id}>
            <Icon name={c.kind === 'group' ? 'users' : 'user'} size="sm" />
            <div className="pinned-main">
              <div className="pinned-name">{convName(c)}</div>
              <div className="pinned-sub">
                {c.kind === 'group' ? `${c.members.length} 名成员` : '单聊'}
              </div>
            </div>
            <button className="btn ghost sm" onClick={() => unpin(c.id)}>
              取消置顶
            </button>
          </div>
        ))
      )}
    </div>
  );
}

/* ---------- 个人信息 ---------- */

function ProfileTab() {
  const { me } = useAuth();
  const cached = useMyProfile();
  const [form, setForm] = useState<ProfileView | null>(null);
  const [loaded, setLoaded] = useState(false);
  const [busy, setBusy] = useState(false);
  const [msg, setMsg] = useState<{ ok: boolean; text: string } | null>(null);
  const [pickerOpen, setPickerOpen] = useState(false);
  const loadOnce = useRef<string | null>(null);

  // 加载资料：优先用 Shell 已缓存的（避免重复请求）；否则拉取
  useEffect(() => {
    const uid = me?.user_id;
    if (!uid || loadOnce.current === uid) return;
    loadOnce.current = uid;
    if (cached && cached.id === uid) {
      setForm(cached);
      setLoaded(true);
      return;
    }
    getProfile(uid)
      .then((p) => {
        setForm(p);
        setLoaded(true);
      })
      .catch(() => {
        setMsg({ ok: false, text: '资料加载失败，请刷新重试' });
        setLoaded(true);
      });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [me?.user_id]);

  if (!me) return null;

  const set = <K extends keyof ProfileView>(k: K, v: ProfileView[K]) =>
    setForm((f) => (f ? { ...f, [k]: v } : f));

  const save = async (e: FormEvent) => {
    e.preventDefault();
    if (!form || busy) return;
    setBusy(true);
    setMsg(null);
    try {
      const updated = await updateProfile(me.user_id, {
        display_name: form.display_name,
        title: form.title,
        gender: form.gender,
        birthday: form.birthday,
        phone: form.phone,
        landline: form.landline,
        email: form.email,
        bio: form.bio,
        avatar: form.avatar,
        avatar_color: form.avatar_color,
        department: form.department,
      });
      setForm(updated);
      setMyProfile(updated); // 侧边栏头像/昵称/用户菜单即时同步
      setMsg({ ok: true, text: '已保存，通讯录与聊天中的资料即时更新' });
    } catch (err) {
      setMsg({ ok: false, text: err instanceof Error ? err.message : '保存失败' });
    } finally {
      setBusy(false);
    }
  };

  if (!loaded || !form) {
    return (
      <div className="pf-wrap">
        <div className="pf-skeleton" style={{ margin: 0 }} />
        <p className="psub" style={{ margin: '12px 4px 4px' }}>
          {loaded ? '资料加载失败，请刷新重试' : '加载中…'}
        </p>
      </div>
    );
  }

  const heroSub =
    [form.title, form.department].filter(Boolean).join(' · ') || '未设置职务与部门';

  return (
    <div className="pf-wrap">
      {/* ---- Hero：头像 + 姓名 + 职务 ---- */}
      <div className="pf-hero">
        <Avatar
          name={form.display_name || form.username}
          avatar={form.avatar}
          color={form.avatar_color || null}
          size={72}
          className="pf-avatar"
        />
        <div className="pf-hero-info">
          <div className="pf-hero-name">{form.display_name || form.username}</div>
          <div className="pf-hero-sub">{heroSub}</div>
          <div className="pf-hero-sub pf-hero-account">
            <Icon name="at" size="xs" /> {form.username}
          </div>
        </div>
        <button
          type="button"
          className="btn ghost sm pf-hero-btn"
          onClick={() => setPickerOpen(true)}
        >
          更换头像
        </button>
      </div>

      <form onSubmit={save} className="pf-form">
        {/* ---- 基本信息 ---- */}
        <div className="pf-section">
          <div className="pf-sec-head">
            <Icon name="user" size="sm" />
            <span>基本信息</span>
          </div>
          <div className="pf-grid">
            <div className="pf-field">
              <span className="pf-label">昵称</span>
              <input
                value={form.display_name}
                onChange={(e) => set('display_name', e.target.value)}
                placeholder="1~32 字符"
                maxLength={32}
                disabled={busy}
                required
              />
            </div>
            <div className="pf-field">
              <span className="pf-label">性别</span>
              <select
                value={form.gender}
                onChange={(e) => set('gender', e.target.value)}
                disabled={busy}
              >
                <option value="">未设置</option>
                <option value="male">男</option>
                <option value="female">女</option>
              </select>
            </div>
            <div className="pf-field">
              <span className="pf-label">生日</span>
              <input
                type="date"
                value={form.birthday}
                max={new Date().toISOString().slice(0, 10)}
                min="1920-01-01"
                onChange={(e) => set('birthday', e.target.value)}
                disabled={busy}
              />
            </div>
            <div className="pf-field">
              <span className="pf-label">部门</span>
              <input
                value={form.department}
                onChange={(e) => set('department', e.target.value)}
                placeholder="如：产品部"
                maxLength={32}
                disabled={busy}
              />
            </div>
            <div className="pf-field">
              <span className="pf-label">职务</span>
              <input
                value={form.title}
                onChange={(e) => set('title', e.target.value)}
                placeholder="如：产品经理（选填）"
                maxLength={32}
                disabled={busy}
              />
            </div>
            <div className="pf-field">
              <span className="pf-label">账号</span>
              <input value={form.username} disabled title="账号不可修改" />
            </div>
          </div>
        </div>

        {/* ---- 联系方式 ---- */}
        <div className="pf-section">
          <div className="pf-sec-head">
            <Icon name="phone" size="sm" />
            <span>联系方式</span>
          </div>
          <div className="pf-grid">
            <div className="pf-field">
              <span className="pf-label">手机号</span>
              <input
                value={form.phone}
                onChange={(e) => set('phone', e.target.value)}
                placeholder="选填"
                maxLength={20}
                disabled={busy}
              />
            </div>
            <div className="pf-field">
              <span className="pf-label">座机号</span>
              <input
                value={form.landline}
                onChange={(e) => set('landline', e.target.value)}
                placeholder="如：010-8888-6666（选填）"
                maxLength={20}
                disabled={busy}
              />
            </div>
            <div className="pf-field pf-wide">
              <span className="pf-label">邮箱</span>
              <input
                type="email"
                value={form.email}
                onChange={(e) => set('email', e.target.value)}
                placeholder="选填"
                maxLength={64}
                disabled={busy}
              />
            </div>
          </div>
          <p className="pf-privacy-hint">
            <Icon name="lock" size="xs" /> 手机号 / 座机 / 邮箱 / 生日 / 签名仅本人与管理员可见
          </p>
        </div>

        {/* ---- 个性签名 ---- */}
        <div className="pf-section">
          <div className="pf-sec-head">
            <Icon name="smile" size="sm" />
            <span>个性签名</span>
          </div>
          <div className="pf-field">
            <span className="pf-label">
              一句话介绍自己
              <span className="pf-count">{form.bio.length}/120</span>
            </span>
            <textarea
              value={form.bio}
              onChange={(e) => set('bio', e.target.value.slice(0, 120))}
              placeholder="选填"
              rows={2}
              maxLength={120}
              disabled={busy}
            />
          </div>
        </div>

        {msg && (
          <div className={msg.ok ? 'form-notice' : 'login-error'} style={{ margin: '2px 0 10px' }}>
            {msg.text}
          </div>
        )}
        <div className="pf-foot">
          <span className="pf-foot-hint">保存后即时同步至通讯录、聊天与侧边栏</span>
          <button type="submit" className="btn" disabled={busy}>
            {busy ? '保存中…' : '保存修改'}
          </button>
        </div>
      </form>

      {pickerOpen && (
        <AvatarPickerModal
          name={form.display_name || form.username}
          value={{ avatar: form.avatar, color: form.avatar_color }}
          onClose={() => setPickerOpen(false)}
          onApply={(sel) => {
            setForm((f) => (f ? { ...f, avatar: sel.avatar, avatar_color: sel.color } : f));
            setPickerOpen(false);
          }}
        />
      )}
    </div>
  );
}
