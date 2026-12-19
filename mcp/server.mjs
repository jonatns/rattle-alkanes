import { createServer } from 'node:http';
import { createInterface } from 'node:readline';
import { pathToFileURL } from 'node:url';
import { once } from 'node:events';
import { available, contract } from './catalog.mjs';
import { tools, callTool } from './tools.mjs';

const versions = ['2025-11-25', '2025-06-18', '2025-03-26', '2024-11-05'];
const limit = 1024 * 1024;
const error = (id, code, message) => ({ jsonrpc: '2.0', id, error: { code, message } });
const uri = d => 'rattle://contracts/' + d.id;
const isObject = o => o !== null && typeof o === 'object' && !Array.isArray(o);

function rpc(request, http) {
  if (!isObject(request) || request.jsonrpc !== '2.0' || typeof request.method !== 'string' ||
      (request.id != null && !['number', 'string'].includes(typeof request.id)))
    return error(null, -32600, 'Invalid Request');
  const { id, method, params = {} } = request;
  if (id === undefined) return null; // Includes notifications/initialized.
  const success = result => ({ id, jsonrpc: '2.0', result });
  if (!isObject(params)) return error(id, -32602, 'Invalid params');
  switch (method) {
    case 'initialize': return success({
      protocolVersion: versions.includes(params.protocolVersion) ? params.protocolVersion : versions[0],
      serverInfo: { name: 'rattle-alkanes', version: '1.0.0' },
      capabilities: { tools: {}, resources: {} },
    });
    case 'ping': return success({});
    case 'tools/list': return success({ tools });
    case 'tools/call': {
      if (!tools.some(t => t.name === params.name)) return error(id, -32602, 'Unknown tool');
      try {
        const value = callTool(params.name, params.arguments, { http });
        return success({ content: [{ type: 'text', text: JSON.stringify(value) }], structuredContent: value });
      } catch (e) {
        return success({ isError: true, content: [{ type: 'text', text: e.message }] });
      }
    }
    case 'resources/list': return success({ resources: available().map(d => ({
      name: d.name, uri: uri(d), mimeType: 'application/json', description: 'Source, ABI, proof models and logs',
    })) });
    case 'resources/read': {
      const d = available().find(d => uri(d) === params.uri);
      if (!d) return error(id, -32002, 'Resource not found');
      return success({ contents: [{ uri: uri(d), mimeType: 'application/json', text: JSON.stringify(contract(d.id, true)) }] });
    }
    default: return error(id, -32601, 'Method not found');
  }
}

function dispatch(body, http) {
  let message;
  try { message = JSON.parse(body); } catch { return error(null, -32700, 'Parse error'); }
  try { return rpc(message, http); } catch (e) { return error(message?.id ?? null, -32603, e.message); }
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
    const response = dispatch(await bodyText(req), true);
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
      const response = Buffer.byteLength(line) > limit ? error(null, -32600, 'Body exceeds 1 MiB') : dispatch(line, false);
      if (response && !process.stdout.write(JSON.stringify(response) + '\n')) await once(process.stdout, 'drain');
    }
  }
}
