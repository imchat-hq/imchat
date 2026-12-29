/** 消息文本渲染：@提及高亮 + 表情统一放大（动态表情持续播放动画，收到时另有大特效） */
import { useMemo, type ReactNode } from 'react';
import { ANIM_BY_CHAR } from './emojiData';
import type { UserSummary } from '../types';

function escapeRe(s: string): string {
  return s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

/**
 * 完整表情序列：基础字符 + 变体选择符 + 肤色 + ZWJ 组合，
 * 另含国旗（区域指示符对）与键帽（#️⃣/1️⃣ 等）。
 */
const EMOJI_SEQUENCE = String.raw`[\u{1F1E6}-\u{1F1FF}]{2}|[#*0-9]\uFE0F?\u20E3|\p{Extended_Pictographic}(?:\uFE0F|\uFE0E)?(?:[\u{1F3FB}-\u{1F3FF}])?(?:\u200D\p{Extended_Pictographic}(?:\uFE0F|\uFE0E)?(?:[\u{1F3FB}-\u{1F3FF}])?)*`;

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
    if (names.length === 0 && !/\p{Extended_Pictographic}/u.test(text)) return [text];

    const alternatives: string[] = [];
    if (names.length > 0) {
      alternatives.push(`(@(?:${names.map((n) => escapeRe(n.name)).join('|')}))`);
    }
    alternatives.push(`(${EMOJI_SEQUENCE})`);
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
          <span key={`e-${key++}`} className={anim ? `emoji-anim anim-${anim}` : 'emoji-glyph'}>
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
