// Synthetic funding transactions only. No wallet, Bitcoin node or chain access.
const fs = require('node:fs');
const assert = require('node:assert/strict');
const path = require('node:path');
const os = require('node:os');
const btc = require('bitcoinjs-lib');
const { prepare, savePlan, networks } = require('../tools/prepare.cjs');
const { check } = require('../tools/check.cjs');
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'token-plans-'));
try {
  function fixture(network, type, value = 25000n) {
    const t = new btc.Transaction();
    t.addInput(Buffer.alloc(32, 4), 0);
    const addr = btc.address.toBech32(
      Buffer.alloc(type ? 32 : 20, 1),
      type,
      networks[network].bech32,
    );
    t.addOutput(btc.address.toOutputScript(addr, networks[network]), value);
    return {
      action: 'deploy',
      address: addr,
      network,
      txid: t.getId(),
      vout: 0,
      fundingHex: t.toHex(),
      feeRate: 2,
    };
  }
  for (const network of Object.keys(networks)) {
    for (const version of [0, 1]) {
      const request = fixture(network, version);
      const plan = path.join(tmp, network + version);
      const { info, reveal } = savePlan(request, plan);
      assert.deepEqual(check(plan), info);
      assert.throws(() => savePlan(request, plan), /exist/);
      const bad = btc.Transaction.fromHex(reveal);
      bad.ins[0].witness[0][0] ^= 1;
      fs.writeFileSync(path.join(plan, 'reveal.hex'), bad.toHex());
      assert.throws(() => check(plan), /signature/);
      const id = '2:456789';
      const mint = savePlan({ ...request, action: 'mint', alkaneId: id }, plan + '-mint');
      assert.equal(mint.reveal, undefined);
      assert.deepEqual(check(plan + '-mint'), mint.info);
      assert.throws(() => check(plan + '-mint', reveal), /changed/);
    }
  }
  const base = fixture('mainnet', 0);
  for (const patch of [
    { vout: 4 },
    { feeRate: 0 },
    { feeRate: -1 },
    { feeRate: 201 },
    { network: 'regtest' },
    { txid: '00'.repeat(32) },
    { action: 'mint', alkaneId: '1:0' },
    { action: 'mint' },
  ]) {
    assert.throws(() => prepare({ ...base, ...patch }));
  }
  assert.throws(() => prepare(fixture('mainnet', 0, 1500n)), /too small/);
  console.log(
    'PASS  Offline PSBT checks for P2WPKH and P2TR. Invalid requests and changed transactions rejected.',
  );
} finally {
  fs.rmSync(tmp, { recursive: true, force: true });
}
