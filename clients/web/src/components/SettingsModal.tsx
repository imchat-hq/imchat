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
import {
  deleteMailAccount,
  getMailAccount,
  saveMailAccount,
  testMailAccount,
  MAIL_ACCOUNT_UPDATED_EVENT,
  MAIL_TEST_KIND_LABEL,
  type MailAccount,
  type MailAccountInput,
} from '../api/mail';
import {
  CONTACTS_SECTION_ORDER_KEY,
  DEFAULT_CONTACTS_SECTION_ORDER,
  notifyContactsSectionOrder,
  readLocalContactsSectionOrder,
  savePreference,
  writeLocalContactsSectionOrder,
} from '../api/preferences';
import {
  REMIND_MIN_OPTIONS,
  STICKY_SECONDS_OPTIONS,
  useTodoPrefs,
} from '../config/todoPrefs';
import { getTheme, setTheme, type Theme } from '../theme';
import Icon from './Icons';
import { Dialog } from '../ui';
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
  { id: 'todo', label: '待办', icon: 'calendar' },
  { id: 'mail', label: '邮件', icon: 'mail' },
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
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      title="系统设置"
      className="setm-dialog"
    >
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
            {tab === 'todo' && <TodoTab />}
            {tab === 'mail' && <MailTab />}
            {tab === 'profile' && <ProfileTab />}
            {tab === 'security' && <SecuritySettingsPage embedded />}
          </div>
        </div>
    </Dialog>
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
  const { me } = useAuth();
  const [theme, setThemeState] = useState<Theme>(getTheme);
  const [resettingOrder, setResettingOrder] = useState(false);
  const [orderMsg, setOrderMsg] = useState<{ ok: boolean; text: string } | null>(null);

  const pick = (t: Theme) => {
    setTheme(t);
    setThemeState(t);
  };

  /** 恢复通讯录左栏默认顺序：本地即时生效 + 通知通讯录页 + 写入服务端 */
  const restoreSectionOrder = async () => {
    const uid = me?.user_id;
    if (!uid || resettingOrder) return;
    setResettingOrder(true);
    setOrderMsg(null);
    const previous = readLocalContactsSectionOrder(uid);
    const next = [...DEFAULT_CONTACTS_SECTION_ORDER];
    writeLocalContactsSectionOrder(uid, next);
    notifyContactsSectionOrder(next);
    try {
      await savePreference(CONTACTS_SECTION_ORDER_KEY, next);
      setOrderMsg({ ok: true, text: '已恢复默认顺序' });
    } catch {
      if (previous) {
        writeLocalContactsSectionOrder(uid, previous);
        notifyContactsSectionOrder(previous);
      }
      setOrderMsg({ ok: false, text: '恢复默认失败' });
    } finally {
      setResettingOrder(false);
    }
  };

  return (
    <>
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

      <div className="pcard" style={{ marginTop: 12 }}>
        <div className="h">通讯录区块顺序</div>
        <p className="psub" style={{ marginBottom: 12 }}>
          在通讯录左栏拖动「组织架构 / 我的分组 / 群聊」的标题即可调整顺序，偏好按账号保存。
        </p>
        <div className="pf-foot">
          <span className="pf-foot-hint">
            默认顺序：组织架构 → 我的分组 → 群聊
          </span>
          <button
            type="button"
            className="btn ghost sm"
            onClick={() => void restoreSectionOrder()}
            disabled={resettingOrder || !me?.user_id}
          >
            {resettingOrder ? '恢复中…' : '恢复默认'}
          </button>
        </div>
        {orderMsg && (
          <div
            className={orderMsg.ok ? 'form-notice' : 'login-error'}
            style={{ margin: '10px 0 0' }}
          >
            {orderMsg.text}
          </div>
        )}
      </div>
    </>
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

/* ---------- 待办：提醒与便利贴偏好 ---------- */

function TodoTab() {
  const { me } = useAuth();
  const [prefs, update] = useTodoPrefs(me?.user_id);

  return (
    <>
      <div className="pcard">
        <div className="h">提醒时间</div>
        <p className="psub" style={{ marginBottom: 12 }}>
          新建待办时默认使用的「开始前提醒」分钟数；单个待办仍可在详情里单独调整。
        </p>
        <label className="todo-pref-row">
          <span className="todo-pref-k">默认提前提醒</span>
          <select
            className="todo-pref-select"
            value={prefs.defaultRemindMin}
            onChange={(e) => update({ defaultRemindMin: Number(e.target.value) })}
          >
            {REMIND_MIN_OPTIONS.map((m) => (
              <option key={m} value={m}>
                {m === 0 ? '不提醒' : `开始前 ${m} 分钟`}
              </option>
            ))}
          </select>
        </label>
      </div>

      <div className="pcard" style={{ marginTop: 12 }}>
        <div className="h">便利贴</div>
        <p className="psub" style={{ marginBottom: 12 }}>
          桌面端为屏幕右侧置顶浮窗，浏览器端为页面内便利贴；到期自动关闭。
        </p>
        <label className="todo-pref-row">
          <span className="todo-pref-k">开始提醒停留</span>
          <select
            className="todo-pref-select"
            value={prefs.startStickySeconds}
            onChange={(e) => update({ startStickySeconds: Number(e.target.value) })}
          >
            {STICKY_SECONDS_OPTIONS.map((s) => (
              <option key={s} value={s}>
                {s} 秒
              </option>
            ))}
          </select>
        </label>
        <label className="todo-pref-row">
          <span className="todo-pref-k">到期提醒停留</span>
          <select
            className="todo-pref-select"
            value={prefs.endStickySeconds}
            onChange={(e) => update({ endStickySeconds: Number(e.target.value) })}
          >
            {STICKY_SECONDS_OPTIONS.map((s) => (
              <option key={s} value={s}>
                {s} 秒
              </option>
            ))}
          </select>
        </label>
      </div>

      <div className="pcard" style={{ marginTop: 12 }}>
        <div className="h">提醒开关</div>
        <label className="todo-pref-row">
          <span className="todo-pref-k">
            到期提醒
            <small className="todo-pref-hint">结束时间到点弹「待办已到期」便利贴</small>
          </span>
          <input
            type="checkbox"
            className="todo-pref-switch"
            checked={prefs.endReminderEnabled}
            onChange={(e) => update({ endReminderEnabled: e.target.checked })}
          />
        </label>
        <label className="todo-pref-row">
          <span className="todo-pref-k">
            系统通知（浏览器）
            <small className="todo-pref-hint">
              标签页在后台时推送系统通知，需浏览器通知授权
            </small>
          </span>
          <input
            type="checkbox"
            className="todo-pref-switch"
            checked={prefs.systemNotify}
            onChange={(e) => update({ systemNotify: e.target.checked })}
          />
        </label>
      </div>
    </>
  );
}

/* ---------- 邮件：绑定自己的上游邮箱 ---------- */

interface MailFormState {
  email: string;
  password: string;
  username: string;
  imap_host: string;
  imap_port: string;
  smtp_host: string;
  smtp_port: string;
}

const EMPTY_MAIL_FORM: MailFormState = {
  email: '',
  password: '',
  username: '',
  imap_host: '',
  imap_port: '993',
  smtp_host: '',
  smtp_port: '465',
};

function mailFormOf(account: MailAccount): MailFormState {
  return {
    email: account.email,
    password: '',
    username: account.username,
    imap_host: account.imap_host,
    imap_port: String(account.imap_port || 993),
    smtp_host: account.smtp_host,
    smtp_port: String(account.smtp_port || 465),
  };
}

function mailPayload(form: MailFormState): MailAccountInput {
  return {
    email: form.email.trim(),
    password: form.password,
    username: form.username.trim(),
    imap_host: form.imap_host.trim(),
    imap_port: Number(form.imap_port) || 993,
    smtp_host: form.smtp_host.trim(),
    smtp_port: Number(form.smtp_port) || 465,
  };
}

function MailTab() {
  const [account, setAccount] = useState<MailAccount | null>(null);
  const [form, setForm] = useState<MailFormState>(EMPTY_MAIL_FORM);
  const [loaded, setLoaded] = useState(false);
  const [busy, setBusy] = useState<'test' | 'save' | 'unbind' | null>(null);
  const [msg, setMsg] = useState<{ ok: boolean; text: string } | null>(null);

  useEffect(() => {
    getMailAccount()
      .then((acct) => {
        setAccount(acct);
        if (acct.configured) setForm(mailFormOf(acct));
      })
      .catch((err) =>
        setMsg({ ok: false, text: err instanceof Error ? err.message : '邮箱配置加载失败' }),
      )
      .finally(() => setLoaded(true));
  }, []);

  const set = <K extends keyof MailFormState>(key: K, value: MailFormState[K]) =>
    setForm((current) => ({ ...current, [key]: value }));

  const applySaved = (saved: MailAccount) => {
    setAccount(saved);
    setForm(mailFormOf(saved));
    window.dispatchEvent(new Event(MAIL_ACCOUNT_UPDATED_EVENT));
  };

  const test = async () => {
    if (busy) return;
    setBusy('test');
    setMsg(null);
    try {
      const result = await testMailAccount(mailPayload(form));
      if (result.ok) {
        setMsg({ ok: true, text: '连接成功：IMAP 登录与 SMTP 连接均正常' });
      } else {
        const kind = result.kind ?? 'other';
        setMsg({
          ok: false,
          text: `${MAIL_TEST_KIND_LABEL[kind]}${result.error ? `：${result.error}` : ''}`,
        });
      }
    } catch (err) {
      setMsg({ ok: false, text: err instanceof Error ? err.message : '连接测试失败' });
    } finally {
      setBusy(null);
    }
  };

  const save = async (event: FormEvent) => {
    event.preventDefault();
    if (busy) return;
    setBusy('save');
    setMsg(null);
    try {
      const saved = await saveMailAccount(mailPayload(form));
      applySaved(saved);
      setMsg({ ok: true, text: '已保存，邮箱页即可收发真实邮件' });
    } catch (err) {
      setMsg({ ok: false, text: err instanceof Error ? err.message : '保存失败' });
    } finally {
      setBusy(null);
    }
  };

  const unbind = async () => {
    if (busy || !account?.configured) return;
    if (!window.confirm(`解绑邮箱 ${account.email}？解绑后邮件页将无法收发，直到重新登录。`)) return;
    setBusy('unbind');
    setMsg(null);
    try {
      await deleteMailAccount();
      setAccount(null);
      setForm(EMPTY_MAIL_FORM);
      window.dispatchEvent(new Event(MAIL_ACCOUNT_UPDATED_EVENT));
      setMsg({ ok: true, text: '已解绑邮箱账号' });
    } catch (err) {
      setMsg({ ok: false, text: err instanceof Error ? err.message : '解绑失败' });
    } finally {
      setBusy(null);
    }
  };

  if (!loaded) {
    return (
      <div className="pcard">
        <div className="h">邮箱绑定</div>
        <div className="psub">加载中…</div>
      </div>
    );
  }

  return (
    <div className="pcard">
      <div className="h">
        邮箱绑定
        <span className="pf-count" style={{ color: 'var(--muted)', fontWeight: 400 }}>
          {account?.configured ? account.email : '未绑定'}
        </span>
      </div>
      <p className="psub" style={{ marginBottom: 14 }}>
        imchat 不部署邮件服务器：填写你自己的邮箱账号与 IMAP/SMTP 地址即可收发。
        密码/授权码经 AES-256-GCM 加密保存，邮件正文与附件不落库。QQ 邮箱请使用
        “设置 → 账户”中生成的授权码。
      </p>
      <form className="pf-form" onSubmit={(event) => void save(event)}>
        <div className="pf-grid">
          <div className="pf-field pf-wide">
            <span className="pf-label">邮箱地址</span>
            <input
              type="email"
              value={form.email}
              onChange={(event) => set('email', event.target.value)}
              placeholder="you@example.com"
              autoComplete="off"
              disabled={busy === 'save'}
              required
            />
          </div>
          <div className="pf-field">
            <span className="pf-label">密码 / 授权码</span>
            <input
              type="password"
              value={form.password}
              onChange={(event) => set('password', event.target.value)}
              placeholder={account?.password_set ? '留空表示不修改' : '请输入邮箱密码或授权码'}
              autoComplete="new-password"
              disabled={busy === 'save'}
            />
          </div>
          <div className="pf-field">
            <span className="pf-label">登录账号（选填）</span>
            <input
              value={form.username}
              onChange={(event) => set('username', event.target.value)}
              placeholder="默认与邮箱地址相同"
              autoComplete="off"
              disabled={busy === 'save'}
            />
          </div>
          <div className="pf-field">
            <span className="pf-label">IMAP 服务器</span>
            <input
              value={form.imap_host}
              onChange={(event) => set('imap_host', event.target.value)}
              placeholder="imap.qq.com"
              autoComplete="off"
              disabled={busy === 'save'}
            />
          </div>
          <div className="pf-field">
            <span className="pf-label">IMAP 端口（993 隐式 TLS）</span>
            <input
              type="number"
              min={1}
              max={65535}
              value={form.imap_port}
              onChange={(event) => set('imap_port', event.target.value)}
              disabled={busy === 'save'}
            />
          </div>
          <div className="pf-field">
            <span className="pf-label">SMTP 服务器</span>
            <input
              value={form.smtp_host}
              onChange={(event) => set('smtp_host', event.target.value)}
              placeholder="smtp.qq.com"
              autoComplete="off"
              disabled={busy === 'save'}
            />
          </div>
          <div className="pf-field">
            <span className="pf-label">SMTP 端口（465 隐式 TLS / 587 STARTTLS）</span>
            <input
              type="number"
              min={1}
              max={65535}
              value={form.smtp_port}
              onChange={(event) => set('smtp_port', event.target.value)}
              disabled={busy === 'save'}
            />
          </div>
        </div>

        {msg && (
          <div className={msg.ok ? 'form-notice' : 'login-error'} style={{ margin: '2px 0 10px' }}>
            {msg.text}
          </div>
        )}

        <div className="pf-foot">
          <span className="pf-foot-hint">
            {account?.configured ? `已绑定：${account.email}` : '保存后可在邮箱页收发真实邮件'}
          </span>
          <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
            <button
              type="button"
              className="btn ghost sm"
              onClick={() => void test()}
              disabled={!!busy}
            >
              {busy === 'test' ? '测试中…' : '测试连接'}
            </button>
            {account?.configured && (
              <button
                type="button"
                className="btn ghost sm"
                onClick={() => void unbind()}
                disabled={!!busy}
              >
                {busy === 'unbind' ? '解绑中…' : '解绑'}
              </button>
            )}
            <button type="submit" className="btn" disabled={!!busy}>
              {busy === 'save' ? '保存中…' : '保存'}
            </button>
          </div>
        </div>
      </form>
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
