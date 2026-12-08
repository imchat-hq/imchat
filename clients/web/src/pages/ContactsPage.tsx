/**
 * 通讯录页（微信风格双栏）：
 *
 * - 左栏：搜索框 + 按拼音首字母分组的人名列表（pinyin-pro 取首字母，
 *   zh-CN collator 组内排序）+ 右侧 A-Z 快速索引（点击滚动到分组）
 * - 右栏：选中的同事资料卡——公开字段（账号/部门/职务）始终可见；
 *   同事联系卡片经 GET /users/{id}/card 获取（手机号/生日掩码，座机/邮箱可见）；
 *   本人或 admin 经 GET /users/{id}/profile 获取完整资料（含未掩码隐私字段）。
 * - 单击选中看资料，双击（或卡片「发消息」）发起私聊：createDm → 跳转会话
 */
import { useEffect, useMemo, useState } from 'react';
import { useNavigate } from 'react-router-dom';
import { pinyin } from 'pinyin-pro';
import { getProfile, getUserCard, listUsers } from '../api/users';
import { createDm } from '../api/im';
import { useAuth } from '../auth/AuthContext';
import Icon from '../components/Icons';
import { avColor } from '../components/Shell';
import { usePresence } from '../components/PresenceProvider';
import { presenceLabel } from '../api/presence';
import Avatar from '../components/Avatar';
import type { ProfileView, UserSummary } from '../types';

const INDEX_LETTERS = [...'ABCDEFGHIJKLMNOPQRSTUVWXYZ', '#'];

/** 姓名首字母分组键：中文取拼音首字母，英文取字母，数字/符号归 # */
function initialOf(name: string): string {
  const ch = (name || '').trim().charAt(0);
  if (!ch) return '#';
  if (/[a-zA-Z]/.test(ch)) return ch.toUpperCase();
  if (ch >= '0' && ch <= '9') return '#';
  try {
    const first = pinyin(ch, { pattern: 'first', toneType: 'none' });
    const c = first.charAt(0).toUpperCase();
    return c >= 'A' && c <= 'Z' ? c : '#';
  } catch {
    return '#';
  }
}

function genderLabel(g: string): string {
  return g === 'male' ? '男' : g === 'female' ? '女' : '未设置';
}

type DetailState = 'idle' | 'loading' | 'ok' | 'card' | 'forbidden';

export default function ContactsPage() {
  const { me } = useAuth();
  const navigate = useNavigate();
  const { statuses, isOnline } = usePresence();
  const [users, setUsers] = useState<UserSummary[]>([]);
  const [query, setQuery] = useState('');
  const [notice, setNotice] = useState<string | null>(null);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [selected, setSelected] = useState<UserSummary | null>(null);
  const [profile, setProfile] = useState<ProfileView | null>(null);
  const [detailState, setDetailState] = useState<DetailState>('idle');

  const isAdmin = useMemo(() => (me?.roles ?? []).includes('admin'), [me]);

  useEffect(() => {
    let alive = true;
    listUsers()
      .then((us) => {
        if (alive) setUsers(us);
      })
      .catch((e) => {
        if (alive) setNotice(e instanceof Error ? e.message : '加载通讯录失败');
      });
    return () => {
      alive = false;
    };
  }, []);

  useEffect(() => {
    if (!notice) return;
    const t = window.setTimeout(() => setNotice(null), 6000);
    return () => window.clearTimeout(t);
  }, [notice]);

  // 选中变更 → 拉取完整资料（仅 admin/本人有权；普通用户停留在公开字段）
  useEffect(() => {
    if (!selected) {
      setProfile(null);
      setDetailState('idle');
      return;
    }
    if (!isAdmin && selected.id !== me?.user_id) {
      // 同事可见联系卡片：手机号/生日由服务端掩码，座机/邮箱保留
      let alive = true;
      setDetailState('loading');
      getUserCard(selected.id)
        .then((p) => {
          if (!alive) return;
          setProfile(p);
          setDetailState('card');
        })
        .catch(() => {
          if (!alive) return;
          setProfile(null);
          setDetailState('forbidden');
        });
      return () => {
        alive = false;
      };
    }
    let alive = true;
    setDetailState('loading');
    getProfile(selected.id)
      .then((p) => {
        if (!alive) return;
        setProfile(p);
        setDetailState('ok');
      })
      .catch(() => {
        if (!alive) return;
        setProfile(null);
        setDetailState('forbidden');
      });
    return () => {
      alive = false;
    };
  }, [selected, isAdmin, me?.user_id]);

  /** 搜索过滤（排除自己）+ 拼音首字母分组 */
  const groups = useMemo(() => {
    const q = query.trim().toLowerCase();
    const list = users.filter((u) => {
      if (u.id === me?.user_id) return false;
      if (!q) return true;
      return (
        u.username.toLowerCase().includes(q) ||
        u.display_name.toLowerCase().includes(q) ||
        u.department.toLowerCase().includes(q) ||
        u.title.toLowerCase().includes(q)
      );
    });
    const collator = new Intl.Collator('zh-CN', { sensitivity: 'base' });
    const map = new Map<string, UserSummary[]>();
    for (const u of list) {
      const l = initialOf(u.display_name);
      const arr = map.get(l);
      if (arr) arr.push(u);
      else map.set(l, [u]);
    }
    return [...map.entries()]
      .map(([letter, arr]) => [
        letter,
        [...arr].sort((a, b) => collator.compare(a.display_name, b.display_name)),
      ] as const)
      .sort((a, b) =>
        a[0] === '#' ? 1 : b[0] === '#' ? -1 : a[0].localeCompare(b[0]),
      );
  }, [users, query, me]);

  const presentLetters = useMemo(
    () => new Set(groups.map(([l]) => l)),
    [groups],
  );

  const scrollToGroup = (letter: string) => {
    document
      .getElementById(`ct-g-${letter}`)
      ?.scrollIntoView({ behavior: 'smooth', block: 'start' });
  };

  /** 发起私聊 → 创建/复用会话 → 跳转聊天页并打开 */
  const startDm = async (peer: UserSummary) => {
    setBusyId(peer.id);
    try {
      const conv = await createDm(peer.id);
      navigate(`/chat?conv=${conv.id}`);
    } catch (e) {
      setNotice(e instanceof Error ? e.message : '创建会话失败');
    } finally {
      setBusyId(null);
    }
  };

  return (
    <div className="contacts-page">
      {/* ---- 左栏：搜索 + 分组列表 + A-Z 索引 ---- */}
      <div className="ct-left">
        <div className="ct-search">
          <Icon name="search" size="sm" />
          <input
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="搜索姓名 / 账号 / 部门"
          />
        </div>
        <div className="ct-list">
          {notice && (
            <div
              className="chat-notice"
              style={{ position: 'static', transform: 'none', marginBottom: 8, display: 'block' }}
            >
              {notice}
            </div>
          )}
          {groups.length === 0 && <div className="modal-empty">没有匹配的同事</div>}
          {groups.map(([letter, list]) => (
            <div key={letter}>
              <div className="ct-group-head" id={`ct-g-${letter}`}>
                {letter}
              </div>
              {list.map((u) => (
                <div
                  key={u.id}
                  className={`ct-row${selected?.id === u.id ? ' on' : ''}`}
                  title="双击发起私聊"
                  onClick={() => setSelected(u)}
                  onDoubleClick={() => startDm(u)}
                >
                  <Avatar
                    name={u.display_name}
                    avatar={u.avatar || ''}
                    color={u.avatar_color || avColor(u.username)}
                    size={38}
                    className="ct-av"
                    status={statuses[u.id] ?? 'offline'}
                  />
                  <span className="ct-row-name">{u.display_name}</span>
                </div>
              ))}
            </div>
          ))}
        </div>
        <div className="ct-index" aria-label="快速索引">
          {INDEX_LETTERS.map((l) => (
            <button
              key={l}
              className={`ct-index-l${presentLetters.has(l) ? '' : ' off'}`}
              disabled={!presentLetters.has(l)}
              onClick={() => scrollToGroup(l)}
            >
              {l}
            </button>
          ))}
        </div>
      </div>

      {/* ---- 右栏：资料卡 ---- */}
      <div className="ct-detail">
        {!selected ? (
          <div className="ct-detail-empty">
            <Icon name="users" size="lg" />
            <p>选择同事查看资料</p>
            <span>双击列表行可直接发起私聊</span>
          </div>
        ) : (
          <div className="ct-card">
            {/* 头部：头像居左，右侧姓名 / 账号 / 性别 */}
            <div className="ct-card-head">
              <Avatar
                name={selected.display_name}
                avatar={selected.avatar || ''}
                color={selected.avatar_color || avColor(selected.username)}
                size={72}
                className="ct-card-av"
                status={statuses[selected.id] ?? 'offline'}
              />
              <div className="ct-card-id">
                <div className="ct-card-name">{selected.display_name}</div>
                <div className="ct-card-line">账号：{selected.username}</div>
                <div className={`ct-status${isOnline(selected.id) ? ' on' : ''}`}>
                  <i />
                  {presenceLabel(statuses[selected.id])}
                </div>
                {(detailState === 'ok' || detailState === 'card') && profile && (
                  <div className="ct-card-line">性别：{genderLabel(profile.gender)}</div>
                )}
              </div>
            </div>

            <div className="pcard ct-info">
              <div className="ct-info-row">
                <span>账号</span>
                <b>{selected.username}</b>
              </div>
              {selected.department && (
                <div className="ct-info-row">
                  <span>部门</span>
                  <b>{selected.department}</b>
                </div>
              )}
              {selected.title && (
                <div className="ct-info-row">
                  <span>职务</span>
                  <b>{selected.title}</b>
                </div>
              )}
              {(detailState === 'ok' || detailState === 'card') && profile && (
                <>
                  <div className="ct-info-row">
                    <span>性别</span>
                    <b>{genderLabel(profile.gender)}</b>
                  </div>
                  <div className="ct-info-row">
                    <span>生日</span>
                    <b>{profile.birthday || '未设置'}</b>
                  </div>
                  <div className="ct-info-row">
                    <span>手机号</span>
                    <b>{profile.phone || '未设置'}</b>
                  </div>
                  <div className="ct-info-row">
                    <span>座机号</span>
                    <b>{profile.landline || '未设置'}</b>
                  </div>
                  <div className="ct-info-row">
                    <span>邮箱</span>
                    <b>{profile.email || '未设置'}</b>
                  </div>
                </>
              )}
              {(detailState === 'ok' || detailState === 'card') && profile?.bio ? (
                <div className="ct-info-row ct-info-bio">
                  <span>签名</span>
                  <b>{profile.bio}</b>
                </div>
              ) : null}
              {detailState === 'card' && (
                <div className="ct-info-note">
                  手机号与生日已掩码；座机、邮箱对同事可见，便于工作协同
                </div>
              )}
              {detailState === 'loading' && (
                <div className="ct-info-note">资料加载中…</div>
              )}
              {detailState === 'forbidden' && (
                <div className="ct-info-note">资料加载失败，请稍后重试</div>
              )}
            </div>

            {/* 表格下方操作区：消息 / 语音通话 / 视频通话 */}
            <div className="ct-card-actions">
              <button
                className="btn"
                onClick={() => startDm(selected)}
                disabled={busyId === selected.id}
              >
                <Icon name="msg" size="sm" />
                {busyId === selected.id ? '创建中…' : '消息'}
              </button>
              <button className="btn ghost" disabled title="语音通话（M3 开放）">
                <Icon name="phone" size="sm" /> 语音通话
              </button>
              <button className="btn ghost" disabled title="视频通话（M3 开放）">
                <Icon name="video" size="sm" /> 视频通话
              </button>
            </div>
          </div>
        )}
      </div>
    </div>
  );
}