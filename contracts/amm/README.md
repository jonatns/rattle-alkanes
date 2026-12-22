# Constant-product AMM

[Rattle Alkanes](../../README.md) · [Open in compiler](https://rattle-alkanes.vercel.app/#compile/amm) · [Try a swap](https://rattle-alkanes.vercel.app/#playground/amm)

[This example](src/main.rt) pools two assets, charges 0.3% on swaps and issues
liquidity shares under the pool’s own Alkane ID. A deposit of 10,000 units of
each asset creates 10,000 shares. The first provider gets 9,000 and the other
1,000 stay locked. Each reserve and the total share supply must stay below
2^112 raw units.

**Experimental and unaudited. Use test assets only.** The tests include
14 Bitcoin regtest blocks. Live mainnet behavior remains unverified.

## Reproduce

Run from the repository root with Rust, Node.js 22 or later and Z3 installed.

```sh
npm ci --ignore-scripts
npm run amm:build
cargo run --locked -p rattle-alkanes-cli --bin ra -- audit contracts/amm
npm run amm:math
npm run amm:test
```

The build runs `ra build contracts/amm` with the workspace compiler. It emits
[WebAssembly](dist/amm.wasm) with an embedded [ABI](dist/abi.json), a
[gzip archive](dist/amm.wasm.gz), a [TypeScript client](dist/client.ts),
[Z3 obligations](dist/proof.smt2) and [checksums](dist/SHA256SUMS).
The module starts with one 64 KiB page. The host can grow it to 512 pages.

## Interface

Each argument is an unsigned 128-bit integer. A deadline of zero disables
expiration. Otherwise the current block height must be at most the deadline.
Initialization alone permits omitting the deadline. Only zero padding may
follow a call. Send the exact incoming assets shown below.

| Opcode | Method and arguments | Incoming | Success |
| ---: | --- | --- | --- |
| 0 | initialize([deadline]) | A and B in seed order | LP shares |
| 1 | swap(min_out, deadline) | Either A or B | The other asset |
| 2 | state() | None | 112 bytes of pool state |
| 3 | quote(dir, dx) | None | 16-byte LE output, possibly zero |
| 4 | add_liquidity(min_shares, deadline) | A and B in either order | LP shares followed by nonzero refunds in A, B order |
| 5 | remove_liquidity(min_a, min_b, deadline) | Pool LP shares | A and B in seed order |

Initialization is permissionless and one-time. IDs must be distinct, in
namespaces 2, 4 or 32, and different from the pool ID. Direction 0 spends A
and 1 spends B. Swaps derive direction from the actual transfer and require
positive min_out. All mutations reject zero inputs and zero payouts.
Add and remove minima may be zero. An error calls abort and returns no
transfers or storage writes.

Storage uses one key, `/pool`. Offsets 0, 32, 48, 80 and 96 hold the
32-byte A ID, 16-byte reserve X, 32-byte B ID, 16-byte reserve Y and
16-byte supply S respectively. Each ID contains two little-endian u128
words. Quantities are little-endian.

The host follows [alkanes-rs at ea38c87](https://github.com/kungfuflex/alkanes-rs/tree/ea38c878931ff4b6dd64dd011962f2203d6e0a35).
The linker in `src/vm/instance.rs` registers `env.__height(i32) -> ()`.
It writes a little-endian u64 into the supplied ArrayBuffer.
The load functions in `src/vm/host_functions.rs` return the destination
pointer through `send_to_arraybuffer` in `src/vm/utils.rs`. The generated code checks
these pointers and buffer lengths. Context sizes are bounded at 4,096 bytes.

## Editing the example

Set `FEE_FACTOR` to the input retained for pricing per 1,000 units. Its allowed
range is 1 through 1,000. Swaps and quotes should use the same factor.
`LOCKED_SHARES` must be a positive `u64`. Edit these constants in
[src/main.rt](src/main.rt) and rebuild. The independent models and recorded
blocks describe the original parameters.

Each `pool::` call uses a `liquidity_pool` field and occupies one whole opcode
handler. Forward the handler’s `u128` words in declaration order, then supply
any constant required by the operation. The compiler limits `u128` to these
interfaces. The contract can own one such pool because every share uses the
same Alkane ID. The compiler rejects extra `transfer_self` calls and additional
proof clauses on these handlers.

## Accounting

- Seed supply is floor(sqrt(X × Y)). It must exceed 1,000. Exactly 1,000
  shares remain permanently unissued, and circulating supply is S − 1,000.
  The lock rejects tiny seeds such as (100, 100). Price manipulation can
  still make small deposits impractical. Set minimum outputs and deadlines.
- For input reserve x, output reserve y and input dx, the largest fee-safe
  payout is floor(997 × dx × y / (1000 × x + 997 × dx)). The pool credits
  the whole input. Its reserve product strictly increases on each swap.
- Adding dx and dy mints the smaller of floor(dx × S / X) and
  floor(dy × S / Y). For s shares, the pool consumes ceil(s × X / S)
  and ceil(s × Y / S) and refunds any excess. Inputs can span u128.
  A candidate quotient beyond u128 saturates at 2^128 − 1 before the
  minimum is taken. This preserves every acceptable mint. A limiting
  candidate that large would fail the supply cap.
- Redeeming s shares consumes the incoming LP transfer, reduces supply
  by s and releases floor(s × X / S) and floor(s × Y / S). The pool
  never returns the redeemed shares. Even the last circulating share
  cannot drain either reserve. A redemption yielding dust on either
  side reverts, so a tiny LP position may need to be combined with others.

## Verification scope

The compiler generates 17 arithmetic checks from the six operations and their
constants, including a check that swap and quote use the same fee. Try changing
only the last argument of `pool::swap` to `998`. Z3 finds a counterexample for
`swap.fee.1`. The following models check the default parameters independently.

[Integer lemmas](math/amm.smt2) check 19 negated claims with Z3 over
mathematical integers. These cover swap optimality and growth, square-root
brackets, the locked floor, capacity, refund bounds, per-asset LP backing,
circulation, long division and cross-product carries. Three negative
controls are satisfiable. Rounding redemptions up or deposit costs down
dilutes LPs. Without the lock, a (1, 3) seed issues one share. Trading
1,000 A for 2 B leaves (1,001, 1), so an offer of 1,000 of each now
buys zero shares. This demonstrates exclusion of a depositor. Such an
offer would revert without transferring the deposit.

[Bit-vector lemmas](math/limbs.smt2) check 15 negated claims about
64-bit limbs, carry and borrow, four 32-bit partial products, and product
widths through 240 bits. The runner rejects unknown results, unexpected
satisfiability and missing checks. The proofs cover the arithmetic models.
Execution tests check the emitted instructions and indexer behavior.

[The host suite](tests/host.cjs) checks complete response bytes against a
BigInt oracle, including every transfer, storage write and error. It uses
Newton iteration for square roots and a binary search for the largest
fee-safe payout. The run includes 22,918 calls with 8,751 expected reverts,
4,096 exhaustive quote triples in the range 1–16, 8,192 seeded mixed
operations and 512 extra full-width cases. It checks the lock through
redemption, both deposit orders, high-limb IDs, deadlines, damaged host
loads, cap boundaries and 18-decimal quantities. The exhaustive grid is
bounded. Full u112 input space is covered only by the stated model lemmas.

[The block replay](tests/replay.cjs) feeds [14 recorded blocks](records/chain.json)
to the bundled indexer, starting from an empty index. Bitcoin Core 29 accepted
every transaction on a private regtest chain. The replay deploys two copies of the token example
and the pool, refunds an expired swap and one below its minimum, swaps both ways,
adds liquidity with a refund of the excess, and redeems the seeder's shares.
After each step it compares the pool's stored reserves with the indexer's own
token ledger. At the end every issued unit is accounted for. To record a fresh
chain with `bitcoind` and `bitcoin-cli` on PATH, run `npm run amm:regtest`.
