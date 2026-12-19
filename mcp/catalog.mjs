import { existsSync, readFileSync, readdirSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { createHash } from 'node:crypto';
import { gzipSync, gunzipSync } from 'node:zlib';
import { join } from 'node:path';

export const root = fileURLToPath(new URL('../', import.meta.url));
// Recorded deploy vbytes less ceil(packaged bytes / 4). For v2 use the
// two-input AMM template as an estimate, without assigning it a chain ID.
const definitions = [
  { id: 'aspane-token', name: 'Aspane RT21 Token', dir: '', file: 'rt21.wasm',
    regtest_id: '2:1', overhead_vbytes: 299, spec: 'mcp/supply.smt2' },
  { id: 'constant-product-amm', name: 'Constant-Product AMM', dir: 'amm/', file: 'amm.wasm',
    regtest_id: '2:3', overhead_vbytes: 435, spec: 'amm/math/quote.smt2' },
  { id: 'amm-v2', name: 'AMM v2', dir: 'amm-v2/', file: 'amm_v2.wasm',
    regtest_id: null, overhead_vbytes: 435, spec: 'amm-v2/math/amm_v2.smt2' },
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
export const spec = id => read(definition(id).spec);

export function contract(id, full = false) {
  const d = definition(id), bytes = wasm(id), hash = sha256(bytes);
  const compressedPath = join(root, binary(d) + '.gz');
  const packed = existsSync(compressedPath) && readFileSync(compressedPath);
  const gzip_bytes = packed && gunzipSync(packed).equals(bytes) ? packed.length : gzipBytes(bytes);
  const rt = d.dir + 'contract/src/main.rt';
  const source_path = id === 'amm-v2' && !read(rt) ? 'amm-v2/contract/amm_v2.wat' : rt;
  const logsDir = join(root, d.dir, 'records');
  const logs = Object.fromEntries((existsSync(logsDir) ? readdirSync(logsDir) : [])
    .filter(f => f.endsWith('.log')).map(f => [f, readFileSync(join(logsDir, f), 'utf8')]));
  const math = logs['math.log'] || '';
  const v2 = id === 'amm-v2';
  const description = v2 && read('amm-v2/README.md');
  const pinned = read(d.dir + 'dist/SHA256SUMS')?.includes(hash + '  ' + d.file) ?? false;
  const verification = {
    checksum_matches_manifest: pinned,
    rattle: /Rattle proof and native run passed|PASS +Rattle checked/.test(logs['proof.log'])
      ? 'Recorded Rattle source proof'
      : v2 ? 'Unproved Rattle specification. WASM assembled separately from WAT.' : 'No recorded Rattle proof',
    z3: /PASS +Eight universal claims/.test(math) ? 'Recorded Z3 integer and range proofs'
      : spec(id) ? 'Independent SMT2 model available' : 'No SMT2 model',
    wasm: math.includes(hash) && /PASS +Checked .*quote equivalence/.test(math)
      ? 'Verified optimized quote arithmetic only' : 'No compiled arithmetic proof',
    execution: pinned && /PASS.*(?:WASM host calls|direct WASM mints)/.test(logs['tests.log'])
      ? 'Recorded WASM execution tests'
      : description && description.includes('host suite') ? 'Host tests described in the v2 README' : 'No matching execution record',
    host: 'Adapter, host, indexer and settlement outside proof scope',
  };
  const summary = {
    id, name: d.name, regtest_id: d.regtest_id, source_path, wasm_path: binary(d),
    sha256: hash, raw_bytes: bytes.length, gzip_bytes, overhead_vbytes: d.overhead_vbytes,
    estimated_deploy_sats_at_2_sat_vb: 2 * (d.overhead_vbytes + Math.ceil(gzip_bytes / 4)),
    abi: JSON.parse(read(d.dir + 'dist/abi.json')), verification,
  };
  if (!full) return summary;
  return { ...summary, source: read(source_path), lib_antt: read(d.dir + 'contract/proofs/Lib.antt'),
    smt2_path: d.spec, smt2: spec(id), logs,
    ...(v2 ? { wat: read('amm-v2/contract/amm_v2.wat'), limbs_smt2: read('amm-v2/math/limbs.smt2') } : {}) };
}
export const catalog = (full = false) => available().map(d => contract(d.id, full));
