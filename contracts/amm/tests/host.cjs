'use strict';
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { gunzipSync } = require('node:zlib');
const artifact = (name) => fs.readFileSync(path.join(__dirname, '../dist', name));
const binary = artifact('amm.wasm');
assert.deepEqual(gunzipSync(artifact('amm.wasm.gz')), binary);
const empty = Buffer.alloc(0),
  zero = Buffer.alloc(20),
  key = Buffer.from('/pool');
const max = (1n << 112n) - 1n,
  word = (1n << 128n) - 1n,
  lock = 1000n;
const full = 2_100_000_000_000_000n; // 21 million units at eight decimals
const le = (n, size = 16) => {
  n = BigInt(n);
  assert(n >= 0n && n < 1n << BigInt(8 * size));
  return Buffer.from(n.toString(16).padStart(size * 2, '0'), 'hex').reverse();
};
const cat = (...xs) => Buffer.concat(xs.map((x) => (Buffer.isBuffer(x) ? x : le(x))));
const me = cat(2, (1n << 117n) + 99n),
  caller = cat(2, 18);
const A = cat(2, (1n << 112n) + 103n),
  B = cat(2, 103),
  C = cat(4, 2);
const input = (assets, ...args) => cat(me, caller, 0, assets.length, ...assets, ...args);
const pool = (x, y, s) => cat(A, x, B, y, s);
const write = (state, ...transfers) =>
  cat(transfers.length, ...transfers, le(1, 4), le(5, 4), key, le(112, 4), state);
const pair = (x, y, rev = false) => (rev ? [cat(B, y), cat(A, x)] : [cat(A, x), cat(B, y)]);
let height = 905000n,
  ctx,
  storage,
  aborted,
  fault,
  calls = 0,
  rejects = 0;
const mem = () => Buffer.from(wasm.exports.memory.buffer);
const read = (p) => Buffer.from(mem().subarray(p, p + mem().readUInt32LE(p - 4)));
function load(p, data, name) {
  assert.equal(read(p).length, data.length);
  data.copy(mem(), p);
  if (fault === name + 'Length') mem().writeUInt32LE(data.length - 1, p - 4);
  return fault === name ? -1 : p;
}
const wasm = new WebAssembly.Instance(new WebAssembly.Module(binary), {
  env: {
    __request_context() {
      return ctx.length;
    },
    __load_context(p) {
      return load(p, ctx, 'ctx');
    },
    __request_storage(p) {
      assert.deepEqual(read(p), key);
      return storage.length;
    },
    __load_storage(p, q) {
      assert.deepEqual(read(p), key);
      return load(q, storage, 'storage');
    },
    __height(p) {
      load(p, le(height, 8), 'height');
    },
    abort() {
      assert(!aborted);
      aborted = true;
    },
  },
});
assert.deepEqual(JSON.parse(read(wasm.exports.__meta())), require('../dist/abi.json'));
const abi = require('../dist/abi.json');
assert.equal(abi.contract, 'Amm');
assert.deepEqual(abi.methods.map(({ opcode, name, params, returns }) => {
  assert(params.every(p => p.type === 'u128'));
  return [opcode, name, params.map(p => p.name), returns];
}), [
  [0, 'initialize', ['deadline'], 'void'],
  [1, 'swap', ['min_out', 'deadline'], 'void'],
  [2, 'state', [], 'Vec<u8>'],
  [3, 'quote', ['dir', 'dx'], 'u128'],
  [4, 'add_liquidity', ['min_shares', 'deadline'], 'void'],
  [5, 'remove_liquidity', ['min_a', 'min_b', 'deadline'], 'void'],
]);
function check(c, state, expected, injected) {
  ctx = c;
  storage = state;
  aborted = false;
  fault = injected;
  const p = wasm.exports.__execute(),
    result = read(p);
  assert.equal(
    aborted,
    typeof expected === 'string',
    'call ' +
      (calls + 1) +
      (aborted ? ' unexpected abort ' + result.subarray(24) : ' expected ' + expected)
  );
  if (aborted) {
    rejects++;
    expected = cat(zero, Buffer.from('08c379a0', 'hex'), Buffer.from(expected));
  }
  assert.deepEqual(result, expected);
  // Reuse a single instance, even after failures. No bytes from a previous
  // response may survive beyond the current payload.
  assert(
    mem()
      .subarray(p + result.length, p + 320)
      .every((x) => x === 0)
  );
  calls++;
}

// Independent BigInt oracle. Newton iteration for the square root, a
// binary search for the greatest fee-safe payout, no fixed-width limbs.
function sqrt(n) {
  if (!n) return 0n;
  let x = n,
    y = (x + 1n) / 2n;
  while (y < x) {
    x = y;
    y = (y + n / y) / 2n;
  }
  assert(x * x <= n && (x + 1n) ** 2n > n);
  return x;
}
function price(x, y, dx) {
  const safe = (q) => (1000n * (x + dx) - 3n * dx) * (y - q) >= 1000n * x * y;
  let lo = 0n,
    hi = y;
  while (lo + 1n < hi) {
    const mid = (lo + hi) / 2n;
    if (safe(mid)) lo = mid;
    else hi = mid;
  }
  assert(safe(lo) && !safe(lo + 1n));
  return lo;
}
const ceil = (n, d) => (n + d - 1n) / d;
let X, Y, S;
const current = () => pool(X, Y, S);
function seed(x, y, ...args) {
  X = x;
  Y = y;
  S = sqrt(x * y);
  assert(S > lock && S <= max);
  check(input(pair(x, y), 0, ...args), empty, write(current(), cat(me, S - lock)));
}
function update(c, x, y, s, ...transfers) {
  assert(x > 0n && y > 0n && x <= max && y <= max && s >= lock && s <= max);
  if (s === S) assert(x * y > X * Y);
  else assert(x * S >= X * s && y * S >= Y * s);
  check(c, current(), write(pool(x, y, s), ...transfers));
  X = x;
  Y = y;
  S = s;
}
function trade(rev, dx, quote = false) {
  const q = rev ? price(Y, X, dx) : price(X, Y, dx);
  if (quote) return check(input([], 3, +rev, dx), current(), cat(zero, q));
  const assets = [cat(rev ? B : A, dx)];
  check(input(assets, 1, q + 1n, height), current(), 'slippage');
  if (q)
    update(
      input(assets, 1, q, height),
      X + (rev ? -q : dx),
      Y + (rev ? dx : -q),
      S,
      cat(rev ? A : B, q)
    );
}
function add(dx, dy, rev) {
  const a = (dx * S) / X,
    b = (dy * S) / Y,
    s = a < b ? a : b;
  const ux = ceil(s * X, S),
    uy = ceil(s * Y, S);
  assert(s > 0n && ux <= dx && uy <= dy);
  const assets = pair(dx, dy, rev),
    out = [cat(me, s)];
  if (dx > ux) out.push(cat(A, dx - ux));
  if (dy > uy) out.push(cat(B, dy - uy));
  check(input(assets, 4, s + 1n, 0), current(), 'slippage');
  update(input(assets, 4, s, height), X + ux, Y + uy, S + s, ...out);
}
function remove(s) {
  const a = (s * X) / S,
    b = (s * Y) / S,
    assets = [cat(me, s)];
  assert(a && b && a < X && b < Y);
  check(input(assets, 5, a + 1n, b, 0), current(), 'slippage');
  check(input(assets, 5, a, b + 1n, 0), current(), 'slippage');
  update(input(assets, 5, a, b, height), X - a, Y - b, S - s, cat(A, a), cat(B, b));
}

// Custody lifecycle at 21 million 8-decimal tokens on each side.
seed(full, full);
assert.equal(S - lock, 2_099_999_999_999_000n);
check(input([], 2), current(), cat(zero, current()));
check(input(pair(full, full), 0), current(), 'already initialized');
add(8000001n, 5000000n, false);
trade(false, full / 7n);
add(1000000n, 5000001n, true);
trade(true, full / 8n);
for (const [assets, args] of [
  [pair(full, full), [0]],
  [[cat(A, 5000)], [1, 1]],
  [pair(4000, 5000), [4, 1]],
  [[cat(me, 4000)], [5, 0, 0]],
]) {
  check(input(assets, ...args, height - 1n), args[0] ? current() : empty, 'expired');
}
remove(S / 7n);
remove(S - lock);
assert(S === lock && X > 0n && Y > 0n);
check(input([cat(me, 1)], 5, 0, 0, 0), current(), 'invalid amount');
check(input([cat(me, lock)], 5, 0, 0, 0), current(), 'invalid amount');
add(10000n, 30000n, true);
remove(S - lock);

// Threshold, namespaces, truncated contexts, ABI padding, host failures.
const base = pool(full, full, full),
  state = input([], 2);
for (const n of [1, 100, 999, 1000]) check(input(pair(n, n), 0), empty, 'invalid amount');
check(input(pair(1, 3), 0), empty, 'invalid amount');
check(input([cat(me, full), cat(B, full)], 0), empty, 'invalid assets');
check(input(pair(1, 1002000), 0), empty, 'invalid amount');
seed(1n, 1002001n);
check(input([cat(me, 1)], 5, 0, 0, 0), current(), 'invalid amount');
check(
  input([cat(me, 1)], 5, 0, 0, 0),
  base,
  write(pool(full - 1n, full - 1n, full - 1n), cat(A, 1), cat(B, 1))
);
check(input(pair(1, 1), 4, 0, 0), base, write(pool(full + 1n, full + 1n, full + 1n), cat(me, 1)));
seed(1001n, 1001n, height);
for (const bad of [A, me, cat(0, 1), cat(1, 1), cat(3, 1), cat(5, 9), cat((1n << 64n) + 2n, 1)]) {
  check(input([cat(A, full), cat(bad, full)], 0), empty, 'invalid assets');
  check(state, cat(A, full, bad, full, full), 'invalid assets');
}
for (const id of [C, cat(32, word)])
  check(
    input([cat(id, full), cat(B, full)], 0),
    empty,
    write(cat(id, full, B, full, full), cat(me, full - lock))
  );
for (const bad of [0n, max + 1n, word]) {
  check(input(pair(bad, full), 0), empty, 'invalid amount');
  check(input(pair(full, bad), 0), empty, 'invalid amount');
  check(state, pool(full, bad, full), 'invalid amount');
  check(state, pool(bad, full, full), 'invalid amount');
  check(state, pool(full, full, bad), 'invalid pool');
  check(input([cat(A, bad)], 1, 1, 0), base, 'invalid amount');
  check(input([], 3, 1, bad), base, 'invalid amount');
  check(input([cat(me, bad)], 5, 0, 0, 0), base, 'invalid amount');
}
for (const n of [0, 96, 111, 113, 4097, 4112]) check(Buffer.alloc(n), base, 'invalid input');
for (const n of [0, 96, 111, 113]) check(state, Buffer.alloc(n), 'invalid pool');
for (const op of [6, 2n + (1n << 32n), 2n + (1n << 64n), word])
  check(input([], op), base, 'unknown opcode');
for (const c of [
  input([], 3, 0),
  input([], 3, 2, 1),
  input([], 3, 1n << 64n, 7),
  input([], 2, 0, word),
  input([cat(A, 1)], 1, 1),
  input(pair(1, 1), 4, 1),
  input([cat(me, 1)], 5, 0, 0),
  cat(me, caller, 0, 2, 1),
])
  check(c, base, 'invalid input');
for (const c of [
  input([], 0),
  input([], 1, 1, 0),
  input([cat(me, 1)], 2),
  input([cat(A, 1)], 3, 0, 1),
  input([], 4, 0, 0),
  input(pair(1, 1), 5, 0, 0, 0),
  input([cat(C, 1)], 1, 1, 0),
  input([cat(me, 1)], 1, 1, 0),
  input([cat(A, 5)], 5, 0, 0, 0),
  input([cat(2, 99, 5)], 5, 0, 0, 0),
  input([cat(A, 1), cat(A, 1)], 4, 0, 0),
  input([cat(C, 1), cat(A, 1)], 4, 0, 0),
  input([cat(B, 1), cat(C, 1)], 4, 0, 0),
  cat(me, caller, 0, 1n << 64n, 2),
])
  check(c, base, 'invalid assets');
for (const f of ['ctx', 'ctxLength', 'storage', 'storageLength'])
  check(state, base, f.startsWith('ctx') ? 'invalid input' : 'invalid pool', f);
check(input(pair(full, full), 0, height), empty, 'expired', 'heightLength');
height = (1n << 64n) - 1n;
check(input(pair(full, full), 0, height - 1n), empty, 'expired');
seed(full, full, height);
seed(full, full, height + 1n);
height = 905000n;
check(cat(state, Buffer.alloc(4096 - state.length)), base, cat(zero, base));
check(input([], 3, 0, 1, 0, 0), base, cat(zero, 0));
check(input([cat(A, 1)], 1, 1, 0), base, 'slippage');
check(input([cat(A, 1)], 1, 0, 0), base, 'invalid amount');
check(input([cat(me, full - lock + 1n)], 5, 0, 0, 0), base, 'invalid amount');
check(input([cat(me, 1)], 5, 0, 0, 0), pool(1, max, full), 'invalid amount');
check(input(pair(1, 1), 4, 0, 0), pool(max, max, full), 'invalid amount');
check(input(pair(0, 10), 4, 0, 0), base, 'invalid amount');
check(input(pair(10, 0), 4, 0, 0), base, 'invalid amount');
check(input(pair(1, 1), 4, 0, 0), pool(max, max, max), 'invalid amount');
check(input(pair(2, 1), 4, 0, 0), pool(max, max / 2n, max / 2n), 'invalid amount');
check(input(pair(word, word), 4, 0, 0), base, 'invalid amount');
check(input([cat(A, full)], 1, word, 0), base, 'slippage');
check(input([], 3, 1, 1), pool(1, max, full), 'invalid amount');
check(input([cat(A, 1)], 1, 1, 0), pool(max, 1, full), 'invalid amount');

// Full-width products, reserve capacity, square-root discontinuities, and
// a deposit whose non-binding candidate cannot be represented as a u128.
seed(max, max);
remove(S - lock);
seed(1n, 1n << 100n);
add(word, 1n << 90n, true);
seed(1n << 100n, 1n);
add(1n << 90n, word, false);
seed(max - 100000n, max - 100000n);
add(100000n, 100001n, false);
assert(X === max && Y === max && S === max);
seed(1n, max);
trade(false, max - 1n, true);
trade(false, max - 1n);
trade(true, max - Y);
seed(max - 1n, max);
trade(false, 1n, true);
seed(21_000_000n * 10n ** 18n, full);
trade(false, X / 1000n);
trade(true, Y / 123n);
add(X / 500n, Y / 1000n, true);
remove(S / 2n);
// Synthetic post-fee storage to exercise both refunds in a single reply.
X = 5000n;
Y = 5000n;
S = 2000n;
add(4n, 4n, true);
check(state, current(), cat(zero, current()));
for (const bits of [32n, 48n, 56n, 63n, 64n, 65n, 80n, 96n, 111n, 112n]) {
  const boundary = 1n << bits;
  for (const d of [-2n, -1n, 0n, 1n, 2n]) {
    const x = boundary + d;
    if (x > max) continue;
    seed(x, x);
    seed(x, max);
    seed(max, x);
    if (x < max) {
      seed(x, x + 1n);
      trade(false, max - x, true);
      trade(false, max - x);
    }
  }
}
const beforeGrid = calls;
// Exhaust every triple on a bounded domain including zero-payout and
// near-empty output cases. These are synthetic reserve snapshots.
for (let x = 1n; x <= 16n; x++)
  for (let y = 1n; y <= 16n; y++)
    for (let dx = 1n; dx <= 16n; dx++) {
      const q = price(x, y, dx);
      check(input([], 3, 0, dx), pool(x, y, lock), cat(zero, q));
    }
assert.equal(calls - beforeGrid, 4096);

// Seeded xorshift64. Each of eight independent histories has 1,024 valid
// mixed requests, plus rejection checks before every state transition.
let rng = 0x8a28c3e469bd15fn;
const draw = () => {
  rng = BigInt.asUintN(64, rng ^ (rng << 13n));
  rng ^= rng >> 7n;
  rng = BigInt.asUintN(64, rng ^ (rng << 17n));
  return rng;
};
const fraction = (n) => 1n + (((draw() << 64n) | draw()) % (n / 200n));
const mixed = { swap: 0, add: 0, remove: 0, quote: 0 };
for (let i = 0; i < 8; i++) {
  const scale = 1n << BigInt(44 + 9 * i);
  seed(scale + (draw() % scale), scale + (draw() % scale));
  for (let j = 0; j < 1024; j++) {
    const rev = !!(draw() & 1n);
    switch (Number(draw() % 4n)) {
      case 0:
        trade(rev, fraction(rev ? Y : X) + 100n);
        mixed.swap++;
        break;
      case 1:
        add(fraction(X) + 100n, fraction(Y) + 100n, rev);
        mixed.add++;
        break;
      case 2:
        remove(fraction(S) + 100n);
        mixed.remove++;
        break;
      case 3:
        trade(rev, fraction(rev ? Y : X), true);
        mixed.quote++;
        break;
    }
  }
  check(state, current(), cat(zero, current()));
  remove(S - lock);
}
assert.equal(
  Object.values(mixed).reduce((a, b) => a + b),
  8192
);
// Additional independent full-width products, with the total input
// reserve uniformly selected up to the cap for the selected direction.
const random112 = () => (((draw() << 64n) | draw()) % (max - 1n)) + 1n;
for (let i = 0; i < 512; i++) {
  seed(random112(), random112());
  const rev = !!(draw() & 1n);
  const dx = 1n + (random112() % (max - (rev ? Y : X)));
  trade(rev, dx, true);
  trade(rev, dx);
}
console.log(
  'PASS',
  calls,
  'WASM host calls,',
  rejects,
  'expected rejections, 4096 exhaustive quote triples'
);
console.log('8192 randomized mixed operations', mixed);
