import { existsSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { isDeepStrictEqual } from 'node:util';
import { gzipSync } from 'node:zlib';
import { validate } from '../compiler/abi-gen.mjs';
import { fields, parse, types } from '../compiler/wat.mjs';
import { readJSON, root, run, sha, writeJSON } from '../compiler/tools.mjs';
import { sourceHash } from '../compiler/splice.mjs';

const requireThat = (ok, message) => { if (!ok) throw Error(message); };
const code = fn => {
  let i = 1;
  while (Array.isArray(fn[i]) && ['type', 'param', 'result', 'local'].includes(fn[i][0])) i++;
  return fn.slice(i);
};

function unescapeData(str) {
  const bytes = [];
  for (let i = 1; i < str.length - 1; i++) {
    if (str[i] !== '\\') bytes.push(str.charCodeAt(i));
    else {
      const c = str[++i];
      const literal = {n: 10, t: 9, r: 13, '"': 34, "'": 39, '\\': 92}[c];
      if (literal !== undefined) bytes.push(literal);
      else {
        const value = Number('0x' + str.slice(i, i + 2));
        requireThat(Number.isInteger(value), 'Invalid WAT byte');
        bytes.push(value);
        i++;
      }
    }
  }
  return Buffer.from(bytes);
}

// Never instantiate an untrusted binary. Reconstruct only constant active data.
function metadata(module, meta) {
  const body = code(meta);
  requireThat(body.length === 2 && body[0] === 'i32.const', 'Expected constant __meta pointer');
  const ptr = Number(body[1]), memory = fields(module, 'memory');
  requireThat(memory.length === 1 && Number(memory[0][1]) >= 1 && Number(memory[0][1]) <= 256 &&
    !fields(module, 'start').length, 'Unsupported memory or start function');
  const bytes = Buffer.alloc(Number(memory[0][1]) * 65536);
  for (const [, offset, value] of fields(module, 'data')) {
    requireThat(offset[0] === 'i32.const' && value?.startsWith('"'), 'Unsupported data segment');
    bytes.set(unescapeData(value), Number(offset[1]));
  }
  const end = ptr + bytes.readUInt32LE(ptr - 4);
  requireThat(end <= bytes.length, 'Invalid __meta length');
  return JSON.parse(new TextDecoder('utf-8', {fatal: true}).decode(bytes.subarray(ptr, end)));
}

const builtins = {
  ConstantProduct: 'cli/templates/amm', Token: 'cli/templates/token', Counter: 'compiler/examples/counter',
};
function builtin(contract) {
  requireThat(Object.hasOwn(builtins, contract), 'Unknown ABI. Provide --dir with its manifest');
  return readJSON(resolve(root, 'packages', builtins[contract], 'alkane.json'));
}

export function verifyWasm(file, manifest) {
  run('wasm-validate', [file]);
  const module = parse(run('wasm2wat', ['--no-debug-names', file]));
  const functions = fields(module, 'import').filter(x => x[3][0] === 'func').map(() => null)
    .concat(fields(module, 'func'));
  const exports = new Map(fields(module, 'export').map(([, name, desc]) => [name.slice(1, -1), desc]));
  requireThat(exports.get('memory')?.[0] === 'memory', 'Missing exported memory');
  function lookup(name) {
    const desc = exports.get(name);
    requireThat(desc?.[0] === 'func' && functions[desc[1]], 'Missing function export ' + name);
    return Number(desc[1]);
  }
  const entry = lookup('__execute'), meta = lookup('__meta');
  for (const fn of [functions[entry], functions[meta]]) {
    requireThat(!types(fn, 'param').length && types(fn, 'result').join() === 'i32', 'Invalid entry signature');
  }
  const abi = metadata(module, functions[meta]);
  const spec = manifest ?? builtin(abi.contract);
  requireThat(isDeepStrictEqual(validate(spec), abi), 'Embedded __meta differs from expected ABI');

  const calls = fn => code(fn).flatMap((op, i, list) => op === 'call' ? [Number(list[i + 1])] : []);
  const dispatchCalls = calls(functions[entry]);
  const legacy = !manifest && abi.contract === 'ConstantProduct' && !exports.has('kernel.quote');
  const kernels = (legacy ? spec.kernels.slice(0, 1) : spec.kernels).map(kernel => {
    const signature = fn => fn && types(fn, 'param').join() === kernel.params.map(() => 'i64').join() &&
      types(fn, 'result').join() === 'i64';
    let index;
    if (legacy) {
      const candidates = functions.flatMap((fn, i) => signature(fn) ? [i] : []);
      requireThat(candidates.length === 1, 'Expected exactly one internal quote kernel');
      index = candidates[0];
      requireThat(dispatchCalls.filter(i => i === index).length === 2, 'Expected two internal quote calls');
    } else index = lookup('kernel.' + kernel.name);
    const fn = functions[index];
    requireThat(signature(fn), 'Wrong signature for ' + kernel.name);
    requireThat(!spec.methods.some(m => m.kernel === kernel.name) || dispatchCalls.includes(index),
      'Kernel disconnected from dispatcher: ' + kernel.name);
    const term = s => parse('(term ' + s + ')');
    const requires = term(kernel.requires), ensures = term(kernel.ensures);
    requireThat(requires.length === 2 && ensures.length === 2, 'Expected single SMT terms');
    return {...kernel, index, requires: requires[1], ensures: ensures[1],
      locals: types(fn, 'local').length, code: code(fn)};
  });
  requireThat(new Set(kernels.map(k => k.index)).size === kernels.length, 'Ambiguous kernel indices');
  const result = run('python3', [resolve(import.meta.dirname, 'verify-wasm.py')],
    {input: JSON.stringify(kernels), timeout: 70000 * kernels.length});
  return {contract: abi.contract, wasm_symbolic_check: 'verified', kernels: JSON.parse(result)};
}

export function checkMath(dir) {
  const path = resolve(dir, 'math');
  const files = readdirSync(path).filter(f => f.endsWith('.smt2')).sort();
  requireThat(files.length, 'No math/*.smt2 proofs');
  return files.map(file => {
    const output = run(process.env.Z3 || 'z3', ['-smt2', resolve(path, file)]);
    const verdicts = output.trim().split(/\r?\n/).filter(x => ['sat', 'unsat', 'unknown'].includes(x));
    const control = resolve(path, file + '.expected');
    const expected = existsSync(control) ? readFileSync(control, 'utf8').trim().split(/\s+/) : ['unsat'];
    requireThat(isDeepStrictEqual(expected, verdicts) && verdicts.includes('unsat') && !verdicts.includes('unknown'),
      'Unexpected Z3 verdicts for ' + file + ': ' + verdicts);
    return {file, verdicts};
  });
}

export function targetBytes(target) {
  if (Buffer.isBuffer(target)) return target;
  if (existsSync(target)) {
    const raw = readFileSync(target);
    if (raw[0] === 0) return raw;
    const text = raw.toString().trim();
    if (text.startsWith('{')) {
      const obj = JSON.parse(text);
      return decode(obj.hex ?? obj.base64 ?? obj.wasm);
    }
    return decode(text);
  }
  return decode(target);
}
function decode(value) {
  requireThat(typeof value === 'string', 'Expected wasm file, hex or base64');
  const data = value.replace(/^(0x|hex:|base64:)/, '');
  if (/^(?:[\da-f]{2})+$/i.test(data)) return Buffer.from(data, 'hex');
  requireThat(/^[\w+/]+={0,2}$/.test(data), 'Invalid base64 fixture');
  const bytes = Buffer.from(data, 'base64');
  requireThat(bytes.toString('base64').replace(/=+$/, '') === data.replace(/=+$/, ''), 'Invalid base64');
  return bytes;
}
export function compare(target, reference) {
  const actual = targetBytes(target), expected = readFileSync(reference);
  requireThat(actual.equals(expected) && sha(actual) === sha(expected),
    'Deployed bytecode mismatch. Expected ' + sha(expected) + ', got ' + sha(actual));
  return sha(actual);
}

export function evidence(dir) {
  const manifest = readJSON(resolve(dir, 'alkane.json'));
  validate(manifest);
  const artifact = manifest.artifact ?? manifest.name.toLowerCase();
  const file = resolve(dir, 'dist', artifact + '.wasm');
  const raw = readFileSync(file), compressed = readFileSync(file + '.gz');
  const info = readJSON(resolve(dir, 'dist/build.json'));
  const hash = sourceHash(dir);
  requireThat(info.source_sha256 === hash && info.wasm_sha256 === sha(raw) &&
    compressed.equals(gzipSync(raw, {level: 9})), 'Build is stale or modified. Run ra build');
  return {...verifyWasm(file, manifest), source_sha256: hash, wasm_sha256: sha(raw),
    wasm_bytes: raw.length, gzip_bytes: compressed.length, z3_checks: checkMath(dir)};
}

export function prove(dir) {
  const output = resolve(dir, 'dist/proof-receipt.json');
  rmSync(output, {force: true});
  const checks = evidence(dir);
  let status = 'unrun';
  if (process.env.RATTLE_HOME) {
    const runner = resolve(process.env.RATTLE_HOME, 'bin/rattle-run');
    run(runner, ['--proved', '--name', checks.contract.toLowerCase(), dir], {cwd: dir, stdio: 'inherit'});
    status = 'verified';
  }
  const receipt = {...checks, rattle_proof_status: status, verified_at: new Date().toISOString()};
  writeJSON(output, receipt);
  const sums = resolve(dir, 'dist/SHA256SUMS');
  const other = readFileSync(sums, 'utf8').split('\n').filter(s => s && !s.endsWith('  proof-receipt.json'));
  writeFileSync(sums, [...other, sha(readFileSync(output)) + '  proof-receipt.json'].join('\n') + '\n');
  return receipt;
}

export function verifyDeployed(target, dir, {createReceipt = false} = {}) {
  const manifest = readJSON(resolve(dir, 'alkane.json'));
  validate(manifest);
  const file = resolve(dir, 'dist', (manifest.artifact ?? manifest.name.toLowerCase()) + '.wasm');
  compare(target, file);
  const path = resolve(dir, 'dist/proof-receipt.json');
  if (!existsSync(path) && createReceipt) return {match: true, ...prove(dir)};
  const receipt = readJSON(path);
  const sums = readFileSync(resolve(dir, 'dist/SHA256SUMS'), 'utf8').split('\n');
  requireThat(sums.includes(sha(readFileSync(path)) + '  proof-receipt.json'), 'Receipt checksum mismatch');
  const {verified_at, rattle_proof_status, ...claims} = receipt;
  requireThat(['verified', 'recorded_log_only', 'unrun'].includes(rattle_proof_status) &&
    new Date(verified_at).toISOString() === verified_at && isDeepStrictEqual(claims, evidence(dir)),
    'Invalid proof receipt');
  return {match: true, ...receipt};
}

if (import.meta.main) {
  try {
    const [command, ...args] = process.argv.slice(2);
    const dir = args.includes('--dir') ? resolve(args[args.indexOf('--dir') + 1]) : null;
    if (command === 'verify-deployed') {
      if (dir) console.log(JSON.stringify(verifyDeployed(args[0], dir, {createReceipt: true}), null, 2));
      else {
        const [target, reference] = args;
        const hash = compare(target, reference);
        console.log(JSON.stringify({...verifyWasm(reference), match: true, wasm_sha256: hash}));
      }
    } else {
      const file = resolve(command);
      const result = verifyWasm(file, dir ? readJSON(resolve(dir, 'alkane.json')) : undefined);
      console.log(JSON.stringify({...result, wasm_sha256: sha(readFileSync(file))}, null, 2));
    }
  } catch (error) { console.error(error.message); process.exitCode = 1; }
}
