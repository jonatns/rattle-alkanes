import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { createHash } from 'node:crypto';
import { createHost, hex, u128, unhex, word } from '../mcp/host.mjs';
import { auditStatus, breakInvariant, decodePool, deployEstimate, models, proofDescriptions, proofSummary, starters } from './guides.mjs';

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
  for (const id of ['home', 'playground', 'compile', 'verify', 'mcp']) assert(html.includes('id="' + id + '"'));
  const ids = [...html.matchAll(/\bid="([^"]+)"/g)].map(m => m[1]);
  assert.equal(ids.length, new Set(ids).size, 'Duplicate DOM IDs');
  for (const phrase of ['Not ready for mainnet', 'Test assets only', 'Unaudited', 'https://rattle-alkanes.vercel.app/mcp',
    'https://github.com/jonatns/rattle-alkanes#readme', 'cargo install --locked --git https://github.com/jonatns/rattle-alkanes rattle-alkanes-cli',
    'claude mcp add --transport stdio rattle-local -- ra mcp']) assert(html.includes(phrase), phrase);
  for (const [, id] of html.matchAll(/data-(?:copy|pane)="([^"]+)"/g)) assert(ids.includes(id), 'Missing element #' + id);
  for (const file of ['app.js', 'guides.mjs', 'host.mjs', 'styles.css', 'compiler/rattle_alkanes_wasm.js']) assert((await (await get('/' + file)).text()).length > 500);
  for (const image of ['favicon', 'horizon'])
    assert.equal((await get('/' + image + '.svg')).headers.get('content-type'), 'image/svg+xml');
  for (const font of ['newsreader', 'instrument-sans'])
    assert.equal((await get('/fonts/' + font + '.woff2')).headers.get('content-type'), 'font/woff2');
  const app = await (await get('/app.js')).text();
  const guides = await (await get('/guides.mjs')).text();
  for (const [, id] of app.matchAll(/\$\('([^']+)'\)/g)) assert(ids.includes(id), 'Missing element #' + id);
  for (const [label, text] of [['index.html', html], ['app.js', app], ['guides.mjs', guides]]) {
    assert(!/\b(aspane|rt21|lib\.antt|amm\.wat)\b/i.test(text), 'Legacy branding or file reference in ' + label);
  }
  console.log('PASS  Strict CSP, DOM bindings, generic branding, mainnet warning and copyable setup');
  const compilerWasm = await get('/compiler/rattle_alkanes_wasm_bg.wasm');
  assert.equal(compilerWasm.headers.get('content-type'), 'application/wasm');
  const compilerWasmBytes = Buffer.from(await compilerWasm.arrayBuffer());
  assert(WebAssembly.validate(compilerWasmBytes));
  // Exercise the wasm-bindgen browser compiler directly inside Node!
  const compilerMod = await import(new URL('./compiler/rattle_alkanes_wasm.js', import.meta.url));
  compilerMod.initSync({ module: compilerWasmBytes });
  const templates = JSON.parse(compilerMod.list_templates());
  assert.equal(templates.length, 3);
  assert.deepEqual(templates.map(t => t.title), ['Verified Counter', 'Capped Token', 'Constant-Product AMM']);
  assert.equal(starters.amm.rules, undefined, 'AMM should use compiler-provided obligation descriptions');
  assert.equal(auditStatus(undefined).label, 'No report');
  assert.equal(auditStatus({}).tone, '');
  assert.equal(auditStatus({ passed: true }).tone, 'proved');
  assert.equal(auditStatus({ passed: false }).tone, 'bad');
  assert.throws(() => proofSummary([], 0), /Incomplete/);
  assert.throws(() => proofSummary([{ verdict: 'unsat' }], 2), /Incomplete/);
  assert.equal(proofSummary([{ verdict: 'unsat' }, { verdict: 'unknown' }], 2).state, 'unknown');
  assert.equal(proofSummary([{ verdict: 'sat' }, { verdict: 'unknown' }], 2).text, '1 check failed');
  assert.equal(decodePool(new Uint8Array(96), u128), null);
  assert.deepEqual(proofDescriptions('; --- foo.ensures.1: Example description ---\n(check-sat)\n'), {
    'foo.ensures.1': 'Example description',
  });
  const compiledById = new Map();
  const compile = text => JSON.parse(compilerMod.compile_rattle(text));
  for (const { id, source } of templates) {
    assert(starters[id].description.length > 30);
    const original = compile(source);
    assert(original.ok, id + ': ' + JSON.stringify(original.error));
    compiledById.set(id, original);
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
    const summary = proofSummary(clean.claims, original.obligations.length);
    assert.equal(summary.state, 'passed');
    if (id === 'token') assert(html.includes('>' + summary.text + '<'), 'Home check count is out of date');
    const mutation = breakInvariant(source, id);
    assert(mutation && mutation.line > 1, id + ' mutation must match');
    if (id === 'amm') {
      assert(mutation.source.includes('const FEE_FACTOR: u64 = 997;'), 'AMM mutation must keep const FEE_FACTOR');
      assert(/pool::swap\s*\([^)]*998/.test(mutation.source), 'AMM mutation must replace FEE_FACTOR with 998 inside pool::swap');
    }
    assert.equal(breakInvariant(mutation.source, id), null);
    const broken = compile(mutation.source);
    assert(broken.ok && broken.sha256 !== original.sha256, id);
    const proof = await post('/api/prove', { smt2: broken.smt2 });
    assert(proof.claims.some(c => c.verdict === 'sat'), id + ' mutation must produce a counterexample');
    assert.equal(proofSummary(proof.claims, broken.obligations.length).state, 'failed');
    assert.equal(compile(source).wasm_base64, original.wasm_base64, 'Reset must reproduce ' + id);
  }
  console.log('PASS  All starters reproduce, prove unsat and produce real sat counterexamples after edits');
  const flat = text => text.replace(/\s+/g, ' ').trim();
  const example = (path, start) => {
    const doc = readFileSync(new URL(path, import.meta.url), 'utf8');
    const blocks = [...doc.matchAll(/```rust\r?\n([^]*?)\r?\n```/g)];
    const block = blocks.find(([, text]) => text.startsWith(start));
    assert(block, 'Missing ' + start + ' in ' + path);
    return block[1];
  };
  const counter = templates.find(t => t.id === 'counter').source;
  assert(flat(counter).includes(flat(example('../README.md', 'fn next_count'))));
  assert.equal(compiledById.get('counter').obligations.length, 10);

  const meter = compile(example('../docs/LANGUAGE.md', 'alkane Meter'));
  assert(meter.ok, JSON.stringify(meter.error));
  const meterProof = await post('/api/prove', { smt2: meter.smt2 });
  assert.equal(meterProof.claims.length, 8);
  assert(meterProof.claims.every(c => c.verdict === 'unsat'));
  const meterVm = createHost(Buffer.from(meter.wasm_base64, 'base64'), ['2', '3']);
  let storage = {};
  for (const [inputs, expected] of [
    [['2'], 0n], [['1', '70'], 70n], [['1', '31'], 'over limit'], [['2'], 70n], [['1', '30'], 100n],
  ]) {
    const result = meterVm.execute({ inputs, storage });
    if (result.ok) assert.equal(u128(unhex(result.return_data_hex)), expected);
    else assert.equal(result.error_message, expected);
    storage = result.storage;
  }
  console.log('PASS  README matches the counter and the language guide proves, reverts and resumes at the stored value');

  // The home page demo shows part of a real starter. Keep it that way.
  const shown = html.match(/<pre id="demoSource"[^>]*>([^]*?)<\/pre>/)[1].replaceAll('&lt;', '<').replaceAll('&gt;', '>');
  const sample = templates.find(t => t.id === 'token').source;
  assert(flat(sample).includes(flat(shown)), 'Home example differs from the token starter');
  assert(flat(breakInvariant(sample, 'token').source).includes(flat(breakInvariant(shown, 'token').source)), 'Home bug differs from the starter bug');
  const mintAtCap = text => createHost(Buffer.from(JSON.parse(compilerMod.compile_rattle(text)).wasm_base64, 'base64'), ['2', '3'])
    .execute({ inputs: ['77'], storage: { '/supply': hex(word('2100000000000000')) } });
  const cappedMint = mintAtCap(sample);
  assert.equal(cappedMint.error_message, 'supply cap reached');
  const supply = u128(unhex(cappedMint.storage['/supply'])) / 100000000n;
  assert(html.includes('>Mint rejected<') && html.includes('>' + supply.toLocaleString('en-US') + '<'));
  assert.equal(mintAtCap(breakInvariant(sample, 'token').source).storage['/supply'], hex(word('2100100000000000')));
  console.log('PASS  Home demo matches the token starter, and its bug really mints past the cap');

  const compiledAmm = compiledById.get('amm');
  assert(compiledAmm.ok && compiledAmm.wasm_size > 0 && compiledAmm.obligations.length > 0);
  assert.equal(compiledAmm.abi.contract, 'Amm');
  assert.deepEqual(
    compiledAmm.abi.methods.map(m => [m.name, m.opcode, m.params.map(p => p.name)]),
    [
      ['initialize', 0, ['deadline']],
      ['swap', 1, ['min_out', 'deadline']],
      ['state', 2, []],
      ['quote', 3, ['dir', 'dx']],
      ['add_liquidity', 4, ['min_shares', 'deadline']],
      ['remove_liquidity', 5, ['min_a', 'min_b', 'deadline']],
    ],
  );
  const compiledProof = await post('/api/prove', { smt2: compiledAmm.smt2 });
  assert(compiledProof.claims.every(c => c.verdict === 'unsat'));
  const liveVm = createHost(Buffer.from(compiledAmm.wasm_base64, 'base64'), ['2', '3']);
  const liveSeed = liveVm.execute({
    inputs: ['0', '0'],
    incoming_alkanes: [{ block: '2', tx: '1', value: '20000000' }, { block: '2', tx: '2', value: '40000000' }],
  });
  assert(liveSeed.ok, liveSeed.error_message);
  assert.deepEqual(liveSeed.outgoing_alkanes, [{ block: '2', tx: '3', value: '28283271' }]);
  const liveQuote = liveVm.execute({ inputs: ['3', '0', '1000000'], storage: liveSeed.storage });
  assert.equal(liveQuote.return_data_hex, hex(word('1899318')));
  const state = liveVm.execute({ inputs: ['2'], storage: liveSeed.storage });
  assert.equal(state.return_data_hex, liveSeed.storage['/pool']);
  assert.equal(unhex(state.return_data_hex).length, 112);
  assert.deepEqual(decodePool(unhex(state.return_data_hex), u128), {
    assetA: '2:1', reserveA: 20000000n, assetB: '2:2', reserveB: 40000000n,
    lpSupply: 28284271n, product: 800000000000000n,
  });
  assert.equal(decodePool(unhex(liveQuote.return_data_hex), u128), null);
  const liveAdd = liveVm.execute({
    inputs: ['4', '1', '0'], storage: liveSeed.storage,
    incoming_alkanes: [{ block: '2', tx: '1', value: '10000000' }, { block: '2', tx: '2', value: '20000000' }],
  });
  assert(liveAdd.ok, liveAdd.error_message);
  assert.deepEqual(liveAdd.outgoing_alkanes, [{ block: '2', tx: '3', value: '14142135' }]);
  assert.deepEqual(decodePool(unhex(liveAdd.storage['/pool']), u128), {
    assetA: '2:1', reserveA: 30000000n, assetB: '2:2', reserveB: 60000000n,
    lpSupply: 42426406n, product: 1800000000000000n,
  });
  const liveRemove = liveVm.execute({
    inputs: ['5', '1', '1', '0'], storage: liveAdd.storage,
    incoming_alkanes: [{ block: '2', tx: '3', value: '1000000' }],
  });
  assert(liveRemove.ok, liveRemove.error_message);
  assert.deepEqual(liveRemove.outgoing_alkanes, [
    { block: '2', tx: '1', value: '707106' },
    { block: '2', tx: '2', value: '1414213' },
  ]);
  assert.equal(decodePool(unhex(liveRemove.storage['/pool']), u128).lpSupply, 41426406n);
  // 128-bit amounts (> 2^64, < 2^112).
  const wideSeed = liveVm.execute({
    inputs: ['0', '0'],
    incoming_alkanes: [
      { block: '2', tx: '1', value: '100000000000000000000' },
      { block: '2', tx: '2', value: '400000000000000000000' },
    ],
  });
  assert(wideSeed.ok, wideSeed.error_message);
  assert.deepEqual(decodePool(unhex(wideSeed.storage['/pool']), u128), {
    assetA: '2:1', reserveA: 100000000000000000000n,
    assetB: '2:2', reserveB: 400000000000000000000n,
    lpSupply: 200000000000000000000n,
    product: 40000000000000000000000000000000000000000n,
  });
  const wideQuote = liveVm.execute({ inputs: ['3', '0', '10000000000000000000'], storage: wideSeed.storage });
  assert.equal(u128(unhex(wideQuote.return_data_hex)), 36264435755205965263n);
  const wideSwap = liveVm.execute({
    inputs: ['1', '36264435755205965263', '0'], storage: wideSeed.storage,
    incoming_alkanes: [{ block: '2', tx: '1', value: '10000000000000000000' }],
  });
  assert(wideSwap.ok, wideSwap.error_message);
  assert.deepEqual(wideSwap.outgoing_alkanes, [{ block: '2', tx: '2', value: '36264435755205965263' }]);
  console.log('PASS  Browser WASM compiler compiles AMM .rt -> Alkanes .wasm, 112-byte LP state, 128-bit amounts, Z3 proves all claims unsat');

  assert.equal((await fetch(origin + '/server.mjs')).status, 404);
  const catalog = await (await get('/api/contracts')).json();
  const contract = 'amm', token = 'token';
  assert.deepEqual(catalog.map(c => c.id), [token, contract]);
  for (const c of catalog) {
    assert.equal(c.lib_antt, undefined);
    assert.equal(models[c.id].claims.length, c.smt2.match(/\(check-sat\)/g).length, c.id);
    const tpl = templates.find(t => t.id === c.id);
    const compiled = compiledById.get(c.id);
    assert(tpl && compiled, 'Missing template compile for ' + c.id);
    assert.equal(c.source, tpl.source, c.id + ' artifact source must match template source');
    assert.deepEqual(c.abi, compiled.abi, c.id + ' artifact ABI must match compiled ABI');
    assert.equal(c.proof_smt2, compiled.smt2, c.id + ' artifact dist/proof.smt2 must match compiled smt2');
    const artifactBytes = Buffer.from(await (await get('/api/wasm/' + c.id)).arrayBuffer());
    const compiledBytes = Buffer.from(compiled.wasm_base64, 'base64');
    assert(artifactBytes.equals(compiledBytes), c.id + ' artifact WASM bytes must match compiled bytes');
    assert.equal(c.sha256, compiled.sha256, c.id + ' artifact SHA-256 must match compiled SHA-256');
    const compilerProofRes = await post('/api/prove', { contract: c.id, kind: 'compiler' });
    assert.equal(compilerProofRes.kind, 'compiler');
    assert.equal(compilerProofRes.passed, true);
    assert.equal(compilerProofRes.claims.length, compiled.obligations.length);
    assert(compilerProofRes.claims.every(x => x.verdict === 'unsat'));
  }
  console.log('PASS  Template compiles match checked-in artifacts (source, WASM bytes, ABI and dist/proof.smt2)');

  const pool = catalog.find(c => c.id === contract);
  assert(pool.source && pool.abi && pool.proof_smt2 && pool.smt2 && pool.limbs_smt2);
  const response = await get('/api/wasm/' + contract);
  assert.equal(response.headers.get('content-type'), 'application/wasm');
  const bytes = Buffer.from(await response.arrayBuffer());
  assert.equal(createHash('sha256').update(bytes).digest('hex'), pool.sha256);
  assert(WebAssembly.validate(bytes));
  const builtIn = await post('/api/prove', { contract });
  assert.equal(builtIn.kind, 'math');
  assert(builtIn.passed);
  assert.deepEqual(builtIn.claims.map(c => c.verdict), [...Array(19).fill('unsat'), ...Array(3).fill('sat')]);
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
    const vm = createHost(buffer, c.regtest_id.split(':'));
    assert.deepEqual(vm.meta(), c.abi);
    if (c.id === token) {
      const { storage } = vm.execute({ inputs: ['0'] });
      const mint = vm.execute({ inputs: ['77'], storage });
      assert.equal(mint.outgoing_alkanes[0].value, '100000000000');
      const capped = { '/supply': hex(word('2100000000000000')) };
      const rejected = vm.execute({ inputs: ['77'], storage: capped });
      assert.equal(rejected.error_message, 'supply cap reached');
      assert.deepEqual(rejected.storage, capped);
    } else {
      const asset = (tx, value) => ({ block: '2', tx, value });
      const seed = vm.execute({ inputs: ['0', '0'], incoming_alkanes: [asset('1', '20000000'), asset('2', '40000000')] });
      assert(seed.ok, seed.error_message);
      assert.equal(decodePool(unhex(seed.storage['/pool']), u128).lpSupply, 28284271n);
      const quote = vm.execute({ inputs: ['3', '0', '1000000'], storage: seed.storage });
      assert.equal(quote.return_data_hex, hex(word('1899318')));
      const swap = (min, deadline = '0') => vm.execute({ inputs: ['1', min, deadline], storage: seed.storage,
        incoming_alkanes: [asset('1', '1000000')] });
      assert.equal(swap('1', '879999').error_message, 'expired');
      assert.equal(swap('1899319').error_message, 'slippage');
      assert.equal(swap('1899318').outgoing_alkanes[0].value, '1899318');
      const added = vm.execute({ inputs: ['4', '1', '0'], storage: seed.storage,
        incoming_alkanes: [asset('1', '10000000'), asset('2', '20000000')] });
      assert(added.ok, added.error_message);
      const removed = vm.execute({ inputs: ['5', '1', '1', '0'], storage: added.storage,
        incoming_alkanes: [asset('3', '1000000')] });
      assert(removed.ok, removed.error_message);
    }
    console.log('PASS  Shared browser WASM host with ' + c.id);
  }
} finally {
  server.kill('SIGTERM');
  await stopped;
}
