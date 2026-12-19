import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { encode, decode } from '../dist/client.mjs';

let storage = Buffer.alloc(0), context, aborted;
const mem = () => Buffer.from(instance.exports.memory.buffer);
const {instance} = await WebAssembly.instantiate(readFileSync('dist/token.wasm'), {env: {
  __request_context: () => context.length,
  __load_context(p) { context.copy(mem(), p); return p; },
  __request_storage: () => storage.length,
  __load_storage(_, p) { storage.copy(mem(), p); return p; },
  abort() { aborted = true; },
}});
function call(data) {
  context = Buffer.concat([Buffer.alloc(96), data]);
  context.writeUInt32LE(2);
  context.writeUInt32LE(41, 16);
  aborted = false;
  const p = instance.exports.__execute();
  const result = Buffer.from(mem().subarray(p, p + mem().readUInt32LE(p - 4)));
  if (result.readUInt32LE(16 + result.readUInt32LE() * 48)) storage = result.subarray(-16);
  return result;
}
assert.equal(call(encode.initialize()).length, 51);
const minted = call(encode.mint());
assert.equal(minted.length, 99);
assert.deepEqual(minted.subarray(16, 48), context.subarray(0, 32));
assert.equal(minted.readBigUInt64LE(48), 100000000000n);
assert.equal(decode.totalSupply(call(encode.totalSupply()).subarray(20)), 100000000000n);
storage.writeBigUInt64LE(2100000000000000n);
assert.deepEqual(call(encode.mint()).subarray(0, 20), Buffer.alloc(20));
assert(aborted);
console.log('PASS token host, mint and cap');
