// Deterministic replay into an empty index. No wallet, RPC or state injection.
const assert = require('node:assert/strict');
const { scenario } = require('./chain.cjs');
const record = require('../records/chain.json');
assert.equal(record.network, 'regtest');
let pos = 0;
scenario(() => record.events[pos++]);
assert.equal(pos, record.events.length);
