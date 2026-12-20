# Constant-product AMM v2

An experimental Alkanes pool with a 0.3% swap fee and UTXO-held LP shares.
The deployed pool's own Alkane ID (`myself`) identifies the LP token.
Each reserve and the total share supply must stay below 2^112 raw units.
For example, seeding 21,000,000 Aspane and 21,000,000 frBTC at eight decimals
each records 2,100,000,000,000,000 units on both sides and issues
2,099,999,999,999,000 LP units to the initializer.

**Unaudited. Use test assets only.** The Z3 proofs cover arithmetic models.
The optimized WASM was tested in a Node host. Native Rattle proof checking,
Bitcoin block replay, indexer custody behavior and fuel costs remain unverified.

## Reproduce

From the repository root, with Node, Python 3, Z3, shasum, WABT and Binaryen
installed, run the following commands. The build also looks for the pinned
WABT and Binaryen executables in `amm/node_modules/.bin`.

```sh
sh amm-v2/math/check.sh
sh amm-v2/tools/build.sh
node amm-v2/tests/host.cjs
(cd amm-v2/dist && shasum -a 256 -c SHA256SUMS)
```

The build embeds [the ABI](contract/alkane.json) in [the hand-written WAT](contract/amm_v2.wat),
assembles it with wat2wasm, runs wasm-opt with `--enable-bulk-memory -Oz`,
validates the result and creates the gzip archive and checksums.
The generated [WASM](dist/amm_v2.wasm) is 3,619 bytes and its [gzip archive](dist/amm_v2.wasm.gz)
is 1,906 bytes with the local tool versions. The module declares one initial 64 KiB page with no guest `memory.grow` and allows host-side growth to 512 pages as required by the pinned Alkanes runtime.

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
words. Quantities are little-endian. The v1 state layout is incompatible.

The host follows [alkanes-rs at ea38c87](https://github.com/kungfuflex/alkanes-rs/tree/ea38c878931ff4b6dd64dd011962f2203d6e0a35).
The linker in `src/vm/instance.rs` registers `env.__height(i32) -> ()`.
It writes a little-endian u64 into the supplied ArrayBuffer.
The load functions in `src/vm/host_functions.rs` return the destination
pointer through `send_to_arraybuffer` in `src/vm/utils.rs`. The adapter checks
these pointers and buffer lengths. Context sizes are bounded at 4,096 bytes.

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
  by s and releases floor(s × X / S) and floor(s × Y / S). The adapter
  never returns the redeemed shares. Even the last circulating share
  cannot drain either reserve. A redemption yielding dust on either
  side reverts, so a tiny LP position may need to be combined with others.

## Verification scope

[Integer lemmas](math/amm_v2.smt2) check 19 negated claims with Z3 over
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
satisfiability and missing checks. These proofs do not mechanically connect
the mathematical model to the WAT, optimizer or chain state.

[The host suite](tests/host.cjs) checks complete response bytes against a
BigInt oracle, including every transfer, storage write and error. It uses
Newton iteration for square roots and a binary search for the largest
fee-safe payout. The run includes 22,918 calls with 8,751 expected reverts,
4,096 exhaustive quote triples in the range 1–16, 8,192 seeded mixed
operations and 512 extra full-width cases. It checks the lock through
redemption, both deposit orders, high-limb IDs, deadlines, damaged host
loads, cap boundaries and 18-decimal quantities. The exhaustive grid is
bounded. Full u112 input space is covered only by the stated model lemmas.

[The Rattle source](contract/src/main.rt) specifies the pure arithmetic
and successful LP transitions. [The proof prelude](contract/proofs/Lib.antt)
selects the automatic tactic. The native Linux x86-64 AVX2 toolchain was
unavailable on the macOS ARM64 build host. The Rattle source has not been
compiled or proved and may need loop invariants or further proof work.
The WAT build is independent of that source.
