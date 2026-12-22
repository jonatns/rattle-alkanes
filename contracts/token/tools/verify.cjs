// Resolve the reveal through the actual CREATE trace and compare the indexed bytes.
const fs = require('node:fs');
const path = require('node:path');
const assert = require('node:assert/strict');
const { artifact, sha256 } = require('./prepare.cjs');
const { varints } = require('../../shared/protocol.cjs');
const pb = require('protobufjs').loadSync(path.join(__dirname, '../../shared/fixtures/alkanes.proto'));
const type = (n) => pb.lookupType('alkanes.' + n);
const u128 = (n) => (BigInt(n.hi.toString()) << 64n) + BigInt(n.lo.toString());
async function verify(info, view) {
  const { raw } = artifact();
  assert.equal(info.action, 'deploy');
  assert.equal(info.wasmSha256, sha256(raw));
  // The single protostone is at the virtual outpoint nOutputs+1.
  const req = type('Outpoint')
    .encode({ txid: Buffer.from(info.revealTxid, 'hex').reverse(), vout: 3 })
    .finish();
  const trace = type('AlkanesTrace').decode(await view('trace', req));
  const creations = trace.events.filter((e) => e.createAlkane);
  assert.equal(creations.length, 1, 'missing CREATE, check indexer sync and network');
  const exit = trace.events.at(-1)?.exitContext;
  assert(exit && exit.status === 0, 'unsuccessful deployment');
  const id = creations[0].createAlkane.newAlkane;
  const block = u128(id.block),
    tx = u128(id.tx);
  assert.equal(block, 2n);
  const code = await view('getbytecode', type('BytecodeRequest').encode({ id }).finish());
  assert(Buffer.from(code).equals(raw), 'deployed WASM does not match local build');
  async function read(op) {
    const req = type('MessageContextParcel')
      .encode({ calldata: varints([block, tx, op]) })
      .finish();
    const response = type('SimulateResponse').decode(await view('simulate', req));
    assert(!response.error && response.execution, response.error || 'no response');
    return Buffer.from(response.execution.data);
  }
  const supply = await read(101);
  assert.equal(supply.length, 16);
  const units = (supply.readBigUInt64LE(8) << 64n) + supply.readBigUInt64LE();
  assert(units <= 2100000000000000n && units % 100000000000n === 0n);
  return {
    network: info.network,
    id: block + ':' + tx,
    name: (await read(99)).toString(),
    symbol: (await read(100)).toString(),
    supplyTokens: Number(units / 100000000n),
    wasmSha256: sha256(code),
  };
}
module.exports = { verify };
if (require.main === module) {
  const url = process.env.ALKANES_RPC;
  if (!url) throw Error('Set ALKANES_RPC to your network-specific Metashrew JSON-RPC endpoint.');
  const info = JSON.parse(fs.readFileSync(path.join(process.argv[2], 'plan.json')));
  const view = async (name, bytes) => {
    const params = [name, '0x' + Buffer.from(bytes).toString('hex'), 'latest'];
    const res = await fetch(url, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'metashrew_view', params }),
      signal: AbortSignal.timeout(30000),
    });
    assert(res.ok, 'indexer HTTP ' + res.status);
    const json = await res.json();
    assert(!json.error, json.error?.message);
    assert.equal(typeof json.result, 'string');
    assert(/^(0x)?([a-fA-F0-9]{2})*$/.test(json.result), 'expected hex result from metashrew_view');
    return Buffer.from(json.result.replace(/^0x/, ''), 'hex');
  };
  verify(info, view)
    .then(console.log)
    .catch((err) => {
      console.error(err.message);
      process.exitCode = 1;
    });
}
