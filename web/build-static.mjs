import { cpSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { available, catalog, root, wasm } from '../mcp/catalog.mjs';

const check = process.argv.includes('--check');
const out = check ? mkdtempSync(join(root, 'web', '.build-')) : join(root, 'web-dist');
if (!check) rmSync(out, { recursive: true, force: true });

try {
  mkdirSync(join(out, 'api', 'wasm'), { recursive: true });
  mkdirSync(join(out, 'compiler'), { recursive: true });

  for (const file of ['index.html', 'styles.css', 'app.js', 'guides.mjs', 'favicon.svg', 'horizon.svg']) {
    cpSync(join(root, 'web', file), join(out, file));
  }
  cpSync(join(root, 'mcp', 'host.mjs'), join(out, 'host.mjs'));
  for (const dir of ['compiler', 'fonts']) cpSync(join(root, 'web', dir), join(out, dir), { recursive: true });

  const fullCatalog = catalog(true);
  writeFileSync(join(out, 'api', 'contracts.json'), JSON.stringify(fullCatalog));
  writeFileSync(
    join(out, 'api', 'setup.json'),
    JSON.stringify({ server: 'ra mcp', hosted: true }),
  );

  for (const def of available()) {
    writeFileSync(join(out, 'api', 'wasm', def.id + '.wasm'), wasm(def.id));
  }

  console.log(`Built static ${check ? 'test bundle' : 'web-dist/'} with ${fullCatalog.length} contracts and browser WASM compiler.`);
} finally {
  if (check) rmSync(out, { recursive: true, force: true });
}
