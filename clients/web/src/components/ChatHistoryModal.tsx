import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { FormEvent } from 'react';
import { searchMessages } from '../api/im';
import type { ChatMessage, UserSummary } from '../types';
import { useI18n, msg } from '../i18n';
import Avatar from './Avatar';
import Icon from './Icons';

interface Props {
  convId: string;
  title: string;
  members: UserSummary[];
  meId: string;
  /** 当前登录用户资料（渲染「我」的头像，避免显示占位字母） */
  meName: string;
  meAvatar: string;
  meColor: string;
  onClose: () => void;
  /** 点击某条结果：跳转到会话中对应的消息位置 */
  onJump: (m: ChatMessage) => void;
}

interface Filters {
  q?: string;
  fromTs?: number;
  toTs?: number;
  senderId?: string;
}

const PAGE_SIZE = 50;

function historyText(m: ChatMessage): string {
  if (m.payload.recall) return msg('chat.msg.recalled');
  if (m.payload.meeting_invite) {
    return msg('chat.msg.meetingInvite', { title: m.payload.meeting_invite.title });
  }
  if (m.payload.text) return m.payload.text;
  if (m.payload.file) {
    if (m.payload.file.mime.startsWith('image/')) return msg('chat.msg.image');
    if (m.payload.file.mime.startsWith('video/')) return msg('chat.msg.video');
    return msg('chat.msg.file', { name: m.payload.file.name });
  }
  return msg('chat.msg.generic');
}

function fmtTime(ts: number): string {
  const d = new Date(ts);
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(
    d.getHours(),
  )}:${pad(d.getMinutes())}`;
}

/** 聊天历史消息查询弹窗：按内容 / 成员 / 日期范围过滤当前会话的历史消息 */
export default function ChatHistoryModal({
  convId,
  title,
  members,
  meId,
  meName,
  meAvatar,
  meColor,
  onClose,
  onJump,
}: Props) {
  const { t } = useI18n();
  const [keyword, setKeyword] = useState('');
  const [senderId, setSenderId] = useState('');
  const [fromDate, setFromDate] = useState('');
  const [toDate, setToDate] = useState('');
  const [filters, setFilters] = useState<Filters>({});
  const [items, setItems] = useState<ChatMessage[]>([]);
  const [loading, setLoading] = useState(false);
  const [loadingMore, setLoadingMore] = useState(false);
  const [hasMore, setHasMore] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const reqIdRef = useRef(0);

  const memberMap = useMemo(() => new Map(members.map((m) => [m.id, m])), [members]);

  const fetchPage = useCallback(
    async (f: Filters, beforeSeq: number | undefined, append: boolean) => {
      const id = ++reqIdRef.current;
      if (append) setLoadingMore(true);
      else {
        setLoading(true);
        setItems([]);
      }
      setError(null);
      try {
        const page = await searchMessages(convId, {
          q: f.q,
          fromTs: f.fromTs,
          toTs: f.toTs,
          senderId: f.senderId,
          beforeSeq,
          limit: PAGE_SIZE,
        });
        if (id !== reqIdRef.current) return;
        const msgs = page.messages.filter((m) => m.conv_id === convId);
        setItems((prev) => {
          if (!append) return msgs;
          const known = new Set(prev.map((m) => m.msg_id));
          return [...prev, ...msgs.filter((m) => !known.has(m.msg_id))];
        });
        setHasMore(msgs.length === PAGE_SIZE);
      } catch (e) {
        if (id !== reqIdRef.current) return;
        setError(e instanceof Error ? e.message : msg('chat.history.errorQuery'));
      } finally {
        if (id === reqIdRef.current) {
          setLoading(false);
          setLoadingMore(false);
        }
      }
    },
    [convId],
  );

  // 打开弹窗或提交筛选后查询第一页（无筛选时展示最近的历史消息）
  useEffect(() => {
    void fetchPage(filters, undefined, false);
  }, [filters, fetchPage]);

  // Esc 关闭
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onClose();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [onClose]);

  const applyFilters = (e: FormEvent) => {
    e.preventDefault();
    if (fromDate && toDate && fromDate > toDate) {
      setError(msg('chat.history.errorDateRange'));
      return;
    }
    const fromTs = fromDate ? new Date(`${fromDate}T00:00:00`).getTime() : undefined;
    const toTs = toDate ? new Date(`${toDate}T23:59:59.999`).getTime() : undefined;
    setFilters({
      q: keyword.trim() || undefined,
      senderId: senderId || undefined,
      fromTs: Number.isFinite(fromTs) ? fromTs : undefined,
      toTs: Number.isFinite(toTs) ? toTs : undefined,
    });
  };

  const resetFilters = () => {
    setKeyword('');
    setSenderId('');
    setFromDate('');
    setToDate('');
    setError(null);
    setFilters({});
  };

  const loadMore = () => {
    if (loading || loadingMore || !hasMore || items.length === 0) return;
    const last = items[items.length - 1];
    void fetchPage(filters, last.seq || undefined, true);
  };

  return (
    <div className="modal-mask" onClick={onClose}>
      <div
        className="modal history-modal"
        role="dialog"
        aria-label={t('chat.history.title')}
        onClick={(e) => e.stopPropagation()}
      >
        <div className="modal-header">
          <span>{t('chat.history.heading', { title })}</span>
          <button type="button" onClick={onClose} title={t('chat.action.close')}>
            <Icon name="close" size="sm" />
          </button>
        </div>

        <form className="hist-filters" onSubmit={applyFilters}>
          <label className="hist-field hist-keyword">
            <Icon name="search" size="xs" />
            <input
              value={keyword}
              onChange={(e) => setKeyword(e.target.value)}
              placeholder={t('chat.history.searchPlaceholder')}
            />
          </label>
          <label className="hist-field">
            <Icon name="user" size="xs" />
            <select value={senderId} onChange={(e) => setSenderId(e.target.value)}>
              <option value="">{t('chat.history.allMembers')}</option>
              {members.map((m) => (
                <option key={m.id} value={m.id}>
                  {m.display_name}
                  {m.id === meId ? t('chat.history.meSuffix') : ''}
                </option>
              ))}
            </select>
          </label>
          <label className="hist-field">
            <Icon name="calendar" size="xs" />
            <input
              type="date"
              value={fromDate}
              max={toDate || undefined}
              onChange={(e) => setFromDate(e.target.value)}
              aria-label={t('chat.history.startDate')}
            />
          </label>
          <span className="hist-sep">{t('chat.history.to')}</span>
          <label className="hist-field">
            <input
              type="date"
              value={toDate}
              min={fromDate || undefined}
              onChange={(e) => setToDate(e.target.value)}
              aria-label={t('chat.history.endDate')}
            />
          </label>
          <button type="submit" className="hist-btn primary">
            {t('chat.history.query')}
          </button>
          <button type="button" className="hist-btn" onClick={resetFilters}>
            {t('chat.history.reset')}
          </button>
        </form>

        {error && <div className="hist-error">{error}</div>}

        <div className="hist-list">
          {loading ? (
            <div className="modal-empty">{t('chat.history.querying')}</div>
          ) : items.length === 0 ? (
            <div className="modal-empty">{t('chat.history.empty')}</div>
          ) : (
            items.map((m) => {
              const mine = m.sender_id === meId;
              const sender = mine ? undefined : memberMap.get(m.sender_id);
              const self = mine ? memberMap.get(meId) : undefined;
              // 自己发送的消息同样展示通讯录/个人资料中的原始昵称（不显示为“我”）
              const name = mine
                ? meName || self?.display_name || t('chat.info.me')
                : sender?.display_name || t('chat.sender.unknownUser');
              return (
                <button
                  type="button"
                  className="hist-item"
                  key={m.msg_id}
                  title={t('chat.history.jumpTitle')}
                  onClick={() => onJump(m)}
                >
                  <Avatar
                    name={name}
                    avatar={mine ? meAvatar || self?.avatar || '' : sender?.avatar || ''}
                    color={
                      mine ? meColor || self?.avatar_color || '' : sender?.avatar_color || ''
                    }
                    size={28}
                  />
                  <div className="hist-item-main">
                    <div className="hist-item-head">
                      <span className="hist-sender">
                        {name}
                        {sender?.department ? ` · ${sender.department}` : ''}
                      </span>
                      <span className="hist-time">{fmtTime(m.ts)}</span>
                    </div>
                    <div className="hist-text">{historyText(m)}</div>
                  </div>
                </button>
              );
            })
          )}
          {items.length > 0 && hasMore && (
            <div className="hist-more">
              <button type="button" className="hist-btn" onClick={loadMore} disabled={loadingMore}>
                {loadingMore ? t('common.loading') : t('chat.history.loadMore')}
              </button>
            </div>
          )}
        </div>

        <div className="hist-foot">{t('chat.history.footer')}</div>
      </div>
    </div>
  );
}
