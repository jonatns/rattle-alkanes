import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { createInterface } from 'node:readline';
import { createServer } from 'node:http';
import { once } from 'node:events';
import { fileURLToPath } from 'node:url';
import { handleMcp } from './server.mjs';

const token = 'aspane-token', pool = 'constant-product-amm';
const wasm = readFileSync(new URL('../amm/dist/amm.wasm', import.meta.url));
const asset = (tx, value) => ({ block: '2', tx, value });
async function exercise(send) {
  let id = 0;
  async function rpc(method, params = {}) {
    const request = { jsonrpc: '2.0', method, params, id: ++id };
    const response = await send(request);
    assert.equal(response.jsonrpc, '2.0');
    assert.equal(response.id, id);
    assert(!response.error, JSON.stringify(response.error));
    return response.result;
  }
  async function tool(name, args = {}) {
    const result = await rpc('tools/call', { name, arguments: args });
    assert(!result.isError, result.content[0].text);
    assert.deepEqual(result.structuredContent, JSON.parse(result.content[0].text));
    return result.structuredContent;
  }
  const init = await rpc('initialize', { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'test', version: '1' } });
  assert.equal(init.protocolVersion, '2025-06-18');
  await send({ jsonrpc: '2.0', method: 'notifications/initialized' });
  assert.deepEqual((await rpc('tools/list')).tools.map(t => t.name),
    ['list_contracts', 'read_contract', 'prove_math', 'simulate_alkane', 'verify_bytecode']);
  const { resources } = await rpc('resources/list');
  const resource = await rpc('resources/read', { uri: resources[0].uri });
  assert.match(JSON.parse(resource.contents[0].text).source, /next_supply/);
  const { contracts } = await tool('list_contracts');
  const amm = contracts.find(c => c.id === pool);
  assert.equal(amm.raw_bytes, wasm.length);
  assert.equal(amm.estimated_deploy_sats_at_2_sat_vb, 1402);
  assert.match(amm.verification.wasm, /quote arithmetic only/);
  assert.equal(contracts.find(c => c.id === token).estimated_deploy_sats_at_2_sat_vb, 1074);
  const read = await tool('read_contract', { contract: pool });
  assert(read.source && read.abi && read.lib_antt && read.logs['proof.log'] && read.smt2);
  const proof = await tool('prove_math', { contract: pool });
  assert.equal(proof.passed, true);
  assert.deepEqual(proof.claims.map(c => c.verdict), [...Array(8).fill('unsat'), 'sat']);
  assert.equal((await tool('prove_math', { contract: token })).claims.length, 3);
  const custom = await tool('prove_math', { smt2: '(echo "unsat")(check-sat)(assert false)(check-sat)' });
  assert.deepEqual(custom.claims.map(c => c.verdict), ['sat', 'unsat']);
  for (const smt2 of ['(include "file")(check-sat)', '(set-option :output-channel "x")(check-sat)', ' '.repeat(65537)])
    assert.equal((await rpc('tools/call', { name: 'prove_math', arguments: { smt2 } })).isError, true);

  for (const args of [
    { wasm_base64: Buffer.alloc(256 * 1024 + 1).toString('base64'), inputs: ['0'] },
    { contract: token, inputs: [String(1n << 128n)] },
    { contract: token, inputs: ['0'], storage: { '/supply': 'xyz' } },
  ]) assert.equal((await rpc('tools/call', { name: 'simulate_alkane', arguments: args })).isError, true);

  if (contracts.some(c => c.id === 'amm-v2')) {
    const v2 = await tool('prove_math', { contract: 'amm-v2' });
    assert(v2.passed && v2.claims.some(c => c.verdict === 'sat'));
    const info = await tool('read_contract', { contract: 'amm-v2' });
    assert(info.wat && info.smt2 && info.limbs_smt2);
  }
  const simulate = (contract, inputs, storage, incoming_alkanes) =>
    tool('simulate_alkane', { contract, inputs, storage, incoming_alkanes });
  const initToken = await simulate(token, ['0']);
  const mint = await simulate(token, ['77'], initToken.storage);
  assert(mint.ok);
  assert.deepEqual(mint.outgoing_alkanes, [asset('1', '100000000000')]);
  assert.equal(mint.storage['/supply'], '00e87648170000000000000000000000');
  const seed = await simulate(pool, ['0'], {}, [asset('1', '20000000'), asset('2', '40000000')]);
  assert(seed.ok);
  assert.equal(seed.storage_writes['/pool'].length, 192);
  const incoming = [asset('1', '1000000')];
  const rejected = await simulate(pool, ['1', '1899319'], seed.storage, incoming);
  assert(rejected.aborted && !rejected.ok);
  assert.equal(rejected.error_message, 'slippage');
  assert.deepEqual(rejected.storage, seed.storage);
  assert.deepEqual(rejected.storage_writes, {});
  const swap = await simulate(pool, ['1', '1899318'], seed.storage, incoming);
  assert.deepEqual(swap.outgoing_alkanes, [asset('2', '1899318')]);
  const reverse = await tool('simulate_alkane', { wasm_base64: wasm.toString('base64'), inputs: ['1', '1'],
    incoming_alkanes: [asset('2', '2000000')], storage: swap.storage });
  assert.deepEqual(reverse.outgoing_alkanes, [asset('1', '1044377')]);
  const exact = await tool('verify_bytecode', { reference: pool, target_base64: wasm.toString('base64') });
  assert(exact.match && exact.sha256_match && exact.abi_match);
  assert.deepEqual(exact.target.abi, amm.abi);
  assert.equal(exact.first_diff_offset, null);
  const tamper = Buffer.from(wasm);
  tamper[1] ^= 1;
  const diff = await tool('verify_bytecode', { reference: pool, target_hex: tamper.toString('hex') });
  assert(!diff.match && !diff.sha256_match && diff.target.meta_error);
  assert.equal(diff.first_diff_offset, 1);
  assert((await tool('verify_bytecode', { reference_base64: wasm.toString('base64'), target_path: amm.wasm_path })).match);
}

const child = spawn(process.execPath, [fileURLToPath(new URL('./server.mjs', import.meta.url))],
  { stdio: ['pipe', 'pipe', 'inherit'] });
const exited = once(child, 'exit');
const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]();
try {
  await exercise(async message => {
    child.stdin.write(JSON.stringify(message) + '\n');
    if (message.id) return JSON.parse((await lines.next()).value);
  });
  console.log('PASS  MCP stdio lifecycle, resources, all tools, real WASM and Z3');
} finally {
  child.stdin.end();
  assert.equal((await exited)[0], 0);
}

const server = createServer(handleMcp).listen(0, '127.0.0.1');
await once(server, 'listening');
const url = 'http://127.0.0.1:' + server.address().port + '/mcp';
try {
  await exercise(async message => {
    const response = await fetch(url, { method: 'POST', body: JSON.stringify(message),
      headers: { 'Content-Type': 'application/json', Accept: 'application/json, text/event-stream' } });
    assert.equal(response.status, message.id ? 200 : 202);
    if (message.id) return response.json();
  });
  assert.equal((await fetch(url)).status, 405);
  assert.equal((await fetch(url, { headers: { origin: 'https://example.org' } })).status, 403);
  console.log('PASS  MCP Streamable HTTP lifecycle, resources, all tools, real WASM and Z3');
} finally {
  await new Promise(resolve => server.close(resolve));
}
