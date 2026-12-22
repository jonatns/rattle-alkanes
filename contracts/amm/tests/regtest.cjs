// Regtest-only. Mine into a new wallet with all peer networking disabled.
// No external credentials, wallet, directory or chain selection.
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { execFileSync } = require('node:child_process');
const { randomBytes, randomInt } = require('node:crypto');
const assert = require('node:assert/strict');
const btc = require('bitcoinjs-lib');
const ecc = require('tiny-secp256k1');
const { scenario, taproot, INDEX_START, REGTEST_START } = require('./chain.cjs');
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'amm-regtest-'));
const conf = ['-regtest', '-datadir=' + tmp, '-rpcport=' + randomInt(20000, 50000)];
function rpc(...args) {
  const value = execFileSync('bitcoin-cli', [...conf, ...args.map(String)], {
    encoding: 'utf8',
    maxBuffer: 8000000,
  }).trim();
  if (value.startsWith('{') || value.startsWith('[')) return JSON.parse(value);
  return value;
}

const events = [];
let tap, secret;
function next({ label, inputs, script, deployment }) {
  const commit = deployment && !inputs.length;
  const reveal = deployment && inputs.length;
  const mint = !deployment && !inputs.length;
  const coins = inputs.length ? inputs : [funds.shift()];
  const utxos = coins.map(([tx, n]) => tx.outs[n]);
  const tx = new btc.Transaction();
  tx.version = 2;
  for (const [prev, n] of coins) tx.addInput(prev.getHash(), n, 0xffffffff);
  if (commit) {
    secret = randomBytes(32);
    tap = taproot(ecc.xOnlyPointFromScalar(secret), deployment);
    tx.addOutput(tap.script, 50000n);
  }
  const wallet = btc.address.toOutputScript(
    rpc('getnewaddress', '', 'bech32'),
    btc.networks.regtest,
  );
  const change = tx.addOutput(wallet, 0n);
  if (mint) {
    tx.addOutput(wallet, 10000n); // seed
    tx.addOutput(wallet, 10000n); // trade
  }
  if (script) tx.addOutput(script, 0n);
  for (const [i] of tx.ins.entries()) {
    tx.setWitness(
      i,
      reveal && i === 0
        ? [Buffer.alloc(64), tap.leaf, tap.control]
        : [Buffer.alloc(73), Buffer.alloc(33)],
    );
  }
  const fee = BigInt(tx.virtualSize()) * 2n;
  tx.outs[change].value =
    utxos.reduce((s, v) => s + v.value, 0n) - tx.outs.reduce((s, v) => s + v.value, 0n) - fee;
  assert(tx.outs[change].value >= 546n);
  for (const [i] of tx.ins.entries()) tx.setWitness(i, []);
  if (reveal) {
    const digest = tx.hashForWitnessV1(
      0,
      utxos.map((x) => x.script),
      utxos.map((x) => x.value),
      btc.Transaction.SIGHASH_DEFAULT,
      tap.hash,
    );
    const sig = ecc.signSchnorr(digest, secret, randomBytes(32));
    secret.fill(0);
    tx.setWitness(0, [sig, tap.leaf, tap.control]);
  }
  const raw =
    reveal && coins.length === 1 ? tx.toHex() : rpc('signrawtransactionwithwallet', tx.toHex()).hex;
  const [test] = rpc('testmempoolaccept', JSON.stringify([raw]));
  assert.equal(test.allowed, true, JSON.stringify(test));
  assert.equal(Math.round(test.fees.base * 1e8), Number(fee));
  const txid = rpc('sendrawtransaction', raw);
  assert.equal(txid, tx.getId());
  const hash = rpc('generatetoaddress', 1, miner)[0];
  const event = {
    label,
    regtestHeight: Number(rpc('getblockcount')),
    indexHeight: INDEX_START + events.length,
    txid,
    vsize: test.vsize,
    feeSats: Number(fee),
    hash,
    block: rpc('getblock', hash, 0),
  };
  events.push(event);
  console.log(label, txid, event.vsize, 'vB,', event.feeSats, 'test sats');
  return event;
}

let miner, funds;
execFileSync('bitcoind', [
  ...conf,
  '-listen=0',
  '-dnsseed=0',
  '-connect=0',
  '-networkactive=0',
  '-daemonwait',
]);
try {
  assert.equal(rpc('getblockchaininfo').chain, 'regtest');
  assert.equal(rpc('getnetworkinfo').networkactive, false);
  rpc('createwallet', 'local-only');
  miner = rpc('getnewaddress', 'miner', 'bech32');
  rpc('generatetoaddress', REGTEST_START - 1, miner);
  funds = rpc('listunspent')
    .filter((u) => u.confirmations >= 101)
    .map((u) => [btc.Transaction.fromHex(rpc('gettransaction', u.txid).hex), u.vout]);
  assert(funds.length >= 5);
  scenario(next);
  fs.mkdirSync('records', { recursive: true });
  fs.writeFileSync(
    'records/chain.json',
    JSON.stringify({ network: 'regtest', events }, null, 2) + '\n',
  );
} finally {
  if (secret) secret.fill(0);
  rpc('stop');
}
