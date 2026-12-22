const assert = require('node:assert/strict');
const fs = require('node:fs');
const btc = require('bitcoinjs-lib');
const { Engine, u128, supplyKey, prefix, seqKey } = require('../../shared/engine.cjs');
const { artifact, sha256 } = require('../tools/prepare.cjs');
const amount = 100000000000n,
  cap = 2100000000000000n;
const { raw, packed } = artifact();
const token = require('../token.json');
const abi = require('../dist/abi.json');
const records = require('../records/blocks.json');
const module128 = (n) => BigInt(n.lo.toString()) + (BigInt(n.hi.toString()) << 64n);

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
  assert.equal(rune.name, token.name);
  assert.equal(rune.symbol, token.symbol);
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
  const mint = () => e.call(id, [77]);
  const view = (op, b) => {
    const res = e.call(id, [op]);
    assert.equal(res.error, '');
    assert.deepEqual(Buffer.from(res.execution.data), b);
    assert.equal(res.execution.storage.length + res.execution.alkanes.length, 0);
  };
  for (const [op, b] of [
    [99, Buffer.from(token.name)],
    [100, Buffer.from(token.symbol)],
    [101, u128(amount)],
    [102, u128(21000)],
    [103, u128(1)],
    [104, u128(amount)],
    [105, u128(cap)],
    [1000, Buffer.alloc(0)],
  ]) {
    view(op, b);
  }
  assert.match(e.call(id, [0]).error, /already initialized/);
  assert.match(e.call(id, [77, 1]).error, /invalid input/);
  assert.match(e.call(id, [77n + (1n << 64n)]).error, /invalid input/);
  assert.match(e.call(id, [88]).error, /unknown opcode/);
  const incoming = [{ id: { block: { lo: 2 }, tx: { lo: id[1] } }, value: { lo: 1 } }];
  assert.match(e.call(id, [77], { alkanes: incoming }).error, /no deposits/);
  assert.deepEqual(e.get(key), u128(amount));
  // This is an isolated boundary fixture after the unmodified block replay.
  e.put(key, u128(cap - amount));
  const last = mint();
  assert.equal(last.error, '');
  assert.equal(last.execution.alkanes.length, 1);
  assert.equal(module128(last.execution.alkanes[0].value), amount);
  assert.deepEqual(last.execution.storage[0].value, u128(cap));
  e.put(key, last.execution.storage[0].value);
  view(101, u128(cap));
  view(103, u128(21000));
  const denied = mint();
  assert.match(denied.error, /cap reached/);
  assert.equal(denied.execution, null);
  assert.deepEqual(e.get(key), u128(cap));
  for (const bad of [1n, cap + 1n, 1n << 64n]) {
    e.put(key, u128(bad));
    assert.match(mint().error, /invalid supply/);
  }
  e.put(key, Buffer.alloc(2));
  assert.match(mint().error, /missing supply/);
  e.put(key, Buffer.alloc(0));
  assert.match(mint().error, /missing supply/);
  console.log(
    'PASS  Indexer simulation of views, invalid requests, final mint, and rejection at cap.',
  );
}

// Run every allowed transition through the exact deployment artifact, with
// a small direct WASM host. No indexer state is injected into this sweep.
function sweep() {
  const id = Buffer.concat([u128(2), u128((1n << 80n) + 123n)]);
  const key = Buffer.from('/supply');
  const context = Buffer.concat([id, Buffer.alloc(64), u128(0)]);
  const mem = () => Buffer.from(vm.exports.memory.buffer);
  let value = Buffer.alloc(0),
    aborted = false;
  const vm = new WebAssembly.Instance(new WebAssembly.Module(raw), {
    env: {
      abort() {
        aborted = true;
      },
      __request_context: () => context.length,
      __load_context: (p) => {
        context.copy(mem(), p);
        return p;
      },
      __request_storage: (p) => {
        assert.deepEqual(mem().subarray(p, p + mem().readUInt32LE(p - 4)), key);
        return value.length;
      },
      __load_storage: (p, q) => {
        value.copy(mem(), q);
        return q;
      },
    },
  });
  function call(op) {
    context.writeBigUInt64LE(BigInt(op), 96);
    aborted = false;
    const p = vm.exports.__execute();
    return Buffer.from(mem().subarray(p, p + mem().readUInt32LE(p - 4)));
  }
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
  for (const op of [77, 0, 77]) {
    const result = call(op);
    assert(aborted);
    assert.deepEqual(
      result.subarray(0, 24),
      Buffer.concat([Buffer.alloc(20), Buffer.from('08c379a0', 'hex')]),
    );
  }
  assert.deepEqual(call(101), Buffer.concat([Buffer.alloc(20), u128(cap)]));
  assert(!aborted);
  console.log(
    'PASS  21,000 sequential direct WASM mints of 1,000 tokens. Mint #21,001 and reinitialization rejected.',
  );
}
async function main() {
  sweep();
  const state = replay();
  const { verify } = require('../tools/verify.cjs');
  const info = await verify(records.deploy, (name, input) => state.execute(name, input));
  assert.equal(info.id, records.id.join(':'));
  assert.equal(info.supplyTokens, 1000);
  assert.equal(info.symbol, token.symbol);
  console.log('PASS  CREATE trace resolved, WASM matches, supply and metadata confirmed.');
  simulation(state);
}
main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
