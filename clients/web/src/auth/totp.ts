/**
 * 浏览器端 TOTP 码生成器（Web Crypto，RFC 6238 / SHA-1 / 30s / 6 位）
 *
 * 用于「安全设置」页实时展示当前动码令验证码，方便用户核对绑定是否成功。
 * 依赖 crypto.subtle —— 需要安全上下文（localhost / https）。
 */

import { msg } from '../i18n/core';

const B32_ALPHABET = 'ABCDEFGHIJKLMNOPQRSTUVWXYZ234567';

/** base32 解码（RFC 4648，忽略大小写与填充符）
 *  返回类型不显式标注，让 TS 推断为 Uint8Array<ArrayBuffer>（Web Crypto 要求） */
export function base32Decode(input: string) {
  const clean = input.toUpperCase().replace(/=+$/, '').replace(/\s+/g, '');
  let bits = 0;
  let value = 0;
  const out: number[] = [];
  for (const ch of clean) {
    const idx = B32_ALPHABET.indexOf(ch);
    if (idx < 0) throw new Error(msg('contacts.totp.invalidBase32', { char: ch }));
    value = (value << 5) | idx;
    bits += 5;
    if (bits >= 8) {
      out.push((value >>> (bits - 8)) & 0xff);
      bits -= 8;
    }
  }
  return new Uint8Array(out);
}

/** 生成当前窗口的 TOTP 验证码 */
export async function totpGenerate(
  secretBase32: string,
  timestampMs: number = Date.now(),
  period = 30,
  digits = 6,
): Promise<string> {
  const keyBytes = base32Decode(secretBase32);
  const counter = Math.floor(timestampMs / 1000 / period);

  // 8 字节大端计数器
  const buf = new ArrayBuffer(8);
  new DataView(buf).setBigUint64(0, BigInt(counter), false);

  const key = await crypto.subtle.importKey(
    'raw',
    keyBytes,
    { name: 'HMAC', hash: 'SHA-1' },
    false,
    ['sign'],
  );
  const hmac = new Uint8Array(await crypto.subtle.sign('HMAC', key, buf));

  // 动态截断（RFC 4226）
  const offset = hmac[hmac.length - 1] & 0x0f;
  const bin =
    ((hmac[offset] & 0x7f) << 24) |
    (hmac[offset + 1] << 16) |
    (hmac[offset + 2] << 8) |
    hmac[offset + 3];
  return (bin % 10 ** digits).toString().padStart(digits, '0');
}

/** 当前窗口剩余秒数（用于倒计时展示） */
export function totpSecondsRemaining(period = 30, timestampMs = Date.now()): number {
  return period - (Math.floor(timestampMs / 1000) % period);
}

/** 密钥按 4 位分组美化展示 */
export function formatSecret(secret: string): string {
  return (secret.match(/.{1,4}/g) || []).join(' ');
}