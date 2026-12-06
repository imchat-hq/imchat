/**
 * 邮件页（对齐原型「邮件」+ 专业邮件客户端交互）：
 *
 * - 左侧栏：写邮件 + 文件夹（收件箱/已发送含计数；星标/草稿/回收站未实现置灰占位）
 * - 列表：全选 / 多选批量删除 / 悬停删除 / 未读加粗 + 红点
 * - 阅读：工具栏（回复/转发/删除）+ 发件人卡片 + 正文排版；回复/转发带引用块
 * - 写信：Gmail 式停靠窗口——收件人 chips（通讯录联想，演示域地址）+ 主题 + 大正文 + 底部操作栏
 * - 当前为演示邮箱（mode=demo）：侧栏底部诚实标注；IMAP/SMTP 桥接待接入
 */
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  deleteMessage,
  getMessage,
  listFolders,
  listMessages,
  sendMessage,
  type FoldersView,
  type MailFolder,
  type MailMessage,
  type MailSummary,
} from '../api/mail';
import { listUsers } from '../api/users';
import type { UserSummary } from '../types';
import Icon from '../components/Icons';
import Avatar from '../components/Avatar';

interface Chip {
  name: string;
  addr: string;
}

interface ComposeState {
  open: boolean;
  to: Chip[];
  subject: string;
  body: string;
  sending: boolean;
}

const EMPTY_COMPOSE: ComposeState = { open: false, to: [], subject: '', body: '', sending: false };

function fmtTs(ms: number): string {
  const d = new Date(ms);
  const now = new Date();
  const pad = (n: number) => String(n).padStart(2, '0');
  if (d.toDateString() === now.toDateString()) {
    return `${pad(d.getHours())}:${pad(d.getMinutes())}`;
  }
  if (d.getFullYear() === now.getFullYear()) {
    return `${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
  }
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}

function fmtFull(ms: number): string {
  const d = new Date(ms);
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

function looksLikeAddr(s: string): boolean {
  return /^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(s.trim());
}

/** 回复/转发引用块（专业客户端惯例） */
function quoteOriginal(m: MailMessage): string {
  const head = [
    '------------------ 原始邮件 ------------------',
    `发件人：${m.from.name} <${m.from.addr}>`,
    `发送时间：${fmtFull(m.ts)}`,
    `主题：${m.subject}`,
    '',
  ].join('\n');
  return `${head}\n${m.body}\n`;
}

function stripReplyPrefix(s: string): string {
  return s.replace(/^(回复|答复|Re|re|RE|转发|Fw|Fwd|FW|FWD)[:：]\s*/i, '');
}

/** 原型文件夹清单：inbox/sent 已实现，其余置灰占位（后端未实现，诚实标注） */
const FOLDER_ROWS: { id: string; label: string; icon: string; enabled: boolean; tip?: string }[] = [
  { id: 'inbox', label: '收件箱', icon: 'inbox', enabled: true },
  { id: 'starred', label: '星标', icon: 'star', enabled: false, tip: '星标待接入（M2+）' },
  { id: 'sent', label: '已发送', icon: 'send', enabled: true },
  { id: 'drafts', label: '草稿', icon: 'edit', enabled: false, tip: '草稿箱待接入（M2+）' },
  { id: 'trash', label: '回收站', icon: 'trash', enabled: false, tip: '回收站待接入（M2+）' },
];

export default function MailPage() {
  const [folders, setFolders] = useState<FoldersView | null>(null);
  const [folder, setFolder] = useState<MailFolder>('inbox');
  const [folderCounts, setFolderCounts] = useState<Record<string, number>>({});
  const [messages, setMessages] = useState<MailSummary[]>([]);
  const [total, setTotal] = useState(0);
  const [query, setQuery] = useState('');
  const [searchInput, setSearchInput] = useState('');
  const [loading, setLoading] = useState(true);
  const [selected, setSelected] = useState<MailMessage | null>(null);
  const [checked, setChecked] = useState<Set<string>>(new Set());
  const [notice, setNotice] = useState<{ kind: 'err' | 'ok'; text: string } | null>(null);

  // 写信窗口
  const [compose, setCompose] = useState<ComposeState>(EMPTY_COMPOSE);
  const [addrInput, setAddrInput] = useState('');
  const [showSuggest, setShowSuggest] = useState(false);
  const [directory, setDirectory] = useState<UserSummary[]>([]);
  const dirLoaded = useRef(false);
  const addrInputRef = useRef<HTMLInputElement>(null);

  const flash = useCallback((kind: 'err' | 'ok', text: string) => {
    setNotice({ kind, text });
    window.setTimeout(() => setNotice(null), 3000);
  }, []);

  const reloadFolders = useCallback(async () => {
    try {
      setFolders(await listFolders());
    } catch (e) {
      flash('err', e instanceof Error ? e.message : '加载文件夹失败');
    }
  }, [flash]);

  const reloadMessages = useCallback(async () => {
    setLoading(true);
    setSelected(null);
    setChecked(new Set());
    try {
      const res = await listMessages({ folder, q: query || undefined, limit: 100 });
      setMessages(res.messages);
      setTotal(res.total);
    } catch (e) {
      flash('err', e instanceof Error ? e.message : '加载邮件失败');
    } finally {
      setLoading(false);
    }
  }, [folder, query, flash]);

  /** 文件夹总数（侧栏计数；limit=1 只取 total） */
  const reloadCounts = useCallback(async () => {
    try {
      const [inbox, sent] = await Promise.all([
        listMessages({ folder: 'inbox', limit: 1 }),
        listMessages({ folder: 'sent', limit: 1 }),
      ]);
      setFolderCounts({ inbox: inbox.total, sent: sent.total });
    } catch {
      /* 计数失败不影响主流程 */
    }
  }, []);

  useEffect(() => {
    void reloadFolders();
    void reloadCounts();
  }, [reloadFolders, reloadCounts]);

  useEffect(() => {
    void reloadMessages();
  }, [reloadMessages]);

  const openMessage = async (s: MailSummary) => {
    try {
      const msg = await getMessage(s.id);
      setSelected(msg);
      void reloadFolders();
      setMessages((prev) => prev.map((x) => (x.id === msg.id ? { ...x, read: true } : x)));
    } catch (e) {
      flash('err', e instanceof Error ? e.message : '打开邮件失败');
    }
  };

  const toggleCheck = (id: string) => {
    setChecked((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const allChecked = messages.length > 0 && messages.every((m) => checked.has(m.id));
  const toggleAll = () => {
    setChecked(allChecked ? new Set() : new Set(messages.map((m) => m.id)));
  };

  const removeMessage = async (id: string) => {
    try {
      await deleteMessage(id);
      setMessages((prev) => prev.filter((x) => x.id !== id));
      setTotal((n) => Math.max(0, n - 1));
      if (selected?.id === id) setSelected(null);
      void reloadFolders();
      void reloadCounts();
      flash('ok', '已删除');
    } catch (e) {
      flash('err', e instanceof Error ? e.message : '删除失败');
    }
  };

  const bulkDelete = async () => {
    const ids = [...checked];
    if (ids.length === 0) return;
    let ok = 0;
    for (const id of ids) {
      try {
        await deleteMessage(id);
        ok += 1;
      } catch {
        /* 单条失败继续 */
      }
    }
    flash(ok === ids.length ? 'ok' : 'err', `已删除 ${ok}/${ids.length} 封`);
    void reloadMessages();
    void reloadFolders();
    void reloadCounts();
  };

  // ---- 写信窗口 ----

  const ensureDirectory = useCallback(async () => {
    if (dirLoaded.current) return;
    try {
      setDirectory(await listUsers());
      dirLoaded.current = true;
    } catch {
      /* 联想不可用不影响手输地址 */
    }
  }, []);

  const openCompose = useCallback(
    (preset?: { to?: Chip[]; subject?: string; body?: string }) => {
      setCompose({
        open: true,
        to: preset?.to ?? [],
        subject: preset?.subject ?? '',
        body: preset?.body ?? '',
        sending: false,
      });
      setAddrInput('');
      setShowSuggest(false);
      void ensureDirectory();
      window.setTimeout(() => addrInputRef.current?.focus(), 50);
    },
    [ensureDirectory],
  );

  const addChip = (chip: Chip) => {
    const addr = chip.addr.trim().toLowerCase();
    if (!addr || compose.to.some((c) => c.addr.toLowerCase() === addr)) return;
    setCompose((c) => ({ ...c, to: [...c.to, { name: chip.name || addr, addr }] }));
  };

  const removeChip = (addr: string) => {
    setCompose((c) => ({ ...c, to: c.to.filter((x) => x.addr !== addr) }));
  };

  const commitAddrInput = () => {
    const raw = addrInput.trim().replace(/[,;，；]$/, '');
    if (!raw) return;
    if (looksLikeAddr(raw)) {
      addChip({ name: '', addr: raw });
      setAddrInput('');
    }
    // 非地址格式：保留输入，等待联想选择或继续输入
  };

  const onAddrKeyDown = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (e.key === 'Enter' || e.key === ',' || e.key === '，') {
      e.preventDefault();
      const first = suggestions[0];
      if (first && addrInput.trim()) {
        addChip({ name: first.display_name || first.username, addr: demoAddrOf(first.username) });
        setAddrInput('');
      } else {
        commitAddrInput();
      }
      setShowSuggest(false);
    } else if (e.key === 'Backspace' && !addrInput && compose.to.length > 0) {
      removeChip(compose.to[compose.to.length - 1].addr);
    } else if (e.key === 'Escape') {
      setShowSuggest(false);
    }
  };

  const demoDomain = folders?.demo_domain ?? 'eim.demo';
  const demoAddrOf = (username: string) => `${username}@${demoDomain}`;

  const suggestions = useMemo(() => {
    const q = addrInput.trim().toLowerCase();
    if (!q) return [];
    const added = new Set(compose.to.map((c) => c.addr.toLowerCase()));
    return directory
      .filter((u) => {
        if (added.has(demoAddrOf(u.username).toLowerCase())) return false;
        return (
          u.display_name.toLowerCase().includes(q) ||
          u.username.toLowerCase().includes(q) ||
          u.department.toLowerCase().includes(q)
        );
      })
      .slice(0, 6);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [addrInput, directory, compose.to, demoDomain]);

  const submitCompose = async () => {
    if (compose.to.length === 0) {
      flash('err', '请填写收件人');
      return;
    }
    if (!compose.subject.trim()) {
      flash('err', '主题不能为空');
      return;
    }
    setCompose((c) => ({ ...c, sending: true }));
    try {
      await sendMessage({
        to: compose.to.map((t) => ({ name: t.name, addr: t.addr })),
        subject: compose.subject.trim(),
        body: compose.body,
      });
      setCompose(EMPTY_COMPOSE);
      flash('ok', '邮件已发送（发件箱）');
      if (folder === 'sent') void reloadMessages();
      void reloadFolders();
      void reloadCounts();
    } catch (e) {
      flash('err', e instanceof Error ? e.message : '发送失败');
      setCompose((c) => ({ ...c, sending: false }));
    }
  };

  const replyTo = (m: MailMessage) => {
    openCompose({
      to: [{ name: m.from.name || m.from.addr, addr: m.from.addr }],
      subject: `回复：${stripReplyPrefix(m.subject)}`,
      body: `\n\n${quoteOriginal(m)}`,
    });
  };

  const forwardOf = (m: MailMessage) => {
    openCompose({
      to: [],
      subject: `转发：${stripReplyPrefix(m.subject)}`,
      body: `\n\n${quoteOriginal(m)}`,
    });
  };

  const unreadOf = (id: string) => folders?.folders.find((f) => f.id === id)?.unread ?? 0;

  return (
    <div className="mail-page">
      {/* ---- 左侧栏：写邮件 + 文件夹 ---- */}
      <div className="ml-side">
        <button className="btn ml-compose-btn" onClick={() => openCompose()}>
          <Icon name="edit" size="xs" /> 写邮件
        </button>
        <div className="ml-folders">
          {FOLDER_ROWS.map((row) => {
            const active = folder === row.id;
            const unread = unreadOf(row.id);
            const count = folderCounts[row.id];
            if (!row.enabled) {
              return (
                <div key={row.id} className="ml-folder disabled" title={row.tip}>
                  <Icon name={row.icon} size="sm" />
                  <span>{row.label}</span>
                </div>
              );
            }
            return (
              <button
                key={row.id}
                className={`ml-folder${active ? ' active' : ''}`}
                onClick={() => setFolder(row.id as MailFolder)}
              >
                <Icon name={row.icon} size="sm" />
                <span>{row.label}</span>
                {count !== undefined && <span className="ml-count-mute">{count}</span>}
                {unread > 0 && <span className="ml-unread">{unread}</span>}
              </button>
            );
          })}
        </div>
        {folders?.mode === 'demo' && (
          <div className="ml-demo-note" title={`演示域 ${folders.demo_domain}；企业 IMAP/SMTP 桥接待接入`}>
            演示邮箱 · 桥接待接入
          </div>
        )}
      </div>

      {/* ---- 右栏：列表 / 阅读 ---- */}
      <div className="ml-main">
        {compose.open ? (
          <div className="ml-cw-full">
            <div className="ml-cw-head">
              <span>
                <Icon name="edit" size="xs" /> 写信
              </span>
              <div className="ml-cw-head-btns">
                <button
                  className="btn ghost sm"
                  disabled={compose.sending}
                  onClick={() => setCompose(EMPTY_COMPOSE)}
                >
                  丢弃
                </button>
                <button
                  title="关闭"
                  onClick={() => !compose.sending && setCompose(EMPTY_COMPOSE)}
                >
                  <Icon name="close" size="sm" />
                </button>
              </div>
            </div>

            {/* 收件人 chips + 联想 */}
            <div className="ml-cw-to">
              <label>收件人</label>
              <div className="ml-chipbox" onClick={() => addrInputRef.current?.focus()}>
                {compose.to.map((c) => (
                  <span key={c.addr} className="ml-chip">
                    <Avatar name={c.name} size={16} />
                    {c.name || c.addr}
                    <button
                      title="移除"
                      onClick={(e) => {
                        e.stopPropagation();
                        removeChip(c.addr);
                      }}
                    >
                      <Icon name="close" size="xs" />
                    </button>
                  </span>
                ))}
                <input
                  ref={addrInputRef}
                  value={addrInput}
                  onChange={(e) => {
                    setAddrInput(e.target.value);
                    setShowSuggest(true);
                    void ensureDirectory();
                  }}
                  onFocus={() => setShowSuggest(true)}
                  onBlur={() => window.setTimeout(() => setShowSuggest(false), 150)}
                  onKeyDown={onAddrKeyDown}
                  placeholder={compose.to.length === 0 ? '输入姓名或邮箱地址，回车确认' : ''}
                />
                {showSuggest && suggestions.length > 0 && (
                  <div className="ml-suggest">
                    {suggestions.map((u) => (
                      <button
                        key={u.id}
                        onMouseDown={(e) => {
                          e.preventDefault();
                          addChip({ name: u.display_name || u.username, addr: demoAddrOf(u.username) });
                          setAddrInput('');
                          setShowSuggest(false);
                        }}
                      >
                        <Avatar name={u.display_name || u.username} size={22} />
                        <span className="ml-sg-name">{u.display_name || u.username}</span>
                        <span className="ml-sg-meta">
                          {u.department} · {u.username}
                        </span>
                      </button>
                    ))}
                  </div>
                )}
              </div>
            </div>

            <div className="ml-cw-row">
              <label>主题</label>
              <input
                value={compose.subject}
                maxLength={200}
                onChange={(e) => setCompose((c) => ({ ...c, subject: e.target.value }))}
                placeholder="邮件主题"
              />
            </div>

            <textarea
              className="ml-cw-body"
              value={compose.body}
              maxLength={20000}
              onChange={(e) => setCompose((c) => ({ ...c, body: e.target.value }))}
              placeholder="正文…"
            />

            <div className="ml-cw-foot">
              <span className="ml-cw-hint">
                {compose.to.length > 0
                  ? `${compose.to.length} 位收件人`
                  : '输入姓名联想通讯录，或直接输入邮箱地址'}
              </span>
              <button className="btn" disabled={compose.sending} onClick={() => void submitCompose()}>
                <Icon name="send" size="xs" /> {compose.sending ? '发送中…' : '发送'}
              </button>
            </div>
          </div>
        ) : selected ? (
          <div className="ml-read">
            {/* 工具栏 */}
            <div className="ml-read-toolbar">
              <button className="btn ghost sm" onClick={() => setSelected(null)}>
                ← 返回列表
              </button>
              <div className="ml-read-actions">
                <button className="btn ghost sm" onClick={() => replyTo(selected)}>
                  <Icon name="msg" size="xs" /> 回复
                </button>
                <button className="btn ghost sm" onClick={() => forwardOf(selected)}>
                  <Icon name="send" size="xs" /> 转发
                </button>
                <button
                  className="btn ghost sm danger"
                  onClick={() => void removeMessage(selected.id)}
                >
                  <Icon name="trash" size="xs" /> 删除
                </button>
              </div>
            </div>

            {/* 主题 + 发件人卡片 */}
            <h3 className="ml-read-subject">{selected.subject}</h3>
            <div className="ml-sender-card">
              <Avatar name={selected.from.name || selected.from.addr} size={40} />
              <div className="ml-sender-info">
                <div className="ml-sender-row">
                  <b>{selected.from.name || selected.from.addr}</b>
                  <span className="ml-sender-addr">&lt;{selected.from.addr}&gt;</span>
                </div>
                <div className="ml-sender-to">
                  收件人：
                  {selected.to.length > 0
                    ? selected.to.map((t) => `${t.name} <${t.addr}>`).join('，')
                    : '—'}
                </div>
              </div>
              <div className="ml-sender-time">{fmtFull(selected.ts)}</div>
            </div>

            <div className="ml-read-body">{selected.body}</div>

            {/* 底部操作 */}
            <div className="ml-read-footer">
              <button className="btn" onClick={() => replyTo(selected)}>
                <Icon name="msg" size="xs" /> 回复
              </button>
              <button className="btn ghost" onClick={() => forwardOf(selected)}>
                <Icon name="send" size="xs" /> 转发
              </button>
            </div>
          </div>
        ) : (
          <>
            {/* 列表工具行：全选 + 搜索 */}
            <div className="ml-list-toolbar">
              <button
                className={`check${allChecked ? ' done' : ''}`}
                title={allChecked ? '取消全选' : '全选'}
                onClick={toggleAll}
              >
                {allChecked && <Icon name="check2" size="xs" />}
              </button>
              <form
                className="ml-search"
                onSubmit={(e) => {
                  e.preventDefault();
                  setQuery(searchInput.trim());
                }}
              >
                <Icon name="search" size="sm" />
                <input
                  value={searchInput}
                  onChange={(e) => setSearchInput(e.target.value)}
                  onBlur={() => setQuery(searchInput.trim())}
                  placeholder={`搜索${folder === 'inbox' ? '收件箱' : '已发送'}（主题 / 正文 / 发件人）`}
                />
              </form>
              <span className="ml-count-mute">{total} 封</span>
            </div>

            {checked.size > 0 && (
              <div className="ml-bulkbar">
                <span>已选 {checked.size} 封</span>
                <button className="btn ghost sm" onClick={() => setChecked(new Set())}>
                  取消
                </button>
                <button className="btn sm" onClick={() => void bulkDelete()}>
                  <Icon name="trash" size="xs" /> 删除
                </button>
              </div>
            )}

            {notice && (
              <div className={`td-notice ${notice.kind}`}>
                <Icon name={notice.kind === 'err' ? 'close' : 'check2'} size="sm" />
                {notice.text}
              </div>
            )}

            <div className="ml-list">
              {loading && <div className="td-empty">加载中…</div>}
              {!loading && messages.length === 0 && (
                <div className="td-empty">
                  <Icon name="inbox" size="lg" />
                  <p>{query ? '没有匹配的邮件' : '暂无邮件'}</p>
                </div>
              )}
              {!loading &&
                messages.map((m) => (
                  <div
                    key={m.id}
                    className={`rowline ml-item${m.read ? '' : ' unread'}`}
                    onClick={() => void openMessage(m)}
                  >
                    <button
                      className={`check${checked.has(m.id) ? ' done' : ''}`}
                      title="选择"
                      onClick={(e) => {
                        e.stopPropagation();
                        toggleCheck(m.id);
                      }}
                    >
                      {checked.has(m.id) && <Icon name="check2" size="xs" />}
                    </button>
                    <Avatar
                      name={folder === 'sent' ? m.to[0]?.name || m.from.name : m.from.name}
                      className="ml-av"
                    />
                    <div className="grow">
                      <div className="ml-item-line">
                        <b>
                          {folder === 'sent'
                            ? `至：${m.to.map((t) => t.name || t.addr).join('，')}`
                            : m.from.name || m.from.addr}
                        </b>
                        <span className="ml-item-subject">· {m.subject}</span>
                      </div>
                      <div className="ml-item-preview">{m.preview}</div>
                    </div>
                    <div className="ml-item-right">
                      <div className="ml-item-ts">{fmtTs(m.ts)}</div>
                      {!m.read && <span className="ml-unread-dot" title="未读" />}
                    </div>
                    <button
                      className="ml-item-del"
                      title="删除"
                      onClick={(e) => {
                        e.stopPropagation();
                        void removeMessage(m.id);
                      }}
                    >
                      <Icon name="trash" size="sm" />
                    </button>
                  </div>
                ))}
            </div>

            {/* 统计注记（真实数据；原型 AI 摘要待接入） */}
            <div className="note ml-note">
              <b>{folder === 'inbox' ? '收件箱' : '已发送'}</b> 共 {total} 封
              {folder === 'inbox' && <> · 未读 {unreadOf('inbox')} 封</>}
            </div>
          </>
        )}
      </div>

    </div>
  );
}