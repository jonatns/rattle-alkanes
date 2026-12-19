#!/usr/bin/env node
import { copyFileSync, cpSync, existsSync, mkdirSync, readdirSync } from 'node:fs';
import { resolve } from 'node:path';
import { build } from '../compiler/splice.mjs';
import { root, run } from '../compiler/tools.mjs';
import { prove, verifyDeployed } from '../verifier/verify.mjs';

const usage = `ra new <dir> --template counter|token|amm
ra build <dir>
ra prove <dir>
ra test <dir>
ra verify <wasm-or-fixture> --dir <dir>`;

function scaffold(dir, template) {
  if (!['counter', 'token', 'amm'].includes(template)) throw Error(usage);
  if (existsSync(dir) && readdirSync(dir).length) throw Error('Choose an empty project directory');
  const counter = template === 'counter', amm = template === 'amm';
  const source = resolve(root, counter ? 'packages/compiler/examples/counter' : 'packages/cli/templates/' + template);
  cpSync(source, dir, {recursive: true, filter: p => p !== resolve(source, 'dist') && p !== resolve(source, 'counter.rt')});
  for (const folder of ['src', 'proofs', 'tests', 'math']) mkdirSync(resolve(dir, folder), {recursive: true});
  if (!counter) {
    const contract = resolve(root, amm ? 'amm/contract' : 'contract');
    for (const file of ['src/main.rt', 'proofs/Lib.antt']) copyFileSync(resolve(contract, file), resolve(dir, file));
  }
  if (amm) {
    for (const file of ['math/quote.smt2', 'tests/host.cjs']) copyFileSync(resolve(root, 'amm', file), resolve(dir, file));
  }
  console.log('Created', template, 'project in', dir);
}

function main([cmd, target, option, value]) {
  if (cmd === '--help' || cmd === '-h') return console.log(usage);
  if (!target) throw Error(usage);
  if (cmd === 'verify') {
    if (option !== '--dir' || !value) throw Error(usage);
    return console.log(JSON.stringify(verifyDeployed(target, resolve(value))));
  }
  const dir = resolve(target);
  switch (cmd) {
    case 'new':
      if (option && option !== '--template') throw Error(usage);
      return scaffold(dir, value ?? 'counter');
    case 'build': {
      const info = build(dir);
      // Rough commit + reveal base cost plus the discounted gzip witness payload.
      const cost = 2 * (300 + Math.ceil(info.gzip_bytes / 4));
      console.log(`${info.artifact}.wasm ${info.wasm_bytes} bytes, gzip ${info.gzip_bytes} bytes (${info.kernel_source})`);
      console.log(`Estimated deploy fee ~${cost} sats at 2 sat/vB (300 vB overhead, excludes postage)`);
      return;
    }
    case 'prove': {
      const receipt = prove(dir);
      console.log(JSON.stringify(receipt, null, 2));
      if (receipt.rattle_proof_status === 'unrun') {
        console.log(JSON.stringify({rattle_proof_status: 'not_run_on_host'}));
        console.log('For native proofs on an AVX2-capable Linux amd64 runtime, from the repository root run:');
        console.log('docker build --platform linux/amd64 -f docker/Dockerfile.rattle -t ra-rattle .');
        console.log(`docker run --rm --platform linux/amd64 -v ${JSON.stringify(dir + ':/project')} ra-rattle sh -c 'ra build /project && ra prove /project'`);
      }
      return;
    }
    case 'test': {
      const tests = readdirSync(resolve(dir, 'tests')).filter(f => /\.[cm]?js$/.test(f)).sort();
      if (!tests.length) throw Error('No host tests in tests/');
      for (const file of tests) run(process.execPath, [resolve(dir, 'tests', file)], {cwd: dir, stdio: 'inherit'});
      return;
    }
    default: throw Error(usage);
  }
}

try { main(process.argv.slice(2)); }
catch (error) { console.error(error.message); process.exitCode = 1; }
