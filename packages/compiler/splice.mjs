import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { gzipSync } from 'node:zlib';
import { emit } from './abi-gen.mjs';
import { fields, parse, print, types } from './wat.mjs';
import { run, sha, writeJSON } from './tools.mjs';

const allowed = new Set(('param result local i32 i64 local.get local.set local.tee ' +
  'block if then else end br br_if return unreachable nop select drop').split(' '));
for (const type of ['i32', 'i64']) {
  for (const op of 'const add sub mul div_u rem_u eq ne eqz lt_u le_u gt_u ge_u and or xor shl shr_u'.split(' ')) {
    allowed.add(type + '.' + op);
  }
}

export function extract(source, kernels) {
  const module = parse(source);
  if (module[0] !== 'module') throw Error('Expected WAT module');
  const renamed = new Map(), selected = [];
  for (const {name, params} of kernels) {
    const candidates = fields(module, 'func').filter(fn => ['$main::' + name, '$' + name].includes(fn[1]));
    if (candidates.length !== 1) throw Error('Expected exactly one kernel ' + name);
    const [fn] = candidates;
    if (types(fn, 'param').join() !== params.map(() => 'i64').join() || types(fn, 'result').join() !== 'i64') {
      throw Error('Invalid signature for ' + name);
    }
    renamed.set(fn[1], '$kernel.' + name);
    selected.push(fn);
  }
  // Only already-linked callees are allowed. This also excludes recursion.
  const linked = new Set();
  function rewrite(list) {
    return list.map((token, i) => {
      if (Array.isArray(token)) return rewrite(token);
      if (token === 'call') {
        if (!linked.has(list[i + 1])) throw Error('Undeclared or recursive kernel call');
      } else if (list[i - 1] === 'call') return renamed.get(token);
      else if (!allowed.has(token) && !token.startsWith('$') && !/^-?(?:[0-9_]+|0x[\da-f_]+)$/i.test(token)) {
        throw Error('Impure or unsupported kernel instruction ' + token);
      }
      return token;
    });
  }
  return selected.map(fn => {
    const body = rewrite(fn.slice(2).filter(t => !Array.isArray(t) || !['type', 'export'].includes(t[0])));
    linked.add(fn[1]);
    return '  ' + print(['func', renamed.get(fn[1]), ['export', '"' + renamed.get(fn[1]).slice(1) + '"'], ...body]);
  }).join('\n');
}

export function sourceHash(dir) {
  const paths = ['alkane.json', 'kernel.wat'];
  for (const folder of ['src', 'proofs', 'math']) {
    const path = resolve(dir, folder);
    if (existsSync(path)) for (const file of readdirSync(path, {recursive: true})) {
      if (/\.(rt|antt|smt2|expected)$/.test(file)) paths.push(folder + '/' + file);
    }
  }
  return sha(JSON.stringify(paths.sort().filter(p => existsSync(resolve(dir, p)))
    .map(p => [p, sha(readFileSync(resolve(dir, p)))])));
}

export function compile(dir, output) {
  const {manifest, wat} = emit(dir, output);
  const artifact = manifest.artifact ?? manifest.name.toLowerCase();
  const name = suffix => resolve(output, artifact + suffix);
  let source;
  if (process.env.RATTLE_WASM_HOME) {
    run(resolve(process.env.RATTLE_WASM_HOME, 'bin/rattle-wasm-build'),
      [resolve(dir, 'src/main.rt'), name('.kernel.wasm')], {cwd: dir});
    source = run('wasm2wat', [name('.kernel.wasm')]);
    rmSync(name('.kernel.wasm'));
  } else source = readFileSync(resolve(dir, 'kernel.wat'), 'utf8');
  const functions = extract(source, manifest.kernels);
  writeFileSync(name('.wat'), wat.replace('  ;; KERNELS', () => functions));
  run('wat2wasm', [name('.wat'), '-o', name('.raw.wasm')]);
  // Preserve the call edges from __execute to the kernels checked after optimization.
  run('wasm-opt', ['--enable-bulk-memory', '-Oz', '-imcbs', '1', name('.raw.wasm'), '-o', name('.wasm')]);
  rmSync(name('.raw.wasm'));
  run('wasm-validate', [name('.wasm')]);
  const bytes = readFileSync(name('.wasm')), gzip = gzipSync(bytes, {level: 9});
  writeFileSync(name('.wasm.gz'), gzip);
  const info = {artifact, source_sha256: sourceHash(dir), wasm_sha256: sha(bytes),
    wasm_bytes: bytes.length, gzip_bytes: gzip.length,
    kernel_source: process.env.RATTLE_WASM_HOME ? 'rattle-wasm' : 'kernel.wat'};
  writeJSON(resolve(output, 'build.json'), info);
  const sums = readdirSync(output).sort().map(file => sha(readFileSync(resolve(output, file))) + '  ' + file);
  writeFileSync(resolve(output, 'SHA256SUMS'), sums.join('\n') + '\n');
  return info;
}

export function build(dir) {
  const output = resolve(dir, 'dist');
  const stage = mkdtempSync(resolve(dir, '.ra-build-'));
  try {
    const info = compile(dir, stage);
    mkdirSync(output, {recursive: true});
    rmSync(resolve(output, 'proof-receipt.json'), {force: true});
    for (const file of readdirSync(stage)) renameSync(resolve(stage, file), resolve(output, file));
    return info;
  } finally { rmSync(stage, {recursive: true, force: true}); }
}

if (import.meta.main) console.log(build(resolve(process.argv[2] ?? '.')));
