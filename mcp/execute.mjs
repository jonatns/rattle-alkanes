// Invoked with a hard deadline in a separate process. __meta also runs user code.
import { readFileSync } from 'node:fs';
import { createHost } from './host.mjs';

try {
  const { wasm, self, call } = JSON.parse(readFileSync(0, 'utf8'));
  const host = createHost(Buffer.from(wasm, 'base64'), self);
  const value = call ? host.execute(call) : host.meta();
  process.stdout.write(JSON.stringify({ value }));
} catch (e) {
  process.stdout.write(JSON.stringify({ error: e.message }));
}
