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
  const candidate = await crypto.subtle.generateKey({ name: 'AES-GCM', length: 256 }, false, ['encrypt', 'decrypt']);
  const existing = await commit<CryptoKey | undefined>('keys', store => {
    const get = store.get('key');
    get.onsuccess = () => { if (!get.result) store.add(candidate, 'key'); };
    return get;
  }, 'readwrite');
  const key = existing ?? candidate;
  return {
    close: () => db.close(),
    async load() {
      const rows = await commit<Sealed[]>('pending', store => store.getAll());
      const items = await Promise.allSettled(rows.map(row => unsealJson<ChatMessage>(key, row)));
      const messages: ChatMessage[] = [];
      for (const item of items) {
        if (item.status === 'fulfilled' && item.value.sender_id === user && item.value.client_msg_id) {
          messages.push(item.value);
        } else console.warn('待发消息无法恢复，保留原记录');
      }
      return messages.sort((a, b) => a.ts - b.ts);
    },
    async put(m: ChatMessage) {
      const sealed = await sealJson(key, m);
      await commit('pending', store => store.put(sealed, m.client_msg_id!), 'readwrite');
    },
    remove: (id: string) => commit('pending', store => store.delete(id), 'readwrite'),
  };
}
