// Shared by the isolated Bitcoin Core run and its offline replay. Each step is
// one non-coinbase transaction in one mined block. Raw asset quantities only.
const fs = require('node:fs');
const zlib = require('node:zlib');
const assert = require('node:assert/strict');
const btc = require('bitcoinjs-lib');
const { tapleafHash } = require('bitcoinjs-lib/src/payments/bip341');
const ecc = require('tiny-secp256k1');
const { Engine, u128, prefix, supplyKey, seqKey } = require('../../shared/engine.cjs');
const { varints, envelope, runestone } = require('../../shared/protocol.cjs');
btc.initEccLib(ecc);

const INDEX_START = 880000; // Enable Alkanes for the mainnet-configured local indexer.
const REGTEST_START = 106;
const ISSUE = 100000000000n;
const CREATE = [1, 0, 0];
const hex = (v) => Buffer.from(v).toString('hex');
const read128 = (b, off = 0) => b.readBigUInt64LE(off) + (b.readBigUInt64LE(off + 8) << 64n);
const fromProto = (x) => BigInt(x.lo.toString()) + (BigInt(x.hi.toString()) << 64n);

function payload(stem) {
  const raw = fs.readFileSync(stem + '.wasm');
  const gz = fs.readFileSync(stem + '.wasm.gz');
  assert.deepEqual(zlib.gunzipSync(gz), raw);
  assert(WebAssembly.validate(raw));
  return gz;
}

function taproot(key, gz) {
  const output = envelope(key, gz);
  const leaf = { output, version: 0xc0 };
  const pay = btc.payments.p2tr({
    network: btc.networks.regtest,
    internalPubkey: key,
    scriptTree: leaf,
    redeem: { output, redeemVersion: leaf.version },
  });
  return { script: pay.output, hash: tapleafHash(leaf), leaf: output, control: pay.witness.at(-1) };
}

// Mint and split with two edicts on the same protostone. First ID absolute,
// next ID delta 0:0. Reserve on vout 1, swap input on vout 2, rest on vout 0.
function splitMint({ id, seed, trade }) {
  const asInt = (bytes) => BigInt('0x' + Buffer.from(bytes).reverse().toString('hex'));
  const fields = [91, 0, 93, 0, 81, asInt(varints([...id, 77])), 0, ...id, seed, 1, 0, 0, trade, 2];
  const stone = varints([1, fields.length, ...fields]);
  const tags = [22, 0];
  for (let i = 0; i < stone.length; i += 15) tags.push(16383, asInt(stone.subarray(i, i + 15)));
  const data = varints(tags);
  assert(data.length <= 80);
  return btc.script.compile([btc.opcodes.OP_RETURN, btc.opcodes.OP_13, data]);
}

// The complete set of assets held by one output, as [asset, amount] pairs.
function expectCredits(engine, tx, n, ...expected) {
  const entries = engine.outpoint(tx.getId(), n).map(({ rune, balance }) => [
    [fromProto(rune.runeId.height), fromProto(rune.runeId.txindex)].join(':'),
    fromProto(balance),
  ]);
  assert.deepEqual(
    new Map(entries),
    new Map(expected.map(([asset, amount]) => [asset.id.join(':'), amount])),
    'wrong assets credited at vout ' + n,
  );
  assert.equal(entries.length, expected.length);
}

function checkReveal(tx, prevouts, packed) {
  const [sig, leaf, control] = tx.ins[0].witness;
  assert.equal(tx.ins[0].witness.length, 3);
  const key = control.slice(1);
  const tap = taproot(key, packed);
  assert.equal(hex(leaf), hex(tap.leaf));
  assert.equal(hex(control), hex(tap.control));
  assert.equal(hex(prevouts[0].script), hex(tap.script));
  const digest = tx.hashForWitnessV1(
    0,
    prevouts.map((x) => x.script),
    prevouts.map((x) => x.value),
    btc.Transaction.SIGHASH_DEFAULT,
    tap.hash,
  );
  assert(ecc.verifySchnorr(digest, key, sig));
}

function quote(x, y, dx) {
  return (997n * dx * y) / (1000n * x + 997n * dx);
}

const LOCKED = 1000n;
const ceilDiv = (n, d) => (n + d - 1n) / d;
function sqrt(n) {
  let r = 0n;
  for (let bit = 1n << 64n; bit; bit >>= 1n) if ((r + bit) ** 2n <= n) r += bit;
  return r;
}

function scenario(next) {
  const token = payload('../token/dist/token');
  const amm = payload('dist/amm');
  const e = new Engine();
  let previousHash,
    step = 0;
  const spent = new Set();

  function mine(label, inputs, script, deployment = null) {
    const event = next({ label, inputs, script, deployment });
    assert.equal(event.label, label);
    const block = btc.Block.fromBuffer(Buffer.from(event.block, 'hex'));
    assert(block.checkProofOfWork());
    assert(block.checkTxRoots());
    assert.equal(block.transactions.length, 2);
    assert(block.transactions[0].isCoinbase());
    if (previousHash) assert.equal(hex(block.prevHash), hex(previousHash));
    previousHash = block.getHash();
    assert.equal(event.hash, block.getId());
    assert.equal(event.indexHeight, INDEX_START + step);
    assert.equal(event.regtestHeight, REGTEST_START + step);
    step++;
    const tx = block.transactions[1];
    assert.equal(event.txid, tx.getId());
    assert.equal(event.vsize, tx.virtualSize());
    assert.equal(tx.ins.length, inputs.length || 1);
    for (const input of tx.ins) {
      const ref = hex(input.hash) + ':' + input.index;
      assert(!spent.has(ref), 'duplicate spend');
      spent.add(ref);
    }
    const prevouts = inputs.map(([prev, n], i) => {
      assert.equal(hex(tx.ins[i].hash), hex(prev.getHash()));
      assert.equal(tx.ins[i].index, n);
      return prev.outs[n];
    });
    if (script) {
      assert.equal(hex(tx.outs.at(-1).script), hex(script));
      assert.equal(tx.outs.at(-1).value, 0n);
    }
    if (deployment && inputs.length) checkReveal(tx, prevouts, deployment);
    const inputValue = prevouts.length
      ? prevouts.reduce((sum, out) => sum + out.value, 0n)
      : 5000000000n; // Mature regtest coinbase, before the first halving.
    const fee = inputValue - tx.outs.reduce((sum, out) => sum + out.value, 0n);
    assert.equal(BigInt(event.feeSats), fee);
    assert(fee > 0n);
    assert(e.index(Buffer.from(event.block, 'hex'), event.indexHeight) > 0);
    // Spent entries can retain zero-valued records in the historical indexer.
    for (const [prev, n] of inputs)
      for (const entry of e.outpoint(prev.getId(), n)) assert.equal(fromProto(entry.balance), 0n);
    return tx;
  }

  function deploy(label, packed, inputs) {
    const commit = mine(label + '-commit', [], null, packed);
    const tx = mine(label + '-reveal', [[commit, 0], ...inputs], runestone(CREATE), packed);
    const id = [2, Number(read128(e.get(seqKey))) - 1];
    assert.deepEqual(e.get(prefix(id)), packed, label + ' deployed unexpected code');
    return { id, tx };
  }

  function issue(label, seed, trade) {
    const { id } = deploy(label, token, []);
    assert.deepEqual(e.get(supplyKey(id)), u128(0));
    const asset = { id, seed, trade, label };
    asset.mint = mine(label + '-mint', [], splitMint(asset));
    assert.deepEqual(e.get(supplyKey(id)), u128(ISSUE));
    for (const [i, amount] of [ISSUE - seed - trade, seed, trade].entries())
      expectCredits(e, asset.mint, i, [asset, amount]);
    console.log('PASS', label, id.join(':'), 'mint split into change, seed and swap input');
    return asset;
  }
  const a = issue('A', 20000000n, 1000000n);
  const b = issue('B', 40000000n, 2000000n);
  assert.notDeepEqual(a.id, b.id);
  const pool = deploy('pool', amm, [
    [a.mint, 1],
    [b.mint, 1],
  ]);
  assert.deepEqual(e.meta(pool.id), require('../dist/abi.json'));
  let shares = sqrt(a.seed * b.seed);
  expectCredits(e, pool.tx, 0, [pool, shares - LOCKED]);
  const key = Buffer.concat([prefix(pool.id), Buffer.from('/storage//pool')]);
  function view(inputs) {
    const result = e.call(pool.id, inputs);
    assert.equal(result.error, '');
    assert.equal(result.execution.alkanes.length, 0);
    assert.equal(result.execution.storage.length, 0);
    return Buffer.from(result.execution.data);
  }
  // The indexer determines the order of the incoming asset list.
  const state = e.get(key);
  assert.equal(state.length, 112, 'missing pool state');
  const order = read128(state, 16) === BigInt(a.id[1]) ? [a, b] : [b, a];
  const reserves = new Map([
    [a, a.seed],
    [b, b.seed],
  ]);
  function checkPool() {
    const expected = Buffer.concat(
      [...order.flatMap((asset) => [...asset.id, reserves.get(asset)]), shares].map(u128),
    );
    assert.deepEqual(e.get(key), expected);
    assert.deepEqual(view([2]), expected);
    for (const asset of order) {
      // Independent ledger read, separate from the AMM's /pool storage.
      const balance = Buffer.concat([
        prefix(asset.id),
        Buffer.from('/balances/'),
        ...pool.id.map(u128),
      ]);
      assert.deepEqual(e.get(balance), u128(reserves.get(asset)), 'custody and reserves differ');
    }
  }
  checkPool();
  console.log(
    'PASS pool',
    pool.id.join(':'),
    'seeded with',
    String(a.seed),
    'A and',
    String(b.seed),
    'B',
  );

  function swap(src, dst, prev, { above = 0n, deadline = 0, label } = {}) {
    const x = reserves.get(src),
      y = reserves.get(dst);
    const dx = src.trade;
    const dy = quote(x, y, dx);
    assert.deepEqual(view([3, order.indexOf(src), dx]), u128(dy));
    const tx = mine(
      label ?? src.label + '-to-' + dst.label,
      [prev],
      runestone([...pool.id, 1, dy + above, deadline]),
    );
    if (label) {
      expectCredits(e, tx, 0, [src, dx]);
      console.log('PASS', label, 'returned all', String(dx), src.label);
    } else {
      expectCredits(e, tx, 0, [dst, dy]);
      reserves.set(src, x + dx);
      reserves.set(dst, y - dy);
      assert((x + dx) * (y - dy) > x * y);
      console.log('PASS', src.label, 'to', dst.label, String(dx), 'in,', String(dy), 'out');
    }
    checkPool();
    return tx;
  }
  const late = swap(a, b, [a.mint, 2], { deadline: INDEX_START, label: 'expired-refund' });
  const refund = swap(a, b, [late, 0], { above: 1n, label: 'min-out-refund' });
  const ab = swap(a, b, [refund, 0]);
  const ba = swap(b, a, [b.mint, 2]);

  // Offer far more of both assets than the pool can match, then check that the
  // shares, both charges and every refunded unit reach the same output.
  const offers = new Map([a, b].map((asset) => [asset, ISSUE - asset.seed - asset.trade]));
  const minted = [a, b]
    .map((asset) => (offers.get(asset) * shares) / reserves.get(asset))
    .reduce((x, y) => (x < y ? x : y));
  const refunds = [a, b].map((asset) => {
    const charge = ceilDiv(minted * reserves.get(asset), shares);
    assert(charge <= offers.get(asset));
    reserves.set(asset, reserves.get(asset) + charge);
    return [asset, offers.get(asset) - charge];
  });
  const added = mine(
    'add-liquidity',
    [
      [a.mint, 0],
      [b.mint, 0],
    ],
    runestone([...pool.id, 4, minted, 0]),
  );
  shares += minted;
  const kept = refunds.filter(([, amount]) => amount > 0n);
  expectCredits(e, added, 0, [pool, minted], ...kept);
  checkPool();
  console.log('PASS add', String(minted), 'shares, excess refunded');

  // Redeem every share issued to the seeder.
  const redeemed = sqrt(a.seed * b.seed) - LOCKED;
  const paid = [a, b].map((asset) => [asset, (redeemed * reserves.get(asset)) / shares]);
  const removed = mine(
    'remove-liquidity',
    [[pool.tx, 0]],
    runestone([...pool.id, 5, ...order.map((asset) => paid.find(([x]) => x === asset)[1]), 0]),
  );
  shares -= redeemed;
  for (const [asset, amount] of paid) reserves.set(asset, reserves.get(asset) - amount);
  expectCredits(e, removed, 0, ...paid);
  checkPool();
  console.log('PASS remove', String(redeemed), 'shares for', paid.map(([x, n]) => n + ' ' + x.label).join(', '));

  // Every unit ever minted is in the pool or in an output listed here.
  for (const [asset, output] of [
    [a, ba],
    [b, ab],
  ]) {
    const swapped = e.outpoint(output.getId()).reduce((sum, x) => sum + fromProto(x.balance), 0n);
    const held = [refunds, paid].flat().reduce((sum, [x, n]) => sum + (x === asset ? n : 0n), 0n);
    assert.equal(swapped + held + reserves.get(asset), ISSUE);
    assert.deepEqual(e.get(supplyKey(asset.id)), u128(ISSUE));
  }
  assert.equal(shares - LOCKED, minted, 'circulating shares must match the only unspent LP output');
  console.log(
    'PASS',
    step,
    'blocks. Final pool custody',
    String(reserves.get(a)),
    'A,',
    String(reserves.get(b)),
    'B.',
  );
}
module.exports = { scenario, taproot, INDEX_START, REGTEST_START };
