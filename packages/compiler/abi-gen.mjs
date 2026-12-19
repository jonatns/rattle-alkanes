import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { poolBody, poolHelpers } from './pool.mjs';
import { readJSON, writeJSON } from './tools.mjs';

const defaults = {
  input: 'invalid input', assets: 'invalid assets', opcode: 'unknown opcode',
  initialized: 'already initialized', storage: 'invalid storage', limit: 'limit exceeded',
  amount: 'invalid amount', slippage: 'slippage',
};
// incoming transfers, number of arguments, return types, kernel arity
const modes = {
  init: [0, 0, ['void']], get: [0, 0, ['u128']], state: [0, 0, ['Vec<u8>']],
  update: [0, null, ['void', 'u128'], 'args'], view: [0, null, ['u128'], 'args'],
  mint: [0, 0, ['void'], 1], seed: [2, 0, ['void']],
  quote: [0, 2, ['u128'], 3], swap: [1, 1, ['void'], 4],
};
const identifier = s => typeof s === 'string' && /^[A-Za-z_][A-Za-z_0-9]*$/.test(s);
const unique = items => new Set(items).size === items.length;
const check = (ok, message) => { if (!ok) throw Error(message); };
const poolModes = ['seed', 'quote', 'swap'];
const usesPool = (m, storage) => m.methods.some(method =>
  method.storage === storage && poolModes.includes(method.dispatch));

export function validate(m) {
  check(identifier(m.name) && identifier(m.artifact ?? m.name), 'Invalid contract name');
  check(m.methods.length && unique(m.methods.map(x => x.opcode)) &&
    unique(m.methods.map(x => x.name)), 'Missing methods or duplicate opcode/name');
  check(unique(m.kernels.map(x => x.name)), 'Duplicate kernel');
  for (const k of m.kernels) {
    check(identifier(k.name) && k.params.every(identifier) && unique(k.params) &&
      typeof k.requires === 'string' && typeof k.ensures === 'string', 'Invalid kernel specification');
  }
  check(unique(Object.values(m.storage).map(x => x.key)), 'Duplicate storage key');
  for (const [name, s] of Object.entries(m.storage)) {
    check(identifier(name) && typeof s.key === 'string' && s.key.length &&
      Number.isInteger(s.bytes) && s.bytes > 0 && s.bytes <= 65536, 'Invalid storage slot');
  }
  for (const method of m.methods) {
    const { name, opcode, params, incoming, returns, dispatch, kernel, storage, error } = method;
    check(identifier(name) && Number.isInteger(opcode) && opcode >= 0 && opcode < 0xffffffff &&
      params.every(identifier) && unique(params) && Object.hasOwn(modes, dispatch) &&
      Object.hasOwn(m.storage, storage), 'Invalid method ' + name);
    const [assets, count, results, arity] = modes[dispatch];
    check(assets === incoming && (count === null || params.length === count) &&
      results.includes(returns) && 112 + assets * 48 + params.length * 16 <= 4096,
      'Incompatible ABI for ' + name);
    const s = m.storage[storage];
    if (usesPool(m, storage)) {
      check(poolModes.includes(dispatch) || dispatch === 'state', 'Incompatible pool method');
      check(s.bytes === 96 && Number.isSafeInteger(s.max) && s.max > 0 &&
        s.max <= 100000000, 'Invalid pool bounds');
    } else if (dispatch !== 'state' && dispatch !== 'init') {
      check([8, 16].includes(s.bytes) && Number.isSafeInteger(s.max) && s.max > 0, 'Invalid scalar bounds');
    }
    if (arity) check(m.kernels.find(k => k.name === kernel)?.params.length ===
      (arity === 'args' ? params.length + 1 : arity), 'Invalid kernel arity for ' + name);
    else check(kernel === undefined, 'Unexpected kernel for ' + name);
    if (error !== undefined) check(Object.hasOwn({...defaults, ...m.errors}, error), 'Unknown error');
  }
  return { contract: m.name, methods: m.methods.map(({name, opcode, params, returns}) => ({
    name, opcode, params: params.map(name => ({type: 'u128', name})), returns,
  })) };
}

function response(method, slot) {
  const writes = ['init', 'update', 'mint', 'seed', 'swap'].includes(method.dispatch);
  const sends = ['mint', 'swap'].includes(method.dispatch);
  const data = method.returns === 'void' ? 0 : method.returns === 'u128' ? 16 : slot.bytes;
  const record = writes ? 8 + Buffer.byteLength(slot.key) + slot.bytes : 0;
  const offset = 16 + (sends ? 48 : 0);
  return {writes, offset, size: offset + 4 + record + data, dataOffset: offset + 4 + record};
}

export function generate(manifest) {
  const abi = validate(manifest);
  const regions = [], segments = [];
  let cursor = 16;
  function allocate(name, bytes, data) {
    const ptr = Math.ceil((cursor + 4) / 16) * 16;
    cursor = ptr + bytes;
    check(cursor <= 65536, 'Linear memory exceeds one page at ' + name);
    regions.push({name, start: ptr - 4, ptr, bytes, end: cursor});
    if (data) {
      const length = Buffer.alloc(4);
      length.writeUInt32LE(bytes);
      const encoded = Array.from(Buffer.concat([length, data]), b => '\\' + b.toString(16).padStart(2, '0')).join('');
      segments.push(`  (data (i32.const ${ptr - 4}) "${encoded}")`);
    }
    return ptr;
  }
  const slots = new Map();
  for (const [name, slot] of Object.entries(manifest.storage)) {
    const key = Buffer.from(slot.key);
    slots.set(name, {...slot, keyPtr: allocate('key.' + name, key.length, key),
      ptr: allocate('value.' + name, slot.bytes)});
  }
  const errors = new Map();
  let maxReply = 0;
  for (const [name, message] of Object.entries({...defaults, ...manifest.errors})) {
    check(identifier(name) && typeof message === 'string' && message.length, 'Invalid error ' + name);
    const data = Buffer.from(message);
    errors.set(name, allocate('error.' + name, data.length, data));
    maxReply = Math.max(maxReply, 24 + data.length);
  }
  for (const method of manifest.methods) {
    maxReply = Math.max(maxReply, response(method, slots.get(method.storage)).size);
  }
  const metadata = Buffer.from(JSON.stringify(abi));
  const meta = allocate('meta', metadata.length, metadata);
  const capacity = maxReply + 256;
  const reply = allocate('reply', capacity);
  const ctx = allocate('context', 4096);
  const fail = name => `(return (call $fail (i32.const ${errors.get(name)})))`;
  const guard = (condition, error = 'input') => `(if ${condition} (then ${fail(error)}))`;
  const transfer = (id, amount) => `
    (i32.store (i32.const ${reply}) (i32.const 1))
    (memory.copy (i32.const ${reply + 16}) ${id} (i32.const 32))
    (i64.store (i32.const ${reply + 48}) ${amount})`;

  function branch(method) {
    const {opcode, dispatch, storage, kernel, incoming, params, returns, error = 'limit'} = method;
    const slot = slots.get(storage), {ptr, keyPtr, bytes, max} = slot;
    const {writes, offset, size, dataOffset} = response(method, slot);
    const expected = 112 + incoming * 48 + params.length * 16;
    const init = dispatch === 'init' || dispatch === 'seed';
    const write = reply + offset;
    const finish = () => `
    ${writes ? `(i32.store (i32.const ${write}) (i32.const 1))
    (memory.copy (i32.const ${write + 4}) (i32.const ${keyPtr - 4}) (i32.const ${4 + Buffer.byteLength(slot.key)}))
    (memory.copy (i32.const ${write + 8 + Buffer.byteLength(slot.key)}) (i32.const ${ptr - 4}) (i32.const ${4 + bytes}))` : ''}
    ${returns === 'u128' ? `(i64.store (i32.const ${reply + dataOffset}) (local.get $out))` : ''}
    ${returns === 'Vec<u8>' ? `(memory.copy (i32.const ${reply + dataOffset}) (i32.const ${ptr}) (i32.const ${bytes}))` : ''}
    (return (call $reply (i32.const ${size})))`;
    let code = `
    (if (i32.eq (local.get $op) (i32.const ${opcode})) (then
    ${guard(`(i32.ne (local.get $count) (i32.const ${incoming}))`, 'assets')}
    ${guard(`(i32.lt_u (local.get $len) (i32.const ${expected}))`)}
    (local.set $i (i32.const ${expected}))
    (block $done (loop $pad
      (br_if $done (i32.eq (local.get $i) (local.get $len)))
      ${guard(`(i64.ne (i64.load offset=${ctx} (local.get $i)) (i64.const 0))`)}
      (local.set $i (i32.add (local.get $i) (i32.const 8))) (br $pad)))
    (local.set $size (call $request (i32.const ${keyPtr})))
    (i32.store (i32.const ${ptr - 4}) (i32.const ${bytes}))
    (memory.fill (i32.const ${ptr}) (i32.const 0) (i32.const ${bytes}))
    ${init ? guard('(local.get $size)', 'initialized') : `
    ${guard(`(i32.ne (local.get $size) (i32.const ${bytes}))`, 'storage')}
    ${guard(`(i32.ne (call $load (i32.const ${keyPtr}) (i32.const ${ptr})) (i32.const ${ptr}))`, 'storage')}
    ${guard(`(i32.ne (i32.load (i32.const ${ptr - 4})) (i32.const ${bytes}))`, 'storage')}`}`;
    if (usesPool(manifest, storage)) {
      code += poolBody({method, slot, ctx, guard, finish, transfer});
    } else {
      if (dispatch !== 'init' && dispatch !== 'state') {
        const bounded = (p, high, err) => `
    ${high ? guard(`(i64.ne (i64.load (i32.const ${p + 8})) (i64.const 0))`, err) : ''}
    ${guard(`(i64.gt_u (i64.load (i32.const ${p})) (i64.const ${max}))`, err)}`;
        code += bounded(ptr, bytes === 16, 'storage');
        const args = params.map((_, i) => ctx + 112 + i * 16);
        for (const p of args) code += bounded(p, true, error);
        const inputs = ['(local.get $x)', ...args.map(p => `(i64.load (i32.const ${p}))`)];
        code += `
    (local.set $x (i64.load (i32.const ${ptr})))
    (local.set $out ${kernel ? `(call $kernel.${kernel} ${inputs.join(' ')})` : '(local.get $x)'})
    ${guard(`(i64.gt_u (local.get $out) (i64.const ${max}))`, error)}`;
        if (dispatch === 'mint') code += `
    ${guard('(i64.le_u (local.get $out) (local.get $x))', error)}
    ${transfer(`(i32.const ${ctx})`, '(i64.sub (local.get $out) (local.get $x))')}`;
        if (writes) code += `\n    (i64.store (i32.const ${ptr}) (local.get $out))`;
      }
      code += finish();
    }
    return code + '))';
  }

  const wat = `(module
  (import "env" "__request_context" (func $ctx_size (result i32)))
  (import "env" "__load_context" (func $ctx_load (param i32) (result i32)))
  (import "env" "__request_storage" (func $request (param i32) (result i32)))
  (import "env" "__load_storage" (func $load (param i32 i32) (result i32)))
  (import "env" "abort" (func $abort (param i32 i32 i32 i32)))
  (memory (export "memory") 1 1)
${segments.join('\n')}
  ;; KERNELS
  (func (export "__meta") (result i32) (i32.const ${meta}))
  (func $reply (param $n i32) (result i32)
    (if (i32.gt_u (local.get $n) (i32.const ${maxReply})) (then unreachable))
    (i32.store (i32.const ${reply - 4}) (local.get $n)) (i32.const ${reply}))
  (func $fail (param $p i32) (result i32) (local $n i32)
    (local.set $n (i32.load (i32.sub (local.get $p) (i32.const 4))))
    (memory.fill (i32.const ${reply}) (i32.const 0) (i32.const ${capacity}))
    (i32.store (i32.const ${reply + 20}) (i32.const 0xa079c308))
    (memory.copy (i32.const ${reply + 24}) (local.get $p) (local.get $n))
    (call $abort (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0))
    (call $reply (i32.add (i32.const 24) (local.get $n))))
  (func $small (param $p i32) (result i32)
    (if (i64.ne (i64.load offset=8 (local.get $p)) (i64.const 0)) (then (return (i32.const -1))))
    (if (i32.load offset=4 (local.get $p)) (then (return (i32.const -1))))
    (i32.load (local.get $p)))
${manifest.methods.some(m => poolModes.includes(m.dispatch)) ? poolHelpers : ''}
  (func (export "__execute") (result i32)
    (local $len i32) (local $op i32) (local $count i32) (local $i i32) (local $size i32)
    (local $dir i32) (local $src i32) (local $dst i32)
    (local $x i64) (local $y i64) (local $dx i64) (local $min i64) (local $out i64)
    (memory.fill (i32.const ${reply}) (i32.const 0) (i32.const ${capacity}))
    (local.set $len (call $ctx_size))
    ${guard('(i32.or (i32.and (local.get $len) (i32.const 15)) (i32.or (i32.lt_u (local.get $len) (i32.const 112)) (i32.gt_u (local.get $len) (i32.const 4096))))')}
    (i32.store (i32.const ${ctx - 4}) (local.get $len))
    ${guard(`(i32.ne (call $ctx_load (i32.const ${ctx})) (i32.const ${ctx}))`)}
    ${guard(`(i32.ne (i32.load (i32.const ${ctx - 4})) (local.get $len))`)}
    (local.set $count (call $small (i32.const ${ctx + 80})))
    ${guard('(i32.gt_u (local.get $count) (i32.const 2))', 'assets')}
    (local.set $i (i32.mul (local.get $count) (i32.const 48)))
    ${guard('(i32.gt_u (i32.add (local.get $i) (i32.const 112)) (local.get $len))')}
    (local.set $op (call $small (i32.add (i32.const ${ctx + 96}) (local.get $i))))
${manifest.methods.map(branch).join('\n')}
    ${fail('opcode')}))
`;
  return {wat, abi, layout: {regions, maxReply, capacity}};
}

export function emit(dir, output = resolve(dir, 'dist')) {
  const manifest = readJSON(resolve(dir, 'alkane.json'));
  const {wat, abi, layout} = generate(manifest);
  mkdirSync(output, {recursive: true});
  writeJSON(resolve(output, 'abi.json'), abi);
  writeJSON(resolve(output, 'layout.json'), layout);
  writeFileSync(resolve(output, 'adapter.wat'), wat);
  const client = readFileSync(resolve(import.meta.dirname, 'client.mjs'), 'utf8');
  writeFileSync(resolve(output, 'client.mjs'), 'export const abi = ' + JSON.stringify(abi) + ';\n' + client);
  const ts = {void: 'void', u128: 'bigint', 'Vec<u8>': 'Uint8Array'};
  const enc = abi.methods.map(m => `  ${m.name}(${m.params.map(p => 'arg_' + p.name + ': number | bigint').join(', ')}): Uint8Array;`);
  const dec = abi.methods.map(m => `  ${m.name}(data: Uint8Array): ${ts[m.returns]};`);
  writeFileSync(resolve(output, 'client.d.ts'), `export declare const abi: ${JSON.stringify(abi)};
export declare const encode: {
${enc.join('\n')}
};
export declare const decode: {
${dec.join('\n')}
};
`);
  return {manifest, wat, abi, layout};
}

if (import.meta.main) emit(resolve(process.argv[2] ?? '.'));
