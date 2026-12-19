import { createHost, hex, u128, unhex, word } from './host.mjs';

const $ = id => document.getElementById(id);
const fmt = n => n.toLocaleString('en-US');
const kb = n => (n / 1000).toFixed(1) + ' KB';
const pretty = data => JSON.stringify(data, null, 2);
const escape = s => String(s).replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;').replaceAll('"', '&quot;');
const token = 'aspane-token', amm = 'constant-product-amm';
let contracts;

function status(id, message, bad = false) {
  $(id).textContent = message;
  $(id).classList.toggle('bad', bad);
}
async function api(path, body) {
  const res = await fetch(path, body === undefined ? {} : {
    method: 'POST', headers: { 'content-type': 'application/json', accept: 'application/json, text/event-stream' },
    body: JSON.stringify(body),
  });
  if (res.status === 202) return;
  const value = await res.json();
  if (!res.ok || value.error) throw Error(value.error?.message || value.error || res.statusText);
  return value;
}
async function binary(id) {
  const res = await fetch('/api/wasm/' + id);
  if (!res.ok) throw Error('Cannot load contract bytes');
  const bytes = new Uint8Array(await res.arrayBuffer());
  if (hex(new Uint8Array(await crypto.subtle.digest('SHA-256', bytes))) !== contracts.get(id).sha256)
    throw Error('The build has changed. Reload the page.');
  return bytes;
}

const root = document.documentElement;
root.dataset.theme = localStorage.getItem('rattle-theme') || (matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light');
$('theme').onclick = () => {
  root.dataset.theme = root.dataset.theme === 'light' ? 'dark' : 'light';
  localStorage.setItem('rattle-theme', root.dataset.theme);
};

const icons = {
  [token]: '<ellipse cx="10" cy="6" rx="7.5" ry="3"/><path d="M2.5 6v5c0 4 15 4 15 0V6M2.5 11v5c0 2 4 3 7 3"/><circle cx="17" cy="17" r="5"/>',
  [amm]: '<path d="M3 8h17l-5-5m6 13H4l5 5"/>',
  'amm-v2': '<path d="M12 2 2 7l10 5 10-5zM2 12l10 5 10-5M2 17l10 5 10-5"/>',
};
const descriptions = {
  [token]: 'Public mint of 1,000 RT21 per call. Fixed cap of 21 million tokens.',
  [amm]: 'Two-way swaps with a 0.30% fee and minimum output. Seed liquidity stays locked.',
  'amm-v2': 'Constant-product swaps with liquidity shares, withdrawals and deadlines.',
};
function card(c) {
  const v = c.verification;
  const badge = (label, detail) => '<span class="badge proved" title="' + escape(detail) + '">✓ ' + label + '</span>';
  return `<article class="panel card">
    <div class="spread"><span class="icon"><svg class="symbol" viewBox="0 0 24 24" aria-hidden="true">${icons[c.id]}</svg></span>
      <span class="tag">${c.regtest_id ? 'Regtest ' + c.regtest_id : 'Local build'}</span></div>
    <div class="description"><h3>${escape(c.name)}</h3><p>${descriptions[c.id]}</p></div>
    <div class="row badges">
      <span class="badge">${c.id === 'amm-v2' ? 'WAT build' : 'Rattle Source'}</span>
      ${v.z3.startsWith('Recorded') ? badge('Z3 Proved', v.z3) : ''}
      ${v.wasm.startsWith('Verified') ? badge('WASM Verified · quote', v.wasm) : ''}
      ${v.rattle.startsWith('Recorded') && !v.z3.startsWith('Recorded') ? badge('Rattle proof · log', v.rattle) : ''}
      ${!v.wasm.startsWith('Verified') && v.execution.startsWith('Recorded') ? badge('WASM tested', v.execution) : ''}
      ${!v.z3.startsWith('Recorded') && c.smt2 ? '<span class="badge">Z3 model</span>' : ''}
    </div>
    <dl class="metrics"><div><dt>Raw WASM</dt><dd>${fmt(c.raw_bytes)} B</dd></div><div><dt>Gzip</dt><dd>${fmt(c.gzip_bytes)} B</dd></div></dl>
    <div class="row"><a class="button primary" href="#playground/${c.id}">Playground &nbsp; →</a>
    <a class="button" href="#verify/${c.id}">Verify</a></div>
  </article>`;
}
function estimate() {
  const build = contracts.get($('estimateBuild').value);
  const rate = Number($('rate').value);
  const cost = size => rate * (build.overhead_vbytes + Math.ceil(size / 4));
  const ours = cost(build.gzip_bytes), rust = cost(19200);
  status('fee', rate + ' sat/vB');
  status('rattleCost', fmt(ours) + ' sats');
  status('rustCost', fmt(rust) + ' sats');
  status('rattleSize', kb(build.gzip_bytes));
  $('rattleBar').value = 100 * ours / rust;
  status('estimateNote', 'Estimated savings of ' + fmt(rust - ours) + ' sats. Both use ' + build.overhead_vbytes +
    ' vB of regtest transaction overhead plus one vB per four compressed bytes. Excludes postage.');
}
$('rate').oninput = $('estimateBuild').onchange = estimate;

let vm, storage, active, quote, previousK;
function editor(c) {
  const files = [[c.source_path.split('/').at(-1), c.source], [c.smt2_path.split('/').at(-1), c.smt2], ['abi.json', pretty(c.abi)]];
  if (c.wat && c.source !== c.wat) files.push(['amm_v2.wat', c.wat]);
  if (c.limbs_smt2) files.push(['limbs.smt2', c.limbs_smt2]);
  if (c.lib_antt) files.push(['Lib.antt', c.lib_antt]);
  $('tabs').replaceChildren();
  for (const [name, content] of files) {
    if (!content) continue;
    const button = document.createElement('button');
    button.textContent = name;
    button.onclick = () => {
      for (const b of $('tabs').children) b.setAttribute('aria-pressed', String(b === button));
      $('source').innerHTML = content.trimEnd().split('\n').map(line =>
        '<span class="' + (/^\s*(\/\/|;)/.test(line) ? 'comment' : '') + '">' + escape(line) + '</span>').join('');
      $('source').scrollTo(0, 0);
    };
    $('tabs').append(button);
  }
  $('tabs').firstElementChild.click();
  status('logs', Object.entries(c.logs).map(([file, contents]) => file + '\n' + contents).join('\n\n') || 'No recorded logs.');
  status('proofSummary', c.id === token ? 'Independent supply model' : 'Integer model · ' + c.smt2_path.split('/').at(-1));
  $('claims').replaceChildren();
  $('prove').disabled = !c.smt2;
}
$('prove').onclick = async () => {
  const c = active;
  $('prove').disabled = true;
  status('proofSummary', 'Running Z3 · ' + c.smt2_path.split('/').at(-1));
  $('claims').replaceChildren();
  try {
    const { claims, passed } = await api('/api/prove', { contract: c.id });
    if (active !== c) return;
    status('proofSummary', claims.filter(x => x.passed).length + ' / ' + claims.length + ' expected · ' + c.smt2_path.split('/').at(-1), !passed);
    $('claims').innerHTML = claims.map(x =>
      `<div class="claim"><span>${escape(x.claim)}${x.expected === 'sat' ? ' · control' : ''}</span>
      <code class="${x.passed ? 'good' : 'bad'}">${escape(x.verdict)}</code></div>`).join('');
  } catch (e) {
    if (active === c) status('proofSummary', e.message, true);
  } finally { if (active === c) $('prove').disabled = false; }
};

const asset = (tx, value) => ({ block: '2', tx, value });
const exec = (inputs, incoming_alkanes = []) => vm.execute({ inputs, incoming_alkanes, storage });
const number = id => $(id).value.trim();
function refreshQuote() {
  quote = null;
  let text = 'Seed the pool first';
  if (vm && storage['/pool']) {
    try {
      const res = exec(['3', $('direction').value, number('amount')]);
      if (!res.ok) throw Error(res.error_message);
      quote = u128(unhex(res.return_data_hex));
      text = fmt(quote) + ($('direction').value === '0' ? ' B' : ' A');
    } catch (e) { text = e.message; }
  }
  $('swap').disabled = $('tight').disabled = quote === null;
  status('quote', text, quote === null && !!storage['/pool']);
}
function renderState() {
  const isToken = active.id === token;
  const key = isToken ? '/supply' : '/pool';
  const current = storage[key];
  status('key', 'Storage · ' + key);
  status('storage', current || 'Empty');
  if (isToken) {
    const supply = current ? u128(unhex(current)) : 0n;
    const mints = Number(supply / 100000000000n);
    status('supply', fmt(supply / 100000000n) + ' RT21');
    status('counter', fmt(mints) + ' / 21,000');
    $('progress').value = mints;
    $('init').disabled = !!current;
    $('mint').disabled = !current;
    return;
  }
  $('seed').disabled = $('seedA').disabled = $('seedB').disabled = !!current;
  const pool = current && unhex(current);
  const a = current ? u128(pool, 32) : 0n, b = current ? u128(pool, 80) : 0n;
  status('reserveA', fmt(a));
  status('reserveB', fmt(b));
  status('product', fmt(a * b));
  const delta = previousK === null ? 0n : a * b - previousK;
  status('delta', (delta > 0n ? '+' : '') + fmt(delta), delta < 0n);
  previousK = current ? a * b : null;
  refreshQuote();
}
function transact(inputs, incoming, message) {
  try {
    const response = exec(inputs, incoming);
    storage = response.storage;
    const sent = response.outgoing_alkanes.map(a => fmt(BigInt(a.value)) + ' raw units of ' + a.block + ':' + a.tx);
    status('receipt', response.ok ? [message, ...sent].join(' · ') :
      'Rejected · ' + response.error_message + '. Storage unchanged.', response.aborted);
    renderState();
  } catch (e) { status('receipt', e.message, true); }
}
$('seed').onclick = () => transact(['0'], [asset('1', number('seedA')), asset('2', number('seedB'))], 'Pool seeded');
$('direction').onchange = () => { $('minimum').value = '1'; refreshQuote(); };
$('amount').oninput = refreshQuote;
$('tight').onclick = () => { $('minimum').value = String(quote + 1n); };
$('swap').onclick = () => {
  const args = ['1', number('minimum')];
  if (active.id === 'amm-v2') args.push('0');
  transact(args, [asset($('direction').value === '0' ? '1' : '2', number('amount'))], 'Swap accepted');
};
$('init').onclick = () => transact(['0'], [], 'Initialized with zero supply');
$('mint').onclick = () => transact(['77'], [], 'Minted 1,000 RT21');
$('cap').onclick = () => {
  storage = { '/supply': hex(word('2100000000000000')) };
  transact(['77'], [], 'Mint accepted');
};
function reset() {
  storage = {};
  previousK = null;
  for (const [field, value] of Object.entries({ seedA: '20000000', seedB: '40000000', amount: '1000000', minimum: '1', direction: '0' }))
    $(field).value = value;
  status('receipt', '');
  renderState();
}
$('reset').onclick = reset;

async function playground(c) {
  if (active === c && vm) return;
  active = c;
  vm = undefined;
  editor(c);
  $('token').hidden = $('pool').hidden = $('reset').disabled = true;
  status('vmStatus', 'Checking WASM checksum…');
  status('storage', '');
  status('receipt', '');
  try {
    const bytes = await binary(c.id);
    if (active !== c) return;
    vm = createHost(bytes, (c.regtest_id || '2:3').split(':'));
    $('token').hidden = c.id !== token;
    $('pool').hidden = c.id === token;
    $('reset').disabled = false;
    reset();
    status('vmStatus', 'SHA-256 matched · ' + (c.id === token ? '8 display decimals' :
      'Raw units · 0.30% fee' + (c.id === 'amm-v2' ? ' · No deadline · WAT build' : ' · Locked seed')));
  } catch (e) { if (active === c) status('vmStatus', e.message, true); }
}

let verification = 0;
function clearComparison() {
  verification++;
  status('match', '');
  status('abi', 'Verify a candidate to decode its metadata.');
  $('compare').disabled = false;
}
function verifier(c) {
  clearComparison();
  status('refName', 'Reference evidence only · SHA-256 of ' + c.wasm_path);
  status('refHash', c.sha256);
  const v = c.verification;
  const evidence = [
    ['Build integrity', v.checksum_matches_manifest ? 'Matches the repository checksum' : 'No matching checksum'],
    ['Source', v.rattle], ['Mathematics', v.z3], ['Compiled arithmetic', v.wasm],
    ['Execution', v.execution], ['Outside scope', v.host],
  ];
  $('evidence').innerHTML = evidence.map(([title, detail]) =>
    '<div><b>' + title + '</b>' + escape(detail) + '</div>').join('');
}
$('paste').oninput = () => { $('upload').value = ''; clearComparison(); };
$('upload').onchange = async () => {
  clearComparison();
  const file = $('upload').files[0];
  if (!file) return;
  const seq = verification;
  $('paste').value = '';
  try {
    if (!file.size || file.size > 262144) throw Error('Choose a WASM file up to 256 KiB');
    const text = hex(new Uint8Array(await file.arrayBuffer()));
    if (seq === verification) $('paste').value = text;
  } catch (e) { status('match', e.message, true); }
};
$('sample').onclick = async () => {
  clearComparison();
  const seq = verification;
  $('upload').value = '';
  try {
    const bytes = await binary($('verifyBuild').value);
    if (seq === verification) $('paste').value = hex(bytes);
  } catch (e) { status('match', e.message, true); }
};
$('compare').onclick = async () => {
  const seq = ++verification;
  $('compare').disabled = true;
  status('match', 'Checking bytes…');
  status('abi', 'Decoding…');
  try {
    const source = $('paste').value.replace(/\s/g, '');
    if (!source) throw Error('Upload a file, paste bytes or load the reference first.');
    const key = /^(0x)?[a-f0-9]+$/i.test(source) ? 'target_hex' : 'target_base64';
    const result = await api('/api/verify', { reference: $('verifyBuild').value, [key]: source });
    if (seq !== verification) return;
    const { match, target, first_diff_offset, abi_match } = result;
    $('match').innerHTML = `<h3 class="${match ? 'good' : 'bad'}">${match ? 'Exact byte match' : 'Byte mismatch'}</h3>
      <p>${match ? 'SHA-256 matches' : 'First difference at byte offset ' + first_diff_offset + ' · SHA-256 differs'}.</p>
      <code>${target.sha256}</code>
      <p>${fmt(target.raw_bytes)} B raw · ${fmt(target.gzip_bytes)} B gzip · ABI ${abi_match ? 'matches' : 'unmatched'}</p>
      <p class="small">${escape(result.gzip_method)}</p>`;
    status('abi', target.meta_error || pretty(target.abi), !!target.meta_error);
  } catch (e) {
    if (seq === verification) {
      status('match', e.message, true);
      status('abi', 'Metadata unavailable.');
    }
  } finally { if (seq === verification) $('compare').disabled = false; }
};

let connected = false, rpcId = 0;
async function rpc(method, params = {}) {
  const message = { jsonrpc: '2.0', method, params };
  if (!method.startsWith('notifications/')) message.id = ++rpcId;
  return (await api('/mcp', message))?.result;
}
const examples = {
  list_contracts: {},
  read_contract: { contract: token },
  prove_math: { contract: amm },
  simulate_alkane: { contract: token, inputs: ['77'], storage: { '/supply': '00'.repeat(16) } },
  verify_bytecode: { reference: amm, target_path: 'amm/dist/amm.wasm' },
};
async function connect() {
  if (connected) return;
  $('test').disabled = true;
  try {
    status('claude', 'claude mcp add --transport http rattle-alkanes ' + location.origin + '/mcp');
    const setup = await api('/api/setup');
    if (setup.hosted) examples.verify_bytecode = { reference: amm, target_hex: '0061736d01000000' };
    status('codex', setup.hosted
      ? '[mcp_servers.rattle-alkanes]\ncommand = "ra"\nargs = ["mcp"]'
      : '[mcp_servers.rattle-alkanes]\ncommand = "node"\nargs = [' + JSON.stringify(setup.server) + ']');
    await rpc('initialize', { protocolVersion: '2025-11-25', capabilities: {}, clientInfo: { name: 'playground', version: '1' } });
    await rpc('notifications/initialized');
    const { tools } = await rpc('tools/list');
    $('tools').innerHTML = tools.map(t =>
      `<details><summary>${escape(t.name)}</summary><p>${escape(t.description)}</p><pre>${escape(pretty(t.inputSchema))}</pre></details>`).join('');
    $('tool').replaceChildren(...tools.map(t => new Option(t.name, t.name)));
    connected = true;
    $('test').disabled = false;
  } catch (e) { status('result', e.message, true); }
}
$('tool').onchange = () => { $('args').value = pretty(examples[$('tool').value]); status('result', ''); };
$('test').onclick = async () => {
  $('test').disabled = true;
  status('result', 'Running…');
  try {
    const result = await rpc('tools/call', { name: $('tool').value, arguments: JSON.parse($('args').value) });
    status('result', result.isError ? result.content[0].text : pretty(result.structuredContent), result.isError);
  } catch (e) { status('result', e.message, true); }
  finally { $('test').disabled = false; }
};
for (const button of document.querySelectorAll('[data-copy]')) {
  button.onclick = async () => {
    try {
      await navigator.clipboard.writeText($(button.dataset.copy).textContent);
      button.textContent = 'Copied';
    } catch { button.textContent = 'Select text to copy'; }
    setTimeout(() => { button.textContent = 'Copy'; }, 1600);
  };
}

let compilerMod = null, compiled = null, compiledBytes = null, compiledVm = null, compiledStorage = {};

function fromBase64(b64) {
  const bin = atob(b64);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

async function loadCompiler() {
  if (compilerMod) return compilerMod;
  status('compileStatus', 'Loading pure-Rust WASM compiler…');
  const mod = await import('./compiler/rattle_alkanes_wasm.js');
  await mod.default();
  compilerMod = mod;
  const templates = JSON.parse(mod.list_templates());
  $('compileTemplate').replaceChildren(...templates.map(t => new Option(`${t.title} (.rt)`, t.id)));
  const byId = new Map(templates.map(t => [t.id, t]));
  $('compileTemplate').onchange = () => {
    const t = byId.get($('compileTemplate').value);
    if (t) {
      $('rtEditor').value = t.source;
      runBrowserCompile();
    }
  };
  $('compileTemplate').value = 'amm';
  $('rtEditor').value = byId.get('amm').source;
  status('compilerTag', 'Pure-Rust WASM · ready');
  runBrowserCompile();
  return mod;
}

function renderCompiledTabs(out, bytes) {
  const tabs = [
    ['proof.smt2', out.smt2],
    ['abi.json', pretty(out.abi)],
    ['client.ts', out.client_ts],
    ['wasm.hex', hex(bytes)],
  ];
  $('compileTabs').replaceChildren();
  for (const [label, text] of tabs) {
    const btn = document.createElement('button');
    btn.textContent = label;
    btn.onclick = () => {
      for (const b of $('compileTabs').children) b.setAttribute('aria-pressed', String(b === btn));
      $('compileOutput').textContent = text;
      $('compileOutput').scrollTo(0, 0);
    };
    $('compileTabs').append(btn);
  }
  $('compileTabs').firstElementChild.click();
}

function renderCompiledMethodForm() {
  if (!compiled) return;
  const idx = Number($('compileMethod').value || 0);
  const method = compiled.abi.methods[idx];
  if (!method) return;
  const box = $('compileParams');
  box.replaceChildren();
  for (const p of method.params) {
    const lbl = document.createElement('label');
    lbl.textContent = `${p.name} (${p.type})`;
    const inp = document.createElement('input');
    inp.dataset.param = p.name;
    inp.inputMode = 'numeric';
    inp.value = p.name === 'dir' ? '0' : p.name === 'amount_in' ? '1000000' : p.name === 'min_out' ? '1' : '10';
    lbl.append(inp);
    box.append(lbl);
  }
  if (method.name === 'seed') $('compileIncoming').value = '2:1:20000000\n2:2:40000000';
  else if (method.name === 'swap') $('compileIncoming').value = '2:1:1000000';
  else $('compileIncoming').value = '';
}

function renderCompiledStorage() {
  const entries = Object.entries(compiledStorage);
  $('compileStorage').textContent = entries.length ? pretty(compiledStorage) : 'Empty';
}

function runBrowserCompile() {
  if (!compilerMod) return;
  $('compileClaims').replaceChildren();
  const res = JSON.parse(compilerMod.compile_rattle($('rtEditor').value));
  if (!res.ok) {
    compiled = null;
    compiledBytes = null;
    compiledVm = null;
    $('compileProve').disabled = $('compileDownload').disabled = $('compileReset').disabled = true;
    $('compileCallBox').hidden = true;
    status('compileMetrics', 'Compile error', true);
    const e = res.error;
    status('compileStatus', `line ${e.line}:${e.col}: ${e.message}` + (e.suggestion ? ` · hint: ${e.suggestion}` : ''), true);
    return;
  }
  compiled = res;
  compiledBytes = fromBase64(res.wasm_base64);
  compiledStorage = {};
  compiledVm = createHost(compiledBytes, ['2', '3']);
  status('compileMetrics', `${fmt(res.wasm_size)} B · ${res.obligations.length} Z3 claims`);
  status('compileStatus', `Compiled ${res.contract_name} in browser · sha256 ${res.sha256.slice(0, 16)}… · ${res.abi.methods.length} opcode(s)`);
  renderCompiledTabs(res, compiledBytes);
  $('compileProve').disabled = !res.obligations.length;
  $('compileDownload').disabled = $('compileReset').disabled = false;
  $('compileMethod').replaceChildren(...res.abi.methods.map((m, i) => new Option(`[${m.opcode}] ${m.name}(${m.params.map(p => p.name).join(', ')}) -> ${m.returns}`, String(i))));
  $('compileCallBox').hidden = false;
  renderCompiledMethodForm();
  status('compileVmStatus', `Instantiated fresh ${res.contract_name} WASM in browser (${fmt(res.wasm_size)} B).`);
  status('compileReceipt', '');
  renderCompiledStorage();
}

$('compileRun').onclick = runBrowserCompile;
$('compileFmt').onclick = () => {
  if (!compilerMod) return;
  const res = JSON.parse(compilerMod.format_rattle($('rtEditor').value));
  if (!res.ok) {
    status('compileStatus', `Format error line ${res.error.line}:${res.error.col}: ${res.error.message}`, true);
    return;
  }
  $('rtEditor').value = res.formatted;
  status('compileStatus', 'Formatted canonically.');
};
$('compileDownload').onclick = () => {
  if (!compiled || !compiledBytes) return;
  const blob = new Blob([compiledBytes], { type: 'application/wasm' });
  const a = document.createElement('a');
  a.href = URL.createObjectURL(blob);
  a.download = compiled.contract_name.toLowerCase() + '.wasm';
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 1000);
};
$('compileProve').onclick = async () => {
  if (!compiled) return;
  $('compileProve').disabled = true;
  status('compileStatus', `Running Z3 on ${compiled.obligations.length} auto-synthesized QF_NIA obligation(s)…`);
  $('compileClaims').replaceChildren();
  try {
    const { claims } = await api('/api/prove', { smt2: compiled.smt2 });
    const unsat = claims.filter(c => c.verdict === 'unsat').length;
    const allOk = unsat === claims.length;
    status('compileStatus', `Z3 proved ${unsat} / ${claims.length} obligations (unsat)`, !allOk);
    $('compileClaims').innerHTML = claims.map(c =>
      `<div class="claim"><span>${escape(c.claim)}</span><code class="${c.verdict === 'unsat' ? 'good' : 'bad'}">${escape(c.verdict)}</code></div>`).join('');
  } catch (e) {
    status('compileStatus', e.message, true);
  } finally {
    $('compileProve').disabled = false;
  }
};
$('compileMethod').onchange = renderCompiledMethodForm;
$('compileReset').onclick = () => {
  compiledStorage = {};
  status('compileReceipt', 'Simulation storage cleared.');
  renderCompiledStorage();
};
$('compileExec').onclick = () => {
  if (!compiled || !compiledVm) return;
  try {
    const method = compiled.abi.methods[Number($('compileMethod').value || 0)];
    const args = Array.from($('compileParams').querySelectorAll('input')).map(i => i.value.trim());
    const inputs = [String(method.opcode), ...args];
    const incoming = $('compileIncoming').value.split('\n').map(s => s.trim()).filter(Boolean).map(line => {
      const [block, tx, value] = line.split(':').map(x => x.trim());
      if (!block || !tx || !value) throw Error('Incoming alkane must be block:tx:amount');
      return { block, tx, value };
    });
    const res = compiledVm.execute({ inputs, incoming_alkanes: incoming, storage: compiledStorage });
    compiledStorage = res.storage;
    const parts = [];
    if (res.ok) {
      parts.push(`OK · ${method.name}`);
      if (res.return_data_hex) {
        const raw = unhex(res.return_data_hex);
        if (raw.length === 16) parts.push('return = ' + fmt(u128(raw)));
        else parts.push(`return = ${raw.length} B (${res.return_data_hex.slice(0, 32)}…)`);
      }
      for (const t of res.outgoing_alkanes) parts.push(`sent ${fmt(BigInt(t.value))} of ${t.block}:${t.tx}`);
    } else {
      parts.push(`Reverted · ${res.error_message}`);
    }
    status('compileReceipt', parts.join(' · '), res.aborted);
    renderCompiledStorage();
  } catch (e) {
    status('compileReceipt', e.message, true);
  }
};

const views = ['explore', 'playground', 'compile', 'verify', 'mcp'];
function route() {
  const [page, id] = location.hash.slice(1).split('/');
  const view = views.includes(page) ? page : 'explore';
  for (const name of views) $(name).hidden = view !== name;
  for (const link of document.querySelectorAll('nav a')) {
    if (link.hash === '#' + view) link.setAttribute('aria-current', 'page');
    else link.removeAttribute('aria-current');
  }
  if (view === 'playground' || view === 'verify') {
    const select = $(view === 'playground' ? 'playBuild' : 'verifyBuild');
    if (contracts.has(id)) select.value = id;
    const c = contracts.get(select.value);
    if (view === 'playground') playground(c);
    else verifier(c);
  }
  if (view === 'compile') loadCompiler().catch(e => status('compileStatus', e.message, true));
  if (view === 'mcp') connect();
  window.scrollTo(0, 0);
}

async function start() {
  const isLocal = location.hostname === '127.0.0.1' || location.hostname === 'localhost';
  const envBadge = document.querySelector('header .local');
  if (envBadge) envBadge.textContent = isLocal ? 'Local' : 'Live';
  const data = await api('/api/contracts');
  contracts = new Map(data.map(c => [c.id, c]));
  for (const select of ['estimateBuild', 'playBuild', 'verifyBuild']) {
    $(select).replaceChildren(...data.map(c => new Option(c.name, c.id)));
  }
  $('playBuild').value = amm;
  $('playBuild').onchange = () => { location.hash = 'playground/' + $('playBuild').value; };
  $('verifyBuild').onchange = () => { location.hash = 'verify/' + $('verifyBuild').value; };
  $('cards').innerHTML = data.map(card).join('');
  status('count', String(data.length));
  estimate();
  $('loading').hidden = true;
  window.addEventListener('hashchange', route);
  route();
}
start().catch(e => { $('loading').hidden = false; status('loading', e.message, true); });
