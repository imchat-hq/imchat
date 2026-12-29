/**
 * 个人中心弹窗（微信设置页风格）：居中窗口，左侧竖向菜单 + 右侧配置区。
 *
 * - 由 Shell 全局挂载；用户菜单「个人中心」或 /settings 路由（带 ?tab=）打开
 * - 左侧菜单：通用 / 聊天 / 个人信息 / 安全；右侧为对应配置内容（独立滚动）
 * - 任何组件可经 useOpenSettings().open(tab) 打开（SettingsOpenContext）
 */
import {
  createContext,
  lazy,
  Suspense,
  useContext,
  useEffect,
  useRef,
  useState,
  type FormEvent,
} from 'react';
import { useAuth } from '../auth/AuthContext';
import { listConversations } from '../api/im';
import { getProfile, listUsers, updateProfile } from '../api/users';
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
import { syncEmojiEffectFromServer, useEmojiEffectEnabled } from '../config/emojiEffectPref';
import { LANGUAGE_PREF_KEY, LOCALES, useI18n, type Locale, type MessageKey } from '../i18n';
import Icon from './Icons';
import { Dialog } from '../ui';
import Avatar from './Avatar';
import AvatarPickerModal from './AvatarPickerModal';
import type { AvatarSelection } from './AvatarPickerModal';
import { useMyProfile, setMyProfile } from '../config/myProfile';
import type { Conversation, ProfileView, UserSummary } from '../types';

// 首屏不打包邮箱配置与安全设置：打开对应标签时才下载对应 chunk。
const MailAccountSettings = lazy(() => import('./MailAccountSettings'));
const SecuritySettingsPage = lazy(() => import('../pages/SecuritySettingsPage'));

/** 打开个人中心弹窗（Shell 注入；/settings 路由入口与用户菜单共用） */
export interface SettingsOpenCtx {
  open: (tab?: string) => void;
}
export const SettingsOpenContext = createContext<SettingsOpenCtx>({
  open: () => undefined,
});
export const useOpenSettings = () => useContext(SettingsOpenContext);

const NAV: ReadonlyArray<{ id: string; labelKey: MessageKey; icon: string }> = [
  { id: 'general', labelKey: 'settings.nav.general', icon: 'gear' },
  { id: 'chat', labelKey: 'settings.nav.chat', icon: 'msg' },
  { id: 'todo', labelKey: 'settings.nav.todo', icon: 'calendar' },
  { id: 'mail', labelKey: 'settings.nav.mail', icon: 'mail' },
  { id: 'profile', labelKey: 'settings.nav.profile', icon: 'user' },
  { id: 'security', labelKey: 'settings.nav.security', icon: 'shield' },
];

interface Props {
  /** 初始标签（?tab= 深链）；非法值回退 general */
  initialTab?: string;
  onClose: () => void;
}

export default function SettingsModal({ initialTab, onClose }: Props) {
  const { t } = useI18n();
  const [tab, setTab] = useState<string>(
    NAV.some((n) => n.id === initialTab) ? (initialTab as string) : 'general',
  );

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      title={t('settings.title')}
      className="setm-dialog"
    >
        <div className="setm-body">
          <nav className="setm-nav" aria-label={t('settings.navAria')}>
            {NAV.map((n) => (
              <button
                key={n.id}
                className={`setm-item${tab === n.id ? ' on' : ''}`}
                aria-selected={tab === n.id}
                onClick={() => setTab(n.id)}
              >
                <Icon name={n.icon} size="sm" /> {t(n.labelKey)}
              </button>
            ))}
          </nav>
          <div className="setm-pane">
            {tab === 'general' && <GeneralTab />}
            {tab === 'chat' && <ChatTab />}
            {tab === 'todo' && <TodoTab />}
            {tab === 'mail' && (
              <Suspense fallback={<TabLoading />}>
                <MailAccountSettings />
              </Suspense>
            )}
            {tab === 'profile' && <ProfileTab />}
            {tab === 'security' && (
              <Suspense fallback={<TabLoading />}>
                <SecuritySettingsPage embedded />
              </Suspense>
            )}
          </div>
        </div>
    </Dialog>
  );
}

const PIN_KEY = 'eim-pinned-chats';

/** 懒加载标签的占位（页面 chunk 下载中） */
function TabLoading() {
  const { t } = useI18n();
  return (
    <div className="pcard">
      <div className="h">{t('common.loading')}</div>
    </div>
  );
}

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
  const { t, locale, setLocale } = useI18n();
  const [theme, setThemeState] = useState<Theme>(getTheme);
  const [resettingOrder, setResettingOrder] = useState(false);
  const [orderMsg, setOrderMsg] = useState<{ ok: boolean; text: string } | null>(null);

  const pick = (next: Theme) => {
    setTheme(next);
    setThemeState(next);
  };

  /** 切换语言：本地立即生效；已登录时同步服务端偏好（跨设备） */
  const pickLanguage = (next: Locale) => {
    if (next === locale) return;
    setLocale(next);
    if (me?.user_id) {
      void savePreference(LANGUAGE_PREF_KEY, next).catch(() => {
        /* 服务端保存失败不影响本地语言生效 */
      });
    }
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
      setOrderMsg({ ok: true, text: t('settings.contacts.restored') });
    } catch {
      if (previous) {
        writeLocalContactsSectionOrder(uid, previous);
        notifyContactsSectionOrder(previous);
      }
      setOrderMsg({ ok: false, text: t('settings.contacts.restoreFailed') });
    } finally {
      setResettingOrder(false);
    }
  };

  return (
    <>
      <div className="pcard">
        <div className="h">{t('settings.language.title')}</div>
        <p className="psub" style={{ marginBottom: 12 }}>
          {t('settings.language.desc')}
        </p>
        <div className="theme-opt-row">
          {LOCALES.map((code) => (
            <button
              key={code}
              type="button"
              className={`theme-opt${locale === code ? ' on' : ''}`}
              onClick={() => pickLanguage(code)}
            >
              {t(code === 'zh-CN' ? 'settings.language.zh' : 'settings.language.en')}
            </button>
          ))}
        </div>
      </div>

      <div className="pcard" style={{ marginTop: 12 }}>
        <div className="h">{t('settings.theme.title')}</div>
        <p className="psub" style={{ marginBottom: 12 }}>
          {t('settings.theme.desc')}
        </p>
        <div className="theme-opt-row">
          <button
            className={`theme-opt${theme === 'light' ? ' on' : ''}`}
            onClick={() => pick('light')}
          >
            <div className="theme-swatch light" />
            {t('settings.theme.light')}
          </button>
          <button
            className={`theme-opt${theme === 'dark' ? ' on' : ''}`}
            onClick={() => pick('dark')}
          >
            <div className="theme-swatch dark" />
            {t('settings.theme.dark')}
          </button>
        </div>
      </div>

      <div className="pcard" style={{ marginTop: 12 }}>
        <div className="h">{t('settings.contacts.title')}</div>
        <p className="psub" style={{ marginBottom: 12 }}>
          {t('settings.contacts.desc')}
        </p>
        <div className="pf-foot">
          <span className="pf-foot-hint">
            {t('settings.contacts.defaultOrder')}
          </span>
          <button
            type="button"
            className="btn ghost sm"
            onClick={() => void restoreSectionOrder()}
            disabled={resettingOrder || !me?.user_id}
          >
            {resettingOrder ? t('settings.contacts.restoring') : t('settings.contacts.restore')}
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
  const { t } = useI18n();
  const { me } = useAuth();
  const [convs, setConvs] = useState<Conversation[] | null>(null);
  const [users, setUsers] = useState<UserSummary[]>([]);
  const [pinned, setPinned] = useState<string[]>(loadPinnedIds);
  const [emojiEffect, setEmojiEffect] = useEmojiEffectEnabled();
  useEffect(() => {
    void syncEmojiEffectFromServer();
  }, []);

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
    if (c.kind === 'group') return c.title ?? t('settings.chat.group');
    const peerId = c.members.find((m) => m !== me?.user_id) ?? c.members[0];
    const peer = users.find((u) => u.id === peerId);
    return peer ? peer.display_name || peer.username : t('settings.chat.direct');
  };

  const pinnedConvs = (convs ?? []).filter((c) => pinned.includes(c.id));

  return (
    <>
    <div className="pcard" style={{ marginBottom: 12 }}>
      <div className="h">{t('settings.chat.emojiEffectTitle')}</div>
      <p className="psub" style={{ marginBottom: 12 }}>
        {t('settings.chat.emojiEffectDesc')}
      </p>
      <label className="todo-pref-row">
        <span className="todo-pref-k">{t('settings.chat.emojiEffectLabel')}</span>
        <input
          type="checkbox"
          className="todo-pref-switch"
          checked={emojiEffect}
          onChange={(e) => setEmojiEffect(e.target.checked)}
        />
      </label>
    </div>
    <div className="pcard">
      <div className="h">{t('settings.chat.pinTitle')}</div>
      <p className="psub" style={{ marginBottom: 12 }}>
        {t('settings.chat.pinDesc')}
      </p>
      {convs === null ? (
        <div className="psub">{t('common.loading')}</div>
      ) : pinnedConvs.length === 0 ? (
        <div className="psub">{t('settings.chat.emptyPinned')}</div>
      ) : (
        pinnedConvs.map((c) => (
          <div className="pinned-row" key={c.id}>
            <Icon name={c.kind === 'group' ? 'users' : 'user'} size="sm" />
            <div className="pinned-main">
              <div className="pinned-name">{convName(c)}</div>
              <div className="pinned-sub">
                {c.kind === 'group'
                  ? t('settings.chat.memberCount', { count: c.members.length })
                  : t('settings.chat.privateChat')}
              </div>
            </div>
            <button className="btn ghost sm" onClick={() => unpin(c.id)}>
              {t('settings.chat.unpin')}
            </button>
          </div>
        ))
      )}
    </div>
    </>
  );
}

/* ---------- 待办：提醒与便利贴偏好 ---------- */

function TodoTab() {
  const { t } = useI18n();
  const { me } = useAuth();
  const [prefs, update] = useTodoPrefs(me?.user_id);

  return (
    <>
      <div className="pcard">
        <div className="h">{t('settings.todo.remindTitle')}</div>
        <p className="psub" style={{ marginBottom: 12 }}>
          {t('settings.todo.remindDesc')}
        </p>
        <label className="todo-pref-row">
          <span className="todo-pref-k">{t('settings.todo.defaultRemind')}</span>
          <select
            className="todo-pref-select"
            value={prefs.defaultRemindMin}
            onChange={(e) => update({ defaultRemindMin: Number(e.target.value) })}
          >
            {REMIND_MIN_OPTIONS.map((m) => (
              <option key={m} value={m}>
                {m === 0
                  ? t('settings.todo.noRemind')
                  : t('settings.todo.beforeMinutes', { minutes: m })}
              </option>
            ))}
          </select>
        </label>
      </div>

      <div className="pcard" style={{ marginTop: 12 }}>
        <div className="h">{t('settings.todo.stickyTitle')}</div>
        <p className="psub" style={{ marginBottom: 12 }}>
          {t('settings.todo.stickyDesc')}
        </p>
        <label className="todo-pref-row">
          <span className="todo-pref-k">{t('settings.todo.startSticky')}</span>
          <select
            className="todo-pref-select"
            value={prefs.startStickySeconds}
            onChange={(e) => update({ startStickySeconds: Number(e.target.value) })}
          >
            {STICKY_SECONDS_OPTIONS.map((s) => (
              <option key={s} value={s}>
                {t('settings.todo.seconds', { seconds: s })}
              </option>
            ))}
          </select>
        </label>
        <label className="todo-pref-row">
          <span className="todo-pref-k">{t('settings.todo.endSticky')}</span>
          <select
            className="todo-pref-select"
            value={prefs.endStickySeconds}
            onChange={(e) => update({ endStickySeconds: Number(e.target.value) })}
          >
            {STICKY_SECONDS_OPTIONS.map((s) => (
              <option key={s} value={s}>
                {t('settings.todo.seconds', { seconds: s })}
              </option>
            ))}
          </select>
        </label>
      </div>

      <div className="pcard" style={{ marginTop: 12 }}>
        <div className="h">{t('settings.todo.switchesTitle')}</div>
        <label className="todo-pref-row">
          <span className="todo-pref-k">
            {t('settings.todo.endReminder')}
            <small className="todo-pref-hint">{t('settings.todo.endReminderHint')}</small>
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
            {t('settings.todo.systemNotify')}
            <small className="todo-pref-hint">{t('settings.todo.systemNotifyHint')}</small>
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

/* ---------- 个人信息 ---------- */

function ProfileTab() {
  const { t } = useI18n();
  const { me } = useAuth();
  const cached = useMyProfile();
  const [form, setForm] = useState<ProfileView | null>(null);
  const [loaded, setLoaded] = useState(false);
  const [busy, setBusy] = useState(false);
  const [avBusy, setAvBusy] = useState(false);
  const [msg, setMsg] = useState<{ ok: boolean; text: string } | null>(null);
  const [pickerOpen, setPickerOpen] = useState(false);
  const loadOnce = useRef<string | null>(null);

  // 加载资料：先用 Shell 缓存避免空白，同时向服务端拉取最新资料（同步手机端修改）
  useEffect(() => {
    const uid = me?.user_id;
    if (!uid || loadOnce.current === uid) return;
    loadOnce.current = uid;
    const hasCache = !!(cached && cached.id === uid);
    if (hasCache && cached) {
      setForm(cached);
      setLoaded(true);
    }
    getProfile(uid)
      .then((p) => {
        setForm(p);
        setMyProfile(p);
        setLoaded(true);
      })
      .catch(() => {
        if (!hasCache) {
          setMsg({ ok: false, text: t('settings.profile.loadFailed') });
          setLoaded(true);
        }
      });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [me?.user_id]);

  if (!me) return null;

  const set = <K extends keyof ProfileView>(k: K, v: ProfileView[K]) =>
    setForm((f) => (f ? { ...f, [k]: v } : f));

  /** 选定头像后立即落库（避免用户以为「确定」已保存却丢失） */
  const applyAvatar = async (sel: AvatarSelection) => {
    setPickerOpen(false);
    setForm((f) => (f ? { ...f, avatar: sel.avatar, avatar_color: sel.color } : f));
    setMsg(null);
    setAvBusy(true);
    try {
      const updated = await updateProfile(me.user_id, {
        avatar: sel.avatar,
        avatar_color: sel.color,
      });
      // 只回填头像字段，保留表单里其它未保存的编辑
      setForm((f) =>
        f ? { ...f, avatar: updated.avatar, avatar_color: updated.avatar_color } : f,
      );
      setMyProfile(updated); // 侧边栏头像 / 用户菜单即时同步
      setMsg({ ok: true, text: t('settings.profile.avatarSaved') });
    } catch (err) {
      setMsg({
        ok: false,
        text: err instanceof Error ? err.message : t('settings.profile.avatarSaveFailed'),
      });
    } finally {
      setAvBusy(false);
    }
  };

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
      });
      setForm(updated);
      setMyProfile(updated); // 侧边栏头像/昵称/用户菜单即时同步
      setMsg({ ok: true, text: t('settings.profile.saved') });
    } catch (err) {
      setMsg({
        ok: false,
        text: err instanceof Error ? err.message : t('settings.profile.saveFailed'),
      });
    } finally {
      setBusy(false);
    }
  };

  if (!loaded || !form) {
    return (
      <div className="pf-wrap">
        <div className="pf-skeleton" style={{ margin: 0 }} />
        <p className="psub" style={{ margin: '12px 4px 4px' }}>
          {loaded ? t('settings.profile.loadFailed') : t('common.loading')}
        </p>
      </div>
    );
  }

  const heroSub =
    [form.title, form.department].filter(Boolean).join(' · ') || t('settings.profile.noTitleDept');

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
          disabled={avBusy}
          onClick={() => setPickerOpen(true)}
        >
          {avBusy ? t('settings.profile.avatarSaving') : t('settings.profile.changeAvatar')}
        </button>
      </div>

      <form onSubmit={save} className="pf-form">
        {/* ---- 基本信息 ---- */}
        <div className="pf-section">
          <div className="pf-sec-head">
            <Icon name="user" size="sm" />
            <span>{t('settings.profile.basicInfo')}</span>
          </div>
          <div className="pf-grid">
            <div className="pf-field">
              <span className="pf-label">{t('settings.profile.nickname')}</span>
              <input
                value={form.display_name}
                onChange={(e) => set('display_name', e.target.value)}
                placeholder={t('settings.profile.nicknamePlaceholder')}
                maxLength={32}
                disabled={busy}
                required
              />
            </div>
            <div className="pf-field">
              <span className="pf-label">{t('settings.profile.gender')}</span>
              <select
                value={form.gender}
                onChange={(e) => set('gender', e.target.value)}
                disabled={busy}
              >
                <option value="">{t('settings.profile.notSet')}</option>
                <option value="male">{t('settings.profile.male')}</option>
                <option value="female">{t('settings.profile.female')}</option>
              </select>
            </div>
            <div className="pf-field">
              <span className="pf-label">{t('settings.profile.birthday')}</span>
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
              <span className="pf-label">{t('settings.profile.department')}</span>
              <input
                value={form.department}
                placeholder={t('settings.profile.departmentPlaceholder')}
                disabled
                title={t('settings.profile.departmentReadonly')}
              />
            </div>
            <div className="pf-field">
              <span className="pf-label">{t('settings.profile.jobTitle')}</span>
              <input
                value={form.title}
                onChange={(e) => set('title', e.target.value)}
                placeholder={t('settings.profile.jobTitlePlaceholder')}
                maxLength={32}
                disabled={busy}
              />
            </div>
            <div className="pf-field">
              <span className="pf-label">{t('settings.profile.account')}</span>
              <input
                value={form.username}
                disabled
                title={t('settings.profile.accountReadonly')}
              />
            </div>
          </div>
        </div>

        {/* ---- 联系方式 ---- */}
        <div className="pf-section">
          <div className="pf-sec-head">
            <Icon name="phone" size="sm" />
            <span>{t('settings.profile.contactInfo')}</span>
          </div>
          <div className="pf-grid">
            <div className="pf-field">
              <span className="pf-label">{t('settings.profile.phone')}</span>
              <input
                value={form.phone}
                onChange={(e) => set('phone', e.target.value)}
                placeholder={t('settings.profile.optional')}
                maxLength={20}
                disabled={busy}
              />
            </div>
            <div className="pf-field">
              <span className="pf-label">{t('settings.profile.landline')}</span>
              <input
                value={form.landline}
                onChange={(e) => set('landline', e.target.value)}
                placeholder={t('settings.profile.landlinePlaceholder')}
                maxLength={20}
                disabled={busy}
              />
            </div>
            <div className="pf-field pf-wide">
              <span className="pf-label">{t('settings.profile.email')}</span>
              <input
                type="email"
                value={form.email}
                onChange={(e) => set('email', e.target.value)}
                placeholder={t('settings.profile.optional')}
                maxLength={64}
                disabled={busy}
              />
            </div>
          </div>
          <p className="pf-privacy-hint">
            <Icon name="lock" size="xs" /> {t('settings.profile.privacyHint')}
          </p>
        </div>

        {/* ---- 个性签名 ---- */}
        <div className="pf-section">
          <div className="pf-sec-head">
            <Icon name="smile" size="sm" />
            <span>{t('settings.profile.bioTitle')}</span>
          </div>
          <div className="pf-field">
            <span className="pf-label">
              {t('settings.profile.bioLabel')}
              <span className="pf-count">{form.bio.length}/120</span>
            </span>
            <textarea
              value={form.bio}
              onChange={(e) => set('bio', e.target.value.slice(0, 120))}
              placeholder={t('settings.profile.optional')}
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
          <span className="pf-foot-hint">{t('settings.profile.footHint')}</span>
          <button type="submit" className="btn" disabled={busy}>
            {busy ? t('settings.profile.saving') : t('settings.profile.save')}
          </button>
        </div>
      </form>

      {pickerOpen && (
        <AvatarPickerModal
          name={form.display_name || form.username}
          value={{ avatar: form.avatar, color: form.avatar_color }}
          onClose={() => setPickerOpen(false)}
          onApply={(sel) => {
            void applyAvatar(sel);
          }}
        />
      )}
    </div>
  );
}
