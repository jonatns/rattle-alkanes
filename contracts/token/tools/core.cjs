// Read-only Core queries. Does not request wallet signatures or send transactions.
const { execFileSync } = require('node:child_process');
const assert = require('node:assert/strict');
const { savePlan } = require('./prepare.cjs');
const { check } = require('./check.cjs');
function planFromCore(rpc, network, txid, vout, feeRate, dir, alkaneId) {
  const chain = { mainnet: 'main', regtest: 'regtest', signet: 'signet', testnet4: 'testnet4' }[
    network
  ];
  assert.equal(rpc('getblockchaininfo').chain, chain, 'check network');
  assert(/^[a-fA-F0-9]{64}$/.test(txid));
  assert(Number.isSafeInteger(vout) && vout >= 0);
  const coin = rpc('gettxout', txid, vout);
  assert(coin && coin.confirmations > 0, 'select a confirmed, unspent coin');
  assert(!coin.coinbase || coin.confirmations >= 101, 'immature coinbase');
  const address = coin.scriptPubKey.address;
  assert(
    address && rpc('getaddressinfo', address).ismine,
    'use an address controlled by this wallet',
  );
  const fundingHex = rpc('gettransaction', txid).hex;
  const plan = savePlan(
    {
      network,
      action: alkaneId === undefined ? 'deploy' : 'mint',
      txid,
      vout,
      address,
      fundingHex,
      feeRate,
      alkaneId,
    },
    dir,
  );
  check(dir);
  return plan;
}
module.exports = { planFromCore };
if (require.main === module) {
  const [network, wallet, outpoint, rate, dir, action, id, ...extra] = process.argv.slice(2);
  if (
    !['mainnet', 'regtest', 'testnet4', 'signet'].includes(network) ||
    !wallet ||
    !dir ||
    !/^([a-f0-9]{64}):[0-9]+$/.test(outpoint) ||
    extra.length ||
    !((action === 'deploy' && !id) || (action === 'mint' && id))
  )
    throw Error(
      'node contracts/token/tools/core.cjs NETWORK WALLET TXID:VOUT SAT_PER_VB NEW_DIR deploy|mint [2:N]',
    );
  const chain = network === 'mainnet' ? 'main' : network;
  const rpc = (...args) =>
    JSON.parse(
      execFileSync(
        'bitcoin-cli',
        ['-chain=' + chain, '-rpcwallet=' + wallet, ...args.map(String)],
        { encoding: 'utf8', maxBuffer: 16000000 },
      ),
    );
  const [txid, vout] = outpoint.split(':');
  const { info } = planFromCore(rpc, network, txid, Number(vout), Number(rate), dir, id);
  console.log(info);
  console.log(
    'Nothing sent. Check that the input carries only BTC. Back up the entire plan directory.',
  );
}
