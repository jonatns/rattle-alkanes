import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { appendFileSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { generate } from '../compiler/abi-gen.mjs';
import { extract } from '../compiler/splice.mjs';
import { readJSON, root, sha } from '../compiler/tools.mjs';
import { parse } from '../compiler/wat.mjs';

const temp = mkdtempSync(resolve(import.meta.dirname, '.ra-test-'));
const cli = resolve(import.meta.dirname, 'ra.mjs');
const verifier = resolve(root, 'packages/verifier/verify.mjs');
const env = {...process.env};
delete env.RATTLE_HOME;
delete env.RATTLE_WASM_HOME;

function node(args, failure, overrides = {}) {
  const result = spawnSync(process.execPath, args, {env: {...env, ...overrides}, encoding: 'utf8'});
  assert.equal(result.status, failure ? 1 : 0, result.stderr + result.stdout);
  if (failure) assert.match(result.stderr, failure);
  return result.stdout;
}
const ra = (...args) => node([cli, ...args]);
try {
  for (const kind of ['counter', 'token', 'amm']) {
    const dir = resolve(temp, kind);
    const dist = file => resolve(dir, 'dist', file);
    ra('new', dir, '--template', kind);
    assert.match(ra('build', dir), /2 sat\/vB/);
    assert.match(ra('prove', dir), /not_run_on_host/);
    const host = ra('test', dir);
    assert.match(host, /PASS/);
    console.log(host.trim());
    const file = dist(kind + '.wasm'), bytes = readFileSync(file);
    const receiptPath = dist('proof-receipt.json'), receipt = readJSON(receiptPath);
    assert.equal(receipt.rattle_proof_status, 'unrun');
    assert.equal(receipt.wasm_symbolic_check, 'verified');
    assert.equal(receipt.wasm_sha256, sha(bytes));
    assert.equal(receipt.wasm_bytes, bytes.length);
    assert.equal(receipt.gzip_bytes, readFileSync(file + '.gz').length);
    assert.equal(JSON.parse(ra('verify', file, '--dir', dir)).match, true);
    const {regions, capacity, maxReply} = readJSON(dist('layout.json'));
    let end = 0;
    for (const r of regions) {
      assert(r.start >= end && r.start === r.ptr - 4 && r.end === r.ptr + r.bytes);
      end = r.end;
    }
    assert(end <= 65536 && capacity >= maxReply + 256);
    const reply = regions.find(r => r.name === 'reply');
    assert.equal(reply.bytes, capacity);
    const wat = readFileSync(dist('adapter.wat'), 'utf8');
    assert(wat.includes(`(memory.fill (i32.const ${reply.ptr}) (i32.const 0) (i32.const ${capacity}))`));
    for (const fn of ['$ctx_load', '$load']) {
      assert(wat.includes('(i32.ne (call ' + fn + ' '));
      assert(!wat.includes('(drop (call ' + fn));
    }
    if (kind === 'amm') {
      assert.equal(maxReply, 177);
      assert.deepEqual(readJSON(dist('abi.json')), readJSON(resolve(root, 'amm/dist/abi.json')));
    }
    if (kind !== 'counter') continue;
    const {encode, decode} = await import(dist('client.mjs'));
    const n = (1n << 127n) + 17n, args = encode.increment(n);
    assert.deepEqual(Buffer.from(args.subarray(0, 16)), Buffer.from('01' + '00'.repeat(15), 'hex'));
    assert.equal(decode.increment(args.subarray(16)), n);
    assert.throws(() => encode.increment(-1n));
    assert.throws(() => encode.increment(1n << 128n));
    assert.throws(() => encode.increment(Number.MAX_SAFE_INTEGER + 1));
    assert.throws(() => decode.get(new Uint8Array(8)));
    assert.throws(() => encode.initialize(1));
    for (const form of [bytes.toString('base64'), '0x' + bytes.toString('hex')]) {
      assert.equal(JSON.parse(ra('verify', form, '--dir', dir)).match, true);
    }
    const mutant = resolve(temp, 'mutant.wasm');
    bytes[bytes.length - 1] ^= 1;
    writeFileSync(mutant, bytes);
    node([cli, 'verify', mutant, '--dir', dir], /bytecode mismatch/);
    const original = readFileSync(receiptPath);
    writeFileSync(receiptPath, JSON.stringify({...receipt, rattle_proof_status: 'verified'}));
    node([cli, 'verify', file, '--dir', dir], /checksum mismatch/);
    writeFileSync(receiptPath, original);
    node([cli, 'prove', dir], /rattle-run/, {RATTLE_HOME: resolve(temp, 'not-installed')});
    const deployed = JSON.parse(node([verifier, 'verify-deployed', file, '--dir', dir]));
    assert.equal(deployed.match, true);
    assert.equal(deployed.wasm_sha256, readJSON(receiptPath).wasm_sha256);
    appendFileSync(resolve(dir, 'src/main.rt'), '\n');
    node([cli, 'verify', file, '--dir', dir], /stale/);
    console.log('PASS byte identity, hex, base64, receipt, native runner failure and stale source checks');
  }

  const amm = resolve(root, 'amm/dist/amm.wasm');
  const verified = JSON.parse(node([verifier, amm]));
  assert.equal(verified.kernels[0].counterexample, 'unsat');
  const bytes = readFileSync(amm), fee = Buffer.from([0x42, 0xe5, 0x07]); // i64.const 997
  const i = bytes.indexOf(fee);
  assert(i >= 0 && i === bytes.lastIndexOf(fee));
  bytes[i + 1]++;
  const mutant = resolve(temp, 'amm-998.wasm');
  writeFileSync(mutant, bytes);
  assert(WebAssembly.validate(bytes));
  node([verifier, mutant], /Symbolic verification failed: quote/);
  console.log('PASS optimized AMM verified and 997 → 998 mutant rejected by Z3');

  const spec = readJSON(resolve(temp, 'counter/alkane.json'));
  const kernel = body => '(module (func $add (param i64 i64) (result i64) ' + body + '))';
  const nested = kernel('(; outer (; inner ;) ;) (i64.add (local.get 0) ;; )\n (local.get 1))');
  assert(extract(nested, spec.kernels).includes('kernel.add'));
  assert.throws(() => parse('(module (; unfinished'));
  for (const body of ['memory.size', '(i64.load (i32.const 1))', 'global.get 0',
    'i64.store', 'call_indirect', 'call $other', 'call $add']) {
    assert.throws(() => extract(kernel(body), spec.kernels));
  }
  assert.throws(() => extract(kernel('i64.const 0').replace('i64 i64', 'i64'), spec.kernels));
  spec.errors.limit = '⚠'.repeat(150);
  assert.equal(generate(spec).layout.maxReply, 474);
  spec.storage.extra = {key: '/blob', bytes: 65536};
  assert.throws(() => generate(spec), /one page/);
  console.log('PASS balanced extraction, signatures, purity, memory sizing and non-overlap');
} finally {
  rmSync(temp, {force: true, recursive: true});
}
