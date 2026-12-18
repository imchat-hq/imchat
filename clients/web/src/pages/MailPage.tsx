import { useEffect, useReducer, useRef, useState, type FormEvent, type MouseEvent as ReactMouseEvent } from 'react';
import {
  createLabel,
  deleteMessage,
  deleteLabel,
  downloadAttachment,
  getCapabilities,
  getMailAccount,
  getMessage,
  isMailNotConfigured,
  listFolders,
  listLabels,
  listMessages,
  moveMessage,
  saveMailAccount,
  saveDraft,
  sendMessage,
  setFlagged,
  setMessageLabel,
  testMailAccount,
  MAIL_ACCOUNT_UPDATED_EVENT,
  MAIL_NEW_EVENT,
  MAIL_TEST_KIND_KEYS,
  type LabelTone,
  type MailAccount,
  type MailAccountInput,
  type MailCapabilities,
  type MailLabel,
  type MailFolder,
  type MailMessage,
  type MailSummary,
} from '../api/mail';
import {
  clearMailCache,
  mailCacheEnabled,
  openMailCache,
  type MailCache,
} from '../api/mailCache';
import { MAIL_PREFS_CHANGED_EVENT } from '../alerts/mailPrefs';
import { useAuth } from '../auth/AuthContext';
import { uuid } from '../utils/uuid';
import Avatar from '../components/Avatar';
import Icon from '../components/Icons';
import PageHeader from '../components/PageHeader';
import RichTextEditor from '../components/RichTextEditor';
import { useOpenSettings } from '../components/SettingsModal';
import { ContextMenu, copyText, useContextMenu } from '../ui';
import type { ContextMenuItem } from '../ui';
import { useI18n, msg as i18nMsg, type MessageKey } from '../i18n';
import MailComposer, { type Draft } from './MailComposer';
import './maildesk.css';

const tones: [LabelTone, string][] = [['clay', '#6366F1'], ['olive', '#10B981'], ['slate', '#0EA5E9'], ['plum', '#8B5CF6']];
const folders: ReadonlyArray<{ id: string; labelKey: MessageKey; icon: string }> = [
  { id: 'inbox', labelKey: 'mail.folder.inbox', icon: 'inbox' },
  { id: 'starred', labelKey: 'mail.folder.starred', icon: 'star' },
  { id: 'sent', labelKey: 'mail.folder.sent', icon: 'send' },
  { id: 'drafts', labelKey: 'mail.folder.drafts', icon: 'edit' },
  { id: 'archive', labelKey: 'mail.folder.archive', icon: 'archive' },
  { id: 'trash', labelKey: 'mail.folder.trash', icon: 'trash' },
];
const filters: ReadonlyArray<{ id: string; labelKey: MessageKey }> = [
  { id: 'all', labelKey: 'mail.filter.all' },
  { id: 'unread', labelKey: 'mail.filter.unread' },
  { id: 'starred', labelKey: 'mail.filter.starred' },
];
const dayGroups: MessageKey[] = ['mail.day.today', 'mail.day.yesterday', 'mail.day.earlier'];

function unconfiguredAccount(): MailAccount {
  return {
    configured: false,
    email: '',
    imap_host: '',
    imap_port: 993,
    smtp_host: '',
    smtp_port: 465,
    username: '',
    password_set: false,
  };
}

/** 常见邮箱服务商预设（QQ 需使用授权码） */
function serverPreset(email: string): { imap: string; smtp: string } | null {
  const domain = email.split('@')[1]?.trim().toLowerCase();
  switch (domain) {
    case 'qq.com':
      return { imap: 'imap.qq.com', smtp: 'smtp.qq.com' };
    case '163.com':
      return { imap: 'imap.163.com', smtp: 'smtp.163.com' };
    case '126.com':
      return { imap: 'imap.126.com', smtp: 'smtp.126.com' };
    case 'gmail.com':
      return { imap: 'imap.gmail.com', smtp: 'smtp.gmail.com' };
    case 'outlook.com':
    case 'hotmail.com':
      return { imap: 'outlook.office365.com', smtp: 'smtp.office365.com' };
    default:
      return null;
  }
}

async function fetchMailbox(folder: MailFolder, q?: string) {
  const messages = new Map<string, MailSummary>();
  const limit = 200;
  for (let offset = 0; ; offset += limit) {
    const result = await listMessages({ folder, q, limit, offset });
    result.messages.forEach(message => messages.set(message.id, message));
    if (!result.messages.length || offset + result.messages.length >= result.total) return [...messages.values()];
  }
}

/** 服务端有文件夹的集合：星标不是文件夹，是 flag 视图 */
const FETCH_FOLDERS: MailFolder[] = ['inbox', 'sent', 'drafts', 'archive', 'trash'];

async function fetchAllFolders() {
  const lists = await Promise.all(FETCH_FOLDERS.map(folder => fetchMailbox(folder).catch(() => [])));
  const merged = new Map<string, MailSummary>();
  lists.flat().forEach(mail => merged.set(mail.id, mail));
  return [...merged.values()].sort((a, b) => b.ts - a.ts);
}

function dayLabel(ts: number): MessageKey {
  const today = new Date();
  const date = new Date(ts).toDateString();
  if (date === today.toDateString()) return 'mail.day.today';
  today.setDate(today.getDate() - 1);
  if (date === today.toDateString()) return 'mail.day.yesterday';
  return 'mail.day.earlier';
}

export default function MailPage() {
  const { me } = useAuth();
  return me && <MailDesk key={me.user_id} userId={me.user_id} username={me.username} displayName={me.username} />;
}

function MailDesk({ userId, username, displayName }: { userId: string; username: string; displayName: string }) {
  const { t, formatDateTime } = useI18n();
  const key = `eim.maildesk.${userId}`;
  const { open: openSettings } = useOpenSettings();
  const clock = (ts: number) => formatDateTime(ts, { hour: '2-digit', minute: '2-digit' });
  const fullDate = (ts: number) => formatDateTime(ts, { dateStyle: 'medium', timeStyle: 'short' });
  const monthDay = (ts: number) => formatDateTime(ts, { month: 'numeric', day: 'numeric' });
  const fromLabel = (mail: MailSummary) => mail.folder === 'sent'
    ? t('mail.fromTo', { recipients: mail.to.map(person => person.name || person.addr).join(t('mail.addSeparator')) })
    : mail.from.name || mail.from.addr;
  const [labels, setLabels] = useState<MailLabel[]>([]);
  const [messages, setMessages] = useState<MailSummary[]>([]);
  const [domain, setDomain] = useState('eim.demo');
  const [mode, setMode] = useState<'demo' | 'bridge'>('demo');
  const [account, setAccount] = useState<MailAccount | null>(null);
  const [caps, setCaps] = useState<MailCapabilities | null>(null);
  const [view, setView] = useState('inbox');
  const [filter, setFilter] = useState('all');
  const [query, setQuery] = useState('');
  const [bodyMatches, setBodyMatches] = useState<{ term: string; ids: Set<string> }>();
  const [checked, setChecked] = useState<string[]>([]);
  const [selected, setSelected] = useState<MailMessage | null>(null);
  const [opening, setOpening] = useState('');
  const [compose, setCompose] = useState<Draft>();
  const [labelInput, setLabelInput] = useState('');
  const [labelTone, setLabelTone] = useState<LabelTone>('clay');
  const [addingLabel, setAddingLabel] = useState(false);
  const [addingTag, setAddingTag] = useState(false);
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState('');
  /** 同样的文案连续出现时也要重置计时，因此额外记一个序号（useState 同值不触发渲染） */
  const [noticeTick, bumpNotice] = useReducer((n: number) => n + 1, 0);
  /** 右下角操作提示：显示后自动消失，避免删信/存草稿后一直挂着 */
  const flash = (message: string) => {
    setNotice(message);
    bumpNotice();
  };
  // 操作提示 3.4 秒后自动消失；同一文案连续出现时靠 noticeTick 重置计时
  useEffect(() => {
    if (!notice) return;
    const timer = window.setTimeout(() => setNotice(''), 3400);
    return () => window.clearTimeout(timer);
  }, [notice, noticeTick]);
  const [confirmAsk, setConfirmAsk] = useState<{
    title: string; message: string; confirmText: string; confirmLabel: string; action: () => void;
  } | null>(null);
  const [revision, refresh] = useState(0);
  const searchRef = useRef<HTMLInputElement>(null);
  const root = useRef<HTMLDivElement>(null);
  /** 邮件行右键菜单（只挂列表行，不拦截全局 contextmenu） */
  const { menu, openMenu, closeMenu } = useContextMenu();
  const readerRequest = useRef(0);
  const savingDraft = useRef(false);
  /** 本机加密缓存；未开启或不可用时为 null */
  const cache = useRef<MailCache | null>(null);
  /** 变化时重新打开本机缓存（换绑邮箱、设置里重新开启缓存） */
  const [cacheEpoch, reopenCache] = useReducer((n: number) => n + 1, 0);
  const term = query.trim().toLowerCase();
  const mailboxReady = mode === 'demo' || !!account?.configured;
  const address = account?.configured ? account.email : `${username}@${domain}`;
  const headerAddress = mode === 'bridge' && !mailboxReady ? t('mail.unbound') : address;
  const mailDomain = address.includes('@') ? address.split('@')[1] : domain;

  // 标签来自服务端（不再写本地存储），换浏览器/换设备同一账号看到的是同一套
  useEffect(() => {
    let active = true;
    void listLabels()
      .then(items => { if (active) setLabels(items); })
      .catch(() => { if (active) setLabels([]); });
    return () => { active = false; };
  }, [key, revision]);

  useEffect(() => {
    let active = true;
    setLoading(true);
    void (async () => {
      try {
        const folders = await listFolders();
        if (!active) return;
        setDomain(folders.demo_domain);
        if (folders.mode === 'bridge') {
          const acct = await getMailAccount();
          if (!active) return;
          setAccount(acct);
          setMode('bridge');
          if (!acct.configured) {
            setMessages([]);
            return;
          }
        } else {
          setAccount(null);
          setMode('demo');
        }
        const all = await fetchAllFolders();
        if (!active) return;
        setMessages(all);
        void cache.current?.putList(all);
      } catch (error) {
        if (!active) return;
        if (isMailNotConfigured(error)) {
          setMode('bridge');
          setAccount((current) => current ?? unconfiguredAccount());
          setMessages([]);
        } else if (cache.current) {
          flash(t('mail.refreshFailedCache'));
        } else {
          flash(error instanceof Error ? error.message : t('mail.loadFailed'));
        }
      } finally {
        if (active) setLoading(false);
      }
    })();
    return () => { active = false; };
  }, [revision]);

  // 本机加密缓存：先取出上次看到的邮件列表立即显示，网络刷新完成后再覆盖
  useEffect(() => {
    if (!mailCacheEnabled()) return;
    let active = true;
    let opened: MailCache | null = null;
    void openMailCache(userId)
      .then((handle) => {
        opened = handle;
        if (!active || !handle) return null;
        cache.current = handle;
        return handle.getList();
      })
      .then((list) => {
        // 网络已经先返回时不覆盖
        if (active && list?.length) setMessages(current => (current.length ? current : list));
      });
    return () => {
      active = false;
      opened?.close();
      if (cache.current === opened) cache.current = null;
    };
  }, [userId, cacheEpoch]);

  // 列表有变化（已读、星标、删除、新邮件）后写回本机缓存
  useEffect(() => {
    if (!loading) void cache.current?.putList(messages);
  }, [messages, loading]);

  // 换绑/解绑邮箱：旧邮箱的缓存不再适用，清空后重新建立；
  // 设置里关闭本机缓存：立即清空
  useEffect(() => {
    let active = true;
    const dropCache = async () => {
      cache.current?.close();
      cache.current = null;
      await clearMailCache(userId);
    };
    const onAccount = () => {
      void dropCache().then(() => { if (active) reopenCache(); });
      refresh(value => value + 1);
    };
    const onPrefs = () => {
      if (mailCacheEnabled()) reopenCache();
      else void dropCache();
    };
    window.addEventListener(MAIL_ACCOUNT_UPDATED_EVENT, onAccount);
    window.addEventListener(MAIL_PREFS_CHANGED_EVENT, onPrefs);
    return () => {
      active = false;
      window.removeEventListener(MAIL_ACCOUNT_UPDATED_EVENT, onAccount);
      window.removeEventListener(MAIL_PREFS_CHANGED_EVENT, onPrefs);
    };
  }, []);

  // 停留在邮件页时收到新邮件：直接插到列表顶部，不重新拉取所有文件夹
  useEffect(() => {
    const handler = (event: Event) => {
      const fresh = (event as CustomEvent<{ fresh: MailSummary[] }>).detail?.fresh ?? [];
      if (!fresh.length) return;
      const ids = new Set(fresh.map(mail => mail.id));
      setMessages(current => [...fresh, ...current.filter(mail => !ids.has(mail.id))]);
      flash(i18nMsg('mail.newMailsReceived', { count: fresh.length }));
    };
    window.addEventListener(MAIL_NEW_EVENT, handler);
    return () => window.removeEventListener(MAIL_NEW_EVENT, handler);
  }, []);

  // 能力单独探测：只影响归档按钮的可用态，不阻塞列表
  useEffect(() => {
    if (!mailboxReady) return;
    let active = true;
    void getCapabilities().then(value => { if (active) setCaps(value); }).catch(() => {});
    return () => { active = false; };
  }, [mailboxReady, revision]);

  useEffect(() => {
    if (!term || view === 'drafts') return;
    let active = true;
    const timer = window.setTimeout(() => {
      void Promise.all([fetchMailbox('inbox', term), fetchMailbox('sent', term)]).then(([inbox, sent]) => {
        if (active) setBodyMatches({ term, ids: new Set([...inbox, ...sent].map(mail => mail.id)) });
      }).catch((error: Error) => { if (active) flash(error.message); });
    }, 250);
    return () => { active = false; window.clearTimeout(timer); };
  }, [term, view, revision]);

  // 列表刷新后把星标/已读同步回阅读区，避免阅读器显示旧状态
  useEffect(() => {
    if (!selected) return;
    const fresh = messages.find(mail => mail.id === selected.id);
    if (!fresh) return;
    if (fresh.flagged === selected.flagged && fresh.read === selected.read) return;
    setSelected(current => current && current.id === fresh.id
      ? { ...current, flagged: fresh.flagged, read: fresh.read }
      : current);
  }, [messages, selected]);

  function newMail(preset: Partial<Draft> = {}) {
    setCompose({ id: uuid(), to: [], subject: '', body: '', updated: Date.now(), ...preset });
  }

  useEffect(() => {
    function shortcut(event: KeyboardEvent) {
      if (!mailboxReady) return;
      if (event.defaultPrevented || event.isComposing || event.ctrlKey || event.metaKey || event.altKey || compose) return;
      const target = event.target;
      if (!(target instanceof HTMLElement) || (target !== document.body && !root.current?.contains(target)) ||
          target.closest('input, textarea, select, button, [contenteditable]')) return;
      if (event.key === '/') {
        event.preventDefault();
        searchRef.current?.focus();
      }
      if (event.key.toLowerCase() === 'c') {
        event.preventDefault();
        newMail();
      }
    }
    document.addEventListener('keydown', shortcut);
    return () => document.removeEventListener('keydown', shortcut);
  }, [compose, mailboxReady]);

  // 文件夹归属直接来自服务端：星标是 \Flagged，回收站/归档是服务器文件夹，前端不再本地记账
  const inFolder = (mail: MailSummary, folder: string) => {
    if (folder === 'starred') return mail.flagged && mail.folder !== 'trash';
    if (folder.startsWith('label:')) return mail.folder !== 'trash' && (mail.labels ?? []).includes(folder.slice(6));
    // 归档：服务器无 Archive 文件夹时服务端用数据库标记合成，邮件的 folder 仍是收件箱
    if (folder === 'archive') return mail.archived === true || mail.folder === 'archive';
    if (folder === 'inbox') return mail.folder === 'inbox' && mail.archived !== true;
    return mail.folder === folder;
  };
  const matches = messages.filter(mail => inFolder(mail, view) &&
    ((bodyMatches?.term === term && bodyMatches.ids.has(mail.id)) ||
      [mail.subject, mail.preview, mail.from.name, mail.from.addr, ...mail.to.flatMap(person => [person.name, person.addr])]
        .some(text => text.toLowerCase().includes(term))));
  const visible = matches.filter(mail => filter === 'all' || (filter === 'unread' ? !mail.read : mail.flagged));
  const drafts = messages.filter(mail => inFolder(mail, 'drafts') &&
    [mail.subject, mail.preview, ...mail.to.flatMap(person => [person.name, person.addr])]
      .some(text => text.toLowerCase().includes(term))).sort((a, b) => b.ts - a.ts);
  const draftCount = messages.filter(mail => inFolder(mail, 'drafts')).length;
  const selectedIds = checked.filter(id => visible.some(mail => mail.id === id));
  const inboxMessages = messages.filter(mail => inFolder(mail, 'inbox'));
  const unread = inboxMessages.filter(mail => !mail.read).length;
  const sentCount = messages.filter(mail => inFolder(mail, 'sent')).length;
  const starredCount = messages.filter(mail => inFolder(mail, 'starred')).length;
  const trashCount = messages.filter(mail => inFolder(mail, 'trash')).length;
  /** 归档可用：服务器有 Archive 就真移动，没有则落服务端数据库（仅本应用可见） */
  const canArchive = mode === 'demo' || caps?.archive === 'server' || caps?.archive === 'database';
  const archiveLabel = canArchive ? t('mail.archive')
    : t('mail.archiveUnavailableLabel');
  const title = folders.find(folder => folder.id === view)?.labelKey
    ? t(folders.find(folder => folder.id === view)!.labelKey)
    : view.slice(6);
  const selectedIndex = visible.findIndex(mail => mail.id === selected?.id);
  const unreadPercent = inboxMessages.length ? Math.round(unread * 100 / inboxMessages.length) : 0;
  const toneOf = (label: string) => (labels.find(item => item.name === label)?.tone as LabelTone | undefined)
    ?? tones[Math.max(0, labels.findIndex(item => item.name === label)) % tones.length][0];

  function closeReader() {
    readerRequest.current += 1;
    setSelected(null);
    setOpening('');
    setAddingTag(false);
  }

  function changeView(folder: string) {
    setView(folder);
    setFilter('all');
    setChecked([]);
    closeReader();
  }

  async function open(mail: MailSummary) {
    const request = ++readerRequest.current;
    setOpening(mail.id);
    setAddingTag(false);
    // 本机缓存里有这封邮件：先显示，网络取回后再覆盖
    const cached = await cache.current?.getMessage(mail.id);
    if (cached && request === readerRequest.current) {
      setSelected(cached);
      setOpening('');
    }
    try {
      const message = await getMessage(mail.id);
      setMessages(current => current.map(item => item.id === message.id ? { ...item, read: message.read } : item));
      if (request === readerRequest.current) setSelected(message);
      void cache.current?.putMessage(message);
    } catch (err) {
      if (request !== readerRequest.current) return;
      if (cached) {
        flash(t('mail.refreshFailedCache'));
      } else if (isMailNotConfigured(err)) {
        setMode('bridge');
        setAccount((current) => current ?? unconfiguredAccount());
        setMessages([]);
      } else {
        flash(err instanceof Error ? err.message : t('mail.openFailed'));
      }
    } finally {
      if (request === readerRequest.current) setOpening('');
    }
  }

  /** 星标：写邮件服务器 \Flagged，失败回滚（不再写本地存储） */
  async function toggleStar(mail: MailSummary) {
    const next = !mail.flagged;
    setMessages(current => current.map(item => item.id === mail.id ? { ...item, flagged: next } : item));
    if (selected?.id === mail.id) setSelected(current => current ? { ...current, flagged: next } : current);
    try {
      await setFlagged(mail.id, next);
      flash(next ? t('mail.starredSynced') : t('mail.unstarred'));
    } catch (err) {
      setMessages(current => current.map(item => item.id === mail.id ? { ...item, flagged: mail.flagged } : item));
      if (selected?.id === mail.id) setSelected(current => current ? { ...current, flagged: mail.flagged } : current);
      flash(err instanceof Error ? err.message : t('mail.starFailed'));
    }
  }

  /** 新建标签：写服务端（重名由后端拒绝） */
  async function addLabel(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const name = labelInput.trim();
    if (!name) return;
    if (labels.some(item => item.name === name)) {
      flash(t('mail.labelExists'));
      return;
    }
    try {
      const created = await createLabel(name, labelTone);
      setLabels(current => [...current, created]);
      setLabelInput('');
      setLabelTone('clay');
      setAddingLabel(false);
      flash(t('mail.labelCreated', { name }));
    } catch (error) {
      flash(error instanceof Error ? error.message : t('mail.labelCreateFailed'));
    }
  }

  /** 打标签 / 取消：写服务端，成功后同步列表与阅读区 */
  async function toggleLabel(id: string, label: string) {
    const mail = messages.find(item => item.id === id) ?? (selected?.id === id ? selected : undefined);
    const on = !(mail?.labels ?? []).includes(label);
    const apply = (next: string[]) => {
      setMessages(current => current.map(item => item.id === id ? { ...item, labels: next } : item));
      setSelected(current => current && current.id === id ? { ...current, labels: next } : current);
    };
    const before = mail?.labels ?? [];
    apply(on ? [...before, label] : before.filter(item => item !== label));
    try {
      const result = await setMessageLabel(id, label, on);
      apply(result.labels);
      setLabels(current => current.map(item => item.name === label
        ? { ...item, count: Math.max(0, item.count + (on ? 1 : -1)) } : item));
    } catch (error) {
      apply(before);
      flash(error instanceof Error ? error.message : t('mail.labelOpFailed'));
    }
  }

  /** 删除标签：只删标签与关联，邮件本身不受影响 */
  function askRemoveLabel(name: string) {
    setConfirmAsk({
      title: t('mail.deleteLabel'),
      message: t('mail.deleteLabelMessage', { name }),
      confirmText: t('mail.deleteLabel'),
      confirmLabel: t('mail.confirmDeleteLabel', { name }),
      action: () => void doRemoveLabel(name),
    });
  }

  async function doRemoveLabel(name: string) {
    setConfirmAsk(null);
    try {
      await deleteLabel(name);
      setLabels(current => current.filter(item => item.name !== name));
      setMessages(current => current.map(item => ({
        ...item, labels: (item.labels ?? []).filter(label => label !== name),
      })));
      if (view === `label:${name}`) changeView('inbox');
      flash(t('mail.labelDeleted', { name }));
    } catch (error) {
      flash(error instanceof Error ? error.message : t('mail.labelDeleteFailed'));
    }
  }

  /**
   * 移动邮件：回收站 / 归档 / 还原，全部走邮件服务器。
   *
   * 移动后邮件在新文件夹里会拿到新 id，因此从当前列表移除并重新拉取，
   * 不能在前端“假装”它换了个文件夹（旧 id 之后会 404）。
   */
  async function move(ids: string[], next?: MailFolder) {
    if (busy || !ids.length) return;
    const target: MailFolder = next ?? 'inbox';
    if (target === 'archive' && !canArchive) {
      flash(t('mail.archiveUnavailable'));
      return;
    }
    setBusy(true);
    const results = await Promise.allSettled(ids.map(id => moveMessage(id, target)));
    const done = ids.filter((_, index) => results[index].status === 'fulfilled');
    const archivedInDb = results.some(result => result.status === 'fulfilled'
      && (result.value as { mode?: string }).mode === 'database');
    const failed = results.filter(result => result.status === 'rejected')
      .map(result => (result as PromiseRejectedResult).reason as unknown);
    setMessages(current => current.filter(mail => !done.includes(mail.id)));
    setChecked([]);
    if (done.includes(selected?.id ?? '') || done.includes(opening)) closeReader();
    if (done.length) {
      const base = target === 'trash' ? t('mail.movedToTrash', { count: done.length })
        : target === 'archive' ? t('mail.archivedCount', { count: done.length })
        : t('mail.restoredCount', { count: done.length });
      flash(archivedInDb && target === 'archive' ? t('mail.archivedDbSuffix', { base }) : base);
      refresh(value => value + 1);
    }
    const error = failed.find(item => item instanceof Error) as Error | undefined;
    if (error) flash(error.message);
    setBusy(false);
  }

  async function permanentlyDelete(ids: string[]) {
    if (busy || !ids.length) return;
    setConfirmAsk({
      title: t('mail.deleteMail'),
      message: t('mail.deleteMailsMessage', { count: ids.length }),
      confirmText: t('mail.delete'),
      confirmLabel: t('mail.confirmDelete'),
      action: () => void doPermanentlyDelete(ids),
    });
  }

  async function doPermanentlyDelete(ids: string[]) {
    setConfirmAsk(null);
    setBusy(true);
    const results = await Promise.allSettled(ids.map(deleteMessage));
    const removed = ids.filter((_, index) => results[index].status === 'fulfilled');
    setMessages(current => current.filter(mail => !removed.includes(mail.id)));
    if (removed.includes(selected?.id ?? '') || removed.includes(opening)) closeReader();
    setChecked(current => current.filter(id => !removed.includes(id)));
    flash(t('mail.deleteSubmitted', { removed: removed.length, total: ids.length }));
    setBusy(false);
  }

  function respond(message: MailMessage, reply: boolean) {
    const subject = message.subject.replace(/^(回复|转发|re|fwd?)[:：]\s*/i, '');
    newMail({
      to: reply ? [message.from] : [],
      subject: reply ? t('mail.replySubject', { subject }) : t('mail.forwardSubject', { subject }),
      body: t('mail.quotedBody', {
        from: `${message.from.name} <${message.from.addr}>`,
        time: fullDate(message.ts),
        subject: message.subject,
        body: message.body,
      }),
    });
  }

  async function reloadDrafts() {
    const list = await fetchMailbox('drafts');
    setMessages(current => [...current.filter(mail => mail.folder !== 'drafts'), ...list].sort((a, b) => b.ts - a.ts));
  }

  async function editDraft(id: string) {
    setOpening(id);
    try {
      const message = await getMessage(id);
      setCompose({ id: message.id, to: message.to, subject: message.subject, body: message.body, updated: message.ts });
    } catch (err) {
      flash(err instanceof Error ? err.message : t('mail.openDraftFailed'));
    } finally {
      setOpening('');
    }
  }

  async function discardDraft(id: string) {
    setCompose(undefined);
    if (!drafts.some(draft => draft.id === id)) return;
    try {
      await deleteMessage(id);
      await reloadDrafts();
    } catch (err) {
      flash(err instanceof Error ? err.message : t('mail.draftCleanupFailed'));
    }
  }

  function removeDraft(draft: MailSummary) {
    const subject = draft.subject || t('mail.noSubject');
    setConfirmAsk({
      title: t('mail.deleteDraft'),
      message: t('mail.deleteDraftMessage', { subject }),
      confirmText: t('mail.deleteDraft'),
      confirmLabel: t('mail.confirmDeleteDraft', { subject }),
      action: () => void doRemoveDraft(draft),
    });
  }

  async function doRemoveDraft(draft: MailSummary) {
    setConfirmAsk(null);
    try {
      await deleteMessage(draft.id);
      setMessages(current => current.filter(mail => mail.id !== draft.id));
      if (compose?.id === draft.id) setCompose(undefined);
      flash(t('mail.draftDeleted'));
    } catch (err) {
      flash(err instanceof Error ? err.message : t('mail.deleteDraftFailed'));
    }
  }

  const renderLabels = (mail: MailSummary) => (mail.labels ?? [])
    .map(label => <span className={`maildesk-tag ${toneOf(label)}`} key={label}>{label}</span>);

  const actionButtons = (ids: string[]) => view === 'trash' ? <>
    <MailAction icon="restore" label={t('mail.restoreToInbox')} disabled={busy} onClick={() => void move(ids)} />
    <MailAction icon="trash" label={t('mail.deleteMail')} disabled={busy} onClick={() => void permanentlyDelete(ids)} />
  </> : view === 'archive' ? <>
    <MailAction icon="restore" label={t('mail.restoreToInbox')} disabled={busy} onClick={() => void move(ids)} />
    <MailAction icon="trash" label={t('mail.moveToTrash')} disabled={busy} onClick={() => void move(ids, 'trash')} />
  </> : <>
    <MailAction icon="archive" label={archiveLabel}
      disabled={busy || !canArchive} onClick={() => void move(ids, 'archive')} />
    <MailAction icon="trash" label={t('mail.moveToTrash')} disabled={busy} onClick={() => void move(ids, 'trash')} />
  </>;

  /**
   * 邮件行右键菜单：只复用已有的移动 / 永久删除 / 剪贴板能力。
   * 服务端没有「标记未读」接口（已读只由读取邮件时隐式置位），故不提供已读/未读切换。
   */
  const openMailMenu = (event: ReactMouseEvent, mail: MailSummary) => {
    const items: ContextMenuItem[] = [];
    if (view === 'trash') {
      items.push({ id: 'restore', label: t('mail.restoreToInbox'), disabled: busy, onSelect: () => void move([mail.id]) });
      items.push({ id: 'purge', label: t('mail.deleteMail'), danger: true, disabled: busy, onSelect: () => void permanentlyDelete([mail.id]) });
    } else if (view === 'archive') {
      items.push({ id: 'restore', label: t('mail.restoreToInbox'), disabled: busy, onSelect: () => void move([mail.id]) });
      items.push({ id: 'trash', label: t('mail.moveToTrash'), danger: true, disabled: busy, onSelect: () => void move([mail.id], 'trash') });
    } else {
      items.push({ id: 'archive', label: archiveLabel, disabled: busy || !canArchive, onSelect: () => void move([mail.id], 'archive') });
      items.push({ id: 'trash', label: t('mail.moveToTrash'), danger: true, disabled: busy, onSelect: () => void move([mail.id], 'trash') });
    }
    // 复制的对象：收到的邮件复制发件人，已发送的邮件复制收件人
    const outgoing = mail.folder === 'sent';
    const person = outgoing ? mail.to.map(item => item.addr).join(t('mail.addSeparator')) : mail.from.addr;
    items.push({
      id: 'copy-subject',
      label: t('mail.copySubject'),
      disabled: !mail.subject,
      onSelect: () => void copyText(mail.subject).then(ok => flash(ok ? t('mail.subjectCopied') : t('mail.copyFailed'))),
    });
    items.push({
      id: 'copy-person',
      label: outgoing ? t('mail.copyRecipients') : t('mail.copySender'),
      disabled: !person,
      onSelect: () => void copyText(person).then(ok => flash(ok ? t('mail.copied') : t('mail.copyFailed'))),
    });
    openMenu(event, items);
  };

  const labelForm = <form className="maildesk-label-form" onSubmit={addLabel}>
    <input autoFocus aria-label={t('mail.labelName')} placeholder={t('mail.newLabelName')} maxLength={10}
      value={labelInput} onChange={event => setLabelInput(event.target.value)} />
    <div className="maildesk-swatches" aria-label={t('mail.labelColor')}>
      {tones.map(([tone, color]) => <button key={tone} type="button" className="maildesk-swatch" title={tone}
        aria-label={t('mail.labelColorTone', { tone })} aria-pressed={labelTone === tone} style={{ ['--sw' as string]: color }}
        onClick={() => setLabelTone(tone)} />)}
    </div>
    <button className="maildesk-secondary" disabled={!labelInput.trim()}>{t('mail.create')}</button>
    <button className="maildesk-secondary" type="button" onClick={() => { setAddingLabel(false); setLabelInput(''); }}>{t('mail.cancel')}</button>
  </form>;

  return <div ref={root} className={`maildesk${selected || opening ? ' maildesk-reading' : ''}`}>
    <PageHeader
      icon="mail"
      title={t('mail.title')}
      subtitle={
        <>
          <span className="maildesk-address" title={headerAddress}>{headerAddress}</span>
          <span className="maildesk-environment">
            {mode === 'demo' ? t('mail.demoMailbox') : mailboxReady ? t('mail.boundMailbox') : t('mail.pleaseLogin')}
          </span>
        </>
      }
      actions={
        <>
          <label className="maildesk-search">
            <Icon name="search" />
            <input ref={searchRef} aria-label={t('mail.searchAria')} placeholder={t('mail.searchPlaceholder')} value={query}
              disabled={!mailboxReady}
              onChange={event => { setQuery(event.target.value); setChecked([]); }}
              onKeyDown={event => { if (event.key === 'Escape') setQuery(''); }} />
            {query ? <MailAction icon="close" label={t('mail.clearSearch')} onClick={() => setQuery('')} /> : <kbd>/</kbd>}
          </label>
          <button className="maildesk-primary maildesk-write" disabled={!mailboxReady} onClick={() => newMail()}><Icon name="edit" size="sm" /> {t('mail.compose')} <kbd>C</kbd></button>
        </>
      }
    />

    {mode === 'bridge' && !mailboxReady ? (
      account === null
        ? <p className="maildesk-empty" role="status">{t('mail.loadingMailbox')}</p>
        : <MailLoginCard onBound={() => refresh(value => value + 1)} onOpenSettings={() => openSettings('mail')} />
    ) : (
    <div className="maildesk-workspace">
      <aside className="maildesk-rail">
        <div className="maildesk-nav-label">{t('mail.navMailbox')}</div>
        <nav className="maildesk-folders" aria-label={t('mail.foldersAria')}>
          {folders.map(({ id, labelKey, icon }) => {
            const name = t(labelKey);
            const count = id === 'inbox' ? unread : id === 'drafts' ? draftCount
              : id === 'starred' ? starredCount : id === 'trash' ? trashCount : 0;
            return <button key={id} title={name} aria-label={name} aria-current={view === id ? 'page' : undefined} onClick={() => changeView(id)}>
              <span className={`maildesk-folder-ico ${id}`}><Icon name={icon} size="sm" /></span>
              <span>{name}</span>{count > 0 && <small className={id === 'inbox' ? 'hot' : ''}>{count}</small>}
            </button>;
          })}
        </nav>
        <div className="maildesk-label-head">
          <div className="maildesk-nav-label" style={{ paddingBottom: 4 }}>{t('mail.labelsNav')}</div>
          <MailAction icon="plus" label={t('mail.newLabel')} onClick={() => setAddingLabel(value => !value)} />
        </div>
        <nav className="maildesk-folders" aria-label={t('mail.labelsAria')}>
          {labels.length === 0 && !addingLabel && <button disabled><span>{t('mail.noLabels')}</span></button>}
          {labels.map(item => <button key={item.name} title={t('mail.labelTitle', { name: item.name, count: item.count })} aria-label={item.name} aria-current={view === `label:${item.name}` ? 'page' : undefined}
            onClick={() => changeView(`label:${item.name}`)}>
            <span className="maildesk-swatch" style={{ ['--sw' as string]: tones.find(([tone]) => tone === toneOf(item.name))?.[1] ?? '#B4683F' }} />
            <span>{item.name}</span>
          </button>)}
        </nav>
        <div className="maildesk-overview">
          <div className="maildesk-overview-ring" title={t('mail.inboxUnreadTitle', { unread, total: inboxMessages.length })} style={{ ['--p' as string]: unreadPercent }}>
            <span>{unread}</span>
          </div>
          <div className="maildesk-overview-body">
            <div className="maildesk-overview-top">
              <span className="maildesk-overview-title">{t('mail.inboxUnread')}</span>
              <span className="maildesk-overview-num">{unread} / {inboxMessages.length}</span>
            </div>
            <div className="maildesk-bar"><div className="maildesk-bar-fill" style={{ width: `${unreadPercent}%` }} /></div>
            <div className="maildesk-overview-note">{t('mail.overviewNote', { sent: sentCount, drafts: draftCount, labels: labels.length })}</div>
          </div>
        </div>
      </aside>

      <section className="maildesk-list" aria-label={t('mail.listAria')}>
        <header className="maildesk-list-head">
          <div className="maildesk-list-main">
            <div className="maildesk-folder-title">
              <h2>{title}</h2>
              <label className="maildesk-folder-switch">
                <select aria-label={t('mail.selectFolder')} value={view} onChange={event => changeView(event.target.value)}>
                  {folders.map(({ id, labelKey }) => <option key={id} value={id}>{t(labelKey)}</option>)}
                  {labels.map(item => <option key={item.name} value={`label:${item.name}`}>{item.name}</option>)}
                </select>
                <Icon name="chevron-down" size="xs" />
              </label>
            </div>
            <span className="maildesk-count">
              {view === 'drafts' ? t('mail.mailCount', { count: drafts.length }) :
                view === 'inbox' ? t('mail.inboxCounts', { unread, total: inboxMessages.length }) :
                t('mail.mailCount', { count: visible.length })}
            </span>
            <MailAction icon="tag" label={t('mail.newLabel')} onClick={() => setAddingLabel(value => !value)} />
            {view.startsWith('label:') && <MailAction icon="trash" label={t('mail.deleteLabel')}
              onClick={() => askRemoveLabel(view.slice(6))} />}
            <MailAction icon="refresh" label={t('mail.refreshMail')} disabled={loading} onClick={() => refresh(value => value + 1)} />
          </div>
          {addingLabel && <div className="maildesk-list-label-form">{labelForm}</div>}
          {view !== 'drafts' && <div className="maildesk-list-controls">
            <label className="maildesk-select-all" title={t('mail.selectAll')}>
              <input type="checkbox" aria-label={t('mail.selectAll')} disabled={!visible.length} checked={!!visible.length && selectedIds.length === visible.length}
                onChange={event => setChecked(event.target.checked ? visible.map(mail => mail.id) : [])} />
            </label>
            <div className="maildesk-filters" aria-label={t('mail.filterAria')}>
              {filters.map(({ id, labelKey }) => <button key={id} className="maildesk-chip" aria-pressed={filter === id}
                onClick={() => { setFilter(id); setChecked([]); }}>{t(labelKey)}
                {id === 'unread' && matches.some(mail => !mail.read) && <small>{matches.filter(mail => !mail.read).length}</small>}
              </button>)}
            </div>
          </div>}
        </header>
        <div className="maildesk-list-body">
          {loading && !messages.length ? <p className="maildesk-empty" role="status">{t('mail.loadingMessages')}</p> :
            view === 'drafts' ? drafts.length ? drafts.map(draft => <div className="maildesk-draft-item" key={draft.id}>
              <button className="maildesk-draft" onClick={() => void editDraft(draft.id)}>
                <Icon name="edit" /><span><strong>{draft.subject || t('mail.noSubject')}</strong><small>{draft.preview || draft.to.map(person => person.addr).join(t('mail.addSeparator'))}</small></span>
                <time>{monthDay(draft.ts)}</time>
              </button>
              <button className="maildesk-draft-delete" title={t('mail.deleteDraft')} aria-label={t('mail.deleteDraftAria', { subject: draft.subject || t('mail.noSubject') })}
                onClick={() => removeDraft(draft)}><Icon name="trash" size="sm" /></button>
            </div>) : <div className="maildesk-empty"><b>{t('mail.noDrafts')}</b><span>{t('mail.noDraftsHint')}</span></div> :
            visible.length === 0 ? <div className="maildesk-empty"><b>{query ? t('mail.noMatch') : t('mail.emptyMailbox')}</b><span>{query ? t('mail.noMatchHint') : t('mail.emptyMailboxHint')}</span></div> :
            dayGroups.map(group => {
              const rows = visible.filter(mail => dayLabel(mail.ts) === group);
              if (!rows.length) return null;
              return <section key={group}>
                <div className="maildesk-group-label"><span>{t(group)}</span><small>{rows.length}</small></div>
                {rows.map(mail => <div className="maildesk-row" key={mail.id}
                  data-selected={selected?.id === mail.id || opening === mail.id} data-unread={!mail.read} data-starred={mail.flagged}
                  onContextMenu={event => openMailMenu(event, mail)}>
                  <input type="checkbox" aria-label={t('mail.selectMail', { subject: mail.subject })} checked={checked.includes(mail.id)}
                    onChange={event => setChecked(current => event.target.checked ? [...current, mail.id] : current.filter(id => id !== mail.id))} />
                  <button className="maildesk-row-content" onClick={() => void open(mail)}>
                    <span className="maildesk-avatar" aria-hidden="true"><Avatar
                      name={mail.folder === 'sent' ? mail.to[0]?.name || mail.to[0]?.addr || t('mail.toFallback') : fromLabel(mail)}
                      size={34} /></span>
                    <span className="maildesk-row-text">
                      <span className="maildesk-row-head">
                        <strong>{fromLabel(mail)}</strong>{renderLabels(mail).slice(0, 1)}
                        <time>{group === 'mail.day.today' ? clock(mail.ts) : monthDay(mail.ts)}</time>
                      </span>
                      <span className="maildesk-subject">{!mail.read && <i aria-hidden="true" />}{mail.subject || t('mail.noSubject')}</span>
                      <small className="maildesk-snippet">{mail.preview}</small>
                    </span>
                  </button>
                  <button className="maildesk-star" aria-pressed={mail.flagged} aria-label={t('mail.starMail', { subject: mail.subject })}
                    onClick={() => void toggleStar(mail)}><Icon name="star" size="sm" /></button>
                </div>)}
              </section>;
            })}
        </div>
        {selectedIds.length > 0 && <div className="maildesk-bulk">
          <strong>{t('mail.selectedCount', { count: selectedIds.length })}</strong>
          {actionButtons(selectedIds)}
          <MailAction icon="close" label={t('mail.clearSelection')} onClick={() => setChecked([])} />
        </div>}
      </section>

      <section className="maildesk-reader" aria-label={t('mail.readerAria')}>
        {(selected || opening) && <header className="maildesk-reader-tools">
          <span className="maildesk-back"><MailAction icon="arrow-left" label={t('mail.backToList')} onClick={closeReader} /></span>
          <div className="maildesk-crumb">
            <b>{title}</b>
            <span>{selectedIndex >= 0 ? t('mail.positionOf', { index: selectedIndex + 1, total: visible.length }) : t('mail.readingLabel')}</span>
          </div>
          <div className="maildesk-message-position">
            <MailAction icon="chevron-left" label={t('mail.prevMail')} disabled={!!opening || selectedIndex < 1}
              onClick={() => void open(visible[selectedIndex - 1])} />
            <span>{selectedIndex >= 0 ? `${selectedIndex + 1} / ${visible.length}` : t('mail.mailLabel')}</span>
            <MailAction icon="chevron-right" label={t('mail.nextMail')} disabled={!!opening || selectedIndex < 0 || selectedIndex >= visible.length - 1}
              onClick={() => void open(visible[selectedIndex + 1])} />
          </div>
          {selected && !opening && <div className="maildesk-message-actions">
            {selected.folder === 'inbox' && <MailAction icon="reply" label={t('mail.reply')} onClick={() => respond(selected, true)} />}
            <MailAction icon="forward" label={t('mail.forward')} onClick={() => respond(selected, false)} />
            {!!labels.length && <MailAction icon="tag" label={t('mail.manageLabels')} pressed={addingTag}
              onClick={() => setAddingTag(value => !value)} />}
            <span className="maildesk-tool-divider" />
            {actionButtons([selected.id])}
          </div>}
        </header>}
        {opening ? <p className="maildesk-empty" role="status">{t('mail.openingMail')}</p> : selected ? <div className="maildesk-reader-scroll">
          <div className="maildesk-letter-flow">
            <article className="maildesk-letter">
              {(!!selected.labels?.length || !selected.read) && <div className="maildesk-letter-labels">
                {renderLabels(selected)}{!selected.read && <span className="maildesk-tag clay">{t('mail.filter.unread')}</span>}
              </div>}
              {addingTag && <div className="maildesk-tag-chooser">
                {labels.map(item => <label key={item.name}><input type="checkbox"
                  checked={selected.labels?.includes(item.name) ?? false} onChange={() => void toggleLabel(selected.id, item.name)} />{item.name}</label>)}
              </div>}
              <div className="maildesk-subject-line">
                <h1 className="maildesk-reader-subject">{selected.subject || t('mail.noSubject')}</h1>
                <button className="maildesk-action maildesk-subject-star" aria-label={t('mail.starCurrent')} aria-pressed={selected.flagged}
                  onClick={() => void toggleStar(selected)}><Icon name="star" /></button>
              </div>
              <div className="maildesk-sender">
                <Avatar name={selected.from.name || selected.from.addr} size={40} className="maildesk-sender-avatar" />
                <div className="maildesk-sender-details">
                  <strong>{selected.from.name || selected.from.addr}</strong>
                  {selected.from.name && <span>{selected.from.addr}</span>}
                  <div className="maildesk-recipient-line">{t('mail.recipientsLabel')} <span>{selected.to.map(person => person.addr).join(t('mail.addSeparator'))}</span></div>
                </div>
                <time dateTime={new Date(selected.ts).toISOString()}>{fullDate(selected.ts)}</time>
              </div>
              {selected.body_html
                ? <div className="maildesk-body maildesk-html"
                    // 内容已在服务端做白名单消毒（去脚本/内联事件）
                    dangerouslySetInnerHTML={{ __html: selected.body_html }} />
                : <div className="maildesk-body">{selected.body || t('mail.noBody')}</div>}
              {!!selected.attachments?.length && <div className="maildesk-letter-attachments">
                <b>{t('mail.attachmentsCount', { count: selected.attachments.length })}</b>
                <div className="maildesk-attachment-list">
                  {selected.attachments.map(item => (
                    <button key={item.index} type="button" className="maildesk-attachment"
                      title={t('mail.downloadAttachment', { name: item.name })}
                      onClick={() => void downloadAttachment(selected.id, item.index, item.name)}>
                      <Icon name="clip" size="sm" />
                      <span>{item.name}</span>
                      <small>{attachmentSize(item.size)}</small>
                    </button>
                  ))}
                </div>
              </div>}
            </article>
          </div>
          {selected.folder === 'inbox' && <QuickReply key={selected.id} message={selected}
            onSent={message => {
              setMessages(current => [message, ...current.filter(mail => mail.id !== message.id)]);
              flash(mode === 'demo' ? t('mail.replySavedDemo') : t('mail.replySent'));
            }} />}
        </div> : <div className="maildesk-reader-empty">
          <div className="maildesk-empty-art" aria-hidden="true">
            <i /><i /><i />
            <span className="maildesk-empty-glyph"><Icon name="mail" size="lg" /></span>
          </div>
          <b>{t('mail.emptyReaderTitle')}</b>
          <p>{t('mail.emptyReaderHintBefore')} <kbd>C</kbd> {t('mail.emptyReaderHintAfter')}</p>
          <div className="maildesk-empty-stats">
            <div><strong>{inboxMessages.length}</strong><span>{t('mail.folder.inbox')}</span></div>
            <div><strong>{unread}</strong><span>{t('mail.filter.unread')}</span></div>
            <div><strong>{starredCount}</strong><span>{t('mail.filter.starred')}</span></div>
          </div>
          {visible.length > 0 && <button className="maildesk-empty-cta" onClick={() => void open(visible[0])}>
            {t('mail.readLatest')} <Icon name="chevron-right" size="sm" />
          </button>}
        </div>}
      </section>
    </div>
    )}

    {notice && <div className="maildesk-notice" role="status">{notice}<button className="maildesk-action" aria-label={t('mail.closeNotice')} onClick={() => setNotice('')}><Icon name="close" size="sm" /></button></div>}
    {confirmAsk && <div className="maildesk-confirm-mask" onClick={() => setConfirmAsk(null)}>
      <div className="maildesk-confirm" role="alertdialog" aria-modal="true" aria-label={confirmAsk.title}
        onClick={event => event.stopPropagation()}
        onKeyDown={event => { if (event.key === 'Escape') setConfirmAsk(null); }}>
        <span className="maildesk-confirm-icon" aria-hidden="true"><Icon name="trash" /></span>
        <h2 className="maildesk-confirm-title">{confirmAsk.title}</h2>
        <p className="maildesk-confirm-text">{confirmAsk.message}</p>
        <div className="maildesk-confirm-actions">
          <button type="button" className="maildesk-confirm-btn" onClick={() => setConfirmAsk(null)}>{t('mail.cancel')}</button>
          <button type="button" className="maildesk-confirm-btn danger" aria-label={confirmAsk.confirmLabel}
            autoFocus onClick={() => confirmAsk.action()}>{confirmAsk.confirmText}</button>
        </div>
      </div>
    </div>}
    {menu && <ContextMenu x={menu.x} y={menu.y} items={menu.items} onClose={closeMenu} />}
    {compose && <MailComposer key={compose.id} draft={compose} domain={mailDomain}
      signature={{ name: displayName, addr: address }}
      onDiscard={() => void discardDraft(compose.id)}
      onSave={draft => {
        if (savingDraft.current) return;
        savingDraft.current = true;
        const hasContent = draft.subject.trim() || draft.body.trim() || draft.to.length;
        // 关闭/保存不再等邮件服务器往返（APPEND 到 QQ 草稿箱要 1.5-2 秒），先关弹层；
        // 若保存失败再把弹层恢复出来，内容不丢。
        setCompose(undefined);
        void (async () => {
          try {
            if (!hasContent) {
              await discardDraft(draft.id);
              return;
            }
            await saveDraft({
              id: drafts.some(item => item.id === draft.id) ? draft.id : undefined,
              to: draft.to.map(person => ({ name: person.name, addr: person.addr })),
              subject: draft.subject,
              body: draft.body,
            });
            await reloadDrafts();
            // 草稿箱按 RFC 存正文与收件人；附件要第二批才落草稿，这里如实告知
            flash(
              draft.attachments?.length
                ? t('mail.draftSavedWithAttachmentsHint')
                : t('mail.draftSavedHint'),
            );
          } catch (err) {
            setCompose(draft);
            flash(err instanceof Error ? err.message : t('mail.draftSaveFailed'));
          } finally {
            savingDraft.current = false;
          }
        })();
      }}
      onSend={async draft => {
        const attachments = (draft.attachments ?? [])
          .filter((item): item is typeof item & { file_id: string } => !!item.file_id)
          .map(item => ({
            file_id: item.file_id,
            name: item.name,
            mime: item.mime ?? 'application/octet-stream',
            size: item.size,
          }));
        const sent = await sendMessage({
          to: draft.to,
          subject: draft.subject,
          body: draft.body,
          body_html: draft.bodyHtml,
          attachments,
        });
        setMessages(current => [sent, ...current.filter(mail => mail.id !== sent.id)]);
        await discardDraft(draft.id);
        flash(mode === 'demo' ? t('mail.sentDemo') : t('mail.sent'));
      }} />}
  </div>;
}

/** 附件大小展示 */
function attachmentSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} KB`;
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}

function MailAction({ icon, label, onClick, disabled, pressed }: {
  icon: string;
  label: string;
  onClick: () => void;
  disabled?: boolean;
  pressed?: boolean;
}) {
  return <button type="button" className="maildesk-action" title={label} aria-label={label}
    aria-pressed={pressed} disabled={disabled} onClick={onClick}><Icon name={icon} size="sm" /></button>;
}

interface LoginFormState {
  email: string;
  password: string;
  username: string;
  imap_host: string;
  imap_port: string;
  smtp_host: string;
  smtp_port: string;
}

const EMPTY_LOGIN_FORM: LoginFormState = {
  email: '',
  password: '',
  username: '',
  imap_host: '',
  imap_port: '993',
  smtp_host: '',
  smtp_port: '465',
};

/** 未绑定邮箱时的居中登录卡片：邮箱 + 密码/授权码 + 可展开的服务器设置 */
function MailLoginCard({ onBound, onOpenSettings }: { onBound: () => void; onOpenSettings: () => void }) {
  const { t } = useI18n();
  const [form, setForm] = useState<LoginFormState>(EMPTY_LOGIN_FORM);
  const [advanced, setAdvanced] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');

  const set = <K extends keyof LoginFormState>(key: K, value: LoginFormState[K]) =>
    setForm((current) => ({ ...current, [key]: value }));

  function changeEmail(email: string) {
    setForm((current) => {
      const previous = serverPreset(current.email);
      const preset = serverPreset(email);
      return {
        ...current,
        email,
        imap_host: preset && (!current.imap_host || current.imap_host === previous?.imap) ? preset.imap : current.imap_host,
        smtp_host: preset && (!current.smtp_host || current.smtp_host === previous?.smtp) ? preset.smtp : current.smtp_host,
      };
    });
  }

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (busy) return;
    const payload: MailAccountInput = {
      email: form.email.trim(),
      password: form.password,
      username: form.username.trim(),
      imap_host: form.imap_host.trim(),
      imap_port: Number(form.imap_port) || 993,
      smtp_host: form.smtp_host.trim(),
      smtp_port: Number(form.smtp_port) || 465,
    };
    if (!payload.email || !payload.password) {
      setError(t('mail.login.errorMissing'));
      return;
    }
    if (!payload.imap_host || !payload.smtp_host) {
      setAdvanced(true);
      setError(t('mail.login.errorServers'));
      return;
    }
    setBusy(true);
    setError('');
    try {
      const result = await testMailAccount(payload);
      if (!result.ok) {
        const kind = result.kind ?? 'other';
        const label = t(MAIL_TEST_KIND_KEYS[kind]);
        setError(result.error ? t('mail.testErrorWithDetail', { label, detail: result.error }) : label);
        return;
      }
      await saveMailAccount(payload);
      onBound();
    } catch (err) {
      setError(err instanceof Error ? err.message : t('mail.login.failed'));
    } finally {
      setBusy(false);
    }
  }

  return <div className="maildesk-login-wrap">
    <form className="maildesk-login-card" onSubmit={(event) => void submit(event)}>
      <div className="maildesk-login-icon"><Icon name="mail" size="lg" /></div>
      <h2>{t('mail.login.title')}</h2>
      <p>{t('mail.login.desc')}</p>

      <label className="maildesk-login-field">
        <span>{t('mail.login.email')}</span>
        <input type="email" autoFocus autoComplete="off" value={form.email}
          placeholder="you@example.com" disabled={busy}
          onChange={(event) => changeEmail(event.target.value)} required />
      </label>
      <label className="maildesk-login-field">
        <span>{t('mail.login.password')}</span>
        <input type="password" autoComplete="current-password" value={form.password}
          placeholder={t('mail.login.passwordPlaceholder')} disabled={busy}
          onChange={(event) => set('password', event.target.value)} required />
      </label>

      <button type="button" className="maildesk-login-advanced"
        onClick={() => setAdvanced((value) => !value)}>
        {advanced ? t('mail.login.hideServer') : t('mail.login.showServer')}
        <Icon name="chevron-down" size="xs" />
      </button>

      {advanced && <div className="maildesk-login-grid">
        <label className="maildesk-login-field">
          <span>{t('mail.login.username')}</span>
          <input value={form.username} autoComplete="off" placeholder={t('mail.login.usernamePlaceholder')} disabled={busy}
            onChange={(event) => set('username', event.target.value)} />
        </label>
        <label className="maildesk-login-field">
          <span>{t('mail.login.imapPort')}</span>
          <input type="number" min={1} max={65535} value={form.imap_port} disabled={busy}
            onChange={(event) => set('imap_port', event.target.value)} />
        </label>
        <label className="maildesk-login-field">
          <span>{t('mail.login.imapHost')}</span>
          <input value={form.imap_host} autoComplete="off" placeholder="imap.qq.com" disabled={busy}
            onChange={(event) => set('imap_host', event.target.value)} />
        </label>
        <label className="maildesk-login-field">
          <span>{t('mail.login.smtpPort')}</span>
          <input type="number" min={1} max={65535} value={form.smtp_port} disabled={busy}
            onChange={(event) => set('smtp_port', event.target.value)} />
        </label>
        <label className="maildesk-login-field">
          <span>{t('mail.login.smtpHost')}</span>
          <input value={form.smtp_host} autoComplete="off" placeholder="smtp.qq.com" disabled={busy}
            onChange={(event) => set('smtp_host', event.target.value)} />
        </label>
      </div>}

      {error && <p className="maildesk-login-error" role="alert">{error}</p>}

      <button className="maildesk-primary maildesk-login-submit" disabled={busy}>
        <Icon name="mail" size="sm" />{busy ? t('mail.login.connecting') : t('mail.login.submit')}
      </button>
      <button type="button" className="maildesk-login-link" onClick={onOpenSettings}>
        {t('mail.login.goBind')}
      </button>
    </form>
  </div>;
}

function QuickReply({ message, onSent }: { message: MailMessage; onSent: (mail: MailMessage) => void }) {
  const { t } = useI18n();
  const [rich, setRich] = useState({ text: '', html: '' });
  const [sending, setSending] = useState(false);
  const [error, setError] = useState('');
  // 默认收起：阅读时正文尽量完整，只有点了右下角悬浮按钮才展开回复框
  const [open, setOpen] = useState(false);
  const panel = useRef<HTMLDivElement>(null);
  const ready = !!rich.text.trim();
  const hasDraft = !!rich.text.trim();

  useEffect(() => {
    if (!open) return;
    const body = panel.current?.querySelector<HTMLElement>('.maildesk-editor-body');
    body?.focus();
  }, [open]);

  async function send(event?: FormEvent<HTMLFormElement>) {
    event?.preventDefault();
    if (sending || !ready) return;
    setSending(true);
    setError('');
    try {
      const subject = message.subject.replace(/^(回复|re)[:：]\s*/i, '');
      onSent(await sendMessage({
        to: [message.from],
        subject: t('mail.replySubject', { subject }),
        body: rich.text.trim(),
        body_html: rich.html,
      }));
      setOpen(false);
    } catch (error) {
      setError(error instanceof Error ? error.message : t('mail.replyFailed'));
    } finally {
      setSending(false);
    }
  }

  // key 绑邮件 id：切换到另一封时编辑器重建，不会把上一封的草稿内容带过来
  return <>
    {!open && <button type="button" className="maildesk-reply-fab" aria-label={t('mail.replyThisMail')}
      title={hasDraft ? t('mail.continueReply') : t('mail.reply')}
      onClick={() => setOpen(true)}>
      <Icon name="reply" />
      {hasDraft && <i className="maildesk-reply-fab-dot" aria-hidden="true" />}
    </button>}
    <div ref={panel} className="maildesk-reply-dock" hidden={!open}>
      <form className="maildesk-quick-reply" onSubmit={event => void send(event)}>
        <label htmlFor="maildesk-quick-body">{t('mail.replyToPrefix')} <strong>{message.from.name || message.from.addr}</strong><kbd style={{ float: 'right' }}>⌘ + ↵</kbd></label>
        <RichTextEditor
          compact
          ariaLabel={t('mail.replyBodyAria')}
          placeholder={t('mail.replyPlaceholder')}
          disabled={sending}
          onChange={setRich}
          onSubmit={() => void send()}
        />
        {error && <p role="alert">{error}</p>}
        <div className="maildesk-reply-actions">
          <span>⌘ / Ctrl + Enter</span>
          <div className="maildesk-reply-actions-end">
            <button type="button" className="maildesk-reply-collapse" onClick={() => setOpen(false)} disabled={sending}>{t('mail.collapse')}</button>
            <button className="maildesk-primary" disabled={sending || !ready}><Icon name="send" size="sm" />{sending ? t('mail.sending') : t('mail.send')}</button>
          </div>
        </div>
      </form>
    </div>
  </>;
}
