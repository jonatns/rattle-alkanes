// The same Alkanes host runs in the browser and in the isolated Node process.
// Host buffers have a four-byte LE length immediately before their pointer.
const decoder = new TextDecoder('utf-8', { fatal: true });
export const hex = bytes => Array.from(bytes, b => b.toString(16).padStart(2, '0')).join('');

export function unhex(s) {
  if (typeof s !== 'string' || s.length % 2 || /[^0-9a-f]/i.test(s)) throw Error('Invalid hex');
  return Uint8Array.from({ length: s.length / 2 }, (_, i) => parseInt(s.slice(i * 2, i * 2 + 2), 16));
}

export function word(n) {
  if (typeof n !== 'string' || !/^\d{1,39}$/.test(n) || BigInt(n) >= 1n << 128n)
    throw Error('Expected an unsigned 128-bit decimal string');
  return unhex(BigInt(n).toString(16).padStart(32, '0')).reverse();
}

export function u128(bytes, offset = 0) {
  const view = new DataView(bytes.buffer, bytes.byteOffset + offset, 16);
  return view.getBigUint64(0, true) + (view.getBigUint64(8, true) << 64n);
}

function decode(bytes, aborted, storage) {
  const outgoing_alkanes = [];
  const storage_writes = Object.create(null);
  let pos = 0;
  function take(n) {
    if (pos + n > bytes.length) throw Error('Truncated Alkanes response');
    pos += n;
    return bytes.subarray(pos - n, pos);
  }
  const uint = () => u128(take(16)).toString();
  function size() {
    const prefix = take(4);
    return new DataView(prefix.buffer, prefix.byteOffset, 4).getUint32(0, true);
  }
  const count = BigInt(uint());
  if (count > 1024n) throw Error('Too many outgoing assets');
  for (let i = 0; i < count; i++)
    outgoing_alkanes.push({ block: uint(), tx: uint(), value: uint() });
  const writes = size();
  if (writes > 1024) throw Error('Too many storage writes');
  for (let i = 0; i < writes; i++) {
    const key = decoder.decode(take(size()));
    storage_writes[key] = hex(take(size()));
  }
  const data = bytes.subarray(pos);
  const error = hex(data.subarray(0, 4)) === '08c379a0' ? data.subarray(4) : data;
  return {
    ok: !aborted, aborted, error_message: aborted ? new TextDecoder().decode(error) : null,
    return_data_hex: hex(data), outgoing_alkanes: aborted ? [] : outgoing_alkanes,
    storage_writes: aborted ? {} : storage_writes,
    storage: aborted ? storage : { ...storage, ...storage_writes },
  };
}

export function createHost(bytes, self = ['2', '3']) {
  let context, aborted, state, vm, blockHeight;
  function buffer(p) {
    const memory = vm.exports.memory.buffer;
    const length = new DataView(memory).getUint32(p - 4, true);
    if (length > 262144) throw Error('Host buffer exceeds 256 KiB');
    return new Uint8Array(memory, p, length);
  }
  function load(p, data) {
    buffer(p).set(data);
    return p;
  }
  const get = p => state.get(decoder.decode(buffer(p))) ?? new Uint8Array();
  vm = new WebAssembly.Instance(new WebAssembly.Module(bytes), {
    env: {
      __height: p => load(p, blockHeight),
      __request_context: () => context.length,
      __load_context: p => load(p, context),
      __request_storage: p => get(p).length,
      __load_storage: (p, q) => load(q, get(p)),
      abort() { aborted = true; },
    },
  });
  return {
    meta() { return JSON.parse(decoder.decode(buffer(vm.exports.__meta()))); },
    execute({ inputs, incoming_alkanes = [], storage = {}, height = '880000' }) {
      blockHeight = word(height).slice(0, 8);
      if (BigInt(height) >= 1n << 64n) throw Error('Expected an unsigned 64-bit height');
      if (!Array.isArray(inputs) || !Array.isArray(incoming_alkanes) ||
          !storage || typeof storage !== 'object' || Array.isArray(storage))
        throw Error('Expected arrays for inputs and incoming_alkanes and an object for storage');
      const fields = [...self, '2', '12', '0', String(incoming_alkanes.length),
        ...incoming_alkanes.flatMap(({ block, tx, value }) => [block, tx, value]), ...inputs];
      if (fields.length > 16384) throw Error('Context exceeds 256 KiB');
      context = new Uint8Array(fields.length * 16);
      fields.forEach((s, i) => context.set(word(s), 16 * i));
      state = new Map(Object.entries(storage).map(([k, v]) => [k, unhex(v)]));
      aborted = false;
      const result = buffer(vm.exports.__execute());
      return decode(result, aborted, storage);
    },
  };
}
