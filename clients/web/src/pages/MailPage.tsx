import { useEffect, useRef, useState, type FormEvent } from 'react';
import { deleteMessage, getMessage, listFolders, listMessages, sendMessage, type MailMessage, type MailSummary } from '../api/mail';
import { useAuth } from '../auth/AuthContext';
import Avatar from '../components/Avatar';
import Icon from '../components/Icons';
import PageHeader from '../components/PageHeader';
import MailComposer, { type Draft } from './MailComposer';
import './maildesk.css';

type Location = 'archive' | 'trash';
type LabelTone = 'clay' | 'olive' | 'slate' | 'plum';
interface MailPreferences {
  starred: string[];
  labels: string[];
  labelColors: Record<string, LabelTone>;
  tagged: Record<string, string[]>;
  moved: Record<string, Location>;
  drafts: Draft[];
}

const empty: MailPreferences = { starred: [], labels: [], labelColors: {}, tagged: {}, moved: {}, drafts: [] };
const tones: [LabelTone, string][] = [['clay', '#6366F1'], ['olive', '#10B981'], ['slate', '#0EA5E9'], ['plum', '#8B5CF6']];
const folders = [
  ['inbox', '收件箱', 'inbox'], ['starred', '星标邮件', 'star'], ['sent', '已发送', 'send'],
  ['drafts', '草稿', 'edit'], ['archive', '归档', 'archive'], ['trash', '回收站', 'trash'],
] as const;
const filters = [['all', '全部'], ['unread', '未读'], ['starred', '星标']] as const;
const clock = new Intl.DateTimeFormat('zh-CN', { hour: '2-digit', minute: '2-digit' });
const fullDate = new Intl.DateTimeFormat('zh-CN', { dateStyle: 'medium', timeStyle: 'short' });
const monthDay = new Intl.DateTimeFormat('zh-CN', { month: 'numeric', day: 'numeric' });

async function fetchMailbox(folder: 'inbox' | 'sent', q?: string) {
  const messages = new Map<string, MailSummary>();
  const limit = 200;
  for (let offset = 0; ; offset += limit) {
    const result = await listMessages({ folder, q, limit, offset });
    result.messages.forEach(message => messages.set(message.id, message));
    if (!result.messages.length || offset + result.messages.length >= result.total) return [...messages.values()];
  }
}

function dayLabel(ts: number) {
  const today = new Date();
  const date = new Date(ts).toDateString();
  if (date === today.toDateString()) return '今天';
  today.setDate(today.getDate() - 1);
  if (date === today.toDateString()) return '昨天';
  return '更早';
}

function fromLabel(mail: MailSummary) {
  return mail.folder === 'sent'
    ? `至 ${mail.to.map(person => person.name || person.addr).join('，')}`
    : mail.from.name || mail.from.addr;
}

export default function MailPage() {
  const { me } = useAuth();
  return me && <MailDesk key={me.user_id} userId={me.user_id} username={me.username} displayName={me.username} />;
}

function MailDesk({ userId, username, displayName }: { userId: string; username: string; displayName: string }) {
  const key = `eim.maildesk.${userId}`;
  const [preferences, setPreferences] = useState<MailPreferences>(() => {
    try { return { ...empty, ...JSON.parse(localStorage.getItem(key) ?? '{}') }; }
    catch { return empty; }
  });
  const [messages, setMessages] = useState<MailSummary[]>([]);
  const [domain, setDomain] = useState('eim.demo');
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
  const [revision, refresh] = useState(0);
  const searchRef = useRef<HTMLInputElement>(null);
  const root = useRef<HTMLDivElement>(null);
  const readerRequest = useRef(0);
  const term = query.trim().toLowerCase();

  useEffect(() => {
    try { localStorage.setItem(key, JSON.stringify(preferences)); }
    catch { setNotice('浏览器存储不可用，本次更改仅在当前页面保留'); }
  }, [key, preferences]);

  useEffect(() => {
    let active = true;
    setLoading(true);
    void Promise.all([fetchMailbox('inbox'), fetchMailbox('sent'), listFolders()])
      .then(([inbox, sent, data]) => {
        if (!active) return;
        setMessages([...inbox, ...sent].sort((a, b) => b.ts - a.ts));
        setDomain(data.demo_domain);
      })
      .catch((error: Error) => { if (active) setNotice(error.message); })
      .finally(() => { if (active) setLoading(false); });
    return () => { active = false; };
  }, [revision]);

  useEffect(() => {
    if (!term || view === 'drafts') return;
    let active = true;
    const timer = window.setTimeout(() => {
      void Promise.all([fetchMailbox('inbox', term), fetchMailbox('sent', term)]).then(([inbox, sent]) => {
        if (active) setBodyMatches({ term, ids: new Set([...inbox, ...sent].map(mail => mail.id)) });
      }).catch((error: Error) => { if (active) setNotice(error.message); });
    }, 250);
    return () => { active = false; window.clearTimeout(timer); };
  }, [term, view, revision]);

  function newMail(preset: Partial<Draft> = {}) {
    setCompose({ id: crypto.randomUUID(), to: [], subject: '', body: '', updated: Date.now(), ...preset });
  }

  useEffect(() => {
    function shortcut(event: KeyboardEvent) {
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
  }, [compose]);

  const inFolder = (mail: MailSummary, folder: string) => {
    const moved = preferences.moved[mail.id];
    if (folder === 'trash' || folder === 'archive') return moved === folder;
    if (folder === 'starred') return moved !== 'trash' && preferences.starred.includes(mail.id);
    if (folder.startsWith('label:')) return moved !== 'trash' && preferences.tagged[mail.id]?.includes(folder.slice(6));
    return !moved && mail.folder === folder;
  };
  const matches = messages.filter(mail => inFolder(mail, view) &&
    ((bodyMatches?.term === term && bodyMatches.ids.has(mail.id)) ||
      [mail.subject, mail.preview, mail.from.name, mail.from.addr, ...mail.to.flatMap(person => [person.name, person.addr])]
        .some(text => text.toLowerCase().includes(term))));
  const visible = matches.filter(mail => filter === 'all' || (filter === 'unread' ? !mail.read : preferences.starred.includes(mail.id)));
  const drafts = preferences.drafts.filter(draft => [draft.subject, draft.body, ...draft.to.map(person => person.addr)]
    .some(text => text.toLowerCase().includes(term))).sort((a, b) => b.updated - a.updated);
  const selectedIds = checked.filter(id => visible.some(mail => mail.id === id));
  const inboxMessages = messages.filter(mail => inFolder(mail, 'inbox'));
  const unread = inboxMessages.filter(mail => !mail.read).length;
  const sentCount = messages.filter(mail => inFolder(mail, 'sent')).length;
  const title = folders.find(([id]) => id === view)?.[1] ?? view.slice(6);
  const selectedIndex = visible.findIndex(mail => mail.id === selected?.id);
  const unreadPercent = inboxMessages.length ? Math.round(unread * 100 / inboxMessages.length) : 0;
  const toneOf = (label: string) => preferences.labelColors[label]
    ?? tones[Math.max(0, preferences.labels.indexOf(label)) % tones.length][0];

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
    try {
      const message = await getMessage(mail.id);
      setMessages(current => current.map(item => item.id === message.id ? { ...item, read: message.read } : item));
      if (request === readerRequest.current) setSelected(message);
    } catch (err) {
      if (request === readerRequest.current) setNotice(err instanceof Error ? err.message : '无法打开邮件');
    } finally {
      if (request === readerRequest.current) setOpening('');
    }
  }

  function toggleStar(id: string) {
    setPreferences(current => ({
      ...current,
      starred: current.starred.includes(id) ? current.starred.filter(item => item !== id) : [...current.starred, id],
    }));
  }

  function addLabel(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const name = labelInput.trim();
    if (!name) return;
    if (preferences.labels.includes(name)) {
      setNotice('同名标签已存在');
      return;
    }
    setPreferences(current => ({
      ...current,
      labels: [...current.labels, name],
      labelColors: { ...current.labelColors, [name]: labelTone },
    }));
    setLabelInput('');
    setLabelTone('clay');
    setAddingLabel(false);
  }

  function toggleLabel(id: string, label: string) {
    setPreferences(current => {
      const labels = current.tagged[id] ?? [];
      return { ...current, tagged: { ...current.tagged, [id]: labels.includes(label) ? labels.filter(item => item !== label) : [...labels, label] } };
    });
  }

  function move(ids: string[], next?: Location) {
    setPreferences(current => {
      const moved = { ...current.moved };
      for (const id of ids) {
        if (next) moved[id] = next;
        else delete moved[id];
      }
      return { ...current, moved };
    });
    setChecked([]);
    if (ids.includes(selected?.id ?? '') || ids.includes(opening)) closeReader();
    setNotice(next === 'trash' ? '已移入回收站' : next === 'archive' ? '已归档' : '已恢复');
  }

  async function permanentlyDelete(ids: string[]) {
    if (busy || !window.confirm(`永久删除 ${ids.length} 封邮件？`)) return;
    setBusy(true);
    const results = await Promise.allSettled(ids.map(deleteMessage));
    const removed = ids.filter((_, index) => results[index].status === 'fulfilled');
    setMessages(current => current.filter(mail => !removed.includes(mail.id)));
    setPreferences(current => {
      const moved = { ...current.moved };
      const tagged = { ...current.tagged };
      for (const id of removed) {
        delete moved[id];
        delete tagged[id];
      }
      return { ...current, moved, tagged, starred: current.starred.filter(id => !removed.includes(id)) };
    });
    if (removed.includes(selected?.id ?? '') || removed.includes(opening)) closeReader();
    setChecked(current => current.filter(id => !removed.includes(id)));
    setNotice(`已永久删除 ${removed.length} / ${ids.length} 封`);
    setBusy(false);
  }

  function respond(message: MailMessage, reply: boolean) {
    const subject = message.subject.replace(/^(回复|转发|re|fwd?)[:：]\s*/i, '');
    newMail({
      to: reply ? [message.from] : [],
      subject: `${reply ? '回复' : '转发'}：${subject}`,
      body: `\n\n------------------ 原始邮件 ------------------\n发件人：${message.from.name} <${message.from.addr}>\n发送时间：${fullDate.format(message.ts)}\n主题：${message.subject}\n\n${message.body}`,
    });
  }

  function discardDraft(id: string) {
    setPreferences(current => ({ ...current, drafts: current.drafts.filter(draft => draft.id !== id) }));
    setCompose(undefined);
  }

  const renderLabels = (mail: MailSummary) => (preferences.tagged[mail.id] ?? [])
    .map(label => <span className={`maildesk-tag ${toneOf(label)}`} key={label}>{label}</span>);

  const actionButtons = (ids: string[]) => view === 'trash' ? <>
    <MailAction icon="restore" label="恢复" disabled={busy} onClick={() => move(ids)} />
    <MailAction icon="trash" label="永久删除" disabled={busy} onClick={() => void permanentlyDelete(ids)} />
  </> : <>
    {view === 'archive'
      ? <MailAction icon="restore" label="恢复" onClick={() => move(ids)} />
      : <MailAction icon="archive" label="归档" onClick={() => move(ids, 'archive')} />}
    <MailAction icon="trash" label="移入回收站" onClick={() => move(ids, 'trash')} />
  </>;

  const labelForm = <form className="maildesk-label-form" onSubmit={addLabel}>
    <input autoFocus aria-label="标签名称" placeholder="新标签名称" maxLength={10}
      value={labelInput} onChange={event => setLabelInput(event.target.value)} />
    <div className="maildesk-swatches" aria-label="标签颜色">
      {tones.map(([tone, color]) => <button key={tone} type="button" className="maildesk-swatch" title={tone}
        aria-label={`标签颜色 ${tone}`} aria-pressed={labelTone === tone} style={{ ['--sw' as string]: color }}
        onClick={() => setLabelTone(tone)} />)}
    </div>
    <button className="maildesk-secondary" disabled={!labelInput.trim()}>创建</button>
    <button className="maildesk-secondary" type="button" onClick={() => { setAddingLabel(false); setLabelInput(''); }}>取消</button>
  </form>;

  return <div ref={root} className={`maildesk${selected || opening ? ' maildesk-reading' : ''}`}>
    <PageHeader
      icon="mail"
      title="邮箱工作台"
      subtitle={
        <>
          <span className="maildesk-address" title={`${username}@${domain}`}>{username}@{domain}</span>
          <span className="maildesk-environment">演示邮箱</span>
        </>
      }
      actions={
        <>
          <label className="maildesk-search">
            <Icon name="search" />
            <input ref={searchRef} aria-label="搜索邮件" placeholder="搜索发件人、主题或正文" value={query}
              onChange={event => { setQuery(event.target.value); setChecked([]); }}
              onKeyDown={event => { if (event.key === 'Escape') setQuery(''); }} />
            {query ? <MailAction icon="close" label="清除搜索" onClick={() => setQuery('')} /> : <kbd>/</kbd>}
          </label>
          <button className="maildesk-primary maildesk-write" onClick={() => newMail()}><Icon name="edit" size="sm" /> 写邮件 <kbd>C</kbd></button>
        </>
      }
    />

    <div className="maildesk-workspace">
      <aside className="maildesk-rail">
        <div className="maildesk-nav-label">邮箱</div>
        <nav className="maildesk-folders" aria-label="邮件文件夹">
          {folders.map(([id, name, icon]) => {
            const count = id === 'inbox' ? unread : id === 'drafts' ? preferences.drafts.length
              : id === 'starred' ? messages.filter(mail => inFolder(mail, id)).length : 0;
            return <button key={id} aria-current={view === id ? 'page' : undefined} onClick={() => changeView(id)}>
              <span className={`maildesk-folder-ico ${id}`}><Icon name={icon} size="sm" /></span>
              <span>{name}</span>{count > 0 && <small className={id === 'inbox' ? 'hot' : ''}>{count}</small>}
            </button>;
          })}
        </nav>
        <div className="maildesk-label-head">
          <div className="maildesk-nav-label" style={{ paddingBottom: 4 }}>标签</div>
          <MailAction icon="plus" label="新建标签" onClick={() => setAddingLabel(value => !value)} />
        </div>
        {addingLabel && labelForm}
        <nav className="maildesk-folders" aria-label="邮件标签">
          {preferences.labels.length === 0 && !addingLabel && <button disabled><span>暂无标签</span></button>}
          {preferences.labels.map(label => <button key={label} aria-current={view === `label:${label}` ? 'page' : undefined}
            onClick={() => changeView(`label:${label}`)}>
            <span className="maildesk-swatch" style={{ ['--sw' as string]: tones.find(([tone]) => tone === toneOf(label))?.[1] ?? '#B4683F' }} />
            <span>{label}</span>
          </button>)}
        </nav>
        <div className="maildesk-overview">
          <div className="maildesk-overview-ring" style={{ ['--p' as string]: unreadPercent }}>
            <span>{unread}</span>
          </div>
          <div className="maildesk-overview-body">
            <div className="maildesk-overview-top">
              <span className="maildesk-overview-title">收件箱未读</span>
              <span className="maildesk-overview-num">{unread} / {inboxMessages.length}</span>
            </div>
            <div className="maildesk-bar"><div className="maildesk-bar-fill" style={{ width: `${unreadPercent}%` }} /></div>
            <div className="maildesk-overview-note">已发送 {sentCount} 封 · 草稿 {preferences.drafts.length} 封 · 标签 {preferences.labels.length} 个</div>
          </div>
        </div>
      </aside>

      <section className="maildesk-list" aria-label="邮件列表">
        <header className="maildesk-list-head">
          <div className="maildesk-list-main">
            <div className="maildesk-folder-title">
              <h2>{title}</h2>
              <label className="maildesk-folder-switch">
                <select aria-label="选择文件夹" value={view} onChange={event => changeView(event.target.value)}>
                  {folders.map(([id, name]) => <option key={id} value={id}>{name}</option>)}
                  {preferences.labels.map(label => <option key={label} value={`label:${label}`}>{label}</option>)}
                </select>
                <Icon name="chevron-down" size="xs" />
              </label>
            </div>
            <span className="maildesk-count">
              {view === 'drafts' ? `${drafts.length} 封` :
                view === 'inbox' ? `${unread} 封未读 · 共 ${inboxMessages.length} 封` :
                `${visible.length} 封`}
            </span>
            <span className="maildesk-compact-label">
              <MailAction icon="tag" label="新建标签" onClick={() => setAddingLabel(value => !value)} />
            </span>
            <MailAction icon="refresh" label="刷新邮件" disabled={loading} onClick={() => refresh(value => value + 1)} />
          </div>
          {addingLabel && <div className="maildesk-compact-label">{labelForm}</div>}
          {view !== 'drafts' && <div className="maildesk-list-controls">
            <label className="maildesk-select-all" title="全选">
              <input type="checkbox" aria-label="全选" disabled={!visible.length} checked={!!visible.length && selectedIds.length === visible.length}
                onChange={event => setChecked(event.target.checked ? visible.map(mail => mail.id) : [])} />
            </label>
            <div className="maildesk-filters" aria-label="邮件筛选">
              {filters.map(([id, name]) => <button key={id} className="maildesk-chip" aria-pressed={filter === id}
                onClick={() => { setFilter(id); setChecked([]); }}>{name}
                {id === 'unread' && matches.some(mail => !mail.read) && <small>{matches.filter(mail => !mail.read).length}</small>}
              </button>)}
            </div>
          </div>}
        </header>
        <div className="maildesk-list-body">
          {loading && view !== 'drafts' && !messages.length ? <p className="maildesk-empty" role="status">正在加载邮件…</p> :
            view === 'drafts' ? drafts.length ? drafts.map(draft => <button key={draft.id} className="maildesk-draft" onClick={() => setCompose(draft)}>
              <Icon name="edit" /><span><strong>{draft.subject || '（无主题）'}</strong><small>{draft.body || draft.to.map(person => person.addr).join('，')}</small></span>
              <time>{monthDay.format(draft.updated)}</time>
            </button>) : <div className="maildesk-empty"><b>暂无草稿</b><span>写邮件时可保存草稿。</span></div> :
            visible.length === 0 ? <div className="maildesk-empty"><b>{query ? '没有匹配的邮件' : '这里暂时没有邮件'}</b><span>{query ? '换个关键词再试试。' : '切换左侧文件夹，或按 C 写一封新邮件。'}</span></div> :
            ['今天', '昨天', '更早'].map(group => {
              const rows = visible.filter(mail => dayLabel(mail.ts) === group);
              if (!rows.length) return null;
              return <section key={group}>
                <div className="maildesk-group-label"><span>{group}</span><small>{rows.length}</small></div>
                {rows.map(mail => <div className="maildesk-row" key={mail.id}
                  data-selected={selected?.id === mail.id || opening === mail.id} data-unread={!mail.read} data-starred={preferences.starred.includes(mail.id)}>
                  <input type="checkbox" aria-label={`选择 ${mail.subject}`} checked={checked.includes(mail.id)}
                    onChange={event => setChecked(current => event.target.checked ? [...current, mail.id] : current.filter(id => id !== mail.id))} />
                  <button className="maildesk-row-content" onClick={() => void open(mail)}>
                    <span className="maildesk-avatar" aria-hidden="true"><Avatar
                      name={mail.folder === 'sent' ? mail.to[0]?.name || mail.to[0]?.addr || '至' : fromLabel(mail)}
                      size={34} /></span>
                    <span className="maildesk-row-text">
                      <span className="maildesk-row-head">
                        <strong>{fromLabel(mail)}</strong>{renderLabels(mail).slice(0, 1)}
                        <time>{group === '今天' ? clock.format(mail.ts) : monthDay.format(mail.ts)}</time>
                      </span>
                      <span className="maildesk-subject">{!mail.read && <i aria-hidden="true" />}{mail.subject || '（无主题）'}</span>
                      <small className="maildesk-snippet">{mail.preview}</small>
                    </span>
                  </button>
                  <button className="maildesk-star" aria-pressed={preferences.starred.includes(mail.id)} aria-label={`星标 ${mail.subject}`}
                    onClick={() => toggleStar(mail.id)}><Icon name="star" size="sm" /></button>
                </div>)}
              </section>;
            })}
        </div>
        {selectedIds.length > 0 && <div className="maildesk-bulk">
          <strong>已选 <b>{selectedIds.length}</b> 封</strong>
          {actionButtons(selectedIds)}
          <MailAction icon="close" label="取消选择" onClick={() => setChecked([])} />
        </div>}
      </section>

      <section className="maildesk-reader" aria-label="邮件阅读区">
        {(selected || opening) && <header className="maildesk-reader-tools">
          <span className="maildesk-back"><MailAction icon="arrow-left" label="返回邮件列表" onClick={closeReader} /></span>
          <div className="maildesk-crumb">
            <b>{title}</b>
            <span>{selectedIndex >= 0 ? `第 ${selectedIndex + 1} / ${visible.length} 封` : '阅读'}</span>
          </div>
          <div className="maildesk-message-position">
            <MailAction icon="chevron-left" label="上一封" disabled={!!opening || selectedIndex < 1}
              onClick={() => void open(visible[selectedIndex - 1])} />
            <span>{selectedIndex >= 0 ? `${selectedIndex + 1} / ${visible.length}` : '邮件'}</span>
            <MailAction icon="chevron-right" label="下一封" disabled={!!opening || selectedIndex < 0 || selectedIndex >= visible.length - 1}
              onClick={() => void open(visible[selectedIndex + 1])} />
          </div>
          {selected && !opening && <div className="maildesk-message-actions">
            {selected.folder === 'inbox' && <MailAction icon="reply" label="回复" onClick={() => respond(selected, true)} />}
            <MailAction icon="forward" label="转发" onClick={() => respond(selected, false)} />
            {!!preferences.labels.length && <MailAction icon="tag" label="管理标签" pressed={addingTag}
              onClick={() => setAddingTag(value => !value)} />}
            <span className="maildesk-tool-divider" />
            {actionButtons([selected.id])}
          </div>}
        </header>}
        {opening ? <p className="maildesk-empty" role="status">正在打开邮件…</p> : selected ? <div className="maildesk-reader-scroll">
          <article className="maildesk-letter">
            {(!!preferences.tagged[selected.id]?.length || !selected.read) && <div className="maildesk-letter-labels">
              {renderLabels(selected)}{!selected.read && <span className="maildesk-tag clay">未读</span>}
            </div>}
            {addingTag && <div className="maildesk-tag-chooser">
              {preferences.labels.map(label => <label key={label}><input type="checkbox"
                checked={preferences.tagged[selected.id]?.includes(label) ?? false} onChange={() => toggleLabel(selected.id, label)} />{label}</label>)}
            </div>}
            <div className="maildesk-subject-line">
              <h1 className="maildesk-reader-subject">{selected.subject || '（无主题）'}</h1>
              <button className="maildesk-action maildesk-subject-star" aria-label="星标当前邮件" aria-pressed={preferences.starred.includes(selected.id)}
                onClick={() => toggleStar(selected.id)}><Icon name="star" /></button>
            </div>
            <div className="maildesk-sender">
              <Avatar name={selected.from.name || selected.from.addr} size={40} className="maildesk-sender-avatar" />
              <div className="maildesk-sender-details">
                <strong>{selected.from.name || selected.from.addr}</strong>
                {selected.from.name && <span>{selected.from.addr}</span>}
                <div className="maildesk-recipient-line">收件人 <span>{selected.to.map(person => person.addr).join('，')}</span></div>
              </div>
              <time dateTime={new Date(selected.ts).toISOString()}>{fullDate.format(selected.ts)}</time>
            </div>
            <div className="maildesk-body">{selected.body || '（无正文）'}</div>
          </article>
          {selected.folder === 'inbox' && !preferences.moved[selected.id] && <QuickReply key={selected.id} message={selected}
            onSent={message => {
              setMessages(current => [message, ...current.filter(mail => mail.id !== message.id)]);
              setNotice('回复已写入演示邮箱的已发送文件夹');
            }} />}
        </div> : <div className="maildesk-reader-empty">
          <div className="maildesk-empty-art" aria-hidden="true">
            <i /><i /><i />
            <span className="maildesk-empty-glyph"><Icon name="mail" size="lg" /></span>
          </div>
          <b>选择一封邮件开始阅读</b>
          <p>在左侧列表中点选邮件，或按 <kbd>C</kbd> 写一封新邮件。</p>
          <div className="maildesk-empty-stats">
            <div><strong>{inboxMessages.length}</strong><span>收件箱</span></div>
            <div><strong>{unread}</strong><span>未读</span></div>
            <div><strong>{preferences.starred.length}</strong><span>星标</span></div>
          </div>
          {visible.length > 0 && <button className="maildesk-empty-cta" onClick={() => void open(visible[0])}>
            阅读最新邮件 <Icon name="chevron-right" size="sm" />
          </button>}
        </div>}
      </section>
    </div>

    {notice && <div className="maildesk-notice" role="status">{notice}<button className="maildesk-action" aria-label="关闭提示" onClick={() => setNotice('')}><Icon name="close" size="sm" /></button></div>}
    {compose && <MailComposer key={compose.id} draft={compose} domain={domain}
      signature={{ name: displayName, addr: `${username}@${domain}` }}
      onDiscard={() => discardDraft(compose.id)}
      onSave={draft => {
        if (draft.subject.trim() || draft.body.trim() || draft.to.length) {
          setPreferences(current => ({ ...current, drafts: [draft, ...current.drafts.filter(item => item.id !== draft.id)] }));
          setNotice('草稿已保存到此浏览器');
        } else {
          discardDraft(draft.id);
        }
        setCompose(undefined);
      }}
      onSend={async draft => {
        const sent = await sendMessage({ to: draft.to, subject: draft.subject, body: draft.body });
        setMessages(current => [sent, ...current.filter(mail => mail.id !== sent.id)]);
        discardDraft(draft.id);
        setNotice('已写入演示邮箱的已发送文件夹');
      }} />}
  </div>;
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

function QuickReply({ message, onSent }: { message: MailMessage; onSent: (mail: MailMessage) => void }) {
  const [body, setBody] = useState('');
  const [sending, setSending] = useState(false);
  const [error, setError] = useState('');

  async function send(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (sending || !body.trim()) return;
    setSending(true);
    setError('');
    try {
      const subject = message.subject.replace(/^(回复|re)[:：]\s*/i, '');
      onSent(await sendMessage({ to: [message.from], subject: `回复：${subject}`, body: body.trim() }));
      setBody('');
    } catch (error) {
      setError(error instanceof Error ? error.message : '回复发送失败');
    } finally {
      setSending(false);
    }
  }

  return <form className="maildesk-quick-reply" onSubmit={event => void send(event)}>
    <label htmlFor="maildesk-quick-body">回复 <strong>{message.from.name || message.from.addr}</strong><kbd style={{ float: 'right' }}>⌘ + ↵</kbd></label>
    <textarea id="maildesk-quick-body" placeholder="写下回复…" value={body} maxLength={20000}
      disabled={sending} onChange={event => setBody(event.target.value)} onKeyDown={event => {
        if (event.key === 'Enter' && !event.nativeEvent.isComposing && (event.metaKey || event.ctrlKey)) {
          event.preventDefault();
          event.currentTarget.form?.requestSubmit();
        }
      }} />
    {error && <p role="alert">{error}</p>}
    <div className="maildesk-reply-actions">
      <span>⌘ / Ctrl + Enter</span>
      <button className="maildesk-primary" disabled={sending || !body.trim()}><Icon name="send" size="sm" />{sending ? '发送中…' : '发送'}</button>
    </div>
  </form>;
}
