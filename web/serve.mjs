import { readFileSync } from 'node:fs';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { catalog, available, wasm } from '../mcp/catalog.mjs';
import { callTool } from '../mcp/tools.mjs';
import { bodyText, handleMcp, json, listen, localRequest } from '../mcp/server.mjs';

const files = new Map([
  ['/', ['index.html', 'text/html; charset=utf-8']],
  ['/index.html', ['index.html', 'text/html; charset=utf-8']],
  ['/styles.css', ['styles.css', 'text/css; charset=utf-8']],
  ['/app.js', ['app.js', 'text/javascript; charset=utf-8']],
  ['/guides.mjs', ['guides.mjs', 'text/javascript; charset=utf-8']],
  ['/host.mjs', ['../mcp/host.mjs', 'text/javascript; charset=utf-8']],
  ['/horizon.svg', ['horizon.svg', 'image/svg+xml']],
  ['/favicon.svg', ['favicon.svg', 'image/svg+xml']],
  ['/fonts/newsreader.woff2', ['fonts/newsreader.woff2', 'font/woff2']],
  ['/fonts/instrument-sans.woff2', ['fonts/instrument-sans.woff2', 'font/woff2']],
  ['/compiler/rattle_alkanes_wasm.js', ['compiler/rattle_alkanes_wasm.js', 'text/javascript; charset=utf-8']],
  ['/compiler/rattle_alkanes_wasm_bg.wasm', ['compiler/rattle_alkanes_wasm_bg.wasm', 'application/wasm']],
]);

export async function serve(req, res) {
  const url = req.url;
  if (url === '/mcp') return handleMcp(req, res);
  if (!localRequest(req, res)) return;
  res.setHeader('X-Content-Type-Options', 'nosniff');
  res.setHeader('Content-Security-Policy', "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; frame-ancestors 'none'; base-uri 'none'; object-src 'none'");
  res.setHeader('Cache-Control', 'no-store');
  try {
    if (req.method === 'GET') {
      if (files.has(url)) {
        const [path, type] = files.get(url);
        const file = readFileSync(new URL(path, import.meta.url));
        res.writeHead(200, { 'Content-Type': type }).end(file);
        return;
      }
      if (url === '/api/contracts') return json(res, 200, catalog(true));
      if (url === '/api/setup') return json(res, 200, { server: fileURLToPath(new URL('../mcp/server.mjs', import.meta.url)) });
      const def = available().find(d => url === '/api/wasm/' + d.id);
      if (def) {
        const bytes = wasm(def.id);
        res.writeHead(200, { 'Content-Type': 'application/wasm' }).end(bytes);
        return;
      }
    }
    if (req.method === 'POST' && (url === '/api/prove' || url === '/api/verify')) {
      const args = JSON.parse(await bodyText(req));
      const name = url === '/api/prove' ? 'prove_math' : 'verify_bytecode';
      return json(res, 200, callTool(name, args, { http: true }));
    }
    json(res, 404, { error: 'Not found' });
  } catch (e) {
    json(res, e.status || 400, { error: e.message });
  }
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  const index = process.argv.indexOf('--port');
  listen(serve, index < 0 ? process.env.PORT : process.argv[index + 1]);
}
