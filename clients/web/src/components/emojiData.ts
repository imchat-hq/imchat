/** 表情数据：静态表情分组 + 动态表情（CSS 动画） */

export interface EmojiGroup {
  title: string;
  items: string[];
}

/** 静态表情：按场景分组（面板 11 列网格，组内顺序即展示顺序） */
export const STATIC_EMOJI_GROUPS: EmojiGroup[] = [
  {
    title: '常用',
    items: [
      '😀', '😃', '😄', '😁', '😆', '😅', '😂', '🤣', '😊', '😇', '🙂', '🙃',
      '😉', '😌', '😍', '🥰', '😘', '😋', '😛', '😝', '😜', '🤪', '🤨', '🧐',
      '🤓', '😎', '🥳', '😏', '😒', '🙄', '😬', '🤩', '🤭', '😴', '🤤', '🥱',
      '😵', '🤯', '😷', '🤒', '🤕', '🥴',
    ],
  },
  {
    title: '手势',
    items: [
      '👍', '👎', '👌', '✌️', '🤞', '🤟', '🤘', '🤙', '👈', '👉', '👆', '👇',
      '☝️', '👋', '🤚', '🖐️', '✋', '🖖', '🙏', '💪', '👏', '🙌', '🤝', '👐',
      '🫶', '🤲', '🫰', '🫱', '🫲', '🫳', '🫴', '👊', '✊', '🤛', '🤜', '🤌',
      '🤏', '🫵',
    ],
  },
  {
    title: '心情',
    items: [
      '❤️', '🧡', '💛', '💚', '💙', '💜', '🖤', '🤍', '💔', '💕', '💞', '💓',
      '💗', '💖', '💘', '😢', '😭', '😤', '😠', '😡', '🤬', '😱', '😨', '🤗',
      '💋', '💌', '💝', '💐', '🌹', '🥲',
    ],
  },
  {
    title: '人物',
    items: [
      '👶', '🧒', '👦', '👧', '🧑', '👱', '👨', '🧔', '👩', '👵', '👴', '🧓',
      '👮', '🕵️', '💂', '👷', '🤴', '👸', '🧙', '🧑‍🚀', '👩‍💻', '👨‍💻', '🧑‍🍳',
      '👩‍🏫', '👨‍🔬', '🧑‍🎨', '👩‍⚕️', '👨‍⚕️', '🧑‍✈️', '💃',
    ],
  },
  {
    title: '动物',
    items: [
      '🐶', '🐱', '🐭', '🐹', '🐰', '🦊', '🐻', '🐼', '🐨', '🐯', '🦁', '🐮',
      '🐷', '🐸', '🐵', '🦄', '🐝', '🦋', '🐔', '🐧', '🐦', '🐤', '🦆', '🦅',
      '🦉', '🦇', '🐺', '🐗', '🐴', '🦓', '🦒', '🐘', '🐪', '🐫', '🦘', '🐕',
    ],
  },
  {
    title: '自然',
    items: [
      '🌵', '🌲', '🌳', '🌴', '🌱', '🌿', '☘️', '🍀', '🌾', '🌷', '🌺', '🌸',
      '🌼', '🌻', '🌞', '🌝', '🌙', '🌎', '🌍', '🌏', '🌟', '💫', '✨', '☄️',
      '☀️', '🌤️', '⛅️', '☁️', '🌧️', '⛈️', '🌩️', '❄️', '⛄️', '🌪️', '🌫️', '☔️',
      '💧', '🌊', '🌈', '⛰️',
    ],
  },
  {
    title: '美食',
    items: [
      '🍏', '🍐', '🍊', '🍋', '🍌', '🍉', '🍇', '🍓', '🫐', '🍈', '🍒', '🍑',
      '🥭', '🍍', '🥥', '🥝', '🍅', '🥑', '🥦', '🥒', '🌶️', '🌽', '🥕', '🍞',
      '🥐', '🥨', '🧀', '🥚', '🍳', '🥞', '🥓', '🍗', '🍔', '🍟', '🍕', '🌭',
      '🥪', '🌮', '🥗', '🍜', '🍣', '🍱', '🍤', '🍚',
    ],
  },
  {
    title: '饮品',
    items: ['☕️', '🍵', '🧃', '🥤', '🍶', '🍺', '🍻', '🥂', '🍷', '🥃', '🍸', '🍹', '🍾', '🧉'],
  },
  {
    title: '活动',
    items: [
      '🎆', '🎇', '🧨', '🎈', '🎉', '🎊', '🎀', '🎁', '🎗️', '🎟️', '🎖️', '🏆',
      '🏅', '🥇', '🥈', '🥉', '⚽️', '⚾️', '🥎', '🏀', '🏐', '🏈', '🎾', '🥏',
      '🎳', '🏓', '🏸', '🥊', '🥋', '⛳️', '⛸️', '🎣', '🤿', '🎽', '🎿', '🎯',
      '🎱', '🎮', '🎲', '🧩', '🧸', '🎨', '🎬', '🎤', '🎧', '🎼', '🎵', '🎶',
      '🎹', '🥁', '🎷', '🎺', '🎸', '🎻', '🎭',
    ],
  },
  {
    title: '出行',
    items: [
      '🚗', '🚕', '🚙', '🚌', '🚎', '🚓', '🚑', '🚒', '🚐', '🚚', '🚛', '🚜',
      '🚲', '🛵', '🏍️', '🚨', '🚔', '🚘', '🚖', '🚡', '🚝', '🚄', '🚅', '🚂',
      '🚆', '🚇', '🚉', '✈️', '🛫', '💺', '🛸', '🚁', '🛶', '⛵️', '🚤', '🚢',
      '⚓️', '⛽️', '🚧', '🚦',
    ],
  },
  {
    title: '地点',
    items: [
      '🗺️', '🗿', '🗽', '🗼', '🏰', '🏯', '🏟️', '🎡', '🎢', '⛲️', '🏖️', '🏝️',
      '🏜️', '🌋', '🏔️', '🏕️', '🏠', '🏡', '🏢', '🏬', '🏥', '🏦', '🏨', '🏪',
      '🏫', '💒', '⛪️', '🕌', '🏛️', '🌆', '🌃', '🌉',
    ],
  },
  {
    title: '物品',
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
    title: '符号',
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
  name: string;
  anim: string;
}

export const ANIMATED_EMOJIS: AnimatedEmoji[] = [
  // 庆祝 / 氛围
  { char: '🎉', name: '庆祝', anim: 'party' },
  { char: '🎊', name: '彩带', anim: 'confetti' },
  { char: '🎈', name: '气球', anim: 'float' },
  { char: '🎁', name: '礼物', anim: 'bounce' },
  { char: '🎂', name: '生日', anim: 'party' },
  { char: '🔥', name: '火焰', anim: 'fire' },
  { char: '💥', name: '爆炸', anim: 'boom' },
  { char: '⚡️', name: '闪电', anim: 'flash' },
  { char: '🌈', name: '彩虹', anim: 'rainbow' },
  { char: '⭐️', name: '闪耀', anim: 'twinkle' },
  { char: '🚀', name: '起飞', anim: 'rocket' },
  { char: '🏆', name: '奖杯', anim: 'shine' },
  // 表情
  { char: '😂', name: '笑哭', anim: 'laugh' },
  { char: '😆', name: '偷笑', anim: 'laugh' },
  { char: '🤣', name: '笑翻', anim: 'shake' },
  { char: '😍', name: '心动', anim: 'heart-eyes' },
  { char: '🥰', name: '幸福', anim: 'pulse' },
  { char: '🤩', name: '星星眼', anim: 'twinkle' },
  { char: '😘', name: '飞吻', anim: 'beat' },
  { char: '😎', name: '墨镜', anim: 'glow' },
  { char: '😭', name: '大哭', anim: 'jello' },
  { char: '😡', name: '生气', anim: 'wobble' },
  { char: '😱', name: '惊恐', anim: 'shake' },
  { char: '🤯', name: '炸裂', anim: 'boom' },
  { char: '🥳', name: '派对', anim: 'bounce' },
  // 手势 / 人物
  { char: '👏', name: '鼓掌', anim: 'clap' },
  { char: '👋', name: '招手', anim: 'swing' },
  { char: '👍', name: '点赞', anim: 'bounce' },
  { char: '👎', name: '踩', anim: 'flip' },
  { char: '💪', name: '加油', anim: 'pulse' },
  { char: '🙏', name: '拜托', anim: 'pulse' },
  { char: '🤝', name: '握手', anim: 'wobble' },
  { char: '🫶', name: '比心', anim: 'beat' },
  { char: '💃', name: '跳舞', anim: 'dance' },
  // 心情
  { char: '❤️', name: '心跳', anim: 'beat' },
  { char: '💖', name: '心动', anim: 'beat' },
  { char: '🌹', name: '玫瑰', anim: 'glow' },
  { char: '🌸', name: '樱花', anim: 'float' },
  // 动物
  { char: '🐶', name: '小狗', anim: 'wobble' },
  { char: '🐱', name: '小猫', anim: 'pulse' },
  { char: '🐰', name: '兔子', anim: 'bounce' },
  { char: '🐼', name: '熊猫', anim: 'drift' },
  { char: '🦄', name: '独角兽', anim: 'float' },
  { char: '🐝', name: '蜜蜂', anim: 'drift' },
  { char: '🦋', name: '蝴蝶', anim: 'float' },
  // 自然
  { char: '🌞', name: '太阳', anim: 'spin' },
  { char: '🌙', name: '月亮', anim: 'drift' },
  { char: '🍀', name: '幸运', anim: 'drift' },
  // 生活
  { char: '💰', name: '发财', anim: 'glow' },
  { char: '🍺', name: '干杯', anim: 'clap' },
  { char: '☕️', name: '咖啡', anim: 'pulse' },
  { char: '🍕', name: '披萨', anim: 'wobble' },
  { char: '⚽️', name: '足球', anim: 'spin' },
  { char: '🏀', name: '篮球', anim: 'bounce' },
  { char: '🎯', name: '中靶', anim: 'pulse' },
  { char: '🎮', name: '游戏', anim: 'shake' },
  { char: '🎸', name: '吉他', anim: 'swing' },
  { char: '🎧', name: '音乐', anim: 'pulse' },
  { char: '💡', name: '灵感', anim: 'glow' },
  { char: '✅', name: '完成', anim: 'bounce' },
  { char: '❌', name: '不行', anim: 'flip' },
  { char: '❓', name: '疑问', anim: 'wobble' },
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
