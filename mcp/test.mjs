import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { createInterface } from 'node:readline';
import { createServer } from 'node:http';
import { once } from 'node:events';
import { fileURLToPath } from 'node:url';
import { handleMcp } from './server.mjs';
import { hex, word } from './host.mjs';

const token = 'token', pool = 'amm';
const wasm = readFileSync(new URL('../contracts/amm/dist/amm.wasm', import.meta.url));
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
  assert.deepEqual(resources.map(r => r.uri), ['rattle://contracts/token', 'rattle://contracts/amm']);
  const resource = await rpc('resources/read', { uri: resources[0].uri });
  const resourceDoc = JSON.parse(resource.contents[0].text);
  assert.match(resourceDoc.source, /next_supply/);
  assert(resourceDoc.proof_smt2 && resourceDoc.lib_antt === undefined);
  const { contracts } = await tool('list_contracts');
  const tok = contracts.find(c => c.id === token);
  const amm = contracts.find(c => c.id === pool);
  assert.equal(tok.name, 'Capped Token');
  assert.equal(tok.abi.contract, 'Token');
  assert.equal(tok.wasm_path, 'contracts/token/dist/token.wasm');
  assert.equal(tok.source_path, 'contracts/token/src/main.rt');
  assert.equal(tok.proof_path, 'contracts/token/dist/proof.smt2');
  assert.equal(amm.name, 'Constant-Product AMM');
  assert.equal(amm.abi.contract, 'Amm');
  assert.equal(amm.wasm_path, 'contracts/amm/dist/amm.wasm');
  assert.equal(amm.source_path, 'contracts/amm/src/main.rt');
  assert.equal(amm.proof_path, 'contracts/amm/dist/proof.smt2');
  assert.equal(amm.raw_bytes, wasm.length);
  for (const c of [tok, amm]) {
    assert.equal(c.estimated_deploy_sats_at_2_sat_vb, 2 * (c.overhead_vbytes + Math.ceil(c.gzip_bytes / 4)));
    assert(c.verification.compiler_proof && c.verification.independent_math);
    assert(!/WAT|adapter/i.test(JSON.stringify(c.verification)));
  }
  const read = await tool('read_contract', { contract: pool });
  assert(read.source && read.abi && read.proof_smt2 && read.smt2 && read.limbs_smt2);
  assert.equal(read.lib_antt, undefined);
  const readToken = await tool('read_contract', { contract: token });
  assert(readToken.source && readToken.abi && readToken.proof_smt2 && readToken.smt2);
  assert.equal(readToken.lib_antt, undefined);

  const proof = await tool('prove_math', { contract: pool });
  assert.equal(proof.kind, 'math');
  assert.equal(proof.passed, true);
  assert.deepEqual(proof.claims.map(c => c.verdict), [...Array(19).fill('unsat'), ...Array(3).fill('sat')]);
  const tokenMath = await tool('prove_math', { contract: token });
  assert.equal(tokenMath.kind, 'math');
  assert.equal(tokenMath.passed, true);
  assert.equal(tokenMath.claims.length, 3);
  for (const id of [token, pool]) {
    const compiledProof = await tool('prove_math', { contract: id, kind: 'compiler' });
    assert.equal(compiledProof.kind, 'compiler');
    assert.equal(compiledProof.passed, true);
    assert(compiledProof.claims.length > 0 && compiledProof.claims.every(c => c.verdict === 'unsat'));
  }
  const custom = await tool('prove_math', { smt2: '(echo "unsat")(check-sat)(assert false)(check-sat)' });
  assert.deepEqual(custom.claims.map(c => c.verdict), ['sat', 'unsat']);
  for (const smt2 of ['(include "file")(check-sat)', '(set-option :output-channel "x")(check-sat)', ' '.repeat(65537)])
    assert.equal((await rpc('tools/call', { name: 'prove_math', arguments: { smt2 } })).isError, true);
  assert.equal((await rpc('tools/call', { name: 'prove_math', arguments: { smt2: '(check-sat)', kind: 'compiler' } })).isError, true);
  assert.equal((await rpc('tools/call', { name: 'prove_math', arguments: { contract: token, kind: 'invalid' } })).isError, true);

  for (const args of [
    { wasm_base64: Buffer.alloc(256 * 1024 + 1).toString('base64'), inputs: ['0'] },
    { contract: token, inputs: [String(1n << 128n)] },
    { contract: token, inputs: ['0'], storage: { '/supply': 'xyz' } },
  ]) assert.equal((await rpc('tools/call', { name: 'simulate_alkane', arguments: args })).isError, true);

  const simulate = (contract, inputs, storage, incoming_alkanes) =>
    tool('simulate_alkane', { contract, inputs, storage, incoming_alkanes });
  const initToken = await simulate(token, ['0']);
  const mint = await simulate(token, ['77'], initToken.storage);
  assert(mint.ok);
  assert.deepEqual(mint.outgoing_alkanes, [asset('1', '100000000000')]);
  assert.equal(mint.storage['/supply'], '00e87648170000000000000000000000');
  const capped = { '/supply': hex(word('2100000000000000')) };
  const capReject = await simulate(token, ['77'], capped);
  assert(capReject.aborted && !capReject.ok);
  assert.equal(capReject.error_message, 'supply cap reached');
  assert.deepEqual(capReject.storage, capped);

  const seed = await simulate(pool, ['0', '0'], {}, [asset('1', '20000000'), asset('2', '40000000')]);
  assert(seed.ok, seed.error_message);
  assert.equal(seed.storage_writes['/pool'].length, 224);
  assert.deepEqual(seed.outgoing_alkanes, [asset('3', '28283271')]);
  const incoming = [asset('1', '1000000')];
  const rejected = await simulate(pool, ['1', '1899319', '0'], seed.storage, incoming);
  assert(rejected.aborted && !rejected.ok);
  assert.equal(rejected.error_message, 'slippage');
  assert.deepEqual(rejected.storage, seed.storage);
  assert.deepEqual(rejected.storage_writes, {});
  const swap = await simulate(pool, ['1', '1899318', '0'], seed.storage, incoming);
  assert.deepEqual(swap.outgoing_alkanes, [asset('2', '1899318')]);
  const reverse = await tool('simulate_alkane', { wasm_base64: wasm.toString('base64'), inputs: ['1', '1', '0'],
    incoming_alkanes: [asset('2', '2000000')], storage: swap.storage });
  assert.deepEqual(reverse.outgoing_alkanes, [asset('1', '1044377')]);

  const added = await simulate(pool, ['4', '1', '0'], seed.storage, [asset('1', '10000000'), asset('2', '20000000')]);
  assert(added.ok, added.error_message);
  assert.deepEqual(added.outgoing_alkanes, [asset('3', '14142135')]);
  const removed = await simulate(pool, ['5', '1', '1', '0'], added.storage, [asset('3', '1000000')]);
  assert(removed.ok, removed.error_message);
  assert.deepEqual(removed.outgoing_alkanes, [asset('1', '707106'), asset('2', '1414213')]);

  // 128-bit amounts (> 2^64, < 2^112).
  const wideSeed = await simulate(pool, ['0', '0'], {}, [
    asset('1', '100000000000000000000'),
    asset('2', '400000000000000000000'),
  ]);
  assert(wideSeed.ok, wideSeed.error_message);
  assert.deepEqual(wideSeed.outgoing_alkanes, [asset('3', '199999999999999999000')]);
  const wideSwap = await simulate(pool, ['1', '36264435755205965263', '0'], wideSeed.storage, [
    asset('1', '10000000000000000000'),
  ]);
  assert(wideSwap.ok, wideSwap.error_message);
  assert.deepEqual(wideSwap.outgoing_alkanes, [asset('2', '36264435755205965263')]);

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
