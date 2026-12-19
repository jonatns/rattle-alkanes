const fs = require('node:fs'),
  assert = require('node:assert/strict'),
  vm = require('node:vm');
const html = fs.readFileSync(__dirname + '/amm-demo.html', 'utf8');
const elements = Object.fromEntries(
  Array.from(html.matchAll(/ id="(\w+)"/g), (m) => [
    m[1],
    {
      dataset: {},
      setAttribute(k, v) {
        this[k] = v;
      },
      addEventListener(k, fn) {
        this[k] = fn;
      },
    },
  ]),
);
const js = html.split('<script>')[1].split('</script>')[0];
const ctx = vm.createContext({
  document: { getElementById: (id) => elements[id] },
  crypto: require('node:crypto').webcrypto,
  WebAssembly,
  TextEncoder,
  TextDecoder,
  Uint8Array,
  atob,
  console,
});
(async () => {
  await vm.runInContext(js, ctx);
  const t = (id) => elements[id].textContent;
  const act = () => elements.trade.submit({ preventDefault() {} });
  assert.equal(t('status'), 'Pool ready', t('help'));
  assert.equal(t('before'), '800,000,000,000,000');
  const q = (997n * 1000000n * 40000000n) / (1000n * 20000000n + 997n * 1000000n);
  assert.equal(t('quote'), q.toLocaleString('en-US') + ' B');
  elements.tight.click();
  act();
  assert.equal(t('status'), 'Swap rejected');
  assert.equal(t('before'), t('after'));
  elements.min.value = String(q);
  elements.min.input();
  act();
  assert.equal(t('status'), 'Swap accepted');
  console.log(t('receipt'));
  assert.equal(t('a1'), '21,000,000');
  assert.equal(t('b1'), (40000000n - q).toLocaleString('en-US'));
  elements.ba.click();
  act();
  assert.equal(t('status'), 'Swap accepted');
  console.log(t('receipt'));
  elements.tight.click();
  act();
  assert.equal(t('status'), 'Swap rejected');
  assert.equal(t('before'), t('after'));
  for (const v of ['0', '-3', '.01', '100000000', '1e6', '']) {
    elements.amount.value = v;
    elements.amount.input();
    assert.equal(elements.run.disabled, true);
  }
  elements.reset.click();
  assert.equal(t('after'), '800,000,000,000,000');
  elements.ba.click();
  elements.amount.value = '1';
  elements.amount.input();
  act();
  assert.equal(t('status'), 'Swap rejected');
  assert.equal(t('quote'), '0 A');
  console.log(
    'PASS · SHA-256, seed, contract quote, both directions, minOut success and failure, reserve product, input bounds, reset, zero quote.',
  );
})().catch((e) => {
  console.error(e);
  process.exitCode = 1;
});
