import { scopedKey } from './sessionScope';
import { sealJson, unsealJson, type Sealed } from './mailCache';
import type { ChatMessage } from '../types';

// 独立于可淘汰的聊天历史。按浏览器源、桌面配置档案和用户隔离。
// 每条消息单独提交，避免多个标签页用整份旧快照覆盖新消息。
export async function openOutbox(user: string) {
  const db = await new Promise<IDBDatabase>((resolve, reject) => {
    const request = indexedDB.open(scopedKey('eim-outbox-' + user), 1);
    request.onupgradeneeded = () => {
      request.result.createObjectStore('keys');
      request.result.createObjectStore('pending');
    };
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error);
  });
  db.onversionchange = () => db.close();

  function commit<T>(store: string, op: (s: IDBObjectStore) => IDBRequest<T>, mode: IDBTransactionMode = 'readonly') {
    return new Promise<T>((resolve, reject) => {
      const tx = db.transaction(store, mode);
      const request = op(tx.objectStore(store));
      tx.oncomplete = () => resolve(request.result);
      tx.onabort = () => reject(tx.error);
    });
  }

  // 不依赖邮箱服务。密钥不可导出，首次创建与读取使用互斥的读写事务。
  // 非安全上下文（公网 HTTP）下浏览器不提供 crypto.subtle，此时退化为明文记录，
  // 仅用于离线待发队列；消息确认后立即从本地删除。
  const subtle = typeof crypto !== 'undefined' ? crypto.subtle : undefined;
  let key: CryptoKey | null = null;
  if (subtle) {
    const candidate = await subtle.generateKey({ name: 'AES-GCM', length: 256 }, false, ['encrypt', 'decrypt']);
    const existing = await commit<CryptoKey | undefined>('keys', store => {
      const get = store.get('key');
      get.onsuccess = () => { if (!get.result) store.add(candidate, 'key'); };
      return get;
    }, 'readwrite');
    key = existing ?? candidate;
  }
  function recover(value: unknown): ChatMessage | null {
    if (!value || typeof value !== 'object') return null;
    const m = value as Partial<ChatMessage>;
    return m.sender_id === user && m.client_msg_id && m.conv_id ? (value as ChatMessage) : null;
  }
  return {
    close: () => db.close(),
    async load() {
      const rows = await commit<unknown[]>('pending', store => store.getAll());
      const messages: ChatMessage[] = [];
      for (const row of rows) {
        if (row && typeof row === 'object' && 'plain' in row) {
          const m = recover((row as { plain: unknown }).plain);
          if (m) messages.push(m);
          else console.warn('待发消息无法恢复，保留原记录');
          continue;
        }
        if (!key) {
          console.warn('待发消息无法恢复，保留原记录');
          continue;
        }
        try {
          const m = recover(await unsealJson<ChatMessage>(key, row as Sealed));
          if (m) messages.push(m);
          else console.warn('待发消息无法恢复，保留原记录');
        } catch {
          console.warn('待发消息无法恢复，保留原记录');
        }
      }
      return messages.sort((a, b) => a.ts - b.ts);
    },
    async put(m: ChatMessage) {
      const record = key ? await sealJson(key, m) : { plain: m };
      await commit('pending', store => store.put(record, m.client_msg_id!), 'readwrite');
    },
    remove: (id: string) => commit('pending', store => store.delete(id), 'readwrite'),
  };
}
