import { createRequire } from 'node:module';
import { compilerProof, definition, spec, wasm } from '../mcp/catalog.mjs';
import { createHost } from '../mcp/host.mjs';
import { prepareSmt, readClaims } from '../mcp/prove.mjs';
import { checkArguments, compareBytes, decode, tools } from '../mcp/tools.mjs';

const require = createRequire(import.meta.url);
const maxBodyBytes = 1024 * 1024;
const z3TotalBudgetMs = 12_000;

// The local tools, minus the one argument that reads files.
export const hostedTools = tools.map(tool => {
  if (tool.name !== 'verify_bytecode') return tool;
  const { target_path, ...properties } = tool.inputSchema.properties;
  const [reference, target] = tool.inputSchema.allOf;
  const allOf = [reference, { oneOf: target.oneOf.filter(o => o.required[0] !== 'target_path') }];
  return { ...tool, inputSchema: { ...tool.inputSchema, properties, allOf } };
});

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

export async function runZ3Wasm(source, builtin = false, allowControls = true) {
  const { script, labels } = prepareSmt(source, builtin);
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
      output = await Z3.eval_smtlib2_string(ctx, script);
    } finally {
      Z3.del_context(ctx);
    }
    return readClaims(String(output), labels, builtin, allowControls);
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

const readMeta = bytes => createHost(bytes).meta();
const readUntrustedMeta = bytes => {
  validateUntrustedWasm(bytes);
  return readMeta(bytes);
};

export function verifyBytecode(args = {}) {
  if (args?.target_path !== undefined)
    throw Error('Local file paths are disabled on hosted deployments; use target_hex or target_base64');
  checkArguments(hostedTools, 'verify_bytecode', args);
  const builtin = args.reference !== undefined;
  const ref = builtin ? wasm(args.reference) : decode(args.reference_base64, 'base64');
  const bytes = args.target_hex !== undefined ? decode(args.target_hex, 'hex') : decode(args.target_base64, 'base64');
  return compareBytes(ref, bytes, builtin ? readMeta : readUntrustedMeta, readUntrustedMeta);
}

export async function proveMath(args = {}) {
  checkArguments(hostedTools, 'prove_math', args);
  const hasContract = args.contract !== undefined;
  if (!hasContract && args.kind !== undefined) throw Error('Use kind only with contract');
  const kind = hasContract ? (args.kind ?? 'math') : null;
  const source = hasContract
    ? (kind === 'compiler' ? compilerProof(args.contract) : spec(args.contract))
    : args.smt2;
  if (!source) throw Error(`No ${kind} proof found for ${args.contract}`);
  const claims = await runZ3Wasm(source, hasContract, kind !== 'compiler');
  return {
    contract: args.contract ?? null,
    kind,
    claims,
    passed: hasContract ? claims.every(c => c.passed) : null,
  };
}

export function simulateAlkane(args = {}) {
  checkArguments(hostedTools, 'simulate_alkane', args);
  const hasContract = args.contract !== undefined;
  const bytes = hasContract ? wasm(args.contract) : decode(args.wasm_base64, 'base64');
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
