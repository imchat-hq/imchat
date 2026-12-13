// Run with Node 24: node --test tests/sessionScope.test.mjs
import { test } from 'node:test';
import assert from 'node:assert/strict';

test('switching servers isolates credentials even when the old page refreshes late', async () => {
  const storage = new Map();
  Object.defineProperty(globalThis, 'localStorage', { configurable: true, value: {
    getItem: k => storage.get(k) ?? null,
    setItem: (k, v) => storage.set(k, v),
    removeItem: k => storage.delete(k),
  }});
  const a = await import('../src/api/sessionScope.ts?windowA');
  const b = await import('../src/api/sessionScope.ts?windowB');
  const keys = ['eim_token', 'eim_refresh_token', 'eim_tauri_session_confirmed'];
  for (const key of keys) storage.set(key, 'legacy');
  a.bindSessionScope('A');
  for (const key of keys) {
    assert.equal(storage.has(key), false);
    storage.set(a.scopedKey(key), 'A');
  }
  b.bindSessionScope('B');
  for (const key of keys) {
    assert.equal(storage.has(a.scopedKey(key)), false);
    assert.equal(storage.has(b.scopedKey(key)), false);
    storage.set(b.scopedKey(key), 'B');
    storage.set(a.scopedKey(key), 'late');
    assert.equal(storage.get(b.scopedKey(key)), 'B');
  }
  const restart = await import('../src/api/sessionScope.ts?restart');
  restart.bindSessionScope('B');
  assert.equal(storage.get(restart.scopedKey('eim_token')), 'B');
  assert.notEqual(a.scopedKey('same-user-id'), b.scopedKey('same-user-id'));
});
