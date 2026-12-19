const fs = require('node:fs'),
  assert = require('node:assert/strict');
let ctx, store, abort;
const bytes = () => Buffer.from(wasm.exports.memory.buffer);
const key = Buffer.from('/pool');
const read = (p) => Buffer.from(bytes().subarray(p, p + bytes().readUInt32LE(p - 4)));
const wasm = new WebAssembly.Instance(new WebAssembly.Module(fs.readFileSync('dist/amm.wasm')), {
  env: {
    __request_context() {
      return ctx.length;
    },
    __load_context(p) {
      assert.equal(read(p).length, ctx.length);
      ctx.copy(bytes(), p);
      return p;
    },
    __request_storage(p) {
      assert.deepEqual(read(p), key);
      return store.length;
    },
    __load_storage(p, q) {
      assert.deepEqual(read(p), key);
      assert.equal(read(q).length, store.length);
      store.copy(bytes(), q);
      return q;
    },
    abort() {
      abort = true;
    },
  },
});
assert.deepEqual(JSON.parse(read(wasm.exports.__meta())), require('../dist/abi.json'));
// Serialize unsigned host words by converting their hexadecimal representation to LE.
const le = (n, length = 16) =>
  Buffer.from(
    BigInt(n)
      .toString(16)
      .padStart(2 * length, '0'),
    'hex',
  ).reverse();
const cat = (...args) => Buffer.concat(args.map((v) => (Buffer.isBuffer(v) ? v : le(v))));
const id = cat(2, 99),
  a = cat(2, (1n << 112n) + 103n),
  b = cat(2, 103),
  z = cat(4, 2);
const inp = (assets, ...args) => cat(id, cat(2, 12), 0, assets.length, ...assets, ...args);
const write = (v) => cat(le(1, 4), le(5, 4), key, le(96, 4), v);
const empty = Buffer.alloc(0),
  zero = Buffer.alloc(20);
let count = 0;
function verify(c, s, r) {
  ctx = c;
  store = s;
  abort = false;
  const result = read(wasm.exports.__execute());
  if (typeof r === 'string') {
    assert(abort, 'missing abort, expected ' + r);
    assert.deepEqual(result, cat(zero, Buffer.from('08c379a0', 'hex'), Buffer.from(r)));
  } else {
    assert(!abort, 'unexpected abort ' + result.slice(24).toString());
    assert.deepEqual(result, r);
  }
  count++;
}
const m = 100000000n,
  x = 1000000n,
  y = 2000000n;
const pool = cat(a, x, b, y);
const seed = inp([cat(a, x), cat(b, y)], 0);
// Independent reference: find the maximal feasible payout by binary search.
// No use of WASM or the direct division formula to form the reference result.
function q(x, y, dx) {
  const lhs = 1000n * x + 997n * dx;
  const allowed = (t) => lhs * (y - t) >= 1000n * x * y;
  let lo = 0n,
    hi = y;
  while (lo + 1n < hi) {
    const mid = (lo + hi) / 2n;
    if (allowed(mid)) lo = mid;
    else hi = mid;
  }
  assert(allowed(lo) && !allowed(lo + 1n));
  return lo;
}
verify(seed, empty, cat(0, write(pool)));
verify(seed, pool, 'already initialized');
verify(seed, Buffer.from('x'), 'already initialized');
verify(inp([], 2), pool, cat(zero, pool));
verify(inp([], 2), empty, 'invalid pool');
verify(inp([], 2), Buffer.alloc(95), 'invalid pool');
verify(inp([], 2), Buffer.alloc(97), 'invalid pool');
for (const invalid of [
  a,
  id,
  cat(0, 1),
  cat(1, 1),
  cat(3, 0),
  cat(5, 0),
  cat(6, 1),
  cat((1n << 99n) + 2n, 1),
]) {
  const pair = cat(a, x, invalid, y);
  verify(inp([cat(a, x), cat(invalid, y)], 0), empty, 'invalid assets');
  verify(inp([], 2), pair, 'invalid assets');
}
for (const high of [
  0n,
  m + 1n,
  1n << 32n,
  1n << 64n,
  (1n << 96n) + 7n,
  (1n << 127n) + 5n,
  (1n << 128n) - 1n,
]) {
  verify(inp([cat(a, high), cat(b, y)], 0), empty, 'invalid amount');
  verify(inp([cat(a, x), cat(b, high)], 0), empty, 'invalid amount');
  verify(inp([], 2), cat(a, x, b, high), 'invalid amount');
  verify(inp([], 2), cat(a, high, b, y), 'invalid amount');
  verify(inp([cat(a, high)], 1, 1), pool, 'invalid amount');
  verify(inp([cat(b, 1)], 1, high), pool, 'invalid amount');
  verify(inp([], 3, 1, high), pool, 'invalid amount');
  if (high > 1n) verify(inp([], 3, high, 1), pool, 'invalid input');
}
for (const bad of [4, 2n + (1n << 32n), 2n + (1n << 64n), 2n + (1n << 127n)])
  verify(inp([], bad), pool, 'unknown opcode');
verify(inp([cat(z, 4)], 1, 1), pool, 'invalid assets');
verify(inp([cat(id, 4)], 1, 1), pool, 'invalid assets');
verify(inp([cat(a, m)], 1, 1), pool, 'invalid amount');
verify(inp([], 3, 0, m), pool, 'invalid amount');
verify(inp([], 3, 0, 1), cat(a, m, b, 1), 'invalid amount');
verify(inp([cat(a, 1)], 1, 1), cat(a, m - 1n, b, 1), 'slippage');
verify(inp([], 3, 0, 1), cat(a, m - 1n, b, 1), cat(zero, 0));
verify(inp([], 3, 0, m - 1n), cat(a, 1, b, m), cat(zero, q(1n, m, m - 1n)));
verify(inp([], 3, 0, 123, 0, 0), pool, cat(zero, q(x, y, 123n)));
verify(inp([], 3, 0, 123, 1), pool, 'invalid input');
verify(inp([], 3, 0), pool, 'invalid input');
verify(inp([cat(a, 123)], 1), pool, 'invalid input');
verify(inp([cat(a, 123), cat(b, 123)], 0, 0, 0), empty, cat(0, write(cat(a, 123, b, 123))));
verify(inp([cat(a, 123), cat(b, 123)], 0, 1), empty, 'invalid input');
verify(inp([cat(a, 1)], 2), pool, 'invalid assets');
verify(inp([cat(a, 1)], 3, 0, 1), pool, 'invalid assets');
verify(inp([cat(a, 1)], 0), empty, 'invalid assets');
verify(inp([], 1, 1), pool, 'invalid assets');
verify(inp([], 0), empty, 'invalid assets');
verify(inp([cat(a, 1), cat(b, 2), cat(z, 1)], 0), empty, 'invalid assets');
for (const size of [0, 100, 111, 113, 4097, 4112, 5000])
  verify(Buffer.alloc(size), pool, 'invalid input');
for (const n of [1n, 2n]) verify(cat(id, id, 0, n, 0), empty, 'invalid input');
verify(cat(id, id, 0, 1n << 32n, 0), empty, 'invalid assets');
verify(cat(id, id, 0, 1n << 64n, 0), empty, 'invalid assets');
verify(cat(inp([], 2), Buffer.alloc(4096 - 112)), pool, cat(zero, pool));
for (const i of [0n, 1n, 2n, 3n, 4n, 5n, 6n, 7n, 8n, 9n, 10n]) {
  const X = 1n + ((i * i * 1357n) % m);
  const Y = m - i * i * i * 97n;
  for (const dx of [1n, 2n, m - X, m - X - 1n]) {
    const out = q(X, Y, dx),
      s = cat(a, X, b, Y);
    verify(inp([], 3, 0, dx), s, cat(zero, out));
    verify(inp([cat(a, dx)], 1, out + 1n), s, 'slippage');
    if (out > 0n)
      verify(inp([cat(a, dx)], 1, out), s, cat(1, b, out, write(cat(a, X + dx, b, Y - out))));
  }
}
// Paying 10 rather than 9 in this example would reduce k.
const example = cat(a, 1000, b, 1000);
verify(inp([], 3, 0, 10), example, cat(zero, 9));
verify(inp([cat(a, 10)], 1, 9), example, cat(1, b, 9, write(cat(a, 1010, b, 991))));
verify(inp([cat(a, 10)], 1, 10), example, 'slippage');
assert(1010n * 990n < 1000n * 1000n);
let X = x,
  Y = y;
for (let i = 1n; i < 5001n; i++) {
  const reverse = i % 2n;
  const dx = 100n + ((i * i * 4321n) % 3333n);
  const out = reverse ? q(Y, X, dx) : q(X, Y, dx);
  const s = cat(a, X, b, Y);
  verify(inp([], 3, reverse, dx), s, cat(zero, out));
  verify(inp([cat(reverse ? b : a, dx)], 1, out + 1n), s, 'slippage');
  if (out > 0n) {
    const was = X * Y;
    X += reverse ? -out : dx;
    Y += reverse ? dx : -out;
    assert(X * Y > was);
    verify(
      inp([cat(reverse ? b : a, dx)], 1, out),
      s,
      cat(1, reverse ? a : b, out, write(cat(a, X, b, Y))),
    );
  }
}
console.log(
  'PASS',
  count,
  'WASM host calls, including 5,000 alternating trades checked against an independent binary search.',
);
