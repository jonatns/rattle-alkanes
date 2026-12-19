// Appended to the generated ABI. Encode opcode + arguments as little-endian u128s.
// Decode the data field only (after the host has parsed transfers and writes).
function encodeWords(method, args) {
  if (args.length !== method.params.length) throw RangeError('wrong argument count');
  const bytes = new Uint8Array((args.length + 1) * 16);
  const view = new DataView(bytes.buffer);
  [method.opcode, ...args].forEach((value, i) => {
    if (typeof value !== 'bigint' && !Number.isSafeInteger(value)) throw TypeError('expected integer');
    const n = BigInt(value);
    if (n < 0n || n >= 1n << 128n) throw RangeError('outside u128');
    view.setBigUint64(i * 16, n, true);
    view.setBigUint64(i * 16 + 8, n >> 64n, true);
  });
  return bytes;
}

function decodeData(type, data) {
  if (!(data instanceof Uint8Array)) throw TypeError('expected Uint8Array');
  if (type === 'Vec<u8>') return data;
  if (type === 'void' && !data.length) return;
  if (type !== 'u128' || data.length !== 16) throw RangeError('wrong data length');
  const view = new DataView(data.buffer, data.byteOffset, data.byteLength);
  return view.getBigUint64(0, true) | (view.getBigUint64(8, true) << 64n);
}

export const encode = Object.fromEntries(abi.methods.map(m => [m.name, (...args) => encodeWords(m, args)]));
export const decode = Object.fromEntries(abi.methods.map(m => [m.name, data => decodeData(m.returns, data)]));
