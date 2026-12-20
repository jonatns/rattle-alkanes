#!/usr/bin/env node
'use strict';

// Standalone ABI checks against the shipped module. Compare bytes before any
// host-side filtering so an abort cannot hide a serialized transfer or write.
const assert = require('node:assert/strict');
const { readFileSync } = require('node:fs');
const { join } = require('node:path');

const binary = readFileSync(join(__dirname, '../dist/amm_v2.wasm'));
const MAX = (1n << 112n) - 1n;
const U128 = (1n << 128n) - 1n;
const HIGH = 1n << 64n;
const LOCK = 1000n;
const HEIGHT = 905000n;

function le(value, size = 16) {
  let n = BigInt(value);
  assert(n >= 0n && n < (1n << BigInt(size * 8)));
  const bytes = Buffer.alloc(size);
  for (let i = 0; i < size; i++, n >>= 8n) bytes[i] = Number(n & 255n);
  return bytes;
}
const pack = (...fields) => Buffer.concat(fields.map(v => Buffer.isBuffer(v) ? v : le(v)));
const empty = Buffer.alloc(0);
const key = Buffer.from('/pool');
const header = Buffer.alloc(20);
const selector = Buffer.from('08c379a0', 'hex');
// The IDs differ only in the upper limb of the transaction word.
const A = pack(2, 17);
const B = pack(2, HIGH + 17n);
const me = pack(2, (1n << 127n) + 17n);
const caller = pack(2, 90);
const input = (assets, ...words) => pack(me, caller, 0, assets.length, ...assets, ...words);
const pair = (x, y) => [pack(A, x), pack(B, y)];
const pool = (x, y, supply) => pack(A, x, B, y, supply);
const write = (state, ...out) =>
  pack(out.length, ...out, le(1, 4), le(key.length, 4), key, le(state.length, 4), state);
const stateQuery = input([], 2);
const base = pool(10_000, 10_000, 10_000);
const price = (x, y, dx) => (997n * dx * y) / (1000n * x + 997n * dx);

let request, calls = 0, reverts = 0;
const memory = () => Buffer.from(instance.exports.memory.buffer);
function buffer(ptr) {
  const mem = memory();
  assert(Number.isInteger(ptr) && ptr >= 4 && ptr <= mem.length);
  const length = mem.readUInt32LE(ptr - 4);
  assert(ptr + length <= mem.length);
  return mem.subarray(ptr, ptr + length);
}
function load(ptr, data, kind) {
  const dest = buffer(ptr);
  assert.equal(dest.length, data.length, kind + ' capacity');
  data.copy(dest);
  const short = request.fault === kind + ' length';
  memory().writeUInt32LE(data.length - Number(short), ptr - 4);
  return request.fault === kind + ' pointer' ? -1 : ptr;
}
const instance = new WebAssembly.Instance(new WebAssembly.Module(binary), {
  env: {
    __request_context: () => request.ctx.length,
    __load_context: p => load(p, request.ctx, 'context'),
    __request_storage(p) {
      assert.deepEqual(buffer(p), key);
      return request.state.length;
    },
    __load_storage(p, q) {
      assert.deepEqual(buffer(p), key);
      return load(q, request.state, 'storage');
    },
    __height(p) {
      load(p, le(request.height, 8), 'height');
    },
    abort() {
      request.aborts++;
      assert.deepEqual(memory().subarray(256, 276), header, request.label + ' effects at abort');
    },
  },
});

// Run the same cases with --indexer-memory to additionally reproduce the
// host's pre-execution grow in alkanes-rs ea38c87, src/vm/instance.rs:454-466.
if (process.argv.includes('--indexer-memory')) {
  const pages = memory().length / 65536;
  if (pages < 512) instance.exports.memory.grow(512 - pages);
  assert(memory().length >= 512 * 65536);
}

function check(label, ctx, state, expected, height = HEIGHT, fault) {
  request = { label, ctx, state, height, fault, aborts: 0 };
  const ptr = instance.exports.__execute();
  const raw = buffer(ptr);
  const failed = typeof expected === 'string';
  assert.equal(request.aborts, Number(failed), label + ' abort count');
  if (failed) {
    assert.deepEqual(raw.subarray(0, 20), header, label + ' revert effects');
    expected = pack(header, selector, Buffer.from(expected));
    reverts++;
  }
  assert.deepEqual(raw, expected, label);
  // Reuse the instance across successes and failures, including a full
  // three-transfer reply followed by a late rejection.
  assert.equal(ptr, 256, label);
  assert(raw.length <= 320, label);
  assert(memory().subarray(ptr + raw.length, ptr + 320).every(b => b === 0), label + ' stale reply');
  calls++;
}

// The first mint is positive exactly at X*Y >= (LOCK + 1)^2.
const threshold = (LOCK + 1n) ** 2n;
for (const [x, y] of [[LOCK, LOCK], [1n, threshold - 1n], [threshold - 1n, 1n]]) {
  check('seed at or below lock', input(pair(x, y), 0), empty, 'invalid amount');
}
for (const [x, y] of [[1001n, 1001n], [1n, threshold], [threshold, 1n]]) {
  const seeded = pool(x, y, LOCK + 1n);
  check('mint first share', input(pair(x, y), 0), empty, write(seeded, pack(me, 1)));
  check('cannot burn lock', input([pack(me, 2)], 5, 0, 0, 0), seeded, 'invalid amount');
  const payout = x === y ? write(pool(LOCK, LOCK, LOCK), ...pair(1, 1)) : 'invalid amount';
  check('last share or dust', input([pack(me, 1)], 5, 0, 0, 0), seeded, payout);
}
check('locked supply only', input([pack(me, 1)], 5, 0, 0, 0), pool(LOCK, LOCK, LOCK), 'invalid amount');

// u112 endpoints, carry propagation, rounding and excess refunds.
const full = pool(MAX, MAX, MAX);
check('maximum seed', input(pair(MAX, MAX), 0), empty, write(full, pack(me, MAX - LOCK)));
check('maximum burn', input([pack(me, MAX - LOCK)], 5, LOCK, LOCK, 0), full,
  write(pool(LOCK, LOCK, LOCK), ...pair(MAX - LOCK, MAX - LOCK)));
check('floor just below maximum square', input(pair(MAX - 1n, MAX), 0), empty,
  write(pool(MAX - 1n, MAX, MAX - 1n), pack(me, MAX - 1n - LOCK)));
for (const edge of [HIGH, MAX]) {
  const prev = edge - 1n;
  check('add exactly to boundary', input(pair(1, 2).reverse(), 4, 1, 0), pool(prev, prev, prev),
    write(pool(edge, edge, edge), pack(me, 1), pack(B, 1)));
}
check('one over capacity', input(pair(1, 1), 4, 0, 0), full, 'invalid amount');
check('stored state after capacity failure', stateQuery, full, pack(header, full));
const skew = pool(1, MAX, (1n << 56n) - 1n);
const dx = MAX - 1n;
const q = price(1n, MAX, dx);
check('full-width quote', input([], 3, 0, dx), skew, pack(header, q));
check('slippage after computing reserves', input([pack(A, dx)], 1, q + 1n, 0), skew, 'slippage');
check('swap to exact cap', input([pack(A, dx)], 1, q, 0), skew,
  write(pool(MAX, MAX - q, (1n << 56n) - 1n), pack(B, q)));
check('quote crosses cap', input([], 3, 0, MAX), skew, 'invalid amount');
check('swap crosses cap', input([pack(A, MAX)], 1, 1, 0), skew, 'invalid amount');

// Non-binding quotient exceeds u128. Only one A is needed for the share.
const scale = 1n << 50n;
check('full u128 excess', input(pair(U128, scale).reverse(), 4, 1, 0), pool(1, scale ** 2n, scale),
  write(pool(2, scale ** 2n + scale, scale + 1n), pack(me, 1), pack(A, U128 - 1n)));
const accrued = pool(5000, 5000, 2000);
check('round costs up, refund both', input(pair(4, 4).reverse(), 4, 1, 0), accrued,
  write(pool(5003, 5003, 2001), pack(me, 1), ...pair(1, 1)));
check('late mint minimum', input(pair(4, 4), 4, 2, 0), accrued, 'slippage');
check('re-read after abort', stateQuery, accrued, pack(header, accrued));
check('dust mint', input(pair(2, 2), 4, 0, 0), accrued, 'invalid amount');
check('floor redemption', input([pack(me, 1)], 5, 2, 2, 0), accrued,
  write(pool(4998, 4998, 1999), ...pair(2, 2)));

// The same calldata succeeds at the deadline and fails one block later.
const out = price(10_000n, 10_000n, 100n);
const addFive = write(pool(10_005, 10_005, 10_005), pack(me, 5));
const mutations = [
  ['initialize', pair(10_000, 10_000), [0], empty, write(base, pack(me, 9000))],
  ['swap', [pack(B, 100)], [1, out], base, write(pool(10_000n - out, 10_100, 10_000), pack(A, out))],
  ['add', pair(5, 5), [4, 5], base, addFive],
  ['remove', [pack(me, 5)], [5, 5, 5], base, write(pool(9995, 9995, 9995), ...pair(5, 5))],
];
for (const [name, assets, words, before, after] of mutations) {
  const msg = input(assets, ...words, HEIGHT);
  check(name + ' at deadline', msg, before, after, HEIGHT);
  check(name + ' expired', msg, before, 'expired', HEIGHT + 1n);
  check(name + ' height failure', msg, before, 'expired', HEIGHT, 'height length');
  check(name + ' disabled deadline', input(assets, ...words, 0), before, after, HIGH - 1n);
  check(name + ' u128 deadline', input(assets, ...words, HIGH), before, after, HIGH - 1n);
  check(name + ' missing deadline', input(assets, ...words), before, name === 'initialize' ? after : 'invalid input');
  check(name + ' nonzero padding', pack(msg, 0, HIGH), before, 'invalid input');
}
check('already initialized', input(pair(10_000, 10_000), 0), base, 'already initialized');
check('u64 maximum deadline', input(pair(5, 5), 4, 0, HIGH - 1n), base, addFive, HIGH - 1n);

// Check the entire context length, including the final byte of padded calls.
for (const n of [0, 95, 96, 111, 113, 127, 4095, 4097, 4112]) {
  check('invalid length ' + n, Buffer.alloc(n), base, 'invalid input');
}
const padded = pack(stateQuery, Buffer.alloc(4096 - stateQuery.length));
check('maximum zero padding', padded, base, pack(header, base));
padded[padded.length - 1] = 0x80;
check('last padding bit', padded, base, 'invalid input');
for (const msg of [pack(me, caller, 0, 1, A, 1), input([], 3, 0), input([], 2, 1), input([], 3, HIGH, 1)]) {
  check('truncated or invalid arguments', msg, base, 'invalid input');
}
check('wide count', pack(me, caller, 0, HIGH, 2), base, 'invalid assets');
for (const bit of [1n << 32n, HIGH, 1n << 127n]) {
  check('wide opcode', input([], bit + 2n), base, 'unknown opcode');
}
for (const kind of ['length', 'pointer']) {
  check('failed context ' + kind, stateQuery, base, 'invalid input', HEIGHT, 'context ' + kind);
  check('failed storage ' + kind, stateQuery, base, 'invalid pool', HEIGHT, 'storage ' + kind);
}
for (const size of [0, 96, 111, 113]) check('bad pool size ' + size, stateQuery, Buffer.alloc(size), 'invalid pool');

for (const id of [A, me, ...[0, 1, 3, 5, 31, 33, HIGH + 2n, (1n << 32n) + 4n].map(ns => pack(ns, 7))]) {
  const assets = [pack(A, 10_000), pack(id, 10_000)];
  check('bad seed IDs', input(assets, 0), empty, 'invalid assets');
  check('bad stored IDs', stateQuery, pack(...assets, 10_000), 'invalid assets');
}
const valid = [pack(4, U128, 10_000), pack(32, U128, 10_000)];
check('alternate namespaces', input(valid, 0), empty, write(pack(...valid, 10_000), pack(me, 9000)));
check('self swap', input([pack(me, 10)], 1, 1, 0), base, 'invalid assets');
check('wrong LP high limb', input([pack(A, 1)], 5, 0, 0, 0), base, 'invalid assets');
check('high minimum', input([pack(A, 10)], 1, HIGH + 1n, 0), base, 'slippage');
check('high share minimum', input(pair(5, 5), 4, HIGH + 1n, 0), base, 'slippage');
check('high A minimum', input([pack(me, 5)], 5, HIGH + 1n, 0, 0), base, 'slippage');
check('high B minimum', input([pack(me, 5)], 5, 0, HIGH + 1n, 0), base, 'slippage');
check('supply below lock', stateQuery, pool(10_000, 10_000, LOCK - 1n), 'invalid pool');
for (const bad of [0n, MAX + 1n, U128]) {
  check('bad seed X', input(pair(bad, 10_000), 0), empty, 'invalid amount');
  check('bad seed Y', input(pair(10_000, bad), 0), empty, 'invalid amount');
  check('bad X', stateQuery, pool(bad, 10_000, 10_000), 'invalid amount');
  check('bad Y', stateQuery, pool(10_000, bad, 10_000), 'invalid amount');
  check('bad supply', stateQuery, pool(10_000, 10_000, bad), 'invalid pool');
  check('bad quote', input([], 3, 1, bad), base, 'invalid amount');
  check('bad swap', input([pack(B, bad)], 1, 1, 0), base, 'invalid amount');
  check('bad burn', input([pack(me, bad)], 5, 0, 0, 0), base, 'invalid amount');
}
check('zero A deposit', input(pair(0, 5), 4, 0, 0), base, 'invalid amount');
check('zero B deposit', input(pair(5, 0), 4, 0, 0), base, 'invalid amount');
check('zero minimum swap', input([pack(A, 100)], 1, 0, 0), base, 'invalid amount');
check('zero payout quote', input([], 3, 0, 1), base, pack(header, 0));
check('zero payout swap', input([pack(A, 1)], 1, 1, 0), base, 'slippage');
check('final state read', stateQuery, base, pack(header, base));
console.log('PASS AMM v2 boundaries, ' + calls + ' calls including ' + reverts + ' atomic reverts');
