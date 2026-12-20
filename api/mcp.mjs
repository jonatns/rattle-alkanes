import { available, catalog, contract, proveMath, readJsonBody, sendJson, simulateAlkane, verifyBytecode } from './_lib.mjs';
import { tools } from '../mcp/tools.mjs';

const versions = ['2025-11-25', '2025-06-18', '2025-03-26', '2024-11-05'];
const error = (id, code, message) => ({ jsonrpc: '2.0', id, error: { code, message } });
const uri = d => 'rattle://contracts/' + d.id;
const isObject = o => o !== null && typeof o === 'object' && !Array.isArray(o);

const hostedTools = tools.map(tool => {
  if (tool.name !== 'verify_bytecode') return tool;
  const props = { ...tool.inputSchema.properties };
  delete props.target_path;
  return {
    ...tool,
    inputSchema: {
      ...tool.inputSchema,
      properties: props,
      allOf: [
        tool.inputSchema.allOf[0],
        { oneOf: [{ required: ['target_base64'] }, { required: ['target_hex'] }] },
      ],
    },
  };
});

async function dispatchTool(name, args = {}) {
  if (!isObject(args)) throw Error('Tool arguments must be a JSON object');
  const schema = hostedTools.find(t => t.name === name)?.inputSchema;
  if (!schema) throw Error('Unknown tool');
  if (Object.keys(args).some(k => !Object.hasOwn(schema.properties, k))) {
    throw Error('Invalid tool arguments');
  }
  switch (name) {
    case 'list_contracts': return { contracts: catalog() };
    case 'read_contract': return contract(args.contract, true);
    case 'prove_math': return await proveMath(args);
    case 'simulate_alkane': return simulateAlkane(args);
    case 'verify_bytecode': return verifyBytecode(args);
    default: throw Error('Unknown tool');
  }
}

async function handleRpc(request) {
  if (!isObject(request) || request.jsonrpc !== '2.0' || typeof request.method !== 'string' ||
      (request.id != null && !['number', 'string'].includes(typeof request.id))) {
    return error(null, -32600, 'Invalid Request');
  }
  const { id, method, params = {} } = request;
  if (id === undefined) return null;
  const success = result => ({ id, jsonrpc: '2.0', result });
  if (!isObject(params)) return error(id, -32602, 'Invalid params');

  switch (method) {
    case 'initialize':
      return success({
        protocolVersion: versions.includes(params.protocolVersion) ? params.protocolVersion : versions[0],
        serverInfo: { name: 'rattle-alkanes', version: '1.0.0' },
        capabilities: { tools: {}, resources: {} },
      });
    case 'ping':
      return success({});
    case 'tools/list':
      return success({ tools: hostedTools });
    case 'tools/call': {
      if (!hostedTools.some(t => t.name === params.name)) return error(id, -32602, 'Unknown tool');
      try {
        const value = await dispatchTool(params.name, params.arguments ?? {});
        return success({
          content: [{ type: 'text', text: JSON.stringify(value) }],
          structuredContent: value,
        });
      } catch (e) {
        return success({ isError: true, content: [{ type: 'text', text: e.message }] });
      }
    }
    case 'resources/list':
      return success({
        resources: available().map(d => ({
          name: d.name,
          uri: uri(d),
          mimeType: 'application/json',
          description: 'Source, ABI, proof models and logs',
        })),
      });
    case 'resources/read': {
      const d = available().find(d => uri(d) === params.uri);
      if (!d) return error(id, -32002, 'Resource not found');
      return success({
        contents: [{ uri: uri(d), mimeType: 'application/json', text: JSON.stringify(contract(d.id, true)) }],
      });
    }
    default:
      return error(id, -32601, 'Method not found');
  }
}

export default async function handler(req, res) {
  if (req.method !== 'POST') {
    res.setHeader('Allow', 'POST');
    return sendJson(res, 405, { error: 'Use POST /mcp' });
  }
  const version = req.headers['mcp-protocol-version'];
  if (version && !versions.includes(version)) {
    return sendJson(res, 400, error(null, -32600, 'Unsupported MCP version'));
  }
  try {
    const body = await readJsonBody(req);
    const response = await handleRpc(body);
    if (!response) {
      res.statusCode = 202;
      return res.end();
    }
    const status = [-32700, -32600].includes(response.error?.code) ? 400 : 200;
    return sendJson(res, status, response);
  } catch (e) {
    return sendJson(res, e.status || 400, error(null, -32600, e.message));
  }
}
