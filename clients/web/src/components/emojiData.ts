/** 表情数据：静态表情分组 + 动态表情（CSS 动画） */
import type { MessageKey } from '../i18n';

export interface EmojiGroup {
  titleKey: MessageKey;
  items: string[];
}

/** 静态表情：按场景分组（面板 11 列网格，组内顺序即展示顺序） */
export const STATIC_EMOJI_GROUPS: EmojiGroup[] = [
  {
    titleKey: 'chat.emoji.group.common',
    items: [
      '😀', '😃', '😄', '😁', '😆', '😅', '😂', '🤣', '😊', '😇', '🙂', '🙃',
      '😉', '😌', '😍', '🥰', '😘', '😋', '😛', '😝', '😜', '🤪', '🤨', '🧐',
      '🤓', '😎', '🥳', '😏', '😒', '🙄', '😬', '🤩', '🤭', '😴', '🤤', '🥱',
      '😵', '🤯', '😷', '🤒', '🤕', '🥴',
    ],
  },
  {
    titleKey: 'chat.emoji.group.gestures',
    items: [
      '👍', '👎', '👌', '✌️', '🤞', '🤟', '🤘', '🤙', '👈', '👉', '👆', '👇',
      '☝️', '👋', '🤚', '🖐️', '✋', '🖖', '🙏', '💪', '👏', '🙌', '🤝', '👐',
      '🫶', '🤲', '🫰', '🫱', '🫲', '🫳', '🫴', '👊', '✊', '🤛', '🤜', '🤌',
      '🤏', '🫵',
    ],
  },
  {
    titleKey: 'chat.emoji.group.mood',
    items: [
      '❤️', '🧡', '💛', '💚', '💙', '💜', '🖤', '🤍', '💔', '💕', '💞', '💓',
      '💗', '💖', '💘', '😢', '😭', '😤', '😠', '😡', '🤬', '😱', '😨', '🤗',
      '💋', '💌', '💝', '💐', '🌹', '🥲',
    ],
  },
  {
    titleKey: 'chat.emoji.group.people',
    items: [
      '👶', '🧒', '👦', '👧', '🧑', '👱', '👨', '🧔', '👩', '👵', '👴', '🧓',
      '👮', '🕵️', '💂', '👷', '🤴', '👸', '🧙', '🧑‍🚀', '👩‍💻', '👨‍💻', '🧑‍🍳',
      '👩‍🏫', '👨‍🔬', '🧑‍🎨', '👩‍⚕️', '👨‍⚕️', '🧑‍✈️', '💃',
    ],
  },
  {
    titleKey: 'chat.emoji.group.animals',
    items: [
      '🐶', '🐱', '🐭', '🐹', '🐰', '🦊', '🐻', '🐼', '🐨', '🐯', '🦁', '🐮',
      '🐷', '🐸', '🐵', '🦄', '🐝', '🦋', '🐔', '🐧', '🐦', '🐤', '🦆', '🦅',
      '🦉', '🦇', '🐺', '🐗', '🐴', '🦓', '🦒', '🐘', '🐪', '🐫', '🦘', '🐕',
    ],
  },
  {
    titleKey: 'chat.emoji.group.nature',
    items: [
      '🌵', '🌲', '🌳', '🌴', '🌱', '🌿', '☘️', '🍀', '🌾', '🌷', '🌺', '🌸',
      '🌼', '🌻', '🌞', '🌝', '🌙', '🌎', '🌍', '🌏', '🌟', '💫', '✨', '☄️',
      '☀️', '🌤️', '⛅️', '☁️', '🌧️', '⛈️', '🌩️', '❄️', '⛄️', '🌪️', '🌫️', '☔️',
      '💧', '🌊', '🌈', '⛰️',
    ],
  },
  {
    titleKey: 'chat.emoji.group.food',
    items: [
      '🍏', '🍐', '🍊', '🍋', '🍌', '🍉', '🍇', '🍓', '🫐', '🍈', '🍒', '🍑',
      '🥭', '🍍', '🥥', '🥝', '🍅', '🥑', '🥦', '🥒', '🌶️', '🌽', '🥕', '🍞',
      '🥐', '🥨', '🧀', '🥚', '🍳', '🥞', '🥓', '🍗', '🍔', '🍟', '🍕', '🌭',
      '🥪', '🌮', '🥗', '🍜', '🍣', '🍱', '🍤', '🍚',
    ],
  },
  {
    titleKey: 'chat.emoji.group.drinks',
    items: ['☕️', '🍵', '🧃', '🥤', '🍶', '🍺', '🍻', '🥂', '🍷', '🥃', '🍸', '🍹', '🍾', '🧉'],
  },
  {
    titleKey: 'chat.emoji.group.activities',
    items: [
      '🎆', '🎇', '🧨', '🎈', '🎉', '🎊', '🎀', '🎁', '🎗️', '🎟️', '🎖️', '🏆',
      '🏅', '🥇', '🥈', '🥉', '⚽️', '⚾️', '🥎', '🏀', '🏐', '🏈', '🎾', '🥏',
      '🎳', '🏓', '🏸', '🥊', '🥋', '⛳️', '⛸️', '🎣', '🤿', '🎽', '🎿', '🎯',
      '🎱', '🎮', '🎲', '🧩', '🧸', '🎨', '🎬', '🎤', '🎧', '🎼', '🎵', '🎶',
      '🎹', '🥁', '🎷', '🎺', '🎸', '🎻', '🎭',
    ],
  },
  {
    titleKey: 'chat.emoji.group.travel',
    items: [
      '🚗', '🚕', '🚙', '🚌', '🚎', '🚓', '🚑', '🚒', '🚐', '🚚', '🚛', '🚜',
      '🚲', '🛵', '🏍️', '🚨', '🚔', '🚘', '🚖', '🚡', '🚝', '🚄', '🚅', '🚂',
      '🚆', '🚇', '🚉', '✈️', '🛫', '💺', '🛸', '🚁', '🛶', '⛵️', '🚤', '🚢',
      '⚓️', '⛽️', '🚧', '🚦',
    ],
  },
  {
    titleKey: 'chat.emoji.group.places',
    items: [
      '🗺️', '🗿', '🗽', '🗼', '🏰', '🏯', '🏟️', '🎡', '🎢', '⛲️', '🏖️', '🏝️',
      '🏜️', '🌋', '🏔️', '🏕️', '🏠', '🏡', '🏢', '🏬', '🏥', '🏦', '🏨', '🏪',
      '🏫', '💒', '⛪️', '🕌', '🏛️', '🌆', '🌃', '🌉',
    ],
  },
  {
    titleKey: 'chat.emoji.group.objects',
    items: [
      '📱', '💻', '⌨️', '🖥️', '🖨️', '🖱️', '💽', '💾', '💿', '📷', '📸', '📹',
      '🎥', '📞', '☎️', '📟', '📠', '📺', '📻', '🎙️', '⏰', '⌛️', '⏳', '📡',
      '🔋', '🔌', '💡', '🔦', '🕯️', '💰', '💳', '💎', '🔧', '🔨', '🛠️', '⚙️',
      '🔫', '💣', '🔪', '🛡️', '🔮', '🔭', '🔬', '🧪', '💊', '💉', '🧬', '🦠',
      '🌡️', '🧹', '🧺', '🚿', '🛁', '🧼', '🪥', '🧽', '🧴', '🔑', '🚪', '🪑',
      '🛋️', '🛏️', '🎁', '📿',
    ],
  },
  {
    titleKey: 'chat.emoji.group.symbols',
    items: [
      '✅', '❌', '❗️', '❓', '⚠️', '💯', '💠', '🔱', '📛', '🔰', '♻️', '✳️',
      '❇️', '™️', '©️', '®️', '➰', '➿', '🔚', '🔙', '🔛', '🔝', '🔜', '✔️',
      '☑️', '🔘', '🔴', '🟠', '🟡', '🟢', '🔵', '🟣', '⚫️', '⚪️', '🟤', '🔺',
      '🔻', '🔸', '🔹', '🔶', '🔷', '🔳', '🔲', '🟥', '🟧', '🟨', '🟩', '🟦',
      '🟪', '⬛️', '⬜️', '🟫',
    ],
  },
];

/** 动态表情：气泡内渲染时套用 CSS 动画（anim 对应 styles.css 中的 .anim-*） */
export interface AnimatedEmoji {
  char: string;
  nameKey: MessageKey;
  anim: string;
}

export const ANIMATED_EMOJIS: AnimatedEmoji[] = [
  // 庆祝 / 氛围
  { char: '🎉', nameKey: 'chat.emoji.name.celebrate', anim: 'party' },
  { char: '🎊', nameKey: 'chat.emoji.name.confetti', anim: 'confetti' },
  { char: '🎈', nameKey: 'chat.emoji.name.balloon', anim: 'float' },
  { char: '🎁', nameKey: 'chat.emoji.name.gift', anim: 'bounce' },
  { char: '🎂', nameKey: 'chat.emoji.name.birthday', anim: 'party' },
  { char: '🔥', nameKey: 'chat.emoji.name.fire', anim: 'fire' },
  { char: '💥', nameKey: 'chat.emoji.name.boom', anim: 'boom' },
  { char: '⚡️', nameKey: 'chat.emoji.name.lightning', anim: 'flash' },
  { char: '🌈', nameKey: 'chat.emoji.name.rainbow', anim: 'rainbow' },
  { char: '⭐️', nameKey: 'chat.emoji.name.sparkle', anim: 'twinkle' },
  { char: '🚀', nameKey: 'chat.emoji.name.rocket', anim: 'rocket' },
  { char: '🏆', nameKey: 'chat.emoji.name.trophy', anim: 'shine' },
  // 表情
  { char: '😂', nameKey: 'chat.emoji.name.laughCry', anim: 'laugh' },
  { char: '😆', nameKey: 'chat.emoji.name.giggle', anim: 'laugh' },
  { char: '🤣', nameKey: 'chat.emoji.name.rofl', anim: 'shake' },
  { char: '😍', nameKey: 'chat.emoji.name.heartEyes', anim: 'heart-eyes' },
  { char: '🥰', nameKey: 'chat.emoji.name.blissful', anim: 'pulse' },
  { char: '🤩', nameKey: 'chat.emoji.name.starStruck', anim: 'twinkle' },
  { char: '😘', nameKey: 'chat.emoji.name.kiss', anim: 'beat' },
  { char: '😎', nameKey: 'chat.emoji.name.cool', anim: 'glow' },
  { char: '😭', nameKey: 'chat.emoji.name.sob', anim: 'jello' },
  { char: '😡', nameKey: 'chat.emoji.name.angry', anim: 'wobble' },
  { char: '😱', nameKey: 'chat.emoji.name.shocked', anim: 'shake' },
  { char: '🤯', nameKey: 'chat.emoji.name.mindBlown', anim: 'boom' },
  { char: '🥳', nameKey: 'chat.emoji.name.party', anim: 'bounce' },
  // 手势 / 人物
  { char: '👏', nameKey: 'chat.emoji.name.clap', anim: 'clap' },
  { char: '👋', nameKey: 'chat.emoji.name.wave', anim: 'swing' },
  { char: '👍', nameKey: 'chat.emoji.name.thumbsUp', anim: 'bounce' },
  { char: '👎', nameKey: 'chat.emoji.name.thumbsDown', anim: 'flip' },
  { char: '💪', nameKey: 'chat.emoji.name.cheer', anim: 'pulse' },
  { char: '🙏', nameKey: 'chat.emoji.name.please', anim: 'pulse' },
  { char: '🤝', nameKey: 'chat.emoji.name.handshake', anim: 'wobble' },
  { char: '🫶', nameKey: 'chat.emoji.name.fingerHeart', anim: 'beat' },
  { char: '💃', nameKey: 'chat.emoji.name.dance', anim: 'dance' },
  // 心情
  { char: '❤️', nameKey: 'chat.emoji.name.heartbeat', anim: 'beat' },
  { char: '💖', nameKey: 'chat.emoji.name.lovestruck', anim: 'beat' },
  { char: '🌹', nameKey: 'chat.emoji.name.rose', anim: 'glow' },
  { char: '🌸', nameKey: 'chat.emoji.name.cherryBlossom', anim: 'float' },
  // 动物
  { char: '🐶', nameKey: 'chat.emoji.name.dog', anim: 'wobble' },
  { char: '🐱', nameKey: 'chat.emoji.name.cat', anim: 'pulse' },
  { char: '🐰', nameKey: 'chat.emoji.name.rabbit', anim: 'bounce' },
  { char: '🐼', nameKey: 'chat.emoji.name.panda', anim: 'drift' },
  { char: '🦄', nameKey: 'chat.emoji.name.unicorn', anim: 'float' },
  { char: '🐝', nameKey: 'chat.emoji.name.bee', anim: 'drift' },
  { char: '🦋', nameKey: 'chat.emoji.name.butterfly', anim: 'float' },
  // 自然
  { char: '🌞', nameKey: 'chat.emoji.name.sun', anim: 'spin' },
  { char: '🌙', nameKey: 'chat.emoji.name.moon', anim: 'drift' },
  { char: '🍀', nameKey: 'chat.emoji.name.lucky', anim: 'drift' },
  // 生活
  { char: '💰', nameKey: 'chat.emoji.name.rich', anim: 'glow' },
  { char: '🍺', nameKey: 'chat.emoji.name.cheers', anim: 'clap' },
  { char: '☕️', nameKey: 'chat.emoji.name.coffee', anim: 'pulse' },
  { char: '🍕', nameKey: 'chat.emoji.name.pizza', anim: 'wobble' },
  { char: '⚽️', nameKey: 'chat.emoji.name.soccer', anim: 'spin' },
  { char: '🏀', nameKey: 'chat.emoji.name.basketball', anim: 'bounce' },
  { char: '🎯', nameKey: 'chat.emoji.name.bullseye', anim: 'pulse' },
  { char: '🎮', nameKey: 'chat.emoji.name.game', anim: 'shake' },
  { char: '🎸', nameKey: 'chat.emoji.name.guitar', anim: 'swing' },
  { char: '🎧', nameKey: 'chat.emoji.name.music', anim: 'pulse' },
  { char: '💡', nameKey: 'chat.emoji.name.idea', anim: 'glow' },
  { char: '✅', nameKey: 'chat.emoji.name.done', anim: 'bounce' },
  { char: '❌', nameKey: 'chat.emoji.name.nope', anim: 'flip' },
  { char: '❓', nameKey: 'chat.emoji.name.question', anim: 'wobble' },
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
