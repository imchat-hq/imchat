/**
 * 头像配色：按用户名哈希取色（全站一致的稳定配色）。
 * 独立模块避免 Shell ↔ 头像组件循环依赖；Shell 仍 re-export avColor 兼容旧引用。
 */

/** 头像稳定配色色板（与原型一致） */
export const AV_COLORS = [
  '#4f8cff', '#a78bfa', '#38d39f', '#f5a623',
  '#ff6b6b', '#38bdf8', '#f0762b', '#7c5ce0',
];

export function avColor(seed: string): string {
  let h = 0;
  for (let i = 0; i < seed.length; i++) h = (h * 31 + seed.charCodeAt(i)) >>> 0;
  return AV_COLORS[h % AV_COLORS.length];
}