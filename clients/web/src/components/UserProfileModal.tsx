/**
 * 个人资料卡弹窗（点击头像打开）
 *
 * - 本人：读取完整资料（GET /users/{id}/profile）
 * - 同事：读取联系卡片（GET /users/{id}/card），手机号 / 生日由服务端掩码，
 *   座机 / 邮箱保留，便于工作协同
 */
import { useEffect, useMemo, useState } from 'react';
import { getProfile, getUserCard } from '../api/users';
import { presenceLabel, type PresenceStatus } from '../api/presence';
import { useAuth } from '../auth/AuthContext';
import Avatar from './Avatar';
import Icon from './Icons';
import { avColor } from './avatarColor';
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

export default function UserProfileModal({ user, status, onClose, onMessage }: Props) {
  const { me } = useAuth();
  const isSelf = user.id === me?.user_id;
  const [profile, setProfile] = useState<ProfileView | null>(null);
  const [state, setState] = useState<LoadState>('loading');

  useEffect(() => {
    let alive = true;
    setState('loading');
    setProfile(null);
    const req = isSelf ? getProfile(user.id) : getUserCard(user.id);
    req
      .then((p) => {
        if (!alive) return;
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
    <div className="modal-mask" onClick={onClose}>
      <div className="user-card-modal" onClick={(e) => e.stopPropagation()}>
        <div className="modal-header">
          <span>个人资料</span>
          <button onClick={onClose} title="关闭">
            <Icon name="close" size="sm" />
          </button>
        </div>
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
                  ? '这是你自己的资料，可在个人中心修改。'
                  : '手机号与生日已掩码；座机、邮箱对同事可见，便于工作协同。'}
              </p>
            </>
          )}
        </div>
        <div className="ucm-foot">
          {!isSelf && onMessage && (
            <button className="primary" onClick={() => onMessage(user)}>
              <Icon name="msg" size="sm" /> 发消息
            </button>
          )}
          <button className="ghost" onClick={onClose}>
            关闭
          </button>
        </div>
      </div>
    </div>
  );
}
