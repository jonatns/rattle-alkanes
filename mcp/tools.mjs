import { execFileSync } from 'node:child_process';
import { readFileSync, statSync, realpathSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { isDeepStrictEqual } from 'node:util';
import { root, contract, catalog, compilerProof, definition, wasm, sha256, gzipBytes, spec } from './catalog.mjs';
import { runZ3 } from './prove.mjs';

const maxBytes = 256 * 1024;
const text = description => ({ type: 'string', description });
const name = text('Contract ID from list_contracts, token or amm');
const base64 = text('Base64 encoded raw WASM, up to 256 KiB');
const uint = { type: 'string', pattern: '^[0-9]{1,39}$', description: 'Unsigned decimal u128' };
const object = (properties, required = []) => ({ type: 'object', properties, required, additionalProperties: false });
const exactlyOne = (...keys) => ({ oneOf: keys.map(key => ({ required: [key] })) });

export const tools = [
  {
    name: 'list_contracts', description: 'Discover local WASM builds, artifact sizes, estimated fees, hashes, ABI and recorded evidence.',
    inputSchema: object({}),
  },
  {
    name: 'read_contract', description: 'Read .rt source, ABI, compiler proof (dist/proof.smt2), independent math SMT2 models and recorded logs for a build.',
    inputSchema: object({ contract: name }, ['contract']),
  },
  {
    name: 'prove_math', description: 'Run Z3 on a contract’s independent math model (kind="math", default), compiler-generated proof (kind="compiler"), or custom SMT2. Unsat rules out counterexamples. Sat may be an intentional control in a math model.',
    inputSchema: { ...object({
      contract: name,
      kind: { type: 'string', enum: ['math', 'compiler'], description: 'Proof artifact to check for a contract: math (independent model, default) or compiler (dist/proof.smt2)' },
      smt2: text('Up to 64 KiB of constraint commands, 5 second timeout'),
    }), ...exactlyOne('contract', 'smt2') },
  },
  {
    name: 'simulate_alkane', description: 'Execute __execute in a local WASM host. Pass returned storage into the next call. No ledger or network effects.',
    inputSchema: { ...object({
      contract: name, wasm_base64: base64,
      inputs: { type: 'array', items: uint, description: 'Opcode followed by its arguments' },
      incoming_alkanes: { type: 'array', items: object({ block: uint, tx: uint, value: uint }, ['block', 'tx', 'value']) },
      storage: { type: 'object', additionalProperties: { type: 'string', pattern: '^([0-9a-fA-F]{2})*$' } },
      height: text('Simulated block height as a decimal u64, defaults to 880000'),
      self: object({ block: uint, tx: uint }, ['block', 'tx']),
    }, ['inputs']), ...exactlyOne('contract', 'wasm_base64') },
  },
  {
    name: 'verify_bytecode', description: 'Compare target bytes and SHA-256, decode __meta, and report the first differing byte (zero-based).',
    inputSchema: { ...object({
      reference: name, reference_base64: base64, target_base64: base64,
      target_hex: text('Hex encoded WASM bytes'), target_path: text('Local .wasm path. HTTP accepts files inside the repository only.'),
    }), allOf: [exactlyOne('reference', 'reference_base64'), exactlyOne('target_base64', 'target_hex', 'target_path')] },
  },
];

export function decode(s, format) {
  if (typeof s !== 'string') throw Error('Expected encoded WASM string');
  s = s.replace(/\s/g, '');
  if (format === 'hex') s = s.replace(/^0x/i, '');
  const bytes = Buffer.from(s, format);
  if (!bytes.length || bytes.length > maxBytes) throw Error('Expected 1 byte to 256 KiB of WASM');
  const valid = format === 'hex' ? bytes.toString('hex') === s.toLowerCase()
    : [bytes.toString('base64'), bytes.toString('base64').replace(/=+$/, '')].includes(s);
  if (!valid) throw Error('Invalid ' + format);
  return bytes;
}

function localWasm(path, http) {
  const file = realpathSync(resolve(root, path));
  if (!file.endsWith('.wasm') || (http && !file.startsWith(root))) throw Error('Invalid WASM path');
  const stat = statSync(file);
  if (!stat.isFile() || !stat.size || stat.size > maxBytes) throw Error('Expected a WASM file up to 256 KiB');
  return readFileSync(file);
}

function execute(bytes, call, self) {
  let output;
  try {
    output = execFileSync(process.execPath, ['--max-old-space-size=64', '--wasm-max-mem-pages=256',
      '--wasm-max-table-size=65536', join(root, 'mcp/execute.mjs')], {
      input: JSON.stringify({ wasm: bytes.toString('base64'), self, call }),
      timeout: 1500, killSignal: 'SIGKILL', maxBuffer: 2 * 1024 * 1024, stdio: 'pipe',
    });
  } catch (e) {
    throw Error(e.code === 'ETIMEDOUT' ? 'WASM timeout' : 'WASM execution limit exceeded');
  }
  const result = JSON.parse(output);
  if (result.error) throw Error(result.error);
  return result.value;
}

function inspect(bytes, readMeta) {
  const summary = { sha256: sha256(bytes), raw_bytes: bytes.length, gzip_bytes: gzipBytes(bytes) };
  try {
    return { ...summary, abi: readMeta(bytes), meta_error: null };
  } catch (e) {
    return { ...summary, abi: null, meta_error: e.message };
  }
}

// Each reader runs `__meta` under the limits its caller needs for those bytes.
export function compareBytes(ref, bytes, readReferenceMeta, readTargetMeta) {
  const match = ref.equals(bytes);
  let offset = null;
  if (!match) {
    offset = 0;
    while (ref[offset] === bytes[offset]) offset++;
  }
  const reference = inspect(ref, readReferenceMeta);
  const target = match ? reference : inspect(bytes, readTargetMeta);
  return {
    match, sha256_match: reference.sha256 === target.sha256, first_diff_offset: offset,
    abi_match: !!reference.abi && isDeepStrictEqual(reference.abi, target.abi), reference, target,
    gzip_method: 'Recompressed at gzip level 9. Catalog uses packaged .wasm.gz when available.',
  };
}

function compare(args, http) {
  const ref = args.reference !== undefined ? wasm(args.reference) : decode(args.reference_base64, 'base64');
  const bytes = args.target_path !== undefined ? localWasm(args.target_path, http)
    : args.target_hex !== undefined ? decode(args.target_hex, 'hex') : decode(args.target_base64, 'base64');
  const readMeta = b => execute(b);
  return compareBytes(ref, bytes, readMeta, readMeta);
}

export function checkArguments(available, tool, args) {
  const schema = available.find(t => t.name === tool)?.inputSchema;
  if (!schema) throw Error('Unknown tool');
  if (!args || typeof args !== 'object' || Array.isArray(args) ||
      Object.keys(args).some(k => !Object.hasOwn(schema.properties, k))) throw Error('Invalid tool arguments');
  for (const key of schema.required) if (!Object.hasOwn(args, key)) throw Error('Missing ' + key);
  for (const [key, prop] of Object.entries(schema.properties)) {
    if (Object.hasOwn(args, key) && prop.enum && !prop.enum.includes(args[key]))
      throw Error('Invalid ' + key + '; expected ' + prop.enum.join(' or '));
  }
  for (const rule of schema.allOf || [schema]) {
    if (!rule.oneOf) continue;
    const keys = rule.oneOf.map(o => o.required[0]);
    if (keys.filter(k => Object.hasOwn(args, k)).length !== 1) throw Error('Provide one of ' + keys.join(', '));
  }
}

export function callTool(tool, args = {}, { http = false } = {}) {
  checkArguments(tools, tool, args);
  switch (tool) {
    case 'list_contracts': return { contracts: catalog() };
    case 'read_contract': return contract(args.contract, true);
    case 'prove_math': {
      const builtin = args.contract !== undefined;
      if (!builtin && args.kind !== undefined) throw Error('Use kind only with contract');
      const kind = builtin ? (args.kind ?? 'math') : null;
      const source = builtin
        ? (kind === 'compiler' ? compilerProof(args.contract) : spec(args.contract))
        : args.smt2;
      if (!source) throw Error(`No ${kind} proof found for ${args.contract}`);
      const claims = runZ3(source, builtin, kind !== 'compiler');
      return { contract: args.contract ?? null, kind, claims, passed: builtin ? claims.every(c => c.passed) : null };
    }
    case 'simulate_alkane': {
      const { contract: id, wasm_base64, self, ...call } = args;
      const bytes = id !== undefined ? wasm(id) : decode(wasm_base64, 'base64');
      const address = id ? definition(id).regtest_id : null;
      return execute(bytes, call, self ? [self.block, self.tx] : (address || '2:3').split(':'));
    }
    case 'verify_bytecode': return compare(args, http);
  }
}
