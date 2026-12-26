/**
 * 本机邮件缓存（加密后存 IndexedDB）
 *
 * 缓存内容：邮件列表摘要、打开过的邮件正文（不含附件字节）。
 * 作用：打开邮件页先显示本机已有的邮件，再向服务端刷新；断网时仍可看缓存的邮件。
 *
 * 加密方式：
 * - 密钥来自服务端 `GET /api/v1/mail/cache-key`（每个账号一个随机密钥，只下发给已登录的本人）。
 * - 客户端用 HKDF-SHA-256 由“账号密钥 + 账号 id”派生 AES-256-GCM 密钥，每条记录单独加密并使用随机 IV。
 * - 密钥只存在于内存，不写磁盘；因此直接拷走缓存文件无法解密，换一个账号登录也解不开别人的缓存。
 * - 服务端在解绑邮箱时作废旧密钥，此前缓存在各设备上的邮件随即无法解密，会被自动清空。
 *
 * 上限：总量 200 MB，单封正文超过 1 MB 不缓存，满了淘汰最久未打开的正文。
 * 退出登录、关闭“本机缓存”时整库删除。
 *
 * 依赖 WebCrypto，仅在安全上下文（HTTPS 或本机 127.0.0.1）可用；不可用时不缓存。
 */

import { scopedKey } from './sessionScope';
import { getCacheKey, type MailMessage, type MailSummary } from './mail';
import { msg } from '../i18n/core';

const DB_NAME = 'eim-mail-cache';
const DB_VERSION = 1;
/** 记录仓库：{ key, iv, data, bytes, at, body } */
const ENTRIES = 'entries';
/** 用量仓库：{ name: 'usage', bytes } */
const META = 'meta';
/** 列表记录在“账号:”前缀后的键 */
const LIST_KEY = 'list';
/** 列表最多缓存的邮件条数 */
const LIST_MAX = 500;
const MAX_TOTAL_BYTES = 200 * 1024 * 1024;
const MAX_BODY_BYTES = 1024 * 1024;
const IV_LEN = 12;

/** 本机缓存开关的本地存储键；'0' = 关闭 */
export const MAIL_CACHE_PREF_KEY = 'eim.mail.cache';

export function mailCacheEnabled(): boolean {
  return localStorage.getItem(MAIL_CACHE_PREF_KEY) !== '0';
}

/** 当前环境是否支持加密（非 HTTPS 的局域网地址下浏览器不提供 WebCrypto） */
export function mailCacheSupported(): boolean {
  return typeof crypto !== 'undefined' && typeof crypto.subtle !== 'undefined';
}

/** 当前打开的数据库连接；整库删除前必须先关闭（同一时刻只持有一个缓存库的连接） */
let currentDb: IDBDatabase | null = null;
let currentDbName: string | null = null;

/**
 * 本次运行期间各账号已派生的密钥（只在内存，不写磁盘）。
 * 断网时取不到服务端密钥，但客户端还开着的话仍可解密查看已缓存的邮件；
 * 客户端重启后必须联网取一次密钥。
 */
const sessionKeys = new Map<string, CryptoKey>();

/** 退出登录 / 换绑邮箱：忘掉内存中的密钥 */
export function forgetMailCacheKey(userId?: string): void {
  if (userId) sessionKeys.delete(userId);
  else sessionKeys.clear();
}

function request<T>(r: IDBRequest<T>): Promise<T> {
  return new Promise((resolve, reject) => {
    r.onsuccess = () => resolve(r.result);
    r.onerror = () => reject(r.error ?? new Error(msg('mail.cache.readWriteFailed')));
  });
}

function done(tx: IDBTransaction): Promise<void> {
  return new Promise((resolve, reject) => {
    tx.oncomplete = () => resolve();
    tx.onerror = () => reject(tx.error ?? new Error(msg('mail.cache.writeFailed')));
    tx.onabort = () => reject(tx.error ?? new Error(msg('mail.cache.writeAborted')));
  });
}

/** 整库删除某个本机加密缓存库（先关闭自己持有的连接） */
export async function clearSecureDb(name: string): Promise<void> {
  if (currentDbName === name && currentDb) {
    currentDb.close();
    currentDb = null;
  }
  await new Promise<void>((resolve) => {
    const req = indexedDB.deleteDatabase(name);
    req.onsuccess = () => resolve();
    req.onerror = () => resolve();
    // 仍有连接未关闭时会阻塞；这里已关闭自己持有的连接，直接返回即可
    req.onblocked = () => resolve();
  });
}

/**
 * 邮件缓存的密钥与整库删除。
 * 传入 `userId` 时同时忘掉该账号在内存中的密钥（密钥已被服务端作废的情况）。
 */
export async function clearMailCache(userId?: string): Promise<void> {
  if (userId) forgetMailCacheKey(userId);
  await clearSecureDb(DB_NAME);
}

export interface MailCache {
  /** 读取缓存的邮件列表；没有或无法解密时返回 null */
  getList(): Promise<MailSummary[] | null>;
  putList(list: MailSummary[]): Promise<void>;
  /** 读取缓存的单封邮件；没有或无法解密时返回 null */
  getMessage(id: string): Promise<MailMessage | null>;
  putMessage(message: MailMessage): Promise<void>;
  close(): void;
}

function b64ToBytes(base64: string): Uint8Array<ArrayBuffer> {
  const binary = atob(base64);
  const bytes = new Uint8Array(new ArrayBuffer(binary.length));
  for (let i = 0; i < binary.length; i += 1) bytes[i] = binary.charCodeAt(i);
  return bytes;
}

/**
 * 当前账号在本机加密缓存上的密钥（HKDF-SHA-256 由“账号根密钥 + 账号 id”派生，AES-256-GCM）。
 * 邮件缓存与会话缓存共用：同一条密钥派生规则，换账号登录无法解密他人的缓存。
 * 优先用本次运行已派生的密钥；否则向服务端取根密钥后派生。
 * 取不到（环境不支持加密 / 离线且本次运行尚未取过）时返回 null。
 */
export async function accountCacheKey(userId: string): Promise<CryptoKey | null> {
  if (!mailCacheSupported()) return null;
  const cached = sessionKeys.get(userId);
  if (cached) return cached;
  try {
    const { secret } = await getCacheKey();
    const material = await crypto.subtle.importKey('raw', b64ToBytes(secret), 'HKDF', false, [
      'deriveKey',
    ]);
    const key = await crypto.subtle.deriveKey(
      {
        name: 'HKDF',
        hash: 'SHA-256',
        salt: new TextEncoder().encode('imchat-mail-cache-v1'),
        info: new TextEncoder().encode(scopedKey(userId)),
      },
      material,
      { name: 'AES-GCM', length: 256 },
      // 密钥不可导出：只能通过本对象加解密，无法从内存中取出密钥字节
      false,
      ['encrypt', 'decrypt'],
    );
    sessionKeys.set(userId, key);
    return key;
  } catch {
    return null;
  }
}

/** 加密后的记录形态（每条记录一个随机 IV） */
export interface Sealed {
  iv: ArrayBuffer;
  data: ArrayBuffer;
  bytes: number;
}

export async function sealJson(key: CryptoKey, value: unknown): Promise<Sealed> {
  const plain = new TextEncoder().encode(JSON.stringify(value));
  const iv = crypto.getRandomValues(new Uint8Array(IV_LEN));
  const data = await crypto.subtle.encrypt({ name: 'AES-GCM', iv }, key, plain);
  return { iv: iv.buffer as ArrayBuffer, data, bytes: plain.byteLength };
}

/** 解密一条记录；密钥已更换或数据损坏时抛出异常，由调用方决定是否清空 */
export async function unsealJson<T>(key: CryptoKey, sealed: { iv: ArrayBuffer; data: ArrayBuffer }): Promise<T> {
  const plain = await crypto.subtle.decrypt({ name: 'AES-GCM', iv: new Uint8Array(sealed.iv) }, key, sealed.data);
  return JSON.parse(new TextDecoder().decode(plain)) as T;
}

/**
 * 打开当前账号的本机邮件缓存。
 * 返回 null 的情况：已关闭缓存、环境不支持加密、取不到密钥。
 */
export async function openMailCache(userId: string): Promise<MailCache | null> {
  if (!mailCacheEnabled()) return null;
  const key = await accountCacheKey(userId);
  if (!key) return null;
  const db = await new Promise<IDBDatabase | null>((resolve) => {
    const req = indexedDB.open(DB_NAME, DB_VERSION);
    req.onupgradeneeded = () => {
      const database = req.result;
      if (!database.objectStoreNames.contains(ENTRIES)) {
        const entries = database.createObjectStore(ENTRIES, { keyPath: 'key' });
        // 淘汰时按“正文 + 最久未打开”排序
        entries.createIndex('bodyAt', ['body', 'at']);
      }
      if (!database.objectStoreNames.contains(META)) database.createObjectStore(META, { keyPath: 'name' });
    };
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => resolve(null);
    req.onblocked = () => resolve(null);
  });
  if (!db) return null;
  currentDb = db;
  currentDbName = DB_NAME;

  const prefix = `${userId}:`;
  const seal = (value: unknown) => sealJson(key, value);
  const unseal = <T,>(entry: { iv: ArrayBuffer; data: ArrayBuffer }) => unsealJson<T>(key, entry);

  /** 解密失败 = 密钥已更换或数据损坏：本机缓存已无法使用，清空 */
  const unusable = async () => {
    db.close();
    if (currentDb === db) {
      currentDb = null;
      currentDbName = null;
    }
    await clearMailCache(userId);
  };

  /**
   * 用量读写都在调用方的写事务内排队。
   * 注意：事务打开后不能再 await 加密/解密（会让事务自动提交），加解密一律放在事务之外。
   */
  const usageIn = (tx: IDBTransaction) =>
    request(tx.objectStore(META).get('usage')).then(
      (row) => (row as { bytes?: number } | undefined)?.bytes ?? 0,
    );

  const cache: MailCache = {
    async getList() {
      let entry: (Record<string, unknown> & { iv: ArrayBuffer; data: ArrayBuffer }) | undefined;
      try {
        const tx = db.transaction(ENTRIES, 'readonly');
        entry = await request(tx.objectStore(ENTRIES).get(`${prefix}${LIST_KEY}`));
      } catch {
        return null;
      }
      if (!entry) return null;
      try {
        return await unseal<MailSummary[]>(entry);
      } catch {
        await unusable();
        return null;
      }
    },

    async putList(list) {
      const kept = list.length > LIST_MAX ? list.slice(0, LIST_MAX) : list;
      let sealed: Awaited<ReturnType<typeof seal>>;
      try {
        sealed = await seal(kept);
      } catch {
        return;
      }
      try {
        const tx = db.transaction([ENTRIES, META], 'readwrite');
        const entries = tx.objectStore(ENTRIES);
        const keyName = `${prefix}${LIST_KEY}`;
        const oldReq = request(entries.get(keyName));
        const usageReq = usageIn(tx);
        const old = await oldReq;
        const next = (await usageReq) - ((old as { bytes?: number } | undefined)?.bytes ?? 0) + sealed.bytes;
        entries.put({ key: keyName, ...sealed, at: Date.now(), body: false });
        tx.objectStore(META).put({ name: 'usage', bytes: next });
        await done(tx);
      } catch {
        /* 写入失败只影响下次打开的速度，不打断页面 */
      }
    },

    async getMessage(id) {
      const keyName = `${prefix}body:${id}`;
      let entry: (Record<string, unknown> & { iv: ArrayBuffer; data: ArrayBuffer }) | undefined;
      try {
        const tx = db.transaction(ENTRIES, 'readonly');
        entry = await request(tx.objectStore(ENTRIES).get(keyName));
      } catch {
        return null;
      }
      if (!entry) return null;
      let message: MailMessage;
      try {
        message = await unseal<MailMessage>(entry);
      } catch {
        await unusable();
        return null;
      }
      // 记录最近打开时间，供淘汰时排序
      try {
        const tx = db.transaction(ENTRIES, 'readwrite');
        tx.objectStore(ENTRIES).put({ ...entry, at: Date.now() });
        await done(tx);
      } catch {
        /* 更新打开时间失败不影响读取 */
      }
      return message;
    },

    async putMessage(message) {
      let sealed: Awaited<ReturnType<typeof seal>>;
      try {
        sealed = await seal(message);
      } catch {
        return;
      }
      if (sealed.bytes > MAX_BODY_BYTES) return; // 超大正文不缓存
      try {
        const tx = db.transaction([ENTRIES, META], 'readwrite');
        const entries = tx.objectStore(ENTRIES);
        const keyName = `${prefix}body:${message.id}`;
        const old = await request(entries.get(keyName));
        let next = (await usageIn(tx)) - ((old as { bytes?: number } | undefined)?.bytes ?? 0) + sealed.bytes;
        entries.put({ key: keyName, ...sealed, at: Date.now(), body: true });
        // 超出总量上限：从最久未打开的正文开始淘汰
        if (next > MAX_TOTAL_BYTES) {
          let cursor: IDBCursorWithValue | null = await request(
            entries.index('bodyAt').openCursor(IDBKeyRange.bound([true, 0], [true, Number.MAX_SAFE_INTEGER])),
          );
          while (cursor && next > MAX_TOTAL_BYTES) {
            next -= (cursor.value as { bytes?: number }).bytes ?? 0;
            cursor.delete();
            const step = cursor.request;
            cursor.continue();
            cursor = await request(step);
          }
        }
        tx.objectStore(META).put({ name: 'usage', bytes: next });
        await done(tx);
      } catch {
        /* 同上：缓存写不进去不影响收发与阅读 */
      }
    },

    close() {
      db.close();
      if (currentDb === db) {
        currentDb = null;
        currentDbName = null;
      }
    },
  };
  return cache;
}
