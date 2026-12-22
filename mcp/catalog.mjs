import { existsSync, readFileSync, readdirSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { createHash } from 'node:crypto';
import { gzipSync, gunzipSync } from 'node:zlib';
import { join } from 'node:path';

export const root = fileURLToPath(new URL('../', import.meta.url));
// Recorded regtest deploy vbytes less ceil(packaged bytes / 4).
const definitions = [
  { id: 'token', name: 'Capped Token', dir: 'contracts/token/', file: 'token.wasm',
    source: 'src/main.rt', proof: 'dist/proof.smt2', spec: 'math/supply.smt2', regtest_id: '2:1', overhead_vbytes: 299 },
  { id: 'amm', name: 'Constant-Product AMM', dir: 'contracts/amm/', file: 'amm.wasm',
    source: 'src/main.rt', proof: 'dist/proof.smt2', spec: 'math/amm.smt2', regtest_id: '2:3', overhead_vbytes: 436 },
];
export const sha256 = bytes => createHash('sha256').update(bytes).digest('hex');
export const gzipBytes = bytes => gzipSync(bytes, { level: 9 }).length;
const read = path => existsSync(join(root, path)) ? readFileSync(join(root, path), 'utf8') : null;
const binary = d => d.dir + 'dist/' + d.file;
export const available = () => definitions.filter(d => existsSync(join(root, binary(d))));
export function definition(id) {
  const def = available().find(d => d.id === id);
  if (!def) throw Error('Unknown contract. See list_contracts for available IDs.');
  return def;
}
export const wasm = id => readFileSync(join(root, binary(definition(id))));
export function spec(id) {
  const d = definition(id);
  return read(d.dir + d.spec);
}
export function compilerProof(id) {
  const d = definition(id);
  return read(d.dir + d.proof);
}

export function contract(id, full = false) {
  const d = definition(id), bytes = wasm(id), hash = sha256(bytes);
  const packedPath = join(root, binary(d) + '.gz');
  const packed = existsSync(packedPath) ? readFileSync(packedPath) : null;
  const gzip_bytes = packed && gunzipSync(packed).equals(bytes) ? packed.length : gzipBytes(bytes);
  const logsDir = join(root, d.dir, 'records');
  const logs = existsSync(logsDir)
    ? Object.fromEntries(readdirSync(logsDir)
        .filter(f => f.endsWith('.log')).sort().map(f => [f, readFileSync(join(logsDir, f), 'utf8')]))
    : {};
  const manifest = read(d.dir + 'dist/SHA256SUMS');
  const pinned = manifest?.includes(hash + '  ' + d.file) ?? false;
  const proof = compilerProof(id);
  const proofPinned = !!proof && (manifest?.includes(sha256(Buffer.from(proof)) + '  proof.smt2') ?? false);
  const verification = {
    checksum_matches_manifest: pinned,
    compiler_proof: proof
      ? (proofPinned ? 'The Z3 script matches the recorded checksum.' : 'A Z3 script is available. Its checksum is unverified.')
      : 'No compiler-generated proof artifact',
    independent_math: /^PASS/m.test(logs['math.log'] || '')
      ? 'Recorded independent Z3 math model check'
      : (spec(id) ? 'Independent Z3 math model available' : 'No independent math model'),
    wasm: 'Built from the same .rt file used in the browser compiler. The proofs cover arithmetic, with bytecode equivalence checks for pure helpers.',
    execution: pinned && /PASS.*(?:WASM host calls|direct WASM mints|WASM)/i.test(logs['tests.log'] || '')
      ? 'Recorded WASM execution tests' : 'No matching execution record',
    host: 'Host runtime, indexer and settlement outside proof scope',
  };
  const summary = {
    id, name: d.name, regtest_id: d.regtest_id, source_path: d.dir + d.source, wasm_path: binary(d),
    proof_path: d.dir + d.proof,
    sha256: hash, raw_bytes: bytes.length, gzip_bytes, overhead_vbytes: d.overhead_vbytes,
    estimated_deploy_sats_at_2_sat_vb: 2 * (d.overhead_vbytes + Math.ceil(gzip_bytes / 4)),
    abi: JSON.parse(read(d.dir + 'dist/abi.json')), verification,
  };
  if (!full) return summary;
  return {
    ...summary, source: read(summary.source_path), proof_smt2: proof,
    smt2_path: d.dir + d.spec, smt2: spec(id), limbs_smt2: read(d.dir + 'math/limbs.smt2'), logs,
  };
}
export const catalog = (full = false) => available().map(d => contract(d.id, full));
