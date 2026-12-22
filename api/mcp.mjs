import { hostedTools, proveMath, readJsonBody, sendJson, simulateAlkane, verifyBytecode } from './_lib.mjs';
import { catalog, contract } from '../mcp/catalog.mjs';
import { error, rpc, versions } from '../mcp/rpc.mjs';
import { checkArguments } from '../mcp/tools.mjs';

function callTool(name, args) {
  checkArguments(hostedTools, name, args);
  switch (name) {
    case 'list_contracts': return { contracts: catalog() };
    case 'read_contract': return contract(args.contract, true);
    case 'prove_math': return proveMath(args);
    case 'simulate_alkane': return simulateAlkane(args);
    case 'verify_bytecode': return verifyBytecode(args);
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
    const response = await rpc(body, hostedTools, callTool);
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
