/** 表情数据：静态表情分组 + 动态表情（CSS 动画） */

export interface EmojiGroup {
  title: string;
  items: string[];
}

export const STATIC_EMOJI_GROUPS: EmojiGroup[] = [
  {
    title: '常用',
    items: [
      '😀', '😄', '😁', '😆', '😅', '😂', '🤣', '😊', '😇', '🙂', '🙃', '😉',
      '😌', '😍', '🥰', '😘', '😋', '😛', '😝', '😜', '🤪', '🤨', '🧐', '🤓',
      '😎', '🥳', '😏', '😒', '🙄', '😬',
    ],
  },
  {
    title: '手势',
    items: ['👍', '👎', '👌', '✌️', '🤞', '🤟', '🤘', '🤙', '👈', '👉', '👆', '👇', '☝️', '👋', '🤚', '🖐️', '✋', '🖖', '🙏', '💪'],
  },
  {
    title: '心情',
    items: ['❤️', '🧡', '💛', '💚', '💙', '💜', '🖤', '🤍', '💔', '💕', '💞', '💓', '💗', '💖', '💘', '😢', '😭', '😤', '😠', '😡', '🤬', '😱', '😨', '🤗'],
  },
  {
    title: '动物',
    items: ['🐶', '🐱', '🐭', '🐹', '🐰', '🦊', '🐻', '🐼', '🐨', '🐯', '🦁', '🐮', '🐷', '🐸', '🐵', '🦄', '🐝', '🦋'],
  },
  {
    title: '美食',
    items: ['🍎', '🍉', '🍇', '🍓', '🍒', '🍑', '🥭', '🍍', '🥝', '🍅', '🥑', '🍔', '🍟', '🍕', '🌭', '🍿', '🧁', '🍰', '🎂', '🍭', '🍫', '🍺', '☕️', '🥤'],
  },
  {
    title: '活动',
    items: ['⚽️', '🏀', '🏈', '⚾️', '🎾', '🏐', '🎱', '🏓', '🏸', '🥊', '🎯', '🎮', '🎲', '🎨', '🎬', '🎤', '🎧', '🎼', '🎹', '🥁'],
  },
  {
    title: '符号',
    items: ['✅', '❌', '❗️', '❓', '⚠️', '💯', '🔥', '✨', '⭐️', '🌟', '💫', '⚡️', '🎉', '🎊', '🎈', '🎁', '🏆', '🥇', '🔔', '💡'],
  },
];

/** 动态表情：气泡内渲染时套用 CSS 动画（anim 对应 styles.css 中的 .anim-*） */
export interface AnimatedEmoji {
  char: string;
  name: string;
  anim: string;
}

export const ANIMATED_EMOJIS: AnimatedEmoji[] = [
  { char: '🎉', name: '庆祝', anim: 'party' },
  { char: '🔥', name: '火焰', anim: 'fire' },
  { char: '❤️', name: '心跳', anim: 'beat' },
  { char: '⭐️', name: '闪耀', anim: 'twinkle' },
  { char: '🚀', name: '起飞', anim: 'rocket' },
  { char: '🥳', name: '派对', anim: 'bounce' },
  { char: '😂', name: '笑哭', anim: 'laugh' },
  { char: '😍', name: '心动', anim: 'heart-eyes' },
  { char: '👏', name: '鼓掌', anim: 'clap' },
  { char: '💃', name: '跳舞', anim: 'dance' },
  { char: '🏆', name: '奖杯', anim: 'shine' },
  { char: '🎈', name: '气球', anim: 'float' },
  { char: '💥', name: '爆炸', anim: 'boom' },
  { char: '🌈', name: '彩虹', anim: 'rainbow' },
  { char: '⚡️', name: '闪电', anim: 'flash' },
  { char: '🎊', name: '彩带', anim: 'confetti' },
];

/** 字符 → 动画名（消息渲染用） */
export const ANIM_BY_CHAR: Record<string, string> = Object.fromEntries(
  ANIMATED_EMOJIS.map((e) => [e.char, e.anim]),
);

/** 最近使用（localStorage，最多 16 个） */
const RECENT_KEY = 'eim-recent-emoji';

export function loadRecentEmojis(): string[] {
  try {
    const raw = localStorage.getItem(RECENT_KEY);
    const list = raw ? (JSON.parse(raw) as string[]) : [];
    return Array.isArray(list) ? list.filter((x) => typeof x === 'string').slice(0, 16) : [];
  } catch {
    return [];
  }
}

export function pushRecentEmoji(char: string): string[] {
  const next = [char, ...loadRecentEmojis().filter((c) => c !== char)].slice(0, 16);
  try {
    localStorage.setItem(RECENT_KEY, JSON.stringify(next));
  } catch {
    /* 忽略存储失败 */
  }
  return next;
}
