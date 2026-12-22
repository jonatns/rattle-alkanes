// Offline only. The wallet signs the funding input after the reveal is safely saved.
const fs = require('node:fs');
const path = require('node:path');
const crypto = require('node:crypto');
const assert = require('node:assert/strict');
const btc = require('bitcoinjs-lib');
const { tapleafHash } = require('bitcoinjs-lib/src/payments/bip341');
const ecc = require('tiny-secp256k1');
const { runestone, envelope } = require('../../shared/protocol.cjs');
const { gunzipSync } = require('node:zlib');
btc.initEccLib(ecc);
const POSTAGE = 1000n;
const FINAL = 0xffffffff;
const sha256 = (b) => crypto.createHash('sha256').update(b).digest('hex');
const hex = (b) => Buffer.from(b).toString('hex');
const networks = {
  regtest: btc.networks.regtest,
  signet: btc.networks.testnet,
  testnet4: btc.networks.testnet,
  mainnet: btc.networks.bitcoin,
};

function artifact() {
  const dir = path.join(__dirname, '../dist');
  const raw = fs.readFileSync(path.join(dir, 'token.wasm'));
  const packed = fs.readFileSync(path.join(dir, 'token.wasm.gz'));
  const sums = fs.readFileSync(path.join(dir, 'SHA256SUMS'), 'utf8').split('\n');
  for (const [name, buf] of [
    ['token.wasm', raw],
    ['token.wasm.gz', packed],
  ])
    assert(sums.includes(sha256(buf) + '  ' + name), 'wrong artifact checksum');
  assert.deepEqual(gunzipSync(packed), raw);
  assert(WebAssembly.validate(raw));
  return { raw, packed };
}
function taproot(key, packed, network) {
  const output = envelope(key, packed);
  const leaf = { output, version: 0xc0 };
  const p = btc.payments.p2tr({
    network,
    internalPubkey: key,
    scriptTree: leaf,
    redeem: { output, redeemVersion: 0xc0 },
  });
  return { output: p.output, leaf: output, control: p.witness.at(-1), hash: tapleafHash(leaf) };
}
function revealTx(commitId, dest, tap, inputValue, secret) {
  const tx = new btc.Transaction();
  tx.version = 2;
  tx.addInput(Buffer.from(commitId, 'hex').reverse(), 0, FINAL);
  tx.addOutput(dest, POSTAGE);
  tx.addOutput(runestone([1, 0, 0]), 0n);
  const digest = tx.hashForWitnessV1(
    0,
    [tap.output],
    [inputValue],
    btc.Transaction.SIGHASH_DEFAULT,
    tap.hash,
  );
  const signature = secret
    ? ecc.signSchnorr(digest, secret, crypto.randomBytes(32))
    : Buffer.alloc(64);
  tx.setWitness(0, [signature, tap.leaf, tap.control]);
  return tx;
}
function prepare(request) {
  const { network: chain, action, feeRate, address, vout, fundingHex, txid, alkaneId } = request;
  assert(Object.hasOwn(networks, chain), 'specify network');
  assert(action === 'deploy' || action === 'mint', 'specify deploy or mint');
  assert(
    Number.isInteger(feeRate) && feeRate >= 1 && feeRate <= 200,
    'feeRate must be 1..200 sat/vB',
  );
  const network = networks[chain];
  const dest = btc.address.toOutputScript(address, network);
  const wpkh = /^0014[0-9a-f]{40}$/.test(hex(dest));
  assert(wpkh || /^5120[0-9a-f]{64}$/.test(hex(dest)), 'only native P2WPKH or P2TR');
  const prev = btc.Transaction.fromHex(fundingHex);
  assert.equal(prev.getId(), txid, 'funding txid mismatch');
  assert(Number.isInteger(vout) && vout >= 0 && vout < prev.outs.length, 'bad vout');
  const spent = prev.outs[vout];
  assert.equal(hex(spent.script), hex(dest), 'address must match selected funding output');
  const fee = (tx) => BigInt(tx.virtualSize()) * BigInt(feeRate);
  const info = {
    network: chain,
    action,
    address,
    txid,
    vout,
    feeRate,
    inputSats: Number(spent.value),
    postageSats: Number(POSTAGE),
  };
  let secret,
    tap,
    secondFee = 0n,
    firstScript = dest,
    mintScript;
  try {
    if (action === 'deploy') {
      assert(alkaneId === undefined, 'CREATE automatically assigns the Alkane ID');
      const { raw, packed } = artifact();
      info.wasmSha256 = sha256(raw);
      info.cellpack = [1, 0, 0];
      // A disposable key protects the Taproot commitment. The only reveal
      // we will need is fully signed in memory before the PSBT is returned.
      secret = crypto.randomBytes(32);
      tap = taproot(ecc.xOnlyPointFromScalar(secret), packed, network);
      firstScript = tap.output;
      secondFee = fee(revealTx('00'.repeat(32), dest, tap, POSTAGE));
    } else {
      assert.equal(typeof alkaneId, 'string');
      assert(/^2:(0|[1-9][0-9]{0,19})$/.test(alkaneId), 'use the confirmed ID 2:N');
      info.cellpack = [2, alkaneId.split(':')[1], 77];
      mintScript = runestone(info.cellpack);
    }
    const first = new btc.Transaction();
    first.version = 2;
    first.addInput(prev.getHash(), vout, FINAL);
    first.addOutput(firstScript, POSTAGE + secondFee);
    first.addOutput(dest, 0n);
    if (mintScript) first.addOutput(mintScript, 0n);
    first.setWitness(0, wpkh ? [Buffer.alloc(73), Buffer.alloc(33)] : [Buffer.alloc(65)]);
    const firstFee = fee(first);
    first.setWitness(0, []);
    const change = spent.value - POSTAGE - secondFee - firstFee;
    assert(change >= 546n, 'funding output too small for postage, fees and change');
    first.outs[1].value = change;
    const psbt = new btc.Psbt({ network });
    psbt.setVersion(first.version);
    psbt.addInput({
      hash: txid,
      index: vout,
      sequence: FINAL,
      witnessUtxo: spent,
      nonWitnessUtxo: prev.toBuffer(),
    });
    for (const output of first.outs) psbt.addOutput(output);
    const plan = { info, psbt: psbt.toBase64() };
    Object.assign(info, {
      walletTxid: first.getId(),
      changeSats: Number(change),
      walletFeeSats: Number(firstFee),
      revealFeeSats: Number(secondFee),
      totalFeeSats: Number(firstFee + secondFee),
    });
    if (tap) {
      const reveal = revealTx(first.getId(), dest, tap, POSTAGE + secondFee, secret);
      assert.equal(fee(reveal), secondFee);
      info.revealTxid = reveal.getId();
      plan.reveal = reveal.toHex();
    }
    return plan;
  } finally {
    if (secret) secret.fill(0);
  }
}
function savePlan(request, dir) {
  const plan = prepare(request);
  fs.mkdirSync(dir, { mode: 0o700 });
  function save(name, text) {
    fs.writeFileSync(path.join(dir, name), text + '\n', { mode: 0o600, flag: 'wx' });
  }
  if (plan.reveal) save('reveal.hex', plan.reveal);
  save('plan.json', JSON.stringify(plan.info, null, 2));
  save('wallet.psbt', plan.psbt);
  return plan;
}
module.exports = { prepare, savePlan, artifact, taproot, networks, POSTAGE, sha256, hex };
if (require.main === module) {
  const [file, dir] = process.argv.slice(2);
  if (!file || !dir) throw Error('node contracts/token/tools/prepare.cjs request.json NEW_DIRECTORY');
  const plan = savePlan(JSON.parse(fs.readFileSync(file)), dir);
  console.log(plan.info);
  console.log(
    'Offline only. Review the input and outputs. Back up the whole directory before signing.',
  );
}
