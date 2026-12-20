import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { fileURLToPath } from 'node:url';
import { createHash } from 'node:crypto';
import { createHost, hex, u128, unhex, word } from '../mcp/host.mjs';
import { auditStatus, breakInvariant, decodePool, deployEstimate, models, starters } from './guides.mjs';

const server = spawn(process.execPath, [fileURLToPath(new URL('serve.mjs', import.meta.url)), '--port', '0'],
  { stdio: ['ignore', 'ignore', 'pipe'] });
const stopped = once(server, 'exit');
try {
  const [line] = await once(server.stderr, 'data');
  const origin = line.toString().match(/http:\/\/127\.0\.0\.1:\d+/)?.[0];
  assert(origin, line.toString());
  const get = async path => {
    const response = await fetch(origin + path);
    assert.equal(response.status, 200, path);
    return response;
  };
  const post = async (path, payload, expected = 200) => {
    const response = await fetch(origin + path, {
      method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(payload),
    });
    const body = await response.json();
    assert.equal(response.status, expected, JSON.stringify(body).slice(0, 400));
    return body;
  };
  const index = await get('/');
  const csp = index.headers.get('content-security-policy');
  assert.match(csp, /^default-src 'self'; script-src 'self' 'wasm-unsafe-eval';/);
  assert(!csp.includes("'unsafe-inline'") && !csp.includes("'unsafe-eval'"));
  const html = await index.text();
  for (const id of ['explore', 'playground', 'compile', 'verify', 'mcp']) assert(html.includes('id="' + id + '"'));
  const ids = [...html.matchAll(/\bid="([^"]+)"/g)].map(m => m[1]);
  assert.equal(ids.length, new Set(ids).size, 'Duplicate DOM IDs');
  for (const id of ['readiness', 'runModels', 'modelSummary', 'estimateBuild', 'rate', 'rattleCost', 'rustCost', 'compileTemplate', 'templateDescription',
    'rtEditor', 'breakInvariant', 'resetTemplate', 'compileSize', 'compileWitness', 'compileCost', 'compileHash',
    'compileAudit', 'compileClaimCount', 'compiledPool', 'assetA', 'assetB', 'compiledReserveA', 'compiledReserveB',
    'compiledProduct', 'returnHex', 'compileCli', 'proofGuide', 'refHash', 'hostedUrl', 'raInstall']) assert(ids.includes(id), id);
  for (const phrase of ['Write .rt invariants', 'Prove math with Z3', 'Verify byte-for-byte', 'Mainnet Readiness Gates',
    'Not ready for mainnet', '512 pages', 'Independent third-party audit', 'Signet and indexer pin verification', 'Hardware-wallet PSBT',
    'Break Invariant (Test Z3)', 'Reset Template', 'Negative controls', 'https://rattle-alkanes.vercel.app/mcp',
    'cargo install --locked --path crates/rattle-alkanes-cli\nra mcp']) assert(html.includes(phrase), phrase);
  for (const id of ['compileCli', 'compileHash', 'returnHex', 'hostedUrl', 'claude', 'codex', 'raInstall', 'localClaude', 'localCodex'])
    assert(html.includes('data-copy="' + id + '"'), id);
  for (const file of ['app.js', 'guides.mjs', 'host.mjs', 'styles.css', 'compiler/rattle_alkanes_wasm.js']) assert((await (await get('/' + file)).text()).length > 500);
  const app = await (await get('/app.js')).text();
  for (const [, id] of app.matchAll(/\$\('([^']+)'\)/g)) assert(ids.includes(id), 'Missing element #' + id);
  for (const phrase of ['Z3 Proved', 'WASM Tested', 'Regtest Replayed', 'Regtest Pending', 'Outside Proof Scope',
    'ra new my-', 'ra build && ra prove && ra test']) assert(app.includes(phrase), phrase);
  console.log('PASS  Strict CSP, DOM bindings, readiness and proof labels, studio controls and copyable setup');
  const compilerWasm = await get('/compiler/rattle_alkanes_wasm_bg.wasm');
  assert.equal(compilerWasm.headers.get('content-type'), 'application/wasm');
  const compilerWasmBytes = Buffer.from(await compilerWasm.arrayBuffer());
  assert(WebAssembly.validate(compilerWasmBytes));
  // Exercise the wasm-bindgen browser compiler directly inside Node!
  const compilerMod = await import(new URL('./compiler/rattle_alkanes_wasm.js', import.meta.url));
  compilerMod.initSync({ module: compilerWasmBytes });
  const templates = JSON.parse(compilerMod.list_templates());
  assert.equal(templates.length, 3);
  assert.deepEqual(templates.map(t => t.title), ['Verified Counter', 'Aspane 21M Token', 'Constant-Product AMM']);
  assert.equal(auditStatus(undefined).label, 'No report');
  assert.equal(auditStatus({}).tone, '');
  assert.equal(auditStatus({ passed: true }).tone, 'proved');
  assert.equal(auditStatus({ passed: false }).tone, 'bad');
  for (const { id, source } of templates) {
    assert(starters[id].description.length > 30);
    const compile = text => JSON.parse(compilerMod.compile_rattle(text));
    const original = compile(source);
    const bytes = Buffer.from(original.wasm_base64, 'base64');
    assert.equal(original.wasm_size, bytes.length);
    assert.equal(createHash('sha256').update(bytes).digest('hex'), original.sha256);
    if (original.audit) assert.equal(auditStatus(original.audit).tone, 'proved');
    const estimate = await deployEstimate(bytes);
    assert.equal(estimate.witness, Math.ceil(estimate.size / 4));
    assert.equal(estimate.sats, (150 + estimate.witness) * 2);
    const clean = await post('/api/prove', { smt2: original.smt2 });
    assert.equal(clean.claims.length, original.obligations.length);
    assert(clean.claims.every(c => c.verdict === 'unsat'), id);
    const mutation = breakInvariant(source, id);
    assert(mutation.line > 1);
    assert.equal(breakInvariant(mutation.source, id), null);
    const broken = compile(mutation.source);
    assert(broken.ok && broken.sha256 !== original.sha256, id);
    const proof = await post('/api/prove', { smt2: broken.smt2 });
    assert(proof.claims.some(c => c.verdict === 'sat'), id + ' mutation must produce a counterexample');
    assert.equal(compile(source).wasm_base64, original.wasm_base64, 'Reset must reproduce ' + id);
  }
  console.log('PASS  All starters reproduce, prove unsat and produce real sat counterexamples after edits');
  const compiledAmm = JSON.parse(compilerMod.compile_rattle(templates.find(t => t.id === 'amm').source));
  assert(compiledAmm.ok && compiledAmm.wasm_size > 0 && compiledAmm.obligations.length >= 6);
  const compiledProof = await post('/api/prove', { smt2: compiledAmm.smt2 });
  assert(compiledProof.claims.every(c => c.verdict === 'unsat'));
  const liveVm = createHost(Buffer.from(compiledAmm.wasm_base64, 'base64'), ['2', '3']);
  const liveSeed = liveVm.execute({ inputs: ['0'], incoming_alkanes: [{ block: '2', tx: '1', value: '20000000' }, { block: '2', tx: '2', value: '40000000' }] });
  assert(liveSeed.ok, liveSeed.error_message);
  const liveQuote = liveVm.execute({ inputs: ['3', '0', '1000000'], storage: liveSeed.storage });
  assert.equal(liveQuote.return_data_hex, hex(word('1899318')));
  const state = liveVm.execute({ inputs: ['2'], storage: liveSeed.storage });
  assert.equal(state.return_data_hex, liveSeed.storage['/pool']);
  assert.deepEqual(decodePool(unhex(state.return_data_hex), u128), {
    assetA: '2:1', reserveA: 20000000n, assetB: '2:2', reserveB: 40000000n, product: 800000000000000n,
  });
  assert.equal(decodePool(unhex(liveQuote.return_data_hex), u128), null);
  console.log('PASS  Browser WASM compiler compiles AMM .rt -> Alkanes .wasm, Z3 proves all claims unsat, live host executes');
  assert.equal((await fetch(origin + '/server.mjs')).status, 404);
  const catalog = await (await get('/api/contracts')).json();
  for (const c of catalog) assert.equal(models[c.id].claims.length, c.smt2.match(/\(check-sat\)/g).length, c.id);
  const contract = 'constant-product-amm', token = 'aspane-token';
  const pool = catalog.find(c => c.id === contract);
  assert(pool.source && pool.abi && pool.logs['proof.log'] && pool.smt2);
  const response = await get('/api/wasm/' + contract);
  assert.equal(response.headers.get('content-type'), 'application/wasm');
  const bytes = Buffer.from(await response.arrayBuffer());
  assert.equal(createHash('sha256').update(bytes).digest('hex'), pool.sha256);
  assert(WebAssembly.validate(bytes));
  const builtIn = await post('/api/prove', { contract });
  assert(builtIn.passed);
  assert.deepEqual(builtIn.claims.map(c => c.verdict), [...Array(8).fill('unsat'), 'sat']);
  const custom = await post('/api/prove', { smt2: '(declare-const n Int)(assert (< n n))(check-sat)' });
  assert.equal(custom.claims[0].verdict, 'unsat');
  await post('/api/prove', { smt2: '(include "local")(check-sat)' }, 400);
  const exact = await post('/api/verify', { reference: contract, target_hex: bytes.toString('hex') });
  assert(exact.match && exact.sha256_match && exact.abi_match);
  assert.deepEqual(exact.target.abi, pool.abi);
  const changed = Buffer.from(bytes);
  changed[changed.length - 1] ^= 1;
  const mismatch = await post('/api/verify', { reference: contract, target_base64: changed.toString('base64') });
  assert(!mismatch.match && !mismatch.sha256_match);
  assert.equal(mismatch.first_diff_offset, bytes.length - 1);
  await post('/api/verify', { reference: contract, target_hex: '00f' }, 400);
  console.log('PASS  Static app, catalog, WASM download, Z3, byte verification and rejection');

  const rpc = async (id, method, params = {}) => (await post('/mcp', { jsonrpc: '2.0', id, method, params })).result;
  assert.equal((await rpc(1, 'initialize')).serverInfo.name, 'rattle-alkanes');
  assert.equal((await rpc(2, 'tools/list')).tools.length, 5);
  const init = await rpc(3, 'tools/call', { name: 'simulate_alkane', arguments: { contract: token, inputs: ['0'] } });
  assert.equal(init.structuredContent.storage['/supply'], '00'.repeat(16));
  console.log('PASS  Mounted MCP initialize, tools/list and simulate_alkane');

  for (const c of catalog) {
    const buffer = await (await get('/api/wasm/' + c.id)).arrayBuffer();
    const vm = createHost(buffer, (c.regtest_id || '2:3').split(':'));
    assert.deepEqual(vm.meta(), c.abi);
    if (c.id === token) {
      const { storage } = vm.execute({ inputs: ['0'] });
      const mint = vm.execute({ inputs: ['77'], storage });
      assert.equal(mint.outgoing_alkanes[0].value, '100000000000');
      const capped = { '/supply': hex(word('2100000000000000')) };
      const rejected = vm.execute({ inputs: ['77'], storage: capped });
      assert.equal(rejected.error_message, 'cap reached');
      assert.deepEqual(rejected.storage, capped);
    } else {
      const asset = (tx, value) => ({ block: '2', tx, value });
      const seed = vm.execute({ inputs: ['0'], incoming_alkanes: [asset('1', '20000000'), asset('2', '40000000')] });
      assert(seed.ok, seed.error_message);
      const quote = vm.execute({ inputs: ['3', '0', '1000000'], storage: seed.storage });
      assert.equal(quote.return_data_hex, hex(word('1899318')));
      const swap = (min, ...deadline) => vm.execute({ inputs: ['1', min, ...deadline], storage: seed.storage,
        incoming_alkanes: [asset('1', '1000000')] });
      const extra = c.id === 'amm-v2' ? ['0'] : [];
      if (c.id === 'amm-v2') assert.equal(swap('1', '879999').error_message, 'expired');
      assert.equal(swap('1899319', ...extra).error_message, 'slippage');
      assert.equal(swap('1899318', ...extra).outgoing_alkanes[0].value, '1899318');
    }
    console.log('PASS  Shared browser WASM host with ' + c.id);
  }
} finally {
  server.kill('SIGTERM');
  await stopped;
}
