import { accountCacheKey, clearSecureDb, sealJson, unsealJson } from './mailCache';
import type { ChatSnapshot } from './chatStore';

/**
 * 消息页的本机加密缓存：会话列表、联系人、未读数和每个会话最近的消息。
 * 整份快照一条记录，AES-256-GCM 加密，密钥与邮件缓存同源（按账号派生，换账号登录无法解密）。
 * 更早的历史不缓存，向上翻页仍走服务器；退出登录时整库清空。
 */
const DB_NAME = 'eim-chat-cache';
const DB_VERSION = 1;
const STORE = 'kv';
const RECORD = 'snapshot';
/** 明文总量上限：超过后按“最久未使用的会话”依次丢弃其消息 */
const MAX_BYTES = 8 * 1024 * 1024;

let db: IDBDatabase | null = null;

function openDb(): Promise<IDBDatabase | null> {
  if (db) return Promise.resolve(db);
  return new Promise((resolve) => {
    const req = indexedDB.open(DB_NAME, DB_VERSION);
    req.onupgradeneeded = () => {
      if (!req.result.objectStoreNames.contains(STORE)) {
        req.result.createObjectStore(STORE, { keyPath: 'key' });
      }
    };
    req.onsuccess = () => {
      db = req.result;
      resolve(db);
    };
    req.onerror = () => resolve(null);
    req.onblocked = () => resolve(null);
  });
}

type SealedRow = { key: string; iv: ArrayBuffer; data: ArrayBuffer } | undefined;

/** 读出上次保存的快照；没有、无法解密或数据损坏时返回 null（无法解密时清空整库） */
export async function loadChatCache(userId: string): Promise<ChatSnapshot | null> {
  let key: CryptoKey | null = null;
  try {
    key = await accountCacheKey(userId);
  } catch {
    return null;
  }
  if (!key) return null;
  const database = await openDb();
  if (!database) return null;
  let row: SealedRow;
  try {
    const tx = database.transaction(STORE, 'readonly');
    row = await new Promise<SealedRow>((resolve, reject) => {
      const r = tx.objectStore(STORE).get(RECORD);
      r.onsuccess = () => resolve(r.result as SealedRow);
      r.onerror = () => reject(r.error);
    });
  } catch {
    return null;
  }
  if (!row) return null;
  try {
    return await unsealJson<ChatSnapshot>(key, row);
  } catch {
    // 密钥已更换（换绑/重装）或数据损坏：缓存不可用，清空
    await clearChatCache();
    return null;
  }
}

/** 把快照加密后整份写入；失败只忽略（下次有变化会再写） */
export async function saveChatCache(userId: string, snapshot: ChatSnapshot): Promise<void> {
  let key: CryptoKey | null = null;
  try {
    key = await accountCacheKey(userId);
  } catch {
    return;
  }
  if (!key) return;

  // 控制体积：每次丢弃最久未使用会话的消息，直到明文低于上限
  let data = snapshot;
  for (;;) {
    const bytes = new TextEncoder().encode(JSON.stringify(data)).byteLength;
    if (bytes <= MAX_BYTES || data.messages.length === 0) break;
    data = { ...data, messages: data.messages.slice(0, -1) };
  }

  let sealed;
  try {
    sealed = await sealJson(key, data);
  } catch {
    return;
  }
  const database = await openDb();
  if (!database) return;
  try {
    const tx = database.transaction(STORE, 'readwrite');
    tx.objectStore(STORE).put({ key: RECORD, iv: sealed.iv, data: sealed.data });
    await new Promise<void>((resolve, reject) => {
      tx.oncomplete = () => resolve();
      tx.onerror = () => reject(tx.error);
      tx.onabort = () => reject(tx.error);
    });
  } catch {
    // 写入失败不影响使用
  }
}

/** 退出登录时清空（同时关闭自己持有的连接，否则删库会被阻塞） */
export async function clearChatCache(): Promise<void> {
  if (db) {
    db.close();
    db = null;
  }
  await clearSecureDb(DB_NAME);
}
