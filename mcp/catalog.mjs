import { existsSync, readFileSync, readdirSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { createHash } from 'node:crypto';
import { gzipSync, gunzipSync } from 'node:zlib';
import { join } from 'node:path';

export const root = fileURLToPath(new URL('../', import.meta.url));
// Recorded regtest deploy vbytes less ceil(packaged bytes / 4).
const definitions = [
  { id: 'aspane-token', name: 'Aspane RT21 Token', dir: 'contracts/token/', file: 'rt21.wasm',
    source: 'src/main.rt', spec: 'math/supply.smt2', regtest_id: '2:1', overhead_vbytes: 299 },
  { id: 'amm', name: 'Constant-Product AMM', dir: 'contracts/amm/', file: 'amm.wasm',
    source: 'amm.wat', spec: 'math/amm.smt2', regtest_id: '2:3', overhead_vbytes: 436 },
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

export function contract(id, full = false) {
  const d = definition(id), bytes = wasm(id), hash = sha256(bytes);
  const packed = readFileSync(join(root, binary(d) + '.gz'));
  const gzip_bytes = gunzipSync(packed).equals(bytes) ? packed.length : gzipBytes(bytes);
  const logsDir = join(root, d.dir, 'records');
  const logs = Object.fromEntries(readdirSync(logsDir)
    .filter(f => f.endsWith('.log')).map(f => [f, readFileSync(join(logsDir, f), 'utf8')]));
  const pinned = read(d.dir + 'dist/SHA256SUMS')?.includes(hash + '  ' + d.file) ?? false;
  const verification = {
    checksum_matches_manifest: pinned,
    rattle: /Rattle proof and native run passed/.test(logs['proof.log'])
      ? 'Recorded Rattle source proof' : 'Hand-written WAT with no Rattle proof',
    z3: /^PASS/m.test(logs['math.log'])
      ? 'Recorded Z3 integer and range proofs' : 'Independent SMT2 model available',
    wasm: 'No compiled arithmetic proof',
    execution: pinned && /PASS.*(?:WASM host calls|direct WASM mints)/.test(logs['tests.log'])
      ? 'Recorded WASM execution tests' : 'No matching execution record',
    host: 'Adapter, host, indexer and settlement outside proof scope',
  };
  const summary = {
    id, name: d.name, regtest_id: d.regtest_id, source_path: d.dir + d.source, wasm_path: binary(d),
    sha256: hash, raw_bytes: bytes.length, gzip_bytes, overhead_vbytes: d.overhead_vbytes,
    estimated_deploy_sats_at_2_sat_vb: 2 * (d.overhead_vbytes + Math.ceil(gzip_bytes / 4)),
    abi: JSON.parse(read(d.dir + 'dist/abi.json')), verification,
  };
  if (!full) return summary;
  return { ...summary, source: read(summary.source_path), lib_antt: read(d.dir + 'proofs/Lib.antt'),
    smt2_path: d.dir + d.spec, smt2: spec(id), limbs_smt2: read(d.dir + 'math/limbs.smt2'), logs };
}
export const catalog = (full = false) => available().map(d => contract(d.id, full));
