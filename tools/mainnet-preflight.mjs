#!/usr/bin/env node
// Local checks only. This command never opens a wallet, signs or broadcasts.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, dirname, join, relative, resolve } from 'node:path';
import { isDeepStrictEqual, parseArgs } from 'node:util';
import { gunzipSync } from 'node:zlib';
import { root, sha256 } from '../mcp/catalog.mjs';
import { word } from '../mcp/host.mjs';
import { runZ3 } from '../mcp/prove.mjs';

// A missing build must fail the gate, so don't discover releases by listing dist/.
const releases = [
  {
    id: 'token', name: 'Capped Token',
    path: 'contracts/token/dist/token.wasm', source: 'contracts/token/src/main.rt',
    overhead: 299, model: 'contracts/token/math/supply.smt2', unsat: 3, sat: 0,
  },
  {
    id: 'amm', name: 'Constant-Product AMM',
    path: 'contracts/amm/dist/amm.wasm', source: 'contracts/amm/src/main.rt',
    overhead: 436, limbs: true, model: 'contracts/amm/math/amm.smt2', unsat: 19, sat: 3,
  },
];
const limbsPath = 'contracts/amm/math/limbs.smt2';
const z3 = process.env.Z3 || (existsSync('/opt/homebrew/bin/z3') ? '/opt/homebrew/bin/z3' : 'z3');
const rates = [1, 2, 5, 10, 25, 50];
const blockers = [
  'Obtain an independent third-party security audit and verify fixes against the exact release.',
  'Pin the live mainnet Alkanes indexer version and hash. Replay and reconcile state, custody and refunds.',
  'Rehearse the full flow with test funds on Bitcoin signet or a compatible testnet.',
  'Review the offline PSBT on a hardware wallet, including outputs, reveal backup and absolute fee cap.',
  'Approve only a small-value canary. Verify indexed bytes, ID and balances before increasing exposure.',
];

// V8 checks module structure, indices and stack typing. Walk the binary independently
// for policy checks. Each sized section and function gets a bounded reader.
class Reader {
  constructor(bytes) {
    this.bytes = bytes;
    this.pos = 0;
  }
  get done() { return this.pos === this.bytes.length; }
  byte() {
    if (this.done) throw Error('Truncated WASM');
    return this.bytes[this.pos++];
  }
  take(length) {
    const start = this.pos;
    this.pos += length;
    if (this.pos > this.bytes.length) throw Error('Truncated WASM payload');
    return this.bytes.subarray(start, this.pos);
  }
  u32() {
    let value = 0;
    for (let shift = 0; shift <= 28; shift += 7) {
      const b = this.byte();
      if (shift === 28 && b > 15) throw Error('Invalid u32 LEB128');
      value += (b & 127) * 2 ** shift;
      if (b < 128) return value;
    }
  }
  skipSigned(bits) {
    // Signed values have already been range-checked by WebAssembly.validate.
    for (let shift = 0; shift < bits; shift += 7) if (this.byte() < 128) return;
    throw Error('Invalid signed LEB128');
  }
  sized() { return new Reader(this.take(this.u32())); }
  name() { return this.take(this.u32()).toString('utf8'); }
  integerType() {
    const type = this.byte();
    if (type === 0x7f) return 'i32';
    if (type === 0x7e) return 'i64';
    throw Error('Non-integer WASM type');
  }
  types() {
    const types = [];
    for (let n = this.u32(); n; n--) types.push(this.integerType());
    return types.join(',');
  }
}

const hostSignatures = new Map([
  ['__request_context', '->i32'], ['__load_context', 'i32->i32'],
  ['__request_storage', 'i32->i32'], ['__load_storage', 'i32,i32->i32'],
  ['__height', 'i32->'], ['abort', 'i32,i32,i32,i32->'],
]);

// Decode instructions, never search raw bytes. For example 0x40 can be the
// empty block type or a signed constant, and 0x43 can be a memory offset.
function instruction(body) {
  const op = body.byte();
  if (op === 0x40) throw Error('Forbidden memory.grow (0x40)');
  if ([0x2a, 0x2b, 0x38, 0x39, 0x43, 0x44].includes(op) ||
      (op >= 0x5b && op <= 0x66) || (op >= 0x8b && op <= 0xa6) ||
      (op >= 0xa8 && op <= 0xab) || (op >= 0xae && op <= 0xbf))
    throw Error(`Forbidden floating-point opcode 0x${op.toString(16)}`);

  if ([0x00, 0x01, 0x05, 0x0b, 0x0f, 0x1a, 0x1b, 0xa7, 0xac, 0xad].includes(op) ||
      (op >= 0x45 && op <= 0x5a) || (op >= 0x67 && op <= 0x8a) ||
      (op >= 0xc0 && op <= 0xc4)) return;
  if (op >= 0x02 && op <= 0x04) { // empty, integer result or a type index
    const first = body.bytes[body.pos];
    if (first >= 0x40 && first < 0x80 && ![0x40, 0x7e, 0x7f].includes(first))
      throw Error('Unsupported WASM block type');
    return body.skipSigned(33);
  }
  if (op === 0x41 || op === 0x42) return body.skipSigned(op === 0x41 ? 32 : 64);
  if (op === 0x0e) { // br_table, including the default target
    for (let n = body.u32() + 1; n; n--) body.u32();
    return;
  }
  if ([0x0c, 0x0d, 0x10, 0x3f].includes(op) || (op >= 0x20 && op <= 0x23))
    return body.u32(); // branch, direct call, memory.size, local or global index
  if (op === 0x1c) return body.types(); // typed select
  if (op >= 0x28 && op <= 0x3e) {
    assert(body.u32() < 64, 'Unsupported multi-memory addressing');
    return body.u32(); // offset
  }
  if (op === 0xfc) {
    const sub = body.u32();
    if (sub === 8 || sub === 10) body.u32(); // memory.init, memory.copy
    if (sub >= 8 && sub <= 11) return body.u32(); // also data.drop, memory.fill
    throw Error(`Unsupported WASM opcode 0xfc/${sub}`);
  }
  throw Error(`Unsupported WASM opcode 0x${op.toString(16)}`);
}

export function scanWasm(input) {
  const bytes = Buffer.from(input);
  const module = new Reader(bytes);
  assert(module.take(8).equals(Buffer.from('0061736d01000000', 'hex')), 'Invalid WASM magic or version');
  assert(WebAssembly.validate(bytes), 'Invalid WASM binary');
  const types = [], functions = [], imports = [], exports = [], entryPoints = new Set();
  let memory, bodies = 0;
  while (!module.done) {
    const id = module.byte(), section = module.sized();
    switch (id) {
      case 0: case 11: case 12: continue; // custom data, data segments, data count
      case 1:
        for (let n = section.u32(); n; n--) {
          assert(section.byte() === 0x60, 'Unsupported WASM type definition');
          types.push(`${section.types()}->${section.types()}`);
        }
        break;
      case 2:
        for (let n = section.u32(); n; n--) {
          const namespace = section.name(), name = section.name();
          const key = `${namespace}.${name}`;
          assert(namespace === 'env' && hostSignatures.has(name) && section.byte() === 0,
            'Unauthorized import ' + key);
          assert(!imports.includes(key), 'Duplicate import ' + key);
          assert(types[section.u32()] === hostSignatures.get(name), 'Wrong signature for ' + key);
          imports.push(key);
        }
        break;
      case 3:
        for (let n = section.u32(); n; n--) functions.push(types[section.u32()]);
        break;
      case 4: throw Error('Forbidden table section');
      case 5: {
        assert(section.u32() === 1, 'Expected one module-owned memory');
        const flags = section.u32();
        assert(flags <= 1, 'Expected unshared 32-bit memory');
        const initial = section.u32(), maximum = flags ? section.u32() : null;
        assert(initial >= 1 && initial <= 16, 'Initial memory must be 1..=16 pages');
        assert(maximum === null || maximum >= 512, 'Memory maximum blocks 512-page Alkanes host growth');
        memory = { initial, maximum };
        break;
      }
      case 6:
        for (let n = section.u32(); n; n--) {
          section.integerType();
          assert(section.byte() === 0, 'Forbidden mutable global');
          const op = section.byte();
          assert(op === 0x41 || op === 0x42, 'Expected integer global initializer');
          section.skipSigned(op === 0x41 ? 32 : 64);
          assert(section.byte() === 0x0b, 'Unsupported global initializer');
        }
        break;
      case 7:
        for (let n = section.u32(); n; n--) {
          const name = section.name(), kind = section.byte(), index = section.u32();
          if (name === 'memory') assert(kind === 2 && index === 0, 'Invalid memory export');
          else {
            assert(name === '__meta' || name === '__execute', 'Unexpected export ' + name);
            assert(kind === 0 && functions[index - imports.length] === '->i32', 'Wrong signature for ' + name);
            assert(!entryPoints.has(index), 'Aliased WASM entry points');
            entryPoints.add(index);
          }
          exports.push(name);
        }
        break;
      case 8: throw Error('Forbidden start section');
      case 9: throw Error('Forbidden element section');
      case 10:
        bodies = section.u32();
        for (let i = 0; i < bodies; i++) {
          const body = section.sized();
          for (let n = body.u32(); n; n--) {
            body.u32(); // number of locals of this type
            body.integerType();
          }
          while (!body.done) instruction(body);
        }
        break;
      default: throw Error('Unsupported WASM section ' + id);
    }
    assert(section.done, 'Trailing bytes in section ' + id);
  }
  assert(memory, 'Missing memory');
  assert(exports.length === 3 && bodies === functions.length, 'Expected memory, __meta and __execute exports');
  return { imports, exports, memory: { ...memory, localExecutionPages: memory.initial }, bodies };
}

function readManifest(dir) {
  const sums = new Map();
  for (const line of readFileSync(join(dir, 'SHA256SUMS'), 'utf8').split(/\r?\n/)) {
    if (!line) continue;
    const match = /^([a-f0-9]{64}) [ *](.+)$/i.exec(line);
    assert(match && !sums.has(match[2]), 'Malformed or duplicate SHA256SUMS entry');
    sums.set(match[2], match[1].toLowerCase());
  }
  return sums;
}

function verifyHash(sums, file, bytes) {
  const hash = sha256(bytes);
  assert(sums.get(file) === hash, `${file} missing or mismatched in SHA256SUMS (actual ${hash})`);
  return hash;
}

function pricing(packedBytes, overhead) {
  // One witness byte contributes one weight unit. Only a complete transaction
  // has a rounded vsize. Fixed overhead estimates follow mcp/catalog.mjs.
  const witnessVbytes = Math.ceil(packedBytes / 4);
  const fees = vbytes => Object.fromEntries(rates.map(rate => [rate, rate * vbytes]));
  return {
    witnessWeight: packedBytes, exactWitnessVbytes: packedBytes / 4, witnessVbytes,
    payloadFeeSats: fees(witnessVbytes), estimatedOverheadVbytes: overhead,
    estimatedDeployVbytes: overhead + witnessVbytes, estimatedDeployFeeSats: fees(overhead + witnessVbytes),
  };
}

// All guest execution, including __meta, runs under a hard process deadline.
function isolated(args, input) {
  return execFileSync(process.execPath, ['--max-old-space-size=64', '--wasm-max-mem-pages=16', ...args], {
    cwd: root, input, encoding: 'utf8',
    timeout: 2000, killSignal: 'SIGKILL', maxBuffer: 2 * 1024 * 1024, stdio: 'pipe',
  });
}

function runHost(bytes, call) {
  const output = isolated(['mcp/execute.mjs'], JSON.stringify({ wasm: bytes.toString('base64'), call }));
  const { value, error } = JSON.parse(output);
  if (error) throw Error(error);
  return value;
}

// mcp/host.mjs discards effects on abort. Replay the identical context in a
// second process to check the serialized u128 transfer and u32 write counts
// before that filtering. Only /supply exists in this fixture.
export function probeRevert(bytes) {
  const context = Buffer.concat(['2', '3', '2', '12', '0', '0', '999999'].map(word));
  const supply = Buffer.alloc(16);
  let aborts = 0;
  function buffer(p) {
    const mem = vm.exports.memory.buffer;
    return new Uint8Array(mem, p, new DataView(mem).getUint32(p - 4, true));
  }
  const storage = p => Buffer.from(buffer(p)).equals(Buffer.from('/supply')) ? supply : Buffer.alloc(0);
  const load = (p, data) => { buffer(p).set(data); return p; };
  const vm = new WebAssembly.Instance(new WebAssembly.Module(bytes), {
    env: {
      __request_context: () => context.length,
      __load_context: p => load(p, context),
      __request_storage: p => storage(p).length,
      __load_storage: (p, q) => load(q, storage(p)),
      __height: p => load(p, word('880000').subarray(0, 8)),
      abort: () => { aborts++; },
    },
  });
  const reply = buffer(vm.exports.__execute());
  assert(aborts === 1 && reply.length >= 20 && reply.subarray(0, 20).every(b => b === 0),
    'Expected exactly one abort and an empty serialized effects header');
}

// The limb file uses check-sat-using and a 45 s per-query budget. Neither
// fits runZ3's restricted command set / 5 s deadline. Allow only the reviewed
// file through this direct path. No --target input can select solver commands.
function runLimbs(source) {
  assert(sha256(source) === '0a20e9db59f340ff0186af2c9567fe656c2d315a92c9fb2963a00e4bca9143a1',
    'Review changed limbs.smt2 before updating its pinned SHA-256');
  const output = execFileSync(z3, ['-in', '-smt2', '-memory:512'], {
    input: source, encoding: 'utf8', timeout: 90000, killSignal: 'SIGKILL', stdio: 'pipe',
  });
  const lines = output.trim().split(/\r?\n/);
  const labels = [...source.matchAll(/^\(echo "([^"]+)"\)$/gm)].map(m => m[1]);
  assert(lines.length === 2 * labels.length, 'Unexpected or incomplete Z3 limb output');
  return labels.map((claim, i) => {
    assert(lines[2 * i] === claim, 'Missing Z3 label ' + claim);
    return { claim, verdict: lines[2 * i + 1], expected: 'unsat' };
  });
}

let cachedRa;
function getRaBinary() {
  if (!cachedRa) {
    try {
      const cargo = process.env.CARGO || 'cargo';
      const output = execFileSync(
        cargo,
        ['build', '--locked', '--quiet', '--message-format=json', '-p', 'rattle-alkanes-cli', '--bin', 'ra'],
        { cwd: root, encoding: 'utf8', timeout: 180000, maxBuffer: 16 * 1024 * 1024, stdio: ['ignore', 'pipe', 'pipe'] },
      );
      let executable;
      for (const line of output.split(/\r?\n/)) {
        if (!line.trim()) continue;
        const msg = JSON.parse(line);
        if (msg.reason === 'compiler-artifact' && msg.target?.name === 'ra' &&
            msg.target?.kind?.includes('bin') && msg.executable) {
          executable = msg.executable;
        }
      }
      assert(executable, 'cargo build did not report the ra executable path');
      cachedRa = { ok: true, bin: executable };
    } catch (error) {
      const detail = String(error.stderr || error.message).trim().slice(0, 400);
      cachedRa = { ok: false, error: new Error(`Pinned ra build failed: ${detail}`) };
    }
  }
  if (!cachedRa.ok) throw cachedRa.error;
  return cachedRa.bin;
}

function verifyProvenance(release, dir, wasmName) {
  const ra = getRaBinary();
  const sourcePath = resolve(root, release.source);
  const source = readFileSync(sourcePath);
  const staging = mkdtempSync(join(tmpdir(), 'ra-preflight-'));
  try {
    mkdirSync(join(staging, 'src'));
    writeFileSync(join(staging, 'src', 'main.rt'), source);
    try {
      execFileSync(ra, ['build', staging], {
        cwd: root, encoding: 'utf8', timeout: 30000, killSignal: 'SIGKILL', stdio: 'pipe',
      });
    } catch (error) {
      const detail = String(error.stderr || error.stdout || error.message).trim().slice(0, 400);
      throw Error(`ra build failed for ${release.source}: ${detail}`);
    }
    const artifacts = [wasmName, wasmName + '.gz', 'abi.json', 'proof.smt2', 'client.ts', 'SHA256SUMS'];
    for (const name of artifacts) {
      const expected = readFileSync(join(staging, 'dist', name));
      const actual = readFileSync(join(dir, name));
      assert(actual.equals(expected), `${name} does not match fresh ra build of ${release.source}`);
    }
    return {
      detail: `${release.source} reproduces ${artifacts.length} dist artifacts via cargo --locked`,
      source: release.source,
      sourceSha256: sha256(source),
      compiler: 'cargo --locked (ra)',
    };
  } finally {
    rmSync(staging, { recursive: true, force: true });
  }
}

function prove(path, unsat, sat, sums) {
  const raw = readFileSync(resolve(root, path));
  if (sums) verifyHash(sums, 'proof.smt2', raw);
  const source = raw.toString('utf8');
  const results = path === limbsPath ? runLimbs(source) : runZ3(source, !sums);
  // Built-in counts and the position of every control are independent of
  // the model's own labels. A generated ra proof must disprove every query.
  const theorems = unsat ?? results.length;
  assert(results.length === theorems + sat, `Expected ${theorems + sat} queries, got ${results.length}`);
  const claims = results.map(({ claim, verdict, expected }, i) => {
    const wanted = i < theorems ? 'unsat' : 'sat';
    assert((expected ?? wanted) === wanted, 'Unexpected control label on ' + claim);
    assert(verdict === wanted, `${claim} returned ${verdict}, expected ${wanted}`);
    return { claim, verdict, expected: wanted };
  });
  const detail = sat ? `${theorems} unsat, ${sat} sat (negative controls)` : `${theorems} unsat`;
  return { detail, sha256: sha256(raw), claims };
}

function audit(path, release, known = new Map()) {
  const file = resolve(root, path), dir = dirname(file);
  const gates = [];
  function check(name, test) {
    try {
      const result = test();
      gates.push({ name, passed: true, ...result });
      return result;
    } catch (error) {
      gates.push({ name, passed: false, detail: error.message });
    }
  }

  let bytes, abi, sums, reference = release;
  check('Artifact integrity', () => {
    bytes = readFileSync(file);
    reference ??= known.get(sha256(bytes));
    const packed = readFileSync(file + '.gz');
    abi = readFileSync(join(dir, 'abi.json'));
    sums = readManifest(dir);
    const rawSha256 = verifyHash(sums, basename(file), bytes);
    const gzipSha256 = verifyHash(sums, basename(file) + '.gz', packed);
    const abiSha256 = verifyHash(sums, 'abi.json', abi);
    assert(gunzipSync(packed, { maxOutputLength: bytes.length }).equals(bytes), 'gzip payload differs from raw WASM');
    const fees = pricing(packed.length, reference?.overhead ?? 299);
    return {
      detail: `${bytes.length} B raw, ${packed.length} B gzip, ${fees.exactWitnessVbytes} vB payload (rounded ${fees.witnessVbytes} vB)`,
      rawBytes: bytes.length, gzipBytes: packed.length, rawSha256, gzipSha256, abiSha256, fees,
    };
  });

  if (release) {
    check('Source provenance', () => verifyProvenance(release, dir, basename(file)));
  }

  const scan = check('Static WASM safety', () => {
    assert(bytes, 'No WASM to scan');
    const info = scanWasm(bytes);
    const limit = info.memory.maximum === null ? `${info.memory.initial} initial page, host-growable (>=512)` :
      `${info.memory.initial} initial, declared max ${info.memory.maximum} pages`;
    return { ...info, detail: `${info.imports.length} host imports, 3 exports, ${info.bodies} bodies, ${limit}, no floats or memory.grow` };
  });
  check('__meta ABI', () => {
    assert(scan, 'Unsafe or unavailable WASM, execution blocked');
    const meta = runHost(bytes);
    assert(abi && isDeepStrictEqual(meta, JSON.parse(abi)), '__meta differs from abi.json or ABI unavailable');
    assert(typeof meta?.contract === 'string' && Array.isArray(meta.methods), 'Invalid ABI');
    assert(!meta.methods.some(m => Number(m.opcode) === 999999), 'Opcode 999999 is declared in the ABI');
    return { detail: `${meta.contract}, ${meta.methods.length} methods match abi.json` };
  });
  check('Unknown opcode 999999', () => {
    assert(scan, 'Unsafe or unavailable WASM, execution blocked');
    // Supply fixture ensures contracts that read /supply early still reach opcode dispatch.
    const storage = { '/supply': '00'.repeat(16) };
    const result = runHost(bytes, { inputs: ['999999'], storage });
    assert(result.aborted && !result.ok, 'Expected abort');
    assert(result.error_message === 'unknown opcode', 'Unexpected abort reason ' + result.error_message);
    assert(!result.outgoing_alkanes.length && !Object.keys(result.storage_writes).length &&
      isDeepStrictEqual(result.storage, storage), 'Non-atomic revert');
    isolated(['--input-type=module', '-e',
      'import { readFileSync } from "node:fs"; import { probeRevert } from "./tools/mainnet-preflight.mjs"; probeRevert(readFileSync(0))',
    ], bytes);
    return { detail: 'Aborted, 0 serialized transfers, 0 writes, unchanged host storage' };
  });

  check('Z3 proof.smt2', () => {
    assert(sums, 'Missing manifest for proof.smt2');
    return prove(join(dir, 'proof.smt2'), undefined, 0, sums);
  });
  if (reference) {
    check('Z3 ' + reference.model, () => prove(reference.model, reference.unsat, reference.sat));
    if (reference.limbs && existsSync(join(root, limbsPath)))
      check('Z3 ' + limbsPath, () => prove(limbsPath, 15, 0));
  }
  return { name: release?.name ?? 'Target', path, sha256: bytes && sha256(bytes), gates };
}

function preflight(targets) {
  const contracts = releases.map(release => audit(release.path, release));
  const known = new Map(contracts.map((contract, i) => [contract.sha256, releases[i]]));
  for (const target of targets) contracts.push(audit(relative(root, resolve(target)), undefined, known));
  const gates = contracts.flatMap(contract => contract.gates);
  const passed = gates.filter(gate => gate.passed).length;
  const notes = [];
  if (!existsSync(join(root, limbsPath))) notes.push(limbsPath + ' absent, limb proofs not run');
  const incompatible = contracts.filter(c => c.gates.some(g => (g.memory?.maximum ?? Infinity) < 512));
  if (incompatible.length) notes.push(
    'The 512-page host growth in alkanes-rs ea38c87 exceeds the declared memory maximum of ' +
    incompatible.map(c => c.path).join(', ') + '. Block deployment to hosts with this requirement.');
  return {
    passed: passed === gates.length, mainnetReady: false,
    automatedGates: { passed, total: gates.length, contracts }, notes,
    externalMainnetBlockers: blockers,
  };
}

function printScorecard(report) {
  // Target paths, import names, metadata and diagnostic strings may be untrusted.
  const line = value => value.replace(/[\p{Cc}\p{Cf}\p{Zl}\p{Zp}]/gu, ' ').slice(0, 1024);
  const { passed, total, contracts } = report.automatedGates;
  console.log(`AUTOMATED GATES   ${passed}/${total} ${report.passed ? 'PASS' : 'FAIL'}`);
  for (const contract of contracts) {
    console.log(`\n${contract.name}  (${line(contract.path)})`);
    if (contract.sha256) console.log(`  SHA-256  ${contract.sha256}`);
    for (const { name, passed, detail, fees } of contract.gates) {
      console.log(`  ${passed ? 'PASS' : 'FAIL'}  ${name}  |  ${line(detail)}`);
      if (fees) {
        const estimates = rates.map(rate => `${rate}→${fees.payloadFeeSats[rate]}/${fees.estimatedDeployFeeSats[rate]}`);
        console.log(`        Est. deploy ${fees.estimatedDeployVbytes} vB incl. ~${fees.estimatedOverheadVbytes} vB overhead`);
        console.log('        sat/vB → payload/total sats   ' + estimates.join('  '));
      }
    }
  }
  console.log('\nEXTERNAL MAINNET BLOCKERS   HOLD');
  for (const note of report.notes) console.log('  NOTE  ' + line(note));
  for (const item of report.externalMainnetBlockers) console.log('  [ ] ' + item);
  console.log('No broadcast authorization. See docs/MAINNET_READINESS.md.');
}

if (import.meta.main ?? (process.argv[1] && resolve(process.argv[1]) === import.meta.filename)) {
  try {
    const { values } = parseArgs({ options: {
      json: { type: 'boolean' }, target: { type: 'string', multiple: true, default: [] },
    } });
    if (values.target.some(file => !file.endsWith('.wasm'))) throw Error('Expected --target <path.wasm>');
    const report = preflight(values.target);
    if (values.json) console.log(JSON.stringify(report, null, 2));
    else printScorecard(report);
    if (!report.passed) process.exitCode = 1;
  } catch (error) {
    if (process.argv.includes('--json')) console.log(JSON.stringify({ passed: false, mainnetReady: false, error: error.message }));
    else console.error(error.message);
    process.exitCode = 1;
  }
}
