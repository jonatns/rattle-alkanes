// Local Metashrew host. simulate never commits. Only _start on a block can flush writes.
const fs = require('node:fs');
const assert = require('node:assert/strict');
const crypto = require('node:crypto');
const path = require('node:path');
const protobuf = require('protobufjs');
const fixture = (name) => path.join(__dirname, '../fixtures', name);
const indexer = fs.readFileSync(fixture('indexer.wasm'));
assert.equal(
  crypto.createHash('sha256').update(indexer).digest('hex'),
  '0c0c4f594fb0106eddd9ed03b55c4e5236d0b554d8a576f0c3cd716d2be2330e',
);
const wasm = new WebAssembly.Module(indexer);
const schema = protobuf.loadSync(['alkanes.proto', 'protorune.proto'].map(fixture));
const Flush = protobuf
  .parse('syntax="proto3"; message Flush { repeated bytes list = 1; }')
  .root.lookupType('Flush');
const Message = schema.lookupType('alkanes.MessageContextParcel');
const Response = schema.lookupType('alkanes.SimulateResponse');
const Outpoint = schema.lookupType('protorune.OutpointWithProtocol');
const Balance = schema.lookupType('protorune.OutpointResponse');
const { varints } = require('../tools/protocol.cjs');
const hex = (b) => b.toString('hex');
function u128(n) {
  const b = Buffer.alloc(16);
  b.writeBigUInt64LE(BigInt.asUintN(64, BigInt(n)));
  b.writeBigUInt64LE(BigInt(n) >> 64n, 8);
  return b;
}
function prefix(id) {
  return Buffer.concat([Buffer.from('/alkanes/'), ...id.map(u128)]);
}
function supplyKey(id) {
  return Buffer.concat([prefix(id), Buffer.from('/storage//supply')]);
}
const seqKey = Buffer.from('/alkanes/sequence');
class Engine {
  db = new Map();
  constructor(height = 960000) {
    this.height = height;
  }
  get(key) {
    return this.db.get(hex(key)) ?? Buffer.alloc(0);
  }
  put(key, value) {
    this.db.set(hex(key), Buffer.from(value));
  }
  execute(method, payload) {
    const input = Buffer.concat([Buffer.alloc(4), payload]);
    input.writeUInt32LE(this.height);
    const writes = [];
    const mem = () => Buffer.from(vm.exports.memory.buffer);
    const read = (p) => mem().subarray(p, p + mem().readUInt32LE(p - 4));
    const vm = new WebAssembly.Instance(wasm, {
      env: {
        __host_len: () => input.length,
        __load_input: (p) => input.copy(mem(), p),
        __get_len: (p) => this.get(read(p)).length,
        __get: (p, q) => this.get(read(p)).copy(mem(), q),
        __log: (p) => {
          if (process.env.TRACE) process.stderr.write(read(p).toString().slice(0, 300));
        },
        __flush: (p) => {
          assert.equal(method, '_start');
          const { list } = Flush.decode(read(p));
          assert.equal(list.length % 2, 0);
          for (let i = 0; i < list.length; i += 2)
            writes.push([Buffer.from(list[i]), Buffer.from(list[i + 1])]);
        },
      },
    });
    const ptr = vm.exports[method]();
    if (method !== '_start') return Buffer.from(read(ptr));
    for (const [key, value] of writes) this.put(key, value);
    return writes.length;
  }
  index(block, height) {
    this.height = height;
    return this.execute('_start', block);
  }
  call(id, inputs, args = {}) {
    const encoded = Message.encode({
      height: this.height,
      calldata: varints([...id, ...inputs]),
      ...args,
    }).finish();
    return Response.decode(this.execute('simulate', encoded));
  }
  meta(id) {
    const data = Message.encode({ height: this.height, calldata: varints([...id, 0]) }).finish();
    return JSON.parse(this.execute('meta', data));
  }
  outpoint(txid, vout = 0) {
    const msg = Outpoint.encode({
      txid: Buffer.from(txid, 'hex').reverse(),
      vout,
      protocol: { lo: 1 },
    }).finish();
    return Balance.decode(this.execute('protorunesbyoutpoint', msg)).balances?.entries || [];
  }
}
module.exports = { Engine, u128, prefix, supplyKey, seqKey };
