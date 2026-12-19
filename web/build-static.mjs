import { cpSync, mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { available, catalog, root, wasm } from '../mcp/catalog.mjs';

const out = join(root, 'web-dist');
rmSync(out, { recursive: true, force: true });
mkdirSync(join(out, 'api', 'wasm'), { recursive: true });
mkdirSync(join(out, 'compiler'), { recursive: true });

for (const file of ['index.html', 'styles.css', 'app.js']) {
  cpSync(join(root, 'web', file), join(out, file));
}
cpSync(join(root, 'mcp', 'host.mjs'), join(out, 'host.mjs'));
cpSync(join(root, 'web', 'compiler'), join(out, 'compiler'), { recursive: true });

const fullCatalog = catalog(true);
writeFileSync(join(out, 'api', 'contracts.json'), JSON.stringify(fullCatalog));
writeFileSync(
  join(out, 'api', 'setup.json'),
  JSON.stringify({ server: 'ra mcp', hosted: true }),
);

for (const def of available()) {
  writeFileSync(join(out, 'api', 'wasm', def.id + '.wasm'), wasm(def.id));
}

console.log(`Built static web-dist/ with ${fullCatalog.length} contracts and browser WASM compiler.`);
