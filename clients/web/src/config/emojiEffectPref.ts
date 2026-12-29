/**
 * 表情特效显示偏好
 *
 * - 控制聊天区动态表情大特效是否播放
 * - 本地缓存：localStorage（eim.emoji-effect），默认开启
 * - 账号同步：服务端偏好 chat.emoji_effect，登录后读取、切换时写回
 * - 变更时广播事件，聊天页与设置页即时生效
 */
import { useEffect, useState } from 'react';
import { getPreferences, savePreference } from '../api/preferences';

const STORAGE_KEY = 'eim.emoji-effect';
export const EMOJI_EFFECT_PREF_KEY = 'chat.emoji_effect';
export const EMOJI_EFFECT_EVENT = 'eim:emoji-effect';
let localChangeSeq = 0;
let pendingSaves = 0;

export function getEmojiEffectEnabled(): boolean {
  try {
    return localStorage.getItem(STORAGE_KEY) !== '0';
  } catch {
    return true;
  }
}

function applyLocalEmojiEffect(enabled: boolean): void {
  try {
    localStorage.setItem(STORAGE_KEY, enabled ? '1' : '0');
  } catch {
    /* 本地存储不可用时忽略：本次会话内仍通过事件生效 */
  }
  window.dispatchEvent(new CustomEvent<boolean>(EMOJI_EFFECT_EVENT, { detail: enabled }));
}

export function setEmojiEffectEnabled(enabled: boolean): void {
  localChangeSeq += 1;
  pendingSaves += 1;
  applyLocalEmojiEffect(enabled);
  void savePreference(EMOJI_EFFECT_PREF_KEY, enabled)
    .catch(() => {
      /* 服务端保存失败时保留本地设置 */
    })
    .finally(() => {
      pendingSaves = Math.max(0, pendingSaves - 1);
    });
}

/** 登录后从服务端读取账号偏好；请求期间用户已手动切换或仍有保存请求时以本地为准 */
export async function syncEmojiEffectFromServer(): Promise<void> {
  const seq = localChangeSeq;
  try {
    const values = await getPreferences([EMOJI_EFFECT_PREF_KEY]);
    const value = values[EMOJI_EFFECT_PREF_KEY];
    if (typeof value !== 'boolean') return;
    if (localChangeSeq !== seq || pendingSaves > 0) return;
    if (value !== getEmojiEffectEnabled()) applyLocalEmojiEffect(value);
  } catch {
    /* 读取失败保持本地设置 */
  }
}

export function useEmojiEffectEnabled(): [boolean, (enabled: boolean) => void] {
  const [enabled, setEnabled] = useState(getEmojiEffectEnabled);
  useEffect(() => {
    const onEvent = (event: Event) => {
      setEnabled((event as CustomEvent<boolean>).detail ?? getEmojiEffectEnabled());
    };
    const onStorage = (event: StorageEvent) => {
      if (event.key === STORAGE_KEY) setEnabled(getEmojiEffectEnabled());
    };
    window.addEventListener(EMOJI_EFFECT_EVENT, onEvent);
    window.addEventListener('storage', onStorage);
    return () => {
      window.removeEventListener(EMOJI_EFFECT_EVENT, onEvent);
      window.removeEventListener('storage', onStorage);
    };
  }, []);
  return [enabled, setEmojiEffectEnabled];
}
