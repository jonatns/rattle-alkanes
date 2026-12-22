import { createHost, hex, u128, unhex, word } from './host.mjs';
import { auditStatus, breakInvariant, decodePool, deployEstimate, models, starters } from './guides.mjs';

const $ = id => document.getElementById(id);
const fmt = n => n.toLocaleString('en-US');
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
  [token]: 'Mint 1,000 RT21 per call until the supply reaches 21 million tokens.',
  [amm]: 'Swap either way with a 0.30% fee and a minimum payout. Seed liquidity stays locked.',
  'amm-v2': 'Add or remove liquidity, hold pool shares and set swap deadlines. Built from WAT.',
};
const modelResults = new Map();
function proofEvidence(c) {
  const v = c.verification;
  const recorded = v.execution.startsWith('Recorded');
  const documented = v.execution.includes('v2 README');
  const tests = c.logs['tests.log'] || '';
  const replayed = c.regtest_id && recorded && /Three mined regtest blocks replayed|PASS 11 blocks\. Final pool custody/.test(tests);
  const ran = modelResults.get(c.id);
  const proved = ran ?? v.z3.startsWith('Recorded');
  const scope = c.id === token ? 'Supply cap' : c.id === amm ? 'Quote math' : 'Liquidity math';
  return [
    [proved ? 'Z3 Proved' : ran === false ? 'Z3 Incomplete' : 'Z3 Model', scope,
      ran ? 'The model passed all expected checks in this session.' :
        ran === false ? 'Some model checks failed. Run the model in Playground to see the results.' : v.z3, proved],
    [recorded || documented ? 'WASM Tested' : 'WASM Untested', recorded ? 'Host log' : documented ? 'README only' : 'No record',
      v.execution, recorded || documented],
    [replayed ? 'Regtest Replayed' : 'Regtest Pending', replayed ? (c.id === token ? '3 blocks' : '11 blocks') : 'No replay',
      replayed ? 'Recorded block replay through the pinned local indexer.' : 'No recorded Bitcoin block replay for this build.', replayed],
    ['Outside Proof Scope', 'Host & ledger', v.host, false],
  ];
}
function card(c) {
  return `<article class="panel card">
    <div class="spread"><span class="icon"><svg class="symbol" viewBox="0 0 24 24" aria-hidden="true">${icons[c.id]}</svg></span>
      <span class="tag">${c.regtest_id ? 'Regtest ' + escape(c.regtest_id) : 'WAT build'}</span></div>
    <div class="description"><h3>${escape(c.name)}</h3><p>${descriptions[c.id]}</p></div>
    <dl class="checks">${proofEvidence(c).map(([label, detail, explanation, verified]) =>
      `<div title="${escape(explanation)}"><dt class="${verified ? 'good' : ''}"><span aria-hidden="true">${verified ? '✓' : '–'}</span> ${escape(label)}</dt><dd>${escape(detail)}</dd></div>`).join('')}</dl>
    <dl class="metrics"><div><dt>Raw WASM</dt><dd>${fmt(c.raw_bytes)} B</dd></div><div><dt>Gzip</dt><dd>${fmt(c.gzip_bytes)} B</dd></div></dl>
    <div class="row"><a class="button primary" href="#playground/${c.id}">Playground &nbsp; →</a>
    <a class="button" href="#verify/${c.id}">Verify</a></div>
  </article>`;
}
$('showGates').onclick = () => {
  $('readiness').focus({ preventScroll: true });
  $('readiness').scrollIntoView({ block: 'start' });
};
async function checkModel(c) {
  const result = await api('/api/prove', { contract: c.id });
  if (result.claims.length !== models[c.id].claims.length) throw Error('Unexpected number of model checks for ' + c.name);
  modelResults.set(c.id, result.passed);
  $('cards').innerHTML = [...contracts.values()].map(card).join('');
  return result;
}
$('runModels').onclick = async () => {
  $('runModels').disabled = true;
  let proved = 0, controls = 0;
  try {
    for (const c of contracts.values()) {
      status('modelSummary', 'Checking ' + c.name + '…');
      const result = await checkModel(c);
      if (!result.passed) throw Error('Unexpected result for ' + c.name + '. Review the individual checks in Playground.');
      proved += result.claims.filter(x => x.verdict === 'unsat').length;
      controls += result.claims.filter(x => x.verdict === 'sat').length;
    }
    status('modelSummary', proved + ' model claims proved (unsat). All ' + controls +
      ' negative controls exposed the intended bugs (sat). Mainnet gates remain open.');
  } catch (e) { status('modelSummary', e.message, true); }
  finally { $('runModels').disabled = false; }
};
function estimate() {
  const build = contracts.get($('estimateBuild').value);
  const rate = Number($('rate').value);
  const cost = size => rate * (build.overhead_vbytes + Math.ceil(size / 4));
  const ours = cost(build.gzip_bytes), rust = cost(19200);
  status('fee', rate + ' sat/vB');
  status('rattleCost', fmt(ours) + ' sats');
  status('rustCost', fmt(rust) + ' sats');
  status('rattleSize', fmt(build.gzip_bytes) + ' B gzip');
  $('rattleBar').value = 100 * ours / rust;
  status('estimateNote', 'Estimated savings of ' + fmt(rust - ours) + ' sats against a 19.2 KB example. Both use ' + build.overhead_vbytes +
    ' vB of transaction overhead' + (build.id === 'amm-v2' ? ' from the first AMM' : ' from regtest') +
    ' plus one vB per four compressed bytes, rounded up. Excludes postage.');
}
$('rate').oninput = $('estimateBuild').onchange = estimate;

let vm, storage, active, quote, previousK;
function highlight(source) {
  // Escape the full source before inserting any of our own markup.
  return escape(source).replace(/(\/\/[^\n]*)|(&quot;[^\n]*?&quot;)|\b(\d+|[A-Z][A-Z_]+)\b|\b(alkane|storage|fn|pub|const|let|if|else|return|u64|bytes|pool_pair|requires|ensures|require|prove|opcode|incoming|total|old|transferred_self)\b/g,
    (text, comment, string, value) => {
      const kind = comment ? 'comment' : string ? 'string' : value ? 'value' : 'keyword';
      return '<span class="' + kind + '">' + text + '</span>';
    });
}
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
      const render = name.endsWith('.rt') ? highlight : escape;
      $('source').innerHTML = content.trimEnd().split('\n').map(line =>
        '<span class="' + (/^\s*(\/\/|;)/.test(line) ? 'comment' : '') + '">' + render(line) + '</span>').join('');
      $('source').scrollTo(0, 0);
    };
    $('tabs').append(button);
  }
  $('tabs').firstElementChild.click();
  status('logs', Object.entries(c.logs).map(([file, contents]) => file + '\n' + contents).join('\n\n') || 'No recorded logs.');
  status('proofGuide', models[c.id].scope);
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
    const { claims, passed } = await checkModel(c);
    if (active !== c) return;
    status('proofSummary', claims.filter(x => x.passed).length + ' of ' + claims.length + ' checks returned the expected result.', !passed);
    $('claims').innerHTML = claims.map((x, i) =>
      `<div class="claim"><span><small>${x.expected === 'sat' ? 'Negative control · expected sat' : 'Claim ' + (i + 1)}</small>
      ${escape(models[c.id].claims[i] || x.claim)}</span>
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
  status('refName', 'SHA-256 of ' + c.wasm_path);
  status('refHash', c.sha256);
  const v = c.verification;
  const [proof, host, replay, outside] = proofEvidence(c);
  const evidence = [
    ['Reference integrity', v.checksum_matches_manifest ? 'The reference file matches its repository checksum.' : 'No matching checksum.'],
    ['Source', v.rattle], [proof[0], proof[2] + ' · ' + models[c.id].scope],
    ['Compiled arithmetic', v.wasm], [host[0], host[2]], [replay[0], replay[2]], [outside[0], outside[2]],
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
    const setup = await api('/api/setup');
    if (setup.hosted) examples.verify_bytecode = { reference: amm, target_hex: '0061736d01000000' };
    else {
      $('localHttp').hidden = $('localNode').hidden = false;
      status('localClaude', 'claude mcp add --transport http rattle-alkanes ' + location.origin + '/mcp');
      status('localCodex', '[mcp_servers.rattle-alkanes]\ncommand = "node"\nargs = [' + JSON.stringify(setup.server) + ']');
    }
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

const sourceInput = $('rtEditor');
const studio = document.querySelector('.studio');
let compileTimer, starter;
function syncEditorScroll() {
  $('lineNumbers').scrollTop = sourceInput.scrollTop;
  $('highlight').scrollTo(sourceInput.scrollLeft, sourceInput.scrollTop);
}
function renderEditor() {
  const count = sourceInput.value.split('\n').length;
  $('lineNumbers').textContent = Array.from({ length: count }, (_, i) => i + 1).join('\n');
  $('highlight').innerHTML = highlight(sourceInput.value) + '\u200b';
  syncEditorScroll();
}
sourceInput.onscroll = syncEditorScroll;

async function loadCompiler() {
  if (compilerMod) return;
  status('compileStatus', 'Loading pure-Rust WASM compiler…');
  const mod = await import('./compiler/rattle_alkanes_wasm.js');
  await mod.default();
  compilerMod = mod;
  const templates = JSON.parse(mod.list_templates());
  const select = $('compileTemplate');
  select.replaceChildren(...templates.map(t => new Option(t.title, t.id)));
  select.value = 'amm';
  select.onchange = $('resetTemplate').onclick = () => {
    const id = select.value;
    starter = templates.find(t => t.id === id);
    sourceInput.value = starter.source;
    sourceInput.scrollTo(0, 0);
    status('templateDescription', starters[id].description);
    status('invariantEdit', '');
    status('compileCli', 'ra new my-' + id + ' --template ' + id + ' && cd my-' + id + ' && ra build && ra prove && ra test');
    runBrowserCompile();
  };
  for (const id of ['compileTemplate', 'compileRun', 'compileFmt', 'rtEditor', 'resetTemplate', 'breakInvariant']) $(id).disabled = false;
  status('compilerTag', 'Pure-Rust compiler ready');
  select.onchange();
}

async function renderSummary(res, bytes) {
  $('compileSummary').hidden = false;
  status('compileSize', fmt(bytes.length) + ' B');
  status('compileClaimCount', String(res.obligations.length));
  status('compileHash', res.sha256);
  const audit = auditStatus(res.audit);
  status('compileAudit', audit.label);
  $('compileAudit').className = 'badge ' + audit.tone;
  $('auditDetails').hidden = res.audit == null;
  status('auditReport', res.audit?.checks?.map(c =>
    (c.passed ? '✓ ' : '✕ ') + c.name.replaceAll('_', ' ') + ' · ' + c.detail).join('\n') || pretty(res.audit) || '');
  status('compileWitness', '…');
  status('compileCost', '…');
  status('compileEstimateNote', 'Measuring witness size…');
  try {
    const { size, compressed, witness, sats } = await deployEstimate(bytes);
    if (compiled !== res) return;
    status('compileWitness', fmt(witness) + ' vB');
    status('compileCost', fmt(sats) + ' sats');
    status('compileEstimateNote', fmt(size) + (compressed ? ' B gzip' : ' B raw (gzip unavailable)') +
      ' ÷ 4, rounded up. The reveal estimate adds 150 vB. Commit fees, postage and change are separate.');
  } catch {
    if (compiled !== res) return;
    status('compileCost', '—');
    status('compileWitness', '—');
    status('compileEstimateNote', 'Could not estimate the compressed size in this browser.');
  }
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

function clearReturnData() {
  $('compiledPool').hidden = $('returnData').hidden = true;
  status('returnHex', '');
}

function clearCompiled() {
  clearTimeout(compileTimer);
  studio.removeAttribute('aria-busy');
  for (const panel of studio.querySelectorAll('.outputs, .output-files')) panel.inert = false;
  compiled = compiledBytes = compiledVm = null;
  compiledStorage = {};
  $('compileProve').disabled = $('compileDownload').disabled = $('compileReset').disabled = true;
  $('compileSummary').hidden = $('compileCallBox').hidden = $('viewClaims').hidden = true;
  $('compileTabs').replaceChildren();
  $('compileClaims').replaceChildren();
  status('compileOutput', '');
  status('compileReceipt', '');
  status('compileMetrics', 'Not compiled');
  status('compileVmStatus', 'Compile successfully to start a new simulation.');
  clearReturnData();
  renderCompiledStorage();
}

function runBrowserCompile() {
  if (!compilerMod) return;
  clearCompiled();
  renderEditor();
  try {
    const res = JSON.parse(compilerMod.compile_rattle(sourceInput.value));
    if (!res.ok) {
      const e = res.error;
      throw Error('Line ' + e.line + ', column ' + e.col + ' · ' + e.message + (e.suggestion ? ' · ' + e.suggestion : ''));
    }
    const bytes = fromBase64(res.wasm_base64);
    const host = createHost(bytes, ['2', '3']);
    compiled = res;
    compiledBytes = bytes;
    compiledVm = host;
    renderSummary(res, bytes);
    status('compileMetrics', fmt(bytes.length) + ' B · ' + res.obligations.length + ' claims');
    status('compileStatus', 'Compiled ' + res.contract_name + '. ' +
      (res.obligations.length ? 'Run Z3 to check the generated claims.' : 'No proof claims generated.'));
    renderCompiledTabs(res, bytes);
    $('compileProve').disabled = !res.obligations.length;
    $('compileDownload').disabled = $('compileReset').disabled = false;
    $('compileMethod').replaceChildren(...res.abi.methods.map((m, i) =>
      new Option('[' + m.opcode + '] ' + m.name + '(' + m.params.map(p => p.name).join(', ') + ') → ' + m.returns, String(i))));
    $('compileCallBox').hidden = !res.abi.methods.length;
    renderCompiledMethodForm();
    const first = res.abi.methods[0]?.name;
    status('compileVmStatus', first === 'seed' ? 'Run seed with the sample assets, then select state to inspect reserves.' :
      first === 'initialize' ? 'Run initialize once, then choose another method. Recompiling clears storage.' :
      'Each compile starts a fresh simulation with empty storage.');
    return res;
  } catch (e) {
    clearCompiled();
    status('compileMetrics', 'Compile error', true);
    status('compileStatus', e.message, true);
  }
}

sourceInput.oninput = () => {
  renderEditor();
  clearTimeout(compileTimer);
  compiled = null;
  studio.setAttribute('aria-busy', 'true');
  for (const panel of studio.querySelectorAll('.outputs, .output-files')) panel.inert = true;
  $('compileProve').disabled = $('compileDownload').disabled = true;
  $('viewClaims').hidden = true;
  $('compileClaims').replaceChildren();
  status('invariantEdit', '');
  status('compileStatus', 'Recompiling edits…');
  compileTimer = setTimeout(runBrowserCompile, 350);
};
$('compileRun').onclick = runBrowserCompile;
$('compileFmt').onclick = () => {
  const res = JSON.parse(compilerMod.format_rattle(sourceInput.value));
  if (!res.ok) {
    clearCompiled();
    status('compileStatus', 'Format error at line ' + res.error.line + ' · ' + res.error.message, true);
    return;
  }
  sourceInput.value = res.formatted;
  runBrowserCompile();
};
$('breakInvariant').onclick = () => {
  const id = $('compileTemplate').value;
  const changed = breakInvariant(sourceInput.value, id);
  if (!changed) {
    status('invariantEdit', 'Starter formula already changed. Reset Template to try the example again.');
    return;
  }
  sourceInput.value = changed.source;
  const result = runBrowserCompile();
  const lineHeight = parseFloat(getComputedStyle(sourceInput).lineHeight);
  sourceInput.scrollTo(0, Math.max(0, changed.line - 4) * lineHeight);
  status('invariantEdit', 'Line ' + changed.line + ' · ' + starters[id].change);
  if (result?.obligations.length) proveCompiled();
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
async function proveCompiled() {
  const build = compiled;
  if (!build) return;
  $('compileProve').disabled = true;
  $('viewClaims').hidden = true;
  status('compileStatus', 'Running Z3 on ' + build.obligations.length + ' generated claims…');
  $('compileClaims').replaceChildren();
  try {
    const { claims } = await api('/api/prove', { smt2: build.smt2 });
    // A template change or edit must invalidate the in-flight proof result.
    if (compiled !== build) return;
    if (claims.length !== build.obligations.length) throw Error('Incomplete proof response. Run Z3 again.');
    const passed = claims.filter(c => c.verdict === 'unsat').length;
    const failed = claims.filter(c => c.verdict === 'sat').length;
    const first = claims.findIndex(c => c.verdict === 'sat');
    // Only explain known rules on the exact starter or its demo mutation.
    const rules = sourceInput.value === starter.source || sourceInput.value === breakInvariant(starter.source, starter.id)?.source
      ? starters[starter.id].rules : {};
    const summary = failed ? 'Z3 found a counterexample (sat). ' + failed +
      (failed === 1 ? ' claim failed. ' : ' claims failed. ') +
      (rules[build.obligations[first].name] || build.obligations[first].name) :
      passed === claims.length ? 'Z3 proved all ' + passed + ' claims (unsat). No counterexample exists within the stated assumptions.' :
      'Z3 proved ' + passed + ' of ' + claims.length + ' claims. An unknown result is inconclusive.';
    status('compileStatus', summary, passed !== claims.length);
    $('compileClaims').innerHTML = '<h3>Proof results</h3><p class="small">Each claim expects unsat. A sat result means an allowed input breaks the rule.</p>' +
      claims.map((c, i) => {
        const claim = build.obligations[i];
        return '<div class="claim"><span><small>' + escape(claim.name) + '</small>' + escape(rules[claim.name] || claim.description) +
          '</span><code class="' + (c.verdict === 'unsat' ? 'good' : 'bad') + '">' + escape(c.verdict) + '</code></div>';
      }).join('');
    $('viewClaims').hidden = false;
  } catch (e) {
    if (compiled === build) status('compileStatus', e.message, true);
  } finally {
    if (compiled === build) $('compileProve').disabled = false;
  }
}
$('compileProve').onclick = proveCompiled;
$('viewClaims').onclick = () => {
  $('compileClaims').focus({ preventScroll: true });
  $('compileClaims').scrollIntoView({ block: 'start' });
};
$('compileMethod').onchange = renderCompiledMethodForm;
$('compileReset').onclick = () => {
  compiledStorage = {};
  clearReturnData();
  status('compileReceipt', 'Simulation storage cleared.');
  renderCompiledStorage();
};
$('compileExec').onclick = () => {
  if (!compiled || !compiledVm) return;
  clearReturnData();
  try {
    const method = compiled.abi.methods[Number($('compileMethod').value || 0)];
    const args = Array.from($('compileParams').querySelectorAll('input')).map(i => i.value.trim());
    const inputs = [String(method.opcode), ...args];
    const incoming = $('compileIncoming').value.split('\n').map(s => s.trim()).filter(Boolean).map(line => {
      const [block, tx, value, extra] = line.split(':').map(x => x.trim());
      if (!block || !tx || !value || extra !== undefined) throw Error('Incoming alkane must be block:tx:amount');
      return { block, tx, value };
    });
    const res = compiledVm.execute({ inputs, incoming_alkanes: incoming, storage: compiledStorage });
    compiledStorage = res.storage;
    const parts = [];
    if (res.ok) {
      parts.push(`OK · ${method.name}`);
      if (res.return_data_hex) {
        const raw = unhex(res.return_data_hex);
        $('returnData').hidden = false;
        status('returnHex', res.return_data_hex);
        if (raw.length === 16) parts.push('returned ' + fmt(u128(raw)));
        else if (raw.length === 96) {
          const pool = decodePool(raw, u128);
          status('assetA', pool.assetA);
          status('compiledReserveA', fmt(pool.reserveA));
          status('assetB', pool.assetB);
          status('compiledReserveB', fmt(pool.reserveB));
          status('compiledProduct', fmt(pool.product));
          $('compiledPool').hidden = false;
          parts.push('Pool state · 96 bytes · reserves in raw units');
        } else parts.push('returned ' + raw.length + ' bytes');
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
  if (view === 'compile') loadCompiler().catch(e => {
    status('compilerTag', 'Compiler unavailable', true);
    status('compileStatus', e.message, true);
  });
  if (view === 'mcp') connect();
  window.scrollTo(0, 0);
}

async function start() {
  const isLocal = location.hostname === '127.0.0.1' || location.hostname === 'localhost';
  const envBadge = document.querySelector('header .local');
  if (envBadge) envBadge.textContent = isLocal ? 'Local' : 'Test assets only';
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
