// Tests only. Starts a fresh isolated node. The CLI cannot select any live network.
const fs = require('node:fs');
const path = require('node:path');
const os = require('node:os');
const { execFileSync } = require('node:child_process');
const { randomInt } = require('node:crypto');
const assert = require('node:assert/strict');
const { planFromCore } = require('../tools/core.cjs');
const { check } = require('../tools/check.cjs');
const { Engine, seqKey, prefix, supplyKey, u128 } = require('../../shared/engine.cjs');
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'rt21-regtest-'));
const conf = ['-regtest', '-datadir=' + tmp, '-rpcport=' + randomInt(20000, 50000)];
const rpc = (...args) => {
  const result = execFileSync('bitcoin-cli', [...conf, ...args.map(String)], {
    encoding: 'utf8',
    maxBuffer: 8000000,
  }).trim();
  return result.startsWith('{') || result.startsWith('[') ? JSON.parse(result) : result;
};
const engine = new Engine();
let height = 880000;
const mine = () => rpc('generatetoaddress', 1, rpc('getnewaddress'))[0];
const events = [];
function mineAndIndex(label, txid) {
  const hash = mine();
  const block = rpc('getblock', hash, 0);
  if (txid) assert(rpc('getblock', hash, 1).tx.includes(txid));
  const writes = engine.index(Buffer.from(block, 'hex'), height);
  const event = {
    label,
    regtestHeight: Number(rpc('getblockcount')),
    indexHeight: height++,
    hash,
    txid,
    block,
  };
  events.push(event);
  console.log(label, txid, writes, 'writes, sequence', engine.get(seqKey).toString('hex'));
}
function prepare(action, utxo, id) {
  const dir = path.join(tmp, action);
  const { info, psbt, reveal } = planFromCore(rpc, 'regtest', utxo.txid, utxo.vout, 2, dir, id);
  console.log(action, 'total fees', info.totalFeeSats, 'sat');
  const processed = rpc('walletprocesspsbt', psbt);
  const signed = rpc('finalizepsbt', processed.psbt);
  assert.equal(signed.complete, true);
  check(dir, signed.hex);
  const decoded = rpc('decoderawtransaction', signed.hex);
  assert.equal(decoded.txid, info.walletTxid);
  const mem = rpc('testmempoolaccept', JSON.stringify([signed.hex]))[0];
  assert.equal(mem.allowed, true, JSON.stringify(mem));
  assert.equal(rpc('sendrawtransaction', signed.hex), info.walletTxid);
  mineAndIndex(action === 'deploy' ? 'commit' : 'mint', info.walletTxid);
  if (reveal) {
    const test = rpc('testmempoolaccept', JSON.stringify([reveal]))[0];
    assert.equal(test.allowed, true, JSON.stringify(test));
    assert.equal(rpc('sendrawtransaction', reveal), info.revealTxid);
    mineAndIndex('reveal', info.revealTxid);
  }
  return info;
}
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
  rpc('generatetoaddress', 104, rpc('getnewaddress', 'fund', 'bech32'));
  const utxos = rpc('listunspent');
  assert(utxos.length >= 2);
  const deploy = prepare('deploy', utxos[0]);
  const id = [2, Number(engine.get(seqKey).readBigUInt64LE()) - 1];
  console.log('deployment', id.join(':'), 'stored bytes', engine.get(prefix(id)).length);
  assert.deepEqual(engine.get(prefix(id)), fs.readFileSync('dist/rt21.wasm.gz'));
  assert.deepEqual(engine.get(supplyKey(id)), u128(0));
  assert.deepEqual(engine.meta(id), require('../dist/abi.json'));
  const mint = prepare('mint', utxos[1], id.join(':'));
  assert.deepEqual(engine.get(supplyKey(id)), u128(100000000000));
  const entries = engine.outpoint(mint.walletTxid);
  console.log(
    'Mint output',
    entries[0]?.rune?.symbol,
    'raw units',
    entries[0]?.balance?.lo?.toString(),
  );
  assert.equal(entries.length, 1);
  assert.equal(entries[0].balance.lo.toString(), '100000000000');
  const record = { network: 'regtest', id, deploy, mint, events };
  fs.writeFileSync('records/blocks.json', JSON.stringify(record, null, 2) + '\n');
  console.log(
    'PASS: Bitcoin Core accepted commit, reveal and mint. Indexed mint was credited to output 0.',
  );
} finally {
  rpc('stop');
  console.log('Node stopping. Disposable regtest directory:', tmp);
}
