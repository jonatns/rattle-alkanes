import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { abi, encode, decode } from '../dist/client.mjs';

let context, stored = Buffer.alloc(0), aborted, fault;
const memory = () => Buffer.from(instance.exports.memory.buffer);
const read = p => Buffer.from(memory().subarray(p, p + memory().readUInt32LE(p - 4)));
function load(which, p, value) {
  assert.equal(read(p).length, value.length);
  value.copy(memory(), p);
  if (fault === which + ' length') memory().writeUInt32LE(value.length - 1, p - 4);
  return fault === which + ' pointer' ? p + 4 : p;
}
const {instance} = await WebAssembly.instantiate(readFileSync('dist/counter.wasm'), {env: {
  __request_context: () => context.length,
  __load_context: p => load('context', p, context),
  __request_storage(p) { assert.equal(read(p).toString(), '/count'); return stored.length; },
  __load_storage: (_, p) => load('storage', p, stored),
  abort() { aborted = true; },
}});
assert.deepEqual(JSON.parse(read(instance.exports.__meta())), abi);
function call(data, failure, hostFault) {
  context = Buffer.concat([Buffer.alloc(96), data]);
  aborted = false;
  fault = hostFault;
  const result = read(instance.exports.__execute());
  assert.deepEqual(result.subarray(0, 16), Buffer.alloc(16));
  assert.equal(aborted, Boolean(failure));
  if (failure) {
    assert.deepEqual(result.subarray(16, 24), Buffer.from('0000000008c379a0', 'hex'));
    assert.equal(result.subarray(24).toString(), failure);
    return;
  }
  const count = result.readUInt32LE(16);
  if (!count) return result.subarray(20);
  assert.equal(count, 1);
  assert.equal(result.readUInt32LE(20), 6);
  assert.equal(result.subarray(24, 30).toString(), '/count');
  assert.equal(result.readUInt32LE(30), 16);
  stored = result.subarray(34, 50);
  return result.subarray(50);
}
call(encode.get(), 'invalid storage');
decode.initialize(call(encode.initialize()));
assert.equal(decode.increment(call(encode.increment(42n))), 42n);
for (const type of ['pointer', 'length']) {
  call(encode.increment(1), 'invalid input', 'context ' + type);
  call(encode.increment(1), 'invalid storage', 'storage ' + type);
}
call(encode.initialize(), 'already initialized');
call(encode.increment(1n << 64n), 'counter limit exceeded');
call(encode.increment(1000000000), 'counter limit exceeded');
call(encode.increment(1).subarray(0, 16), 'invalid input');
assert.equal(decode.get(call(encode.get())), 42n);
assert.equal(decode.increment(call(encode.increment(999999958))), 1000000000n);
call(encode.increment(1), 'counter limit exceeded');
console.log('PASS counter host, abort safety, pointer and length guards');
