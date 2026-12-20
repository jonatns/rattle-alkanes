import { isDeepStrictEqual } from 'node:util';
import { createRequire } from 'node:module';
import { available, catalog, contract, definition, gzipBytes, sha256, spec, wasm } from '../mcp/catalog.mjs';
import { createHost } from '../mcp/host.mjs';

const require = createRequire(import.meta.url);
const maxBytes = 256 * 1024;
const maxBodyBytes = 1024 * 1024;
const maxSmtBytes = 64 * 1024;
const z3TotalBudgetMs = 12_000;

// Strict SMT-LIB2 command allowlist matching mcp/prove.mjs (no include or file I/O).
const allowedSmtCommands = new Set([
  'set-logic', 'declare-const', 'declare-fun', 'declare-sort', 'declare-datatype',
  'declare-datatypes', 'define-fun', 'define-sort', 'assert', 'push', 'pop',
  'check-sat', 'check-sat-assuming', 'reset', 'reset-assertions', 'exit',
]);

const allowedHostImports = new Set([
  '__request_context', '__load_context', '__request_storage',
  '__load_storage', '__height', 'abort',
]);

// Serialize all calls against the shared Emscripten Z3 WASM runtime (fixes P1 #10).
let z3Queue = Promise.resolve();
let z3Promise;
async function getZ3() {
  if (!z3Promise) {
    const { init } = require('z3-solver');
    z3Promise = init();
  }
  return z3Promise;
}

function enqueueZ3(fn) {
  const next = z3Queue.then(fn, fn);
  z3Queue = next.catch(() => {});
  return next;
}

function parseSmt(source, builtin) {
  const commands = [];
  const labels = [];
  let start = 0;
  let depth = 0;
  let label;
  for (let i = 0; i < source.length; i++) {
    const c = source[i];
    if (c === ';') {
      while (i < source.length && !/[\r\n]/.test(source[i])) i++;
    } else if (c === '(') {
      if (!depth++) start = i;
    } else if (c === ')' && depth) {
      if (--depth) continue;
      const cmd = source.slice(start, i + 1);
      const name = /^\(\s*([a-z-]+)(?=[\s)])/u.exec(cmd)?.[1];
      if (name === 'echo') {
        const match = /^\(\s*echo\s+"([^"]*)"\s*\)$/.exec(cmd);
        if (!match) throw Error('Expected a simple echo label');
        label = match[1];
        continue;
      }
      if (name === 'set-option' && /^\(\s*set-option\s+:timeout\s+\d+\s*\)$/.test(cmd)) continue;
      if (!allowedSmtCommands.has(name) && !(builtin && name === 'get-value')) {
        throw Error('Unsupported SMT2 command: ' + (name ?? 'invalid syntax'));
      }
      if (name.startsWith('check-sat')) {
        labels.push(label || 'Query ' + (labels.length + 1));
        label = undefined;
      }
      commands.push(cmd);
    } else if (!depth && !/\s/.test(c)) {
      throw Error('Expected SMT2 commands');
    } else if (c === '"' || c === '|') {
      while (source[++i] !== c) {
        if (i >= source.length || source[i] === '\\') throw Error('Invalid SMT2 string or symbol');
      }
    }
  }
  if (depth || !labels.length || labels.length > 128) {
    throw Error('Expected 1–128 complete SMT2 queries');
  }
  return { commands, labels };
}

export async function runZ3Wasm(source, builtin = false) {
  if (typeof source !== 'string' || Buffer.byteLength(source) > maxSmtBytes || source.includes('\0')) {
    throw Error('Expected an SMT2 string up to 64 KiB');
  }
  const { commands, labels } = parseSmt(source.replace(/\r\n?/g, '\n'), builtin);
  const startedAt = Date.now();
  return enqueueZ3(async () => {
    const remaining = z3TotalBudgetMs - (Date.now() - startedAt);
    if (remaining <= 500) {
      throw Object.assign(Error('Z3 queue budget exceeded; retry shortly'), { status: 503 });
    }
    const perQueryTimeout = Math.min(5000, Math.max(500, Math.floor(remaining)));
    const { Z3 } = await getZ3();
    const cfg = Z3.mk_config();
    Z3.set_param_value(cfg, 'timeout', String(perQueryTimeout));
    const ctx = Z3.mk_context(cfg);
    Z3.del_config(cfg);
    let output;
    try {
      output = await Z3.eval_smtlib2_string(ctx, commands.join('\n'));
    } finally {
      Z3.del_context(ctx);
    }
    const verdicts = String(output).match(/^(?:unsat|sat|unknown)$/gm) ?? [];
    if (verdicts.length !== labels.length || /^\(error/m.test(String(output))) {
      throw Error('Incomplete Z3 response');
    }
    return labels.map((claim, i) => {
      const verdict = verdicts[i];
      if (!builtin) return { claim, verdict };
      const expected = /expect sat|^control:/i.test(claim) ? 'sat' : 'unsat';
      return { claim, verdict, expected, passed: verdict === expected };
    });
  });
}

// Fast structural gate before instantiating caller-supplied WASM on hosted routes (P1 #8).
function validateUntrustedWasm(bytes) {
  if (!WebAssembly.validate(bytes)) throw Error('Invalid WebAssembly bytecode');
  const u32 = (buf, state) => {
    let val = 0, shift = 0;
    while (state.p < buf.length && shift <= 28) {
      const b = buf[state.p++];
      val |= (b & 0x7f) << shift;
      if ((b & 0x80) === 0) return val >>> 0;
      shift += 7;
    }
    throw Error('Malformed LEB128 integer');
  };
  const state = { p: 8 };
  const dec = new TextDecoder('utf-8', { fatal: true });
  while (state.p < bytes.length) {
    const id = bytes[state.p++];
    const size = u32(bytes, state);
    const end = state.p + size;
    if (end > bytes.length) throw Error('Truncated WASM section');
    if (id === 4) throw Error('Table section is forbidden on hosted runtime');
    if (id === 8) throw Error('Start section is forbidden on hosted runtime');
    if (id === 9) throw Error('Element section is forbidden on hosted runtime');
    if (id === 2) {
      const n = u32(bytes, state);
      for (let i = 0; i < n; i++) {
        const mLen = u32(bytes, state);
        const mod = dec.decode(bytes.subarray(state.p, state.p + mLen));
        state.p += mLen;
        const nLen = u32(bytes, state);
        const name = dec.decode(bytes.subarray(state.p, state.p + nLen));
        state.p += nLen;
        const kind = bytes[state.p++];
        if (kind !== 0 || mod !== 'env' || !allowedHostImports.has(name)) {
          throw Error(`Unauthorized WASM import ${mod}.${name}`);
        }
        u32(bytes, state);
      }
    } else if (id === 5) {
      const n = u32(bytes, state);
      if (n !== 1) throw Error('Expected exactly one memory');
      const flags = u32(bytes, state);
      if (flags > 1) throw Error('Expected unshared 32-bit memory');
      const initial = u32(bytes, state);
      if (initial > 16) throw Error('Initial memory exceeds 16 pages');
      if (flags) u32(bytes, state);
    }
    state.p = end;
  }
}

function decodeWasmString(s, format) {
  if (typeof s !== 'string') throw Error('Expected encoded WASM string');
  s = s.replace(/\s/g, '');
  if (format === 'hex') s = s.replace(/^0x/i, '');
  const bytes = Buffer.from(s, format);
  if (!bytes.length || bytes.length > maxBytes) throw Error('Expected 1 byte to 256 KiB of WASM');
  const valid = format === 'hex'
    ? bytes.toString('hex') === s.toLowerCase()
    : [bytes.toString('base64'), bytes.toString('base64').replace(/=+$/, '')].includes(s);
  if (!valid) throw Error('Invalid ' + format);
  return bytes;
}

function inspectWasm(bytes, trusted = false) {
  const summary = { sha256: sha256(bytes), raw_bytes: bytes.length, gzip_bytes: gzipBytes(bytes) };
  try {
    if (!trusted) validateUntrustedWasm(bytes);
    const host = createHost(bytes);
    return { ...summary, abi: host.meta(), meta_error: null };
  } catch (e) {
    return { ...summary, abi: null, meta_error: e.message };
  }
}

export function verifyBytecode(args = {}) {
  const hasRef = args.reference !== undefined;
  const hasRefB64 = args.reference_base64 !== undefined;
  if (Number(hasRef) + Number(hasRefB64) !== 1) {
    throw Error('Provide one of reference, reference_base64');
  }
  if (args.target_path !== undefined) {
    throw Error('Local file paths are disabled on hosted deployments; use target_hex or target_base64');
  }
  const hasHex = args.target_hex !== undefined;
  const hasB64 = args.target_base64 !== undefined;
  if (Number(hasHex) + Number(hasB64) !== 1) {
    throw Error('Provide one of target_hex, target_base64');
  }

  const ref = hasRef ? wasm(args.reference) : decodeWasmString(args.reference_base64, 'base64');
  const bytes = hasHex ? decodeWasmString(args.target_hex, 'hex') : decodeWasmString(args.target_base64, 'base64');
  const match = ref.equals(bytes);
  let offset = null;
  if (!match) {
    offset = 0;
    while (ref[offset] === bytes[offset]) offset++;
  }
  const reference = inspectWasm(ref, hasRef);
  const target = match ? reference : inspectWasm(bytes, false);
  return {
    match,
    sha256_match: reference.sha256 === target.sha256,
    first_diff_offset: offset,
    abi_match: !!reference.abi && isDeepStrictEqual(reference.abi, target.abi),
    reference,
    target,
    gzip_method: 'Recompressed at gzip level 9. Catalog uses packaged .wasm.gz when available.',
  };
}

export async function proveMath(args = {}) {
  const hasContract = args.contract !== undefined;
  const hasSmt = args.smt2 !== undefined;
  if (Number(hasContract) + Number(hasSmt) !== 1) {
    throw Error('Provide one of contract, smt2');
  }
  const claims = await runZ3Wasm(hasContract ? spec(args.contract) : args.smt2, hasContract);
  return {
    contract: args.contract ?? null,
    claims,
    passed: hasContract ? claims.every(c => c.passed) : null,
  };
}

export function simulateAlkane(args = {}) {
  const hasContract = args.contract !== undefined;
  const hasWasm = args.wasm_base64 !== undefined;
  if (Number(hasContract) + Number(hasWasm) !== 1) {
    throw Error('Provide one of contract, wasm_base64');
  }
  const bytes = hasContract ? wasm(args.contract) : decodeWasmString(args.wasm_base64, 'base64');
  if (!hasContract) validateUntrustedWasm(bytes);
  const address = hasContract ? definition(args.contract).regtest_id : null;
  const self = args.self ? [args.self.block, args.self.tx] : (address || '2:3').split(':');
  const host = createHost(bytes, self);
  return host.execute({
    inputs: args.inputs,
    incoming_alkanes: args.incoming_alkanes ?? [],
    storage: args.storage ?? {},
    height: args.height ?? '880000',
  });
}

export async function readJsonBody(req) {
  const ct = req.headers?.['content-type'] ?? '';
  if (!/^application\/json(?:\s*;|$)/i.test(ct)) {
    throw Object.assign(Error('Expected application/json'), { status: 415 });
  }
  if (req.body !== undefined && req.body !== null) {
    if (typeof req.body === 'string') {
      if (Buffer.byteLength(req.body) > maxBodyBytes) {
        throw Object.assign(Error('Body exceeds 1 MiB'), { status: 413 });
      }
      return JSON.parse(req.body);
    }
    if (typeof req.body === 'object') {
      if (Buffer.byteLength(JSON.stringify(req.body)) > maxBodyBytes) {
        throw Object.assign(Error('Body exceeds 1 MiB'), { status: 413 });
      }
      return req.body;
    }
  }
  const chunks = [];
  let size = 0;
  for await (const chunk of req) {
    size += chunk.length;
    if (size > maxBodyBytes) {
      throw Object.assign(Error('Body exceeds 1 MiB'), { status: 413 });
    }
    chunks.push(chunk);
  }
  return JSON.parse(Buffer.concat(chunks).toString('utf8'));
}

export function sendJson(res, status, data) {
  res.statusCode = status;
  res.setHeader('Content-Type', 'application/json; charset=utf-8');
  res.setHeader('Cache-Control', 'no-store');
  res.end(JSON.stringify(data));
}

export { available, catalog, contract };
