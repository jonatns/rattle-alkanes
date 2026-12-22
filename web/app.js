import { createHost, hex, u128, unhex, word } from './host.mjs';
import { auditStatus, breakInvariant, decodePool, deployEstimate, models, proofDescriptions, proofSummary, starters } from './guides.mjs';

const $ = id => document.getElementById(id);
const fmt = n => n.toLocaleString('en-US');
const pretty = data => JSON.stringify(data, null, 2);
const escape = s => String(s).replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;').replaceAll('"', '&quot;');
const token = 'token', amm = 'amm';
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

// The initial example is checked against the token starter in test.mjs.
// On each edit, prove the full starter and try one mint with the compiled bytes.
const demoSource = $('demoSource').textContent;
const demoGuide = $('demoGuide').textContent;
const demoAction = $('demoBreak').textContent;
let demoBroken = false;
function renderDemo() {
  const text = demoBroken ? breakInvariant(demoSource, 'token').source : demoSource;
  status('demoGuide', demoBroken ? 'Checking only the old supply lets this mint exceed the cap by 1,000 tokens.' : demoGuide);
  $('demoSource').innerHTML = text.split('\n').map(line => '<span>' + highlight(line) + '</span>').join('');
}
$('demoBreak').onclick = async () => {
  demoBroken = !demoBroken;
  renderDemo();
  $('demoBreak').disabled = true;
  $('demo').dataset.state = 'pending';
  status('demoTitle', 'Checking with Z3…');
  status('demoText', 'Compiling token…');
  $('demoSupply').hidden = true;
  $('demo').scrollIntoView({ block: 'nearest' });
  try {
    const { mod, templates } = await getCompiler();
    const source = templates.find(t => t.id === 'token').source;
    const build = JSON.parse(mod.compile_rattle(demoBroken ? breakInvariant(source, 'token').source : source));
    if (!build.ok) throw Error(build.error.message);
    const cap = 21000000n * 100000000n;
    const mint = createHost(fromBase64(build.wasm_base64), ['2', '3']).execute({
      inputs: ['77'], storage: { '/supply': hex(word(String(cap))) },
    });
    if (!mint.ok && mint.error_message !== 'supply cap reached') throw Error(mint.error_message);
    const supply = u128(unhex(mint.storage['/supply']));
    status('demoText', mint.ok ? 'Mint accepted' : 'Mint rejected', supply > cap);
    $('demoSupply').querySelector('strong').textContent = fmt(supply / 100000000n);
    $('demoSupply').hidden = false;

    const { claims } = await api('/api/prove', { smt2: build.smt2 });
    const result = proofSummary(claims, build.obligations.length);
    $('demo').dataset.state = result.state;
    status('demoTitle', result.text);
  } catch (e) {
    $('demo').dataset.state = 'unavailable';
    status('demoTitle', 'Check unavailable');
    if ($('demoSupply').hidden) status('demoText', e.message, true);
  } finally {
    $('demoBreak').textContent = demoBroken ? 'Restore original' : demoAction;
    $('demoBreak').disabled = false;
  }
};
renderDemo();
$('demoBreak').disabled = false;

for (const button of document.querySelectorAll('[data-pane]')) {
  button.onclick = () => showPane(button.dataset.pane);
}
function showPane(id) {
  for (const b of document.querySelectorAll('[data-pane]')) {
    b.setAttribute('aria-pressed', String(b.dataset.pane === id));
    $(b.dataset.pane).hidden = b.dataset.pane !== id;
  }
}
// One proof result. A missing verdict means Z3 has not run yet.
function claimRow(text, verdict, passed, label) {
  const word = label && passed ? 'caught' : { unsat: 'holds', sat: 'broken' }[verdict] || verdict || 'not run';
  return '<div class="claim"><span>' + (label ? '<small>' + escape(label) + '</small>' : '') + escape(text) + '</span><code class="' +
    (verdict ? passed ? 'good' : 'bad' : '') + '">' + escape(word) + '</code></div>';
}

let vm, storage, active, quote, previousK, proofKind = 'math';
function highlight(source) {
  // Escape the full source before inserting any of our own markup.
  return escape(source).replace(/(\/\/[^\n]*)|(&quot;[^\n]*?&quot;)|\b(\d+|[A-Z][A-Z_]+)\b|\b(alkane|storage|fn|pub|const|let|if|else|return|u64|u128|bool|true|false|bytes|pool_pair|liquidity_pool|requires|ensures|require|prove|opcode|incoming|total|old|transferred_self)\b/g,
    (text, comment, string, value) => {
      const kind = comment ? 'comment' : string ? 'string' : value ? 'value' : 'keyword';
      return '<span class="' + kind + '">' + text + '</span>';
    });
}
function renderProofMode() {
  const c = active;
  if (!c) return;
  for (const b of $('proofTabs').children) {
    const kind = b.dataset.proof;
    b.disabled = kind === 'compiler' ? !c.proof_smt2 : !c.smt2;
    b.setAttribute('aria-pressed', String(kind === proofKind));
  }
  status('proofGuide', proofKind === 'compiler'
    ? 'Run the checks the compiler generated from this example’s source.'
    : models[c.id].scope);
  status('proofSummary', '');
  $('claims').replaceChildren();
  $('prove').disabled = proofKind === 'compiler' ? !c.proof_smt2 : !c.smt2;
}
for (const b of $('proofTabs').children) {
  b.onclick = () => { proofKind = b.dataset.proof; renderProofMode(); };
}
function editor(c) {
  const files = [[c.source_path.split('/').at(-1), c.source]];
  if (c.proof_smt2) files.push(['dist/proof.smt2', c.proof_smt2]);
  if (c.smt2) files.push(['math/' + c.smt2_path.split('/').at(-1), c.smt2]);
  if (c.limbs_smt2) files.push(['math/limbs.smt2', c.limbs_smt2]);
  files.push(['abi.json', pretty(c.abi)]);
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
  proofKind = c.smt2 ? 'math' : 'compiler';
  renderProofMode();
}
$('prove').onclick = async () => {
  const c = active, kind = proofKind;
  $('prove').disabled = true;
  status('proofSummary', 'Running Z3…');
  $('claims').replaceChildren();
  try {
    const { claims, passed } = await api('/api/prove', { contract: c.id, kind });
    if (active !== c || proofKind !== kind) return;
    const rules = claims.filter(x => x.expected !== 'sat'), mistakes = claims.length - rules.length;
    status('proofSummary', !passed ? 'Some checks returned unexpected results.' :
      'All ' + rules.length + ' ' + (kind === 'compiler' ? 'compiler checks' : 'rules') + ' hold.' +
      (mistakes ? ' Z3 also caught all ' + mistakes + ' deliberate mistakes.' : ''), !passed);
    const descriptions = kind === 'compiler' ? proofDescriptions(c.proof_smt2) : null;
    const rows = claims.map((x, i) => {
      const key = x.claim.replace(/^CLAIM:\s*/, '');
      const text = kind === 'compiler' ? (Object.hasOwn(descriptions, key) ? descriptions[key] : key) : (models[c.id].claims[i] || x.claim);
      return claimRow(text, x.verdict, x.passed, x.expected === 'sat' && 'Deliberate mistake');
    }).join('');
    // Fold a long list away unless something needs attention.
    $('claims').innerHTML = passed && claims.length > 5 ?
      '<details><summary>See all ' + claims.length + ' checks</summary>' + rows + '</details>' : rows;
  } catch (e) {
    if (active === c && proofKind === kind) status('proofSummary', e.message, true);
  } finally { if (active === c && proofKind === kind) $('prove').disabled = false; }
};

const asset = (tx, value) => ({ block: '2', tx, value });
const exec = (inputs, incoming_alkanes = []) => vm.execute({ inputs, incoming_alkanes, storage });
const number = id => $(id).value.trim();
function refreshQuote() {
  quote = null;
  let text = 'Fund the pool first';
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
    status('supply', fmt(supply / 100000000n) + ' tokens');
    status('counter', fmt(mints) + ' / 21,000');
    $('progress').value = mints;
    $('init').disabled = !!current;
    $('mint').disabled = !current;
    return;
  }
  $('seed').disabled = $('seedA').disabled = $('seedB').disabled = !!current;
  const pool = current && decodePool(unhex(current), u128);
  const a = pool ? pool.reserveA : 0n, b = pool ? pool.reserveB : 0n, lp = pool ? pool.lpSupply : 0n;
  status('reserveA', fmt(a));
  status('reserveB', fmt(b));
  status('lpSupply', fmt(lp));
  status('product', fmt(a * b));
  const delta = previousK === null ? 0n : a * b - previousK;
  status('delta', (delta > 0n ? '+' : '') + fmt(delta), delta < 0n);
  previousK = pool ? a * b : null;
  $('addLiquidity').disabled = $('addA').disabled = $('addB').disabled = !pool;
  $('removeLiquidity').disabled = $('removeShares').disabled = !pool || lp <= 1000n;
  refreshQuote();
}
function transact(inputs, incoming, message) {
  try {
    const response = exec(inputs, incoming);
    storage = response.storage;
    const sent = response.outgoing_alkanes.map(a => 'sent ' + fmt(BigInt(a.value)) + ' units of ' + a.block + ':' + a.tx);
    status('receipt', response.ok ? [message, ...sent].join(' · ') :
      'Rejected: ' + response.error_message + '. Nothing changed.', response.aborted);
    renderState();
  } catch (e) { status('receipt', e.message, true); }
}
$('seed').onclick = () => transact(['0', '0'], [asset('1', number('seedA')), asset('2', number('seedB'))], 'Pool initialized');
$('direction').onchange = () => { $('minimum').value = '1'; refreshQuote(); };
$('amount').oninput = refreshQuote;
$('tight').onclick = () => { $('minimum').value = String(quote + 1n); };
$('swap').onclick = () => {
  transact(['1', number('minimum'), '0'], [asset($('direction').value === '0' ? '1' : '2', number('amount'))], 'Swap accepted');
};
$('addLiquidity').onclick = () => {
  transact(['4', '1', '0'], [asset('1', number('addA')), asset('2', number('addB'))], 'Liquidity added');
};
$('removeLiquidity').onclick = () => {
  const [block, tx] = active.regtest_id.split(':');
  transact(['5', '1', '1', '0'], [{ block, tx, value: number('removeShares') }], 'Liquidity removed');
};
$('init').onclick = () => transact(['0'], [], 'Started with zero supply');
$('mint').onclick = () => transact(['77'], [], 'Minted 1,000 tokens');
$('cap').onclick = () => {
  storage = { '/supply': hex(word('2100000000000000')) };
  transact(['77'], [], 'Mint accepted');
};
function reset() {
  storage = {};
  previousK = null;
  for (const [field, value] of Object.entries({
    seedA: '20000000', seedB: '40000000', amount: '1000000', minimum: '1', direction: '0',
    addA: '10000000', addB: '20000000', removeShares: '1000000',
  }))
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
  status('vmStatus', 'Loading…');
  status('storage', '');
  status('receipt', '');
  try {
    const bytes = await binary(c.id);
    if (active !== c) return;
    vm = createHost(bytes, c.regtest_id.split(':'));
    $('token').hidden = c.id !== token;
    $('pool').hidden = c.id === token;
    $('reset').disabled = false;
    reset();
    status('vmStatus', c.id === token ? 'Each mint adds 1,000 tokens until 21 million exist.' :
      'Swaps pay a 0.30% fee. Amounts are in the smallest unit.');
  } catch (e) { if (active === c) status('vmStatus', e.message, true); }
}

let verification = 0;
function clearComparison() {
  verification++;
  status('match', '');
  status('abi', 'Verify a file to list its methods.');
  $('compare').disabled = false;
}
function verifier(c) {
  clearComparison();
  status('refName', 'SHA-256 of ' + c.wasm_path.split('/').at(-1));
  status('refHash', c.sha256);
  const v = c.verification;
  const tests = c.logs['tests.log'] || '';
  const blocks = /Three mined regtest blocks replayed/.test(tests) ? 3 : tests.match(/PASS (\d+) blocks\. Final pool custody/)?.[1];
  const evidence = [
    ['Compiler proof', v.compiler_proof],
    ['Independent math', v.independent_math + '. ' + models[c.id].scope],
    ['Compiled code', v.wasm],
    ['Tests', v.execution],
    ...(blocks ? [['Block replay', blocks + ' Bitcoin regtest blocks, through a local indexer']] : []),
    ['Not covered', v.host],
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
    if (!source) throw Error('Choose a file or paste its bytes first.');
    const key = /^(0x)?[a-f0-9]+$/i.test(source) ? 'target_hex' : 'target_base64';
    const result = await api('/api/verify', { reference: $('verifyBuild').value, [key]: source });
    if (seq !== verification) return;
    const { match, target, first_diff_offset, abi_match } = result;
    $('match').innerHTML = `<h3 class="${match ? 'good' : 'bad'}">${match ? 'Exact match' : 'Not a match'}</h3>
      <p>${match ? 'Every byte is the same as our build.' : 'The first difference is at byte ' + fmt(first_diff_offset) + '.'}
      Your file is ${fmt(target.raw_bytes)} bytes${match ? '' : abi_match ? ' and has the same methods' : ' and has different methods'}.</p>
      <code>${target.sha256}</code>`;
    status('abi', target.meta_error || pretty(target.abi), !!target.meta_error);
  } catch (e) {
    if (seq === verification) {
      status('match', e.message, true);
      status('abi', 'Could not read the file.');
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
  verify_bytecode: { reference: amm, target_path: 'contracts/amm/dist/amm.wasm' },
};
const toolText = {
  list_contracts: 'List the contracts with their sizes, hashes and verification metadata.',
  read_contract: 'Read a contract’s .rt source, methods, compiler proof, math models and logs.',
  prove_math: 'Run Z3 on a contract’s math model, compiler proof, or your own formulas.',
  simulate_alkane: 'Call a contract in a local simulator. No network.',
  verify_bytecode: 'Compare a .wasm file with one of the builds.',
};
async function connect() {
  if (connected) return;
  $('test').disabled = true;
  try {
    const setup = await api('/api/setup');
    if (setup.hosted) examples.verify_bytecode = { reference: amm, target_hex: '0061736d01000000' };
    else {
      $('localServer').hidden = false;
      status('localClaude', 'claude mcp add --transport http rattle-alkanes ' + location.origin + '/mcp');
      status('localCodex', '[mcp_servers.rattle-alkanes]\ncommand = "node"\nargs = [' + JSON.stringify(setup.server) + ']');
    }
    await rpc('initialize', { protocolVersion: '2025-11-25', capabilities: {}, clientInfo: { name: 'playground', version: '1' } });
    await rpc('notifications/initialized');
    const { tools } = await rpc('tools/list');
    $('tools').innerHTML = tools.map(t =>
      `<div><dt>${escape(t.name)}</dt><dd>${escape(toolText[t.name] || t.description)}</dd></div>`).join('');
    $('tool').replaceChildren(...tools.map(t => new Option(t.name, t.name)));
    connected = true;
    $('tool').onchange();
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
const outputs = document.querySelector('.studio .outputs');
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

// One download, shared by the home page and the compiler page. Retry after a failure.
let compilerLoad;
function getCompiler() {
  compilerLoad ??= import('./compiler/rattle_alkanes_wasm.js').then(async mod => {
    await mod.default();
    return { mod, templates: JSON.parse(mod.list_templates()) };
  });
  compilerLoad.catch(() => { compilerLoad = undefined; });
  return compilerLoad;
}
async function loadCompiler() {
  if (compilerMod) return;
  status('compileStatus', 'Loading the compiler…');
  const { mod, templates } = await getCompiler();
  if (compilerMod) return;
  compilerMod = mod;
  const select = $('compileTemplate');
  select.replaceChildren(...templates.map(t => new Option(t.title, t.id)));
  select.value = 'token';
  select.onchange = $('resetTemplate').onclick = () => {
    const id = select.value;
    starter = templates.find(t => t.id === id);
    sourceInput.value = starter.source;
    sourceInput.scrollTo(0, 0);
    status('invariantEdit', '');
    runBrowserCompile();
  };
  for (const id of ['compileTemplate', 'compileFmt', 'rtEditor', 'resetTemplate', 'breakInvariant']) $(id).disabled = false;
  select.onchange();
}

async function renderSummary(res, bytes) {
  $('compileSummary').hidden = false;
  status('compileSize', fmt(bytes.length) + ' B');
  status('compileHash', res.sha256);
  const audit = auditStatus(res.audit);
  status('compileAudit', audit.label);
  $('compileAudit').className = audit.tone;
  $('auditDetails').hidden = res.audit == null;
  status('auditReport', res.audit?.checks?.map(c =>
    (c.passed ? '✓ ' : '✕ ') + c.name.replaceAll('_', ' ') + ' · ' + c.detail).join('\n') || pretty(res.audit) || '');
  status('compileCost', '…');
  status('compileEstimateNote', '');
  try {
    const { size, compressed, sats } = await deployEstimate(bytes);
    if (compiled !== res) return;
    status('compileCost', fmt(sats) + ' sats');
    status('compileEstimateNote', 'Estimated from ' + fmt(size) + (compressed ? ' bytes compressed' : ' bytes uncompressed') +
      ', for the reveal transaction only. This build is not audited.');
  } catch {
    if (compiled !== res) return;
    status('compileCost', '—');
    status('compileEstimateNote', 'Could not estimate the fee in this browser.');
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
  const defaults = {
    deadline: '0', dir: '0', dx: '1000000', amount_in: '1000000',
    min_out: '1', min_shares: '1', min_a: '1', min_b: '1',
  };
  for (const p of method.params) {
    const lbl = document.createElement('label');
    lbl.textContent = `${p.name} (${p.type})`;
    const inp = document.createElement('input');
    inp.dataset.param = p.name;
    inp.inputMode = 'numeric';
    inp.maxLength = 39;
    inp.value = defaults[p.name] ?? '10';
    lbl.append(inp);
    box.append(lbl);
  }
  const isAmmInit = method.name === 'initialize' && compiled.abi.methods.some(m => m.name === 'swap');
  if (isAmmInit || method.name === 'seed') $('compileIncoming').value = '2:1:20000000\n2:2:40000000';
  else if (method.name === 'swap') $('compileIncoming').value = '2:1:1000000';
  else if (method.name === 'add_liquidity') $('compileIncoming').value = '2:1:10000000\n2:2:20000000';
  else if (method.name === 'remove_liquidity') $('compileIncoming').value = '2:3:1000000';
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
  outputs.removeAttribute('aria-busy');
  outputs.inert = false;
  compiled = compiledBytes = compiledVm = null;
  compiledStorage = {};
  $('compileProve').disabled = $('compileDownload').disabled = $('compileReset').disabled = true;
  $('compileSummary').hidden = $('compileCallBox').hidden = $('auditDetails').hidden = true;
  $('compileTabs').replaceChildren();
  $('compileClaims').replaceChildren();
  for (const id of ['compileOutput', 'compileHash', 'compileEstimateNote', 'proofStatus']) status(id, '');
  status('compileReceipt', '');
  status('compileVmStatus', 'Fix the error to run this contract.');
  clearReturnData();
  renderCompiledStorage();
}

function runBrowserCompile() {
  if (!compilerMod) return;
  clearCompiled();
  renderEditor();
  status('templateDescription', sourceInput.value === starter.source ? starters[starter.id].description : '');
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
    status('compileStatus', 'Compiled ' + res.contract_name + ' to ' + fmt(bytes.length) + ' bytes.');
    renderClaims(res);
    if (!res.obligations.length) status('proofStatus', 'This contract has no rules to prove yet.');
    renderCompiledTabs(res, bytes);
    $('compileProve').disabled = !res.obligations.length;
    $('compileDownload').disabled = $('compileReset').disabled = false;
    $('compileMethod').replaceChildren(...res.abi.methods.map((m, i) =>
      new Option(m.name + ' · opcode ' + m.opcode, String(i))));
    $('compileCallBox').hidden = !res.abi.methods.length;
    renderCompiledMethodForm();
    const first = res.abi.methods[0]?.name;
    const isAmm = res.abi.methods.some(m => m.name === 'swap');
    status('compileVmStatus', (first === 'initialize' && isAmm) || first === 'seed'
      ? `Run ${first} first. It has sample tokens filled in.`
      : first === 'initialize' ? 'Run initialize first, then try another method.'
      : 'Editing the code clears storage.');
    return res;
  } catch (e) {
    clearCompiled();
    status('compileStatus', e.message, true);
  }
}

sourceInput.oninput = () => {
  renderEditor();
  clearTimeout(compileTimer);
  compiled = null;
  outputs.setAttribute('aria-busy', 'true');
  outputs.inert = true;
  $('compileProve').disabled = $('compileDownload').disabled = true;
  status('invariantEdit', '');
  status('compileStatus', 'Compiling…');
  compileTimer = setTimeout(runBrowserCompile, 350);
};
$('compileFmt').onclick = () => {
  const res = JSON.parse(compilerMod.format_rattle(sourceInput.value));
  if (!res.ok) {
    clearCompiled();
    status('compileStatus', 'Line ' + res.error.line + ' · ' + res.error.message, true);
    return;
  }
  sourceInput.value = res.formatted;
  runBrowserCompile();
};
$('breakInvariant').onclick = () => {
  const id = $('compileTemplate').value;
  const changed = breakInvariant(sourceInput.value, id);
  if (!changed) {
    status('invariantEdit', 'You already changed this line. Press Reset to start again.');
    return;
  }
  sourceInput.value = changed.source;
  const result = runBrowserCompile();
  const lineHeight = parseFloat(getComputedStyle(sourceInput).lineHeight);
  sourceInput.scrollTo(0, Math.max(0, changed.line - 4) * lineHeight);
  status('invariantEdit', 'Line ' + changed.line + ': ' + starters[id].change);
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
// Plain-English rules fit only the untouched starter or its demo mistake.
function starterRules() {
  return sourceInput.value === starter.source || sourceInput.value === breakInvariant(starter.source, starter.id)?.source
    ? starters[starter.id].rules || null : null;
}
// Show the rules a person wrote. Fold away the checks the compiler adds, unless one fails.
function renderClaims(build, results) {
  const rules = starterRules(), main = [], rest = [];
  build.obligations.forEach((claim, i) => {
    const verdict = results?.[i].verdict, passed = verdict === 'unsat';
    const written = Boolean(rules?.[claim.name]) || !/\.(no_overflow|no_div_zero|call_requires|compiled)\./.test(claim.name);
    const row = claimRow(rules?.[claim.name] || claim.description, verdict, passed);
    (written || verdict && !passed ? main : rest).push(row);
  });
  $('compileClaims').innerHTML = main.join('') + (rest.length ? '<details><summary>' + rest.length +
    (main.length ? ' more' : '') + ' automatic checks</summary>' + rest.join('') + '</details>' : '');
}
async function proveCompiled() {
  const build = compiled;
  if (!build) return;
  $('compileProve').disabled = true;
  $('proofStatus').classList.remove('good');
  status('proofStatus', 'Running Z3…');
  try {
    const { claims } = await api('/api/prove', { smt2: build.smt2 });
    // A template change or edit must invalidate the in-flight proof result.
    if (compiled !== build) return;
    const result = proofSummary(claims, build.obligations.length);
    status('proofStatus', result.text + '.', result.state === 'failed');
    $('proofStatus').classList.toggle('good', result.state === 'passed');
    renderClaims(build, claims);
  } catch (e) {
    if (compiled === build) status('proofStatus', e.message, true);
  } finally {
    if (compiled === build) $('compileProve').disabled = false;
  }
}
$('compileProve').onclick = proveCompiled;
$('compileMethod').onchange = renderCompiledMethodForm;
$('compileReset').onclick = () => {
  compiledStorage = {};
  clearReturnData();
  status('compileReceipt', 'Storage cleared.');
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
      if (!block || !tx || !value || extra !== undefined) throw Error('Write each token as block:tx:amount');
      return { block, tx, value };
    });
    const res = compiledVm.execute({ inputs, incoming_alkanes: incoming, storage: compiledStorage });
    compiledStorage = res.storage;
    const parts = [];
    if (res.ok) {
      parts.push(`${method.name} worked`);
      if (res.return_data_hex) {
        const raw = unhex(res.return_data_hex);
        $('returnData').hidden = false;
        status('returnHex', res.return_data_hex);
        if (raw.length === 16) parts.push('returned ' + fmt(u128(raw)));
        else if (raw.length === 112) {
          const pool = decodePool(raw, u128);
          status('assetA', pool.assetA);
          status('compiledReserveA', fmt(pool.reserveA));
          status('assetB', pool.assetB);
          status('compiledReserveB', fmt(pool.reserveB));
          status('compiledLpSupply', fmt(pool.lpSupply));
          status('compiledProduct', fmt(pool.product));
          $('compiledPool').hidden = false;
          parts.push('pool state below');
        } else parts.push('returned ' + raw.length + ' bytes');
      }
      for (const t of res.outgoing_alkanes) parts.push(`sent ${fmt(BigInt(t.value))} of ${t.block}:${t.tx}`);
    } else {
      parts.push(`Rejected: ${res.error_message}`);
    }
    status('compileReceipt', parts.join(' · '), res.aborted);
    renderCompiledStorage();
  } catch (e) {
    status('compileReceipt', e.message, true);
  }
};

const views = ['home', 'playground', 'compile', 'verify', 'mcp'];
let catalog;
async function loadCatalog() {
  const data = await api('/api/contracts');
  contracts = new Map(data.map(c => [c.id, c]));
  for (const select of ['playBuild', 'verifyBuild']) $(select).replaceChildren(...data.map(c => new Option(c.name, c.id)));
  $('playBuild').onchange = () => { location.hash = 'playground/' + $('playBuild').value; };
  $('verifyBuild').onchange = () => { location.hash = 'verify/' + $('verifyBuild').value; };
}
let visit = 0;
async function route() {
  const seq = ++visit;
  const [page, id] = location.hash.slice(1).split('/');
  const view = views.includes(page) ? page : 'home';
  const waits = view === 'playground' || view === 'verify';
  for (const name of views) $(name).hidden = view !== name || waits && !contracts;
  for (const link of document.querySelectorAll('nav a')) {
    if (link.hash === '#' + view) link.setAttribute('aria-current', 'page');
    else link.removeAttribute('aria-current');
  }
  window.scrollTo(0, 0);
  $('loading').hidden = !waits || !!contracts;
  if (waits) {
    try {
      status('loading', 'Loading contracts…');
      await (catalog ??= loadCatalog());
    } catch (e) {
      catalog = undefined;
      if (seq === visit) status('loading', e.message, true);
      return;
    }
    if (seq !== visit) return;
    $('loading').hidden = true;
    $(view).hidden = false;
    const select = $(view === 'playground' ? 'playBuild' : 'verifyBuild');
    if (contracts.has(id)) select.value = id;
    const c = contracts.get(select.value);
    if (view === 'playground') playground(c);
    else verifier(c);
  }
  if (view === 'compile') {
    try {
      await loadCompiler();
      const select = $('compileTemplate');
      if (seq === visit && starters[id] && select.value !== id) { select.value = id; select.onchange(); }
    } catch (e) { status('compileStatus', e.message, true); }
  }
  if (view === 'mcp') connect();
}
window.addEventListener('hashchange', route);
route();
