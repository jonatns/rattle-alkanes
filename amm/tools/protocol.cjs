const { script, opcodes: OP } = require('bitcoinjs-lib');

function varints(numbers) {
  const out = [];
  for (const raw of numbers) {
    let n = BigInt(raw);
    if (n < 0n || n >= 1n << 128n) throw Error('expected unsigned 128-bit integer');
    while (n >= 128n) {
      out.push(128 | Number(n & 127n));
      n >>= 7n;
    }
    out.push(Number(n));
  }
  return Buffer.from(out);
}
// The protostone and its cellpack each use 15-byte little-endian chunks.
function tagChunks(tag, b) {
  const result = [];
  for (let pos = 0; pos < b.length; pos += 15) {
    const hex = Buffer.from(b.subarray(pos, pos + 15))
      .reverse()
      .toString('hex');
    result.push(tag, BigInt('0x' + hex));
  }
  return result;
}
function runestone(cellpack) {
  // Protocol 1, output 0 for both success and refunds.
  const fields = [91, 0, 93, 0, ...tagChunks(81, varints(cellpack))];
  const stone = varints([1, fields.length, ...fields]);
  const data = varints([22, 0, ...tagChunks(16383, stone)]);
  if (data.length > 80) throw Error('oversize runestone');
  return script.compile([OP.OP_RETURN, OP.OP_13, data]);
}
function envelope(key, compressed) {
  const chunks = [];
  for (let p = 0; p < compressed.length; p += 520) chunks.push(compressed.subarray(p, p + 520));
  return script.compile([
    key,
    OP.OP_CHECKSIG,
    OP.OP_FALSE,
    OP.OP_IF,
    Buffer.from('BIN'),
    OP.OP_FALSE,
    ...chunks,
    OP.OP_ENDIF,
  ]);
}
module.exports = { varints, runestone, envelope };
