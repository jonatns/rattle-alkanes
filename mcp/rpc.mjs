// MCP JSON-RPC, shared by the local server and the hosted API.
import { available, contract } from './catalog.mjs';

export const versions = ['2025-11-25', '2025-06-18', '2025-03-26', '2024-11-05'];
export const error = (id, code, message) => ({ jsonrpc: '2.0', id, error: { code, message } });
const uri = d => 'rattle://contracts/' + d.id;
const isObject = o => o !== null && typeof o === 'object' && !Array.isArray(o);

export async function rpc(request, tools, callTool) {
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
        const value = await callTool(params.name, params.arguments ?? {});
        return success({ content: [{ type: 'text', text: JSON.stringify(value) }], structuredContent: value });
      } catch (e) {
        return success({ isError: true, content: [{ type: 'text', text: e.message }] });
      }
    }
    case 'resources/list': return success({ resources: available().map(d => ({
      name: d.name, uri: uri(d), mimeType: 'application/json', description: 'Source, ABI, compiler proof, independent math models and logs',
    })) });
    case 'resources/read': {
      const d = available().find(d => uri(d) === params.uri);
      if (!d) return error(id, -32002, 'Resource not found');
      return success({ contents: [{ uri: uri(d), mimeType: 'application/json', text: JSON.stringify(contract(d.id, true)) }] });
    }
    default: return error(id, -32601, 'Method not found');
  }
}
