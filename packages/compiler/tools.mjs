import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import { createHash } from 'node:crypto';
import { execFileSync } from 'node:child_process';
import { resolve } from 'node:path';

export const root = resolve(import.meta.dirname, '../..');
export const readJSON = file => JSON.parse(readFileSync(file, 'utf8'));
export const writeJSON = (file, value) => writeFileSync(file, JSON.stringify(value, null, 2) + '\n');
export const sha = data => createHash('sha256').update(data).digest('hex');

export function run(name, args, options = {}) {
  const exe = ['amm/node_modules/.bin', 'node_modules/.bin']
    .map(bin => resolve(root, bin, name)).find(path => existsSync(path)) ?? name;
  return execFileSync(exe, args, {
    stdio: 'pipe', encoding: 'utf8', maxBuffer: 16 << 20, timeout: 120000, ...options,
  });
}
