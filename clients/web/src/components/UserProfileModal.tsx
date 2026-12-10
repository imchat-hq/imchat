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

function genderLabel(g: string): string {
  return g === 'male' ? '男' : g === 'female' ? '女' : '未设置';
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
      { label: '部门', value: user.department || '未设置' },
      { label: '职务', value: user.title || '未设置' },
      { label: '性别', value: genderLabel(profile.gender) },
      { label: '手机号', value: profile.phone || '未设置' },
      {
        label: '座机',
        value: profile.landline || '未设置',
        href: profile.landline ? `tel:${profile.landline.replace(/[^\d+]/g, '')}` : undefined,
      },
      {
        label: '邮箱',
        value: profile.email || '未设置',
        href: profile.email ? `mailto:${profile.email}` : undefined,
      },
      { label: '生日', value: profile.birthday || '未设置' },
    ];
  }, [profile, user]);

  return (
    <div className="ucm-overlay" onClick={onClose} role="presentation">
      <div
        className="ucm-card"
        role="dialog"
        aria-modal="true"
        aria-label="个人资料"
        onClick={(e) => e.stopPropagation()}
      >
        <button type="button" className="ui-dialog__close" onClick={onClose} aria-label="关闭">
          ×
        </button>
        <h3 className="ui-dialog__title">个人资料</h3>
        <div className="ui-dialog__body">
      <div className="ucm-body">
          <div className="ucm-hero">
            <Avatar
              name={user.display_name}
              avatar={user.avatar || ''}
              color={user.avatar_color || avColor(user.username)}
              size={64}
              status={status ?? 'offline'}
            />
            <div className="ucm-name">{user.display_name}</div>
            <div className="ucm-sub">
              {user.username} · {user.department || '未设置部门'} · {presenceLabel(status)}
            </div>
            {user.title && <div className="ucm-sub">{user.title}</div>}
          </div>
          {state === 'loading' && <div className="ucm-note">资料加载中…</div>}
          {state === 'error' && <div className="ucm-note">资料加载失败，请稍后重试</div>}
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
                    <span>签名</span>
                    <b>{profile.bio}</b>
                  </div>
                )}
              </div>
              <p className="ucm-note">
                {isSelf
                  ? '这是你自己的资料，可在系统设置中修改。'
                  : '手机号与生日已掩码；座机、邮箱对同事可见，便于工作协同。'}
              </p>
            </>
          )}
      </div>
        </div>
        <div className="ui-dialog__footer">
          {!isSelf && onMessage && (
            <Button variant="primary" size="sm" onClick={() => onMessage(user)}>
              <Icon name="msg" size="sm" /> 发消息
            </Button>
          )}
          <Button variant="secondary" size="sm" onClick={onClose}>
            关闭
          </Button>
        </div>
      </div>
    </div>
  );
}
