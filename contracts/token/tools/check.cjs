// Check the exact package the user will sign, including the signature on the reveal.
const fs = require('node:fs');
const path = require('node:path');
const assert = require('node:assert/strict');
const btc = require('bitcoinjs-lib');
const ecc = require('tiny-secp256k1');
const { artifact, networks, taproot, POSTAGE, sha256, hex } = require('./prepare.cjs');
const { runestone } = require('../../shared/protocol.cjs');

function check(dir, signed) {
  const read = (file) => fs.readFileSync(path.join(dir, file), 'utf8').trim();
  const info = JSON.parse(read('plan.json'));
  assert(Object.hasOwn(networks, info.network));
  const network = networks[info.network];
  const dest = btc.address.toOutputScript(info.address, network);
  const psbt = btc.Psbt.fromBase64(read('wallet.psbt'), { network });
  const first = btc.Transaction.fromBuffer(psbt.data.globalMap.unsignedTx.toBuffer());
  assert.equal(first.getId(), info.walletTxid, 'plan does not match PSBT');
  assert.equal(first.ins.length, 1);
  const prev = btc.Transaction.fromBuffer(psbt.data.inputs[0].nonWitnessUtxo);
  assert.equal(prev.getId(), info.txid);
  const input = prev.outs[info.vout];
  assert.equal(hex(input.script), hex(dest));
  assert.equal(input.value, BigInt(info.inputSats));
  assert.equal(hex(input.script), hex(psbt.data.inputs[0].witnessUtxo.script));
  assert.equal(input.value, psbt.data.inputs[0].witnessUtxo.value);
  assert.equal(first.ins[0].index, info.vout);
  assert.equal(hex(first.ins[0].hash), hex(prev.getHash()));
  assert.equal(first.ins[0].sequence, 0xffffffff);
  assert.equal(hex(first.outs[1].script), hex(dest));
  assert.equal(first.outs[1].value, BigInt(info.changeSats));
  assert.equal(first.outs[0].value, POSTAGE + BigInt(info.revealFeeSats));
  assert.equal(input.value - first.outs[1].value - POSTAGE, BigInt(info.totalFeeSats));
  assert.equal(info.totalFeeSats, info.walletFeeSats + info.revealFeeSats);
  assert(Number.isInteger(info.feeRate) && info.feeRate >= 1 && info.feeRate <= 200);
  const estimate = first.clone();
  estimate.setWitness(
    0,
    dest.length === 22 ? [Buffer.alloc(73), Buffer.alloc(33)] : [Buffer.alloc(65)],
  );
  assert.equal(info.walletFeeSats, estimate.virtualSize() * info.feeRate);
  if (info.action === 'deploy') {
    assert.equal(first.outs.length, 2);
    assert.deepEqual(info.cellpack, [1, 0, 0]);
    const { raw, packed } = artifact();
    assert.equal(info.wasmSha256, sha256(raw));
    const second = btc.Transaction.fromHex(read('reveal.hex'));
    assert.equal(second.getId(), info.revealTxid);
    assert.equal(second.ins.length, 1);
    assert.equal(second.outs.length, 2);
    assert.equal(hex(second.ins[0].hash), hex(first.getHash()));
    assert.equal(second.ins[0].index, 0);
    assert.equal(second.ins[0].script.length, 0);
    assert.equal(hex(second.outs[0].script), hex(dest));
    assert.equal(second.outs[0].value, POSTAGE);
    assert.equal(hex(second.outs[1].script), hex(runestone([1, 0, 0])));
    assert.equal(second.outs[1].value, 0n);
    assert.equal(info.revealFeeSats, second.virtualSize() * info.feeRate);
    assert.equal(second.ins[0].witness.length, 3);
    const [sig, leaf, control] = second.ins[0].witness;
    const key = control.slice(1);
    const tap = taproot(key, packed, network);
    assert.equal(hex(tap.output), hex(first.outs[0].script));
    assert.equal(hex(leaf), hex(tap.leaf), 'unexpected witness or WASM');
    assert.equal(hex(control), hex(tap.control));
    const digest = second.hashForWitnessV1(0, [tap.output], [first.outs[0].value], 0, tap.hash);
    assert(ecc.verifySchnorr(digest, key, sig), 'reveal signature failed');
  } else {
    assert.equal(info.action, 'mint');
    assert.equal(first.outs.length, 3);
    assert.equal(info.revealFeeSats, 0);
    assert.equal(hex(first.outs[0].script), hex(dest));
    assert.deepEqual(info.cellpack, [2, info.cellpack[1], 77]);
    assert.equal(hex(first.outs[2].script), hex(runestone(info.cellpack)));
    assert.equal(first.outs[2].value, 0n);
  }
  if (signed) {
    const tx = btc.Transaction.fromHex(signed.trim());
    assert.equal(tx.getId(), info.walletTxid, 'Wallet changed the transaction. Do not send.');
    assert(tx.hasWitnesses(), 'Missing wallet witness');
  }
  return info;
}
module.exports = { check };
if (require.main === module) {
  const [dir, file] = process.argv.slice(2);
  const info = check(dir, file ? fs.readFileSync(file, 'utf8') : undefined);
  console.log(info);
  console.log(
    'Package matches. Review network, funding outpoint, address and fees. Bitcoin Core must validate the wallet signature.',
  );
}
