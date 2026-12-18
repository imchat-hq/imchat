/**
 * 个人资料卡弹窗（点击头像打开）
 *
 * - 本人：读取完整资料（GET /users/{id}/profile）
 * - 同事：读取联系卡片（GET /users/{id}/card），手机号 / 生日由服务端掩码，
 *   座机 / 邮箱保留，便于工作协同
 */
import { useEffect, useMemo, useState, useSyncExternalStore } from 'react';
import { getProfile, getUserCard } from '../api/users';
import { presenceLabel, type PresenceStatus } from '../api/presence';
import { useAuth } from '../auth/AuthContext';
import Avatar from './Avatar';
import { Button } from '../ui';
import Icon from './Icons';
import { avColor } from './avatarColor';
import { usePresence } from './PresenceProvider';
import { useI18n, type MessageKey, type TranslateParams } from '../i18n';
import type { ProfileView, UserSummary } from '../types';

interface Props {
  user: UserSummary;
  /** 在线状态（缺省视为离线） */
  status?: PresenceStatus;
  onClose: () => void;
  /** 非本人时显示「发消息」按钮 */
  onMessage?: (user: UserSummary) => void;
}

type LoadState = 'loading' | 'ok' | 'error';

function genderLabel(g: string, t: (key: MessageKey, params?: TranslateParams) => string): string {
  return g === 'male'
    ? t('contacts.gender.male')
    : g === 'female'
      ? t('contacts.gender.female')
      : t('shell.notSet');
}

// ==================== 全局资料卡状态 ====================
// 与消息列表解耦：点击头像只通知资料卡宿主重渲染，避免整页历史消息重绘造成卡顿。

let cardTarget: UserSummary | null = null;
const cardListeners = new Set<() => void>();

function emitCard() {
  for (const listener of cardListeners) listener();
}

function subscribeCard(listener: () => void): () => void {
  cardListeners.add(listener);
  return () => {
    cardListeners.delete(listener);
  };
}

function getCard(): UserSummary | null {
  return cardTarget;
}

/** 打开资料卡（任意位置可调用，不触发聊天页重渲染） */
export function openProfileCard(user: UserSummary): void {
  cardTarget = user;
  emitCard();
}

/** 关闭资料卡 */
export function closeProfileCard(): void {
  if (!cardTarget) return;
  cardTarget = null;
  emitCard();
}

/** 资料卡宿主：订阅全局状态，仅有弹窗自身随状态重渲染 */
export function ProfileCardHost({ onMessage }: { onMessage?: (user: UserSummary) => void }) {
  const user = useSyncExternalStore(subscribeCard, getCard, getCard);
  const { statuses } = usePresence();
  if (!user) return null;
  return (
    <UserProfileModal
      user={user}
      status={statuses[user.id]}
      onClose={closeProfileCard}
      onMessage={
        onMessage
          ? (u) => {
              closeProfileCard();
              onMessage(u);
            }
          : undefined
      }
    />
  );
}

/** 资料卡缓存：二次打开立即渲染，避免「加载中 → 内容」的高度跳变 */
const CARD_TTL_MS = 5 * 60 * 1000;
const cardCache = new Map<string, { at: number; data: ProfileView }>();

function cachedCard(id: string): ProfileView | null {
  const hit = cardCache.get(id);
  if (!hit) return null;
  if (Date.now() - hit.at > CARD_TTL_MS) {
    cardCache.delete(id);
    return null;
  }
  return hit.data;
}

export default function UserProfileModal({ user, status, onClose, onMessage }: Props) {
  const { me } = useAuth();
  const { t } = useI18n();
  const isSelf = user.id === me?.user_id;
  const [profile, setProfile] = useState<ProfileView | null>(() => cachedCard(user.id));
  const [state, setState] = useState<LoadState>(() => (cachedCard(user.id) ? 'ok' : 'loading'));

  useEffect(() => {
    let alive = true;
    const cached = cachedCard(user.id);
    if (cached) {
      setProfile(cached);
      setState('ok');
      return;
    }
    setState('loading');
    setProfile(null);
    const req = isSelf ? getProfile(user.id) : getUserCard(user.id);
    req
      .then((p) => {
        if (!alive) return;
        cardCache.set(user.id, { at: Date.now(), data: p });
        setProfile(p);
        setState('ok');
      })
      .catch(() => {
        if (alive) setState('error');
      });
    return () => {
      alive = false;
    };
  }, [user.id, isSelf]);

  // Esc 关闭
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onClose();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [onClose]);

  const fields = useMemo(() => {
    if (!profile) return [];
    return [
      { label: t('shell.department'), value: user.department || t('shell.notSet') },
      { label: t('contacts.jobTitle'), value: user.title || t('shell.notSet') },
      { label: t('contacts.gender'), value: genderLabel(profile.gender, t) },
      { label: t('contacts.mobilePhone'), value: profile.phone || t('shell.notSet') },
      {
        label: t('contacts.landline'),
        value: profile.landline || t('shell.notSet'),
        href: profile.landline ? `tel:${profile.landline.replace(/[^\d+]/g, '')}` : undefined,
      },
      {
        label: t('shell.email'),
        value: profile.email || t('shell.notSet'),
        href: profile.email ? `mailto:${profile.email}` : undefined,
      },
      { label: t('contacts.birthday'), value: profile.birthday || t('shell.notSet') },
    ];
  }, [profile, user, t]);

  return (
    <div className="ucm-overlay" onClick={onClose} role="presentation">
      <div
        className="ucm-card"
        role="dialog"
        aria-modal="true"
        aria-label={t('contacts.profileDialogAria')}
        onClick={(e) => e.stopPropagation()}
      >
        <button type="button" className="ui-dialog__close" onClick={onClose} aria-label={t('ui.close')}>
          ×
        </button>
        <div className="ucm-hero">
          <Avatar
            name={user.display_name}
            avatar={user.avatar || ''}
            color={user.avatar_color || avColor(user.username)}
            size={64}
            status={status ?? 'offline'}
          />
          <div className="ucm-id">
            <div className="ucm-name">{user.display_name}</div>
            <div className="ucm-sub">
              {user.username} · {user.department || t('shell.departmentNotSet')}
            </div>
            {user.title && <div className="ucm-sub">{user.title}</div>}
            <span className="ucm-pill">{presenceLabel(status)}</span>
          </div>
        </div>
        <div className="ucm-body">
          {state === 'loading' && <div className="ucm-note">{t('contacts.profileLoading')}</div>}
          {state === 'error' && <div className="ucm-note">{t('contacts.profileLoadFailed')}</div>}
          {state === 'ok' && profile && (
            <>
              <div className="ucm-rows">
                {fields.map((f) => (
                  <div key={f.label} className="ucm-row">
                    <span>{f.label}</span>
                    {f.href ? <a href={f.href}>{f.value}</a> : <b>{f.value}</b>}
                  </div>
                ))}
                {profile.bio && (
                  <div className="ucm-row">
                    <span>{t('shell.bio')}</span>
                    <b>{profile.bio}</b>
                  </div>
                )}
              </div>
              <p className="ucm-note">
                {isSelf ? t('contacts.selfProfileNote') : t('contacts.profileMaskNote')}
              </p>
            </>
          )}
        </div>
        <div className="ui-dialog__footer">
          {!isSelf && onMessage && (
            <Button variant="primary" size="sm" onClick={() => onMessage(user)}>
              <Icon name="msg" size="sm" /> {t('contacts.sendMessage')}
            </Button>
          )}
          <Button variant="secondary" size="sm" onClick={onClose}>
            {t('ui.close')}
          </Button>
        </div>
      </div>
    </div>
  );
}
