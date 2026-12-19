import { readJsonBody, sendJson, verifyBytecode } from './_lib.mjs';

export default async function handler(req, res) {
  if (req.method !== 'POST') {
    res.setHeader('Allow', 'POST');
    return sendJson(res, 405, { error: 'Use POST /api/verify' });
  }
  try {
    const body = await readJsonBody(req);
    const result = verifyBytecode(body);
    return sendJson(res, 200, result);
  } catch (e) {
    return sendJson(res, e.status || 400, { error: e.message });
  }
}
