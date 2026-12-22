const assert = require('node:assert/strict');
const btc = require('bitcoinjs-lib');
const { Engine, u128, supplyKey, prefix, seqKey } = require('../../shared/engine.cjs');
const { artifact, sha256 } = require('../tools/prepare.cjs');
const amount = 100000000000n,
  cap = 2100000000000000n;
const { raw, packed } = artifact();
const abi = require('../dist/abi.json');
const records = require('../records/blocks.json');
const module128 = (n) => BigInt(n.lo.toString()) + (BigInt(n.hi.toString()) << 64n);
const revertPrefix = Buffer.concat([Buffer.alloc(20), Buffer.from('08c379a0', 'hex')]);

function replay() {
  const e = new Engine();
  const { id, events, deploy, mint } = records;
  assert.deepEqual(
    events.map((event) => event.label),
    ['commit', 'reveal', 'mint'],
  );
  assert.equal(sha256(raw), deploy.wasmSha256);
  let last;
  for (const event of events) {
    const block = Buffer.from(event.block, 'hex');
    const parsed = btc.Block.fromBuffer(block);
    assert.equal(parsed.getId(), event.hash);
    assert(parsed.checkTxRoots());
    assert(parsed.checkProofOfWork());
    if (last) assert.equal(Buffer.from(parsed.prevHash).reverse().toString('hex'), last);
    last = event.hash;
    assert(parsed.transactions.some((t) => t.getId() === event.txid));
    assert(e.index(block, event.indexHeight) > 0);
    if (event.label === 'commit') {
      assert.equal(e.get(prefix(id)).length, 0);
      assert.deepEqual(e.get(seqKey), u128(id[1]));
    }
    if (event.label === 'reveal') {
      assert.equal(event.txid, deploy.revealTxid);
      assert.deepEqual(e.get(prefix(id)), packed);
      assert.deepEqual(e.get(seqKey), u128(id[1] + 1));
      assert.deepEqual(e.get(supplyKey(id)), u128(0));
      assert.deepEqual(e.meta(id), abi);
      assert.deepEqual(e.call(id, [101]).execution.data, u128(0));
      assert.deepEqual(e.outpoint(event.txid), []);
    }
  }
  const entries = e.outpoint(mint.walletTxid);
  assert.equal(entries.length, 1);
  const [{ rune, balance }] = entries;
  assert.deepEqual([module128(rune.runeId.height), module128(rune.runeId.txindex)], id.map(BigInt));
  assert.equal(module128(balance), amount);
  assert.deepEqual(e.get(supplyKey(id)), u128(amount));
  console.log(
    'PASS  Three mined regtest blocks replayed. CREATE stored the matching code, zero premine, mint credited output 0.',
  );
  return e;
}

function simulation(e) {
  const id = records.id;
  const key = supplyKey(id);
  const mint = (args = [77]) => e.call(id, args);
  const view = (args, b) => {
    const res = e.call(id, args);
    assert.equal(res.error, '');
    assert.deepEqual(Buffer.from(res.execution.data), b);
    assert.equal(res.execution.storage.length + res.execution.alkanes.length, 0);
  };
  for (const [op, b] of [
    [101, u128(amount)],
    [102, u128(21000)],
    [103, u128(1)],
    [104, u128(amount)],
    [105, u128(cap)],
  ]) {
    view([op], b);
    view([op, 0], b);
    view([op, 0, 0], b);
  }
  assert.match(e.call(id, [0]).error, /already initialized/);
  for (const args of [
    [77, 1],
    [77, 0, 1],
    [77, 1n << 63n],
    [77, 1n << 64n],
    [77, 0, 1n << 64n],
    [101, 1],
    [101, 1n << 64n],
  ]) {
    const res = e.call(id, args);
    assert.match(res.error, /invalid input/);
    assert.equal(res.execution, null);
  }
  for (const op of [88, 99, 100, 1000, 77n + (1n << 32n), 77n + (1n << 64n), 101n + (1n << 64n), 1n << 127n]) {
    const res = e.call(id, [op]);
    assert.match(res.error, /unknown opcode/);
    assert.equal(res.execution, null);
  }
  const incoming = [{ id: { block: { lo: 2 }, tx: { lo: id[1] } }, value: { lo: 1 } }];
  assert.match(e.call(id, [77], { alkanes: incoming }).error, /invalid assets/);
  assert.match(e.call(id, [101], { alkanes: incoming }).error, /invalid assets/);
  assert.deepEqual(e.get(key), u128(amount));

  // Isolated boundary fixture after the unmodified block replay.
  e.put(key, u128(cap - amount));
  const last = mint([77, 0]);
  assert.equal(last.error, '');
  assert.equal(last.execution.alkanes.length, 1);
  assert.equal(module128(last.execution.alkanes[0].value), amount);
  assert.deepEqual(last.execution.storage[0].value, u128(cap));
  e.put(key, last.execution.storage[0].value);
  view([101], u128(cap));
  view([103], u128(21000));
  const denied = mint();
  assert.match(denied.error, /supply cap reached/);
  assert.equal(denied.execution, null);
  assert.deepEqual(e.get(key), u128(cap));

  // Unsigned high-bit / out-of-range / misaligned u64 storage values.
  for (const bad of [1n, cap + 1n, cap + amount, 1n << 63n, (1n << 63n) + amount, (1n << 64n) - 1n]) {
    e.put(key, u128(bad));
    assert.match(mint().error, /invalid supply/);
  }
  // Nonzero upper 64-bit word in u128 storage.
  for (const bad of [1n << 64n, (1n << 64n) + amount, 1n << 127n]) {
    e.put(key, u128(bad));
    assert.match(mint().error, /invalid storage/);
    assert.match(e.call(id, [101]).error, /invalid storage/);
    assert.match(e.call(id, [103]).error, /invalid storage/);
  }
  // Truncated or oversized storage blobs.
  for (const badLen of [2, 8, 32]) {
    e.put(key, Buffer.alloc(badLen));
    assert.match(mint().error, /invalid storage/);
    assert.match(e.call(id, [101]).error, /invalid storage/);
    assert.match(e.call(id, [103]).error, /invalid storage/);
  }
  // Empty (uninitialized) storage.
  e.put(key, Buffer.alloc(0));
  assert.match(mint().error, /not initialized/);
  assert.match(e.call(id, [101]).error, /not initialized/);
  assert.match(e.call(id, [103]).error, /not initialized/);
  console.log(
    'PASS  Indexer simulation of views, padding, high-word guards, invalid requests, final mint, and rejection at cap.',
  );
}

// Run every allowed transition through the exact deployment artifact, with
// a small direct WASM host. No indexer state is injected into this sweep.
function sweep() {
  const id = Buffer.concat([u128(2), u128((1n << 80n) + 123n)]);
  const key = Buffer.from('/supply');
  let context = Buffer.concat([id, Buffer.alloc(64), u128(0)]);
  const mem = () => Buffer.from(vm.exports.memory.buffer);
  let value = Buffer.alloc(0),
    aborted = false,
    fault;
  const vm = new WebAssembly.Instance(new WebAssembly.Module(raw), {
    env: {
      abort() {
        aborted = true;
      },
      __request_context: () => context.length,
      __load_context: (p) => {
        context.copy(mem(), p);
        if (fault === 'context length') mem().writeUInt32LE(context.length - 1, p - 4);
        return fault === 'context pointer' ? -1 : p;
      },
      __request_storage: (p) => {
        assert.deepEqual(mem().subarray(p, p + mem().readUInt32LE(p - 4)), key);
        return value.length;
      },
      __load_storage: (p, q) => {
        value.copy(mem(), q);
        if (fault === 'storage length') mem().writeUInt32LE(value.length - 1, q - 4);
        return fault === 'storage pointer' ? -1 : q;
      },
    },
  });
  function exec(buf) {
    context = buf;
    aborted = false;
    const p = vm.exports.__execute();
    return Buffer.from(mem().subarray(p, p + mem().readUInt32LE(p - 4)));
  }
  function call(op, extra = []) {
    return exec(Buffer.concat([id, Buffer.alloc(64), u128(op), ...extra.map(u128)]));
  }
  function assertRevert(result, pattern) {
    assert(aborted, 'expected abort');
    assert.deepEqual(result.subarray(0, 24), revertPrefix);
    assert.match(result.subarray(24).toString('utf8'), pattern);
  }

  // Mint before initialization reverts cleanly.
  assertRevert(call(77), /not initialized/);
  assertRevert(call(101), /not initialized/);

  const store = Buffer.from('01000000070000002f737570706c7910000000', 'hex');
  assert.deepEqual(call(0), Buffer.concat([u128(0), store, u128(0)]));
  assert(!aborted);
  value = u128(0);
  const base = Buffer.concat([u128(1), id, u128(amount), store]);
  for (let i = 1n; i <= 21000n; i++) {
    const result = call(77);
    assert(!aborted);
    assert.deepEqual(result, Buffer.concat([base, u128(i * amount)]));
    value = result.subarray(-16);
  }
  assertRevert(call(77), /supply cap reached/);
  assertRevert(call(0), /already initialized/);
  assertRevert(call(77), /supply cap reached/);

  assert.deepEqual(call(101), Buffer.concat([Buffer.alloc(20), u128(cap)]));
  assert(!aborted);
  assert.deepEqual(call(102), Buffer.concat([Buffer.alloc(20), u128(21000)]));
  assert(!aborted);
  assert.deepEqual(call(103), Buffer.concat([Buffer.alloc(20), u128(21000)]));
  assert(!aborted);
  assert.deepEqual(call(104), Buffer.concat([Buffer.alloc(20), u128(amount)]));
  assert(!aborted);
  assert.deepEqual(call(105), Buffer.concat([Buffer.alloc(20), u128(cap)]));
  assert(!aborted);

  // Trailing zero padding accepted; nonzero low or high 64-bit padding rejected.
  assert.deepEqual(call(101, [0, 0]), Buffer.concat([Buffer.alloc(20), u128(cap)]));
  assert(!aborted);
  assertRevert(call(101, [1]), /invalid input/);
  assertRevert(call(101, [1n << 64n]), /invalid input/);
  assertRevert(call(77n + (1n << 32n)), /unknown opcode/);
  assertRevert(call(77n + (1n << 64n)), /unknown opcode/);

  // Malformed context lengths and high-word incoming count.
  for (const badCtx of [Buffer.alloc(0), Buffer.alloc(96), Buffer.alloc(113), Buffer.alloc(4112)]) {
    assertRevert(exec(badCtx), /invalid input/);
  }
  for (const badInc of [1n << 64n, 17n]) {
    const ctx = Buffer.concat([id, Buffer.alloc(48), u128(badInc), u128(101)]);
    assertRevert(exec(ctx), /invalid assets/);
  }

  // Host errors must not reuse a valid buffer from the preceding call.
  for (const kind of ['length', 'pointer']) {
    fault = 'context ' + kind;
    assertRevert(call(77), /invalid input/);
    fault = 'storage ' + kind;
    assertRevert(call(77), /invalid storage/);
    fault = undefined;
    assert.deepEqual(call(101), Buffer.concat([Buffer.alloc(20), u128(cap)]));
    assert(!aborted);
  }

  // Unsigned high-bit and high-word storage guards in direct host.
  value = u128(1n << 63n);
  assertRevert(call(77), /invalid supply/);
  value = u128(1n << 64n);
  assertRevert(call(77), /invalid storage/);
  assertRevert(call(101), /invalid storage/);

  console.log(
    'PASS  21,000 sequential direct WASM mints of 1,000 tokens. Cap, padding, high-word, and malformed-context checks passed.',
  );
}

async function main() {
  sweep();
  const state = replay();
  const { verify } = require('../tools/verify.cjs');
  const info = await verify(records.deploy, (name, input) => state.execute(name, input));
  assert.equal(info.id, records.id.join(':'));
  assert.equal(info.supplyUnits, amount.toString());
  assert.equal(info.minted, 1);
  assert.equal(info.cap, 21000);
  assert.equal(info.mintAmount, amount.toString());
  assert.equal(info.maxSupply, cap.toString());
  console.log('PASS  CREATE trace resolved, WASM matches, supply and parameters confirmed.');
  simulation(state);
}
main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
