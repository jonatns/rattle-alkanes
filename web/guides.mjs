// The reference models are independent of the .rt starters. Each entry follows
// its model's check-sat order, including the deliberate negative controls.
export const models = {
  'aspane-token': {
    scope: 'An independent model checks how each 1,000 RT21 mint changes supply. It does not model the token adapter or transfers.',
    claims: [
      'A mint cannot push supply above 21 million RT21.',
      'When there is room, one mint adds exactly 1,000 RT21.',
      'With less than one mint left, supply stays unchanged.',
    ],
  },
  'constant-product-amm': {
    scope: 'The model checks the 0.30% fee, rounded payout and reserves. The final control intentionally rounds up.',
    claims: [
      'The divisor is positive and the exact quote is smaller than the output reserve.',
      'Division rounds down. An input worth less than one output unit pays zero.',
      'A swap can reduce the output reserve but can never empty it.',
      'After fees, the reserve product meets the required minimum. The division remainder explains the difference.',
      'Paying even one more unit would violate the fee rule.',
      'Keeping the fee makes the product of the two reserves grow.',
      'For bounded reserves, quoting and updating the pool fit in unsigned 64-bit integers.',
      'The products used to check the fee and rounding rules also fit in 64 bits.',
      'Rounding a payout up from 9 to 10 can shrink the reserve product. Z3 should find this bug.',
    ],
  },
  'amm-v2': {
    scope: 'These integer claims cover swaps, liquidity shares and accounting. The hand-written WASM assembly is separate. The last three controls model faulty pool rules.',
    claims: [
      'The initial reserve product fits in the available bits and its square root is in the search range.',
      'Each step in the square-root search keeps the correct answer in range.',
      'The search ends at the unique whole number just below or equal to the square root.',
      'A valid seed issues positive shares and leaves the first 1,000 permanently unissued.',
      'The swap fee and divisor fit in 123 bits and their product calculation fits in 256.',
      'Reserves stay positive and the division remainder stays below the divisor.',
      'No larger whole-unit payout would respect the fee rule.',
      'The reserve product grows even for an input too small to pay one whole unit.',
      'Clamping a very large share calculation leaves the smaller valid share amount unchanged.',
      'Both assets contribute a positive amount and neither refund can be negative.',
      'Deposits preserve the backing of each share and the count of shares in circulation.',
      'Rounding deposit costs up fits in the available bits and respects the exact reserve limit.',
      'Withdrawals leave reserves positive and keep intermediate products within their limits.',
      'Redeeming shares cannot reduce either asset’s backing per remaining share.',
      'Even the last withdrawal preserves the locked share floor and the correct circulating supply.',
      'Each division step keeps the quotient and remainder consistent without overflow.',
      'The division algorithm detects oversized quotients and adjusts for rounding up.',
      'Each bit shift reads the next input bit and writes the correct quotient bit.',
      'The smaller multiplications and carries reconstruct the full 128-bit by 128-bit product.',
      'Rounding a withdrawal up takes too much from remaining liquidity providers.',
      'Rounding deposit costs down gives a new depositor too many shares.',
      'Without locked seed shares, a swap can make a later deposit too small to buy one share.',
    ],
  },
};

export const starters = {
  counter: {
    description: 'Proves increments add exactly the requested amount and updates keep the count within its cap.',
    pattern: /^([ \t]*)current\s*\+\s*delta[ \t]*$/m,
    replacement: '$1current + delta + 1',
    change: 'Added one extra count per increment. A valid increment can now exceed MAX_COUNT.',
    rules: {
      'next_count.ensures.1': 'An increment must add exactly the amount requested.',
      'next_count.ensures.2': 'The result must stay at or below the counter cap.',
      'initialize.ensures.1': 'Initialization must set the count to zero.',
      'increment.prove.3': 'An increment must raise the count without exceeding the cap.',
      'increment.ensures.1': 'The stored count must stay within the cap after an increment.',
      'decrement.ensures.1': 'The stored count must stay within the cap after a decrement.',
    },
  },
  token: {
    description: 'Proves a mint adds 1,000 RT21 when there is room and never exceeds 21 million tokens.',
    pattern: /if\s+s\s*\+\s*MINT_AMOUNT\s*<=\s*MAX_SUPPLY/,
    replacement: 'if s <= MAX_SUPPLY',
    change: 'Removed the mint amount from the cap check. A mint can now succeed at MAX_SUPPLY.',
    rules: {
      'next_supply.ensures.1': 'The next supply must stay within the cap.',
      'next_supply.ensures.2': 'Minting must never reduce supply.',
      'next_supply.ensures.3': 'Below the cap, minting must add exactly 1,000 tokens.',
      'next_supply.ensures.4': 'At the cap, the next supply must equal the current supply.',
      'initialize.ensures.1': 'Initialization must set supply to zero.',
      'mint.prove.3': 'The new supply must fit within the cap before it is stored.',
      'mint.ensures.1': 'After minting, stored supply must stay within the cap.',
      'mint.contract_ensures.1': 'The tokens paid out must equal the increase in recorded supply.',
    },
  },
  amm: {
    description: 'Proves the quote is the largest whole-unit payout allowed by the 0.30% fee and cannot drain the pool.',
    // Keep FEE_FACTOR unchanged in the specification. Changing the constant
    // everywhere would silently change the rule as well as the implementation.
    pattern: /let\s+num\s*=\s*FEE_FACTOR\s*\*\s*dx\s*\*\s*y/,
    replacement: 'let num = 998 * dx * y',
    change: 'Changed only the numerator from 997 to 998. The quote can now pay more than the fee rule allows.',
    rules: {
      'quote_math.ensures.1': 'The quote must leave some of the output asset in the pool.',
      'quote_math.ensures.2': 'The payout must preserve the minimum reserve product after fees.',
      'quote_math.ensures.3': 'Paying one more unit would violate the fee rule.',
      'swap.pool_product.3': 'A swap must never shrink the product of the two reserves.',
    },
  },
};

export function breakInvariant(source, id) {
  const { pattern, replacement } = starters[id];
  const changed = source.replace(pattern, replacement);
  if (changed === source) return null;
  const index = source.search(pattern);
  return { source: changed, line: source.slice(0, index).split('\n').length };
}

export function auditStatus(audit) {
  if (audit == null) return { label: 'No report', tone: '' };
  const passed = audit.passed;
  if (passed === true) return { label: 'Checks passed', tone: 'proved' };
  if (passed === false) return { label: 'Checks failed', tone: 'bad' };
  return { label: 'See report', tone: '' };
}

// A state() result contains two triples of little-endian 128-bit words.
export function decodePool(raw, u128) {
  if (raw.length !== 96) return null;
  const reserveA = u128(raw, 32), reserveB = u128(raw, 80);
  return {
    assetA: u128(raw) + ':' + u128(raw, 16), reserveA,
    assetB: u128(raw, 48) + ':' + u128(raw, 64), reserveB,
    product: reserveA * reserveB,
  };
}

// Same illustrative 150 vB transaction envelope as "ra build". The catalog
// estimator instead has per-build overhead from recorded deployments.
export async function deployEstimate(bytes) {
  let size = bytes.length;
  let compressed = false;
  if (typeof CompressionStream !== 'undefined') {
    const stream = new Blob([bytes]).stream().pipeThrough(new CompressionStream('gzip'));
    size = (await new Response(stream).arrayBuffer()).byteLength;
    compressed = true;
  }
  const witness = Math.ceil(size / 4);
  return { size, compressed, witness, sats: 2 * (150 + witness) };
}
