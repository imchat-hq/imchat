/** 消息文本渲染：@提及高亮 + 动态表情动画 */
import { useMemo, type ReactNode } from 'react';
import { ANIM_BY_CHAR } from './emojiData';
import type { UserSummary } from '../types';

function escapeRe(s: string): string {
  return s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

function namesOf(members: UserSummary[]): { name: string; id: string }[] {
  return members
    .map((m) => ({ name: m.display_name || m.username, id: m.id }))
    .filter((m) => m.name)
    .sort((a, b) => b.name.length - a.name.length);
}

/** 文本是否 @ 了当前用户（用于气泡高亮） */
export function mentionsMe(text: string, members: UserSummary[], meId?: string): boolean {
  if (!text || !meId) return false;
  return namesOf(members).some((m) => m.id === meId && text.includes(`@${m.name}`));
}

interface Props {
  text: string;
  members: UserSummary[];
  meId?: string;
}

export default function MessageText({ text, members, meId }: Props) {
  const parts = useMemo(() => {
    const names = namesOf(members);
    const chars = Object.keys(ANIM_BY_CHAR).sort((a, b) => b.length - a.length);
    if (names.length === 0 && chars.length === 0) return [text];

    const alternatives: string[] = [];
    if (names.length > 0) {
      alternatives.push(`(@(?:${names.map((n) => escapeRe(n.name)).join('|')}))`);
    }
    if (chars.length > 0) {
      alternatives.push(`(${chars.map(escapeRe).join('|')})`);
    }
    const pattern = new RegExp(alternatives.join('|'), 'gu');
    const out: ReactNode[] = [];
    let last = 0;
    let key = 0;
    for (const match of text.matchAll(pattern)) {
      const start = match.index ?? 0;
      if (start > last) out.push(text.slice(last, start));
      const token = match[0];
      if (token.startsWith('@')) {
        const name = token.slice(1);
        const target = names.find((n) => n.name === name);
        const isMe = target?.id === meId;
        out.push(
          <span key={`m-${key++}`} className={`mention${isMe ? ' me' : ''}`}>
            {token}
          </span>,
        );
      } else {
        const anim = ANIM_BY_CHAR[token];
        out.push(
          <span key={`e-${key++}`} className={`emoji-anim anim-${anim}`}>
            {token}
          </span>,
        );
      }
      last = start + token.length;
    }
    if (last < text.length) out.push(text.slice(last));
    return out;
  }, [text, members, meId]);

  return <>{parts}</>;
}
