/**
 * 生成 UUID v4。
 *
 * crypto.randomUUID 仅在安全上下文（HTTPS / localhost）可用，公网 HTTP 访问时
 * 浏览器会直接不提供该方法，导致发送消息等功能异常；这里降级使用同样可用的
 * crypto.getRandomValues 生成合规的 v4 UUID。
 */
export function uuid(): string {
  const c = typeof crypto !== 'undefined' ? crypto : undefined;
  if (c && typeof c.randomUUID === 'function') {
    try {
      return c.randomUUID();
    } catch {
      /* 某些 WebView 暴露方法但调用受限，继续走降级实现 */
    }
  }
  const bytes = new Uint8Array(16);
  if (c && typeof c.getRandomValues === 'function') {
    c.getRandomValues(bytes);
  } else {
    for (let i = 0; i < bytes.length; i++) bytes[i] = Math.floor(Math.random() * 256);
  }
  bytes[6] = (bytes[6] & 0x0f) | 0x40;
  bytes[8] = (bytes[8] & 0x3f) | 0x80;
  const hex = Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join('');
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
}
