import { createServer } from 'node:http';
import { createInterface } from 'node:readline';
import { pathToFileURL } from 'node:url';
import { once } from 'node:events';
import { error, rpc, versions } from './rpc.mjs';
import { tools, callTool } from './tools.mjs';

const limit = 1024 * 1024;

async function dispatch(body, http) {
  let message;
  try { message = JSON.parse(body); } catch { return error(null, -32700, 'Parse error'); }
  try {
    return await rpc(message, tools, (name, args) => callTool(name, args, { http }));
  } catch (e) { return error(message?.id ?? null, -32603, e.message); }
}

export function json(res, status, data) {
  res.writeHead(status, { 'content-type': 'application/json', 'cache-control': 'no-store' });
  res.end(JSON.stringify(data));
}

// Loopback only, including the Host header to prevent DNS rebinding.
export function localRequest(req, res) {
  const { host, origin } = req.headers;
  if (!/^(localhost|127\.0\.0\.1)(:\d+)?$/i.test(host) || (origin && origin !== 'http://' + host)) {
    json(res, 403, { error: 'Only same-origin loopback requests are allowed' });
    return false;
  }
  return true;
}

export async function bodyText(req) {
  if (!/^application\/json(?:\s*;|$)/i.test(req.headers['content-type'] ?? ''))
    throw Object.assign(Error('Expected application/json'), { status: 415 });
  const chunks = [];
  let size = 0;
  for await (const chunk of req) {
    if ((size += chunk.length) > limit) throw Object.assign(Error('Body exceeds 1 MiB'), { status: 413 });
    chunks.push(chunk);
  }
  return Buffer.concat(chunks).toString('utf8');
}

// Stateless Streamable HTTP uses JSON POST responses and no server-initiated SSE.
export async function handleMcp(req, res) {
  if (!localRequest(req, res)) return;
  if (req.url !== '/mcp') return json(res, 404, { error: 'Not found' });
  if (req.method !== 'POST') {
    res.setHeader('Allow', 'POST');
    return json(res, 405, { error: 'Use POST /mcp' });
  }
  const version = req.headers['mcp-protocol-version'];
  if (version && !versions.includes(version)) return json(res, 400, error(null, -32600, 'Unsupported MCP version'));
  try {
    const response = await dispatch(await bodyText(req), true);
    if (!response) return res.writeHead(202).end();
    json(res, [-32700, -32600].includes(response.error?.code) ? 400 : 200, response);
  } catch (e) {
    json(res, e.status || 400, error(null, -32600, e.message));
  }
}

export function listen(handler, port = 4321, path = '') {
  const server = createServer(handler);
  server.listen(Number(port), '127.0.0.1', () => {
    console.error('Rattle Alkanes http://127.0.0.1:' + server.address().port + path);
  });
  return server;
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  if (process.argv[2] === '--http') listen(handleMcp, process.argv[3] ?? process.env.PORT, '/mcp');
  else {
    const lines = createInterface({ input: process.stdin, crlfDelay: Infinity });
    for await (const line of lines) {
      const response = Buffer.byteLength(line) > limit ? error(null, -32600, 'Body exceeds 1 MiB') : await dispatch(line, false);
      if (response && !process.stdout.write(JSON.stringify(response) + '\n')) await once(process.stdout, 'drain');
    }
  }
}
