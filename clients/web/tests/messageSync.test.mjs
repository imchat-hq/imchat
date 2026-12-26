import test from 'node:test';
import assert from 'node:assert/strict';
import { setTimeout as wait } from 'node:timers/promises';
import { createMessageSync, mergeMessages } from '../src/api/messageSync.ts';

const message = seq => ({ conv_id: 'A', msg_id: 'id-' + seq, seq, sender_id: 'peer' });
const page = (after, count) => Array.from({ length: count }, (_, i) => message(after + i + 1));
const options = { conversation: 'A', retryMs: 5 };

test('100 → 500, second page times out, duplicate and out-of-order frames arrive', async t => {
  let messages = [];
  const reads = [], requests = [];
  const sync = createMessageSync({
    ...options,
    async fetchPage(after) {
      requests.push(after);
      if (requests.length === 2) throw Error('timeout');
      return page(after, 200);
    },
    merge(rows) { messages = mergeMessages(messages, rows, 'me'); },
    confirm(seq) { reads.push(seq); },
  });
  t.after(() => sync.stop());
  sync.start(100, []);
  for (const seq of [500, 500, 502, 501]) {
    messages = mergeMessages(messages, [message(seq)], 'me');
    sync.receive(seq);
  }
  await wait(1);
  assert.deepEqual(reads, [300]);
  await wait(40);
  assert.deepEqual(requests, [100, 300, 300]);
  assert.deepEqual(reads, [300, 502]);
  assert.deepEqual(messages, page(100, 402));
});

test('late response after switching away never writes messages or advances read state', async () => {
  let release;
  const applied = [];
  const sync = createMessageSync({
    ...options, fetchPage: () => new Promise(resolve => { release = resolve; }),
    merge: rows => applied.push(rows), confirm: n => applied.push(n),
  });
  sync.start(100, []);
  sync.receive(500);
  sync.stop();
  release(page(100, 200));
  await wait(10);
  assert.deepEqual(applied, []);
});

test('empty and foreign pages back off, then recover the last missing message without another frame', async t => {
  const reads = [], requests = [];
  const sync = createMessageSync({
    ...options,
    async fetchPage(after) {
      requests.push(after);
      if (requests.length === 1) return [];
      if (requests.length === 2) return [{ ...message(1), conv_id: 'B' }];
      return [message(1)];
    },
    merge: rows => assert.deepEqual(rows, [message(1)]),
    confirm: n => reads.push(n),
  });
  t.after(() => sync.stop());
  sync.start(0, []);
  sync.reconcile(1);
  await wait(45);
  assert.deepEqual(requests, [0, 0, 0]);
  assert.deepEqual(reads, [1]);
});

test('optimistic send is confirmed once even if REST precedes the socket echo', () => {
  const sent = { ...message(11), sender_id: 'me', client_msg_id: 'cm' };
  const pending = { ...sent, msg_id: 'tmp', seq: 0, pending: true };
  assert.deepEqual(mergeMessages([pending, sent], [sent], 'me'), [sent]);
});
