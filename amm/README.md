# Rattle Alkanes · Constant-product AMM

**Local prototype. Seed assets stay in this pool permanently.** The contract supports a single pair, one initial deposit, exact-input swaps in both directions, a minimum output, quotes, and reserve inspection. It issues no liquidity shares and offers no liquidity withdrawal. Use only disposable test assets.

[Download the offline swap demo](demo/amm-demo.html) · [Proof note](math/AMM-proof.pdf) · [Rattle source](contract/src/main.rt) · [Adapter](contract/adapter.wat) · [ABI](dist/abi.json) · [Math](math/README.md) · [Tests](records/tests.log)

## What the math guarantees

Let x be the reserve of the asset paid in, y the reserve of the asset paid out, and d the amount received. All are positive integers in raw asset units. Reverse trades exchange the roles of x and y. The fee is 0.3% of the input in the pricing formula. The full input stays in the pool.

    D = 1000x + 997d
    q = floor(997dy / D)
    X = x + d
    Y = y − q

The contract applies the fee before the single final division. Set r = 997dy − Dq. Integer division guarantees 0 ≤ r < D. Substituting q gives two identities.

    D · Y = 1000xy + r
    1000 · (XY − xy) = r + 3dY

The first means q is the largest integer payout that respects the fee-adjusted invariant. One more unit would violate it because r < D. The second shows the actual reserve product increases strictly because d and Y are positive. A zero quote cannot be executed because the minimum must be positive. Trades receiving less than the specified minimum abort.

For example, with 1,000 units on each side and 10 paid in, the contract quotes 9. The new product is 1,010 × 991 = 1,000,910. Rounding up to 10 would instead leave 1,010 × 990 = 999,900, below the starting product.

## Evidence and limits

| Layer | Result | Evidence |
|---|---|---|
| Rattle source | Checked exact floor, the two rounding bounds, positive remaining reserve, fee-adjusted and actual product inequalities, and minimum-output behavior. Two deliberately broken versions failed the proof. | [Source](contract/src/main.rt), [prover run](records/proof.log), [ceiling mutation](records/amm_round_up.log), [ignored minimum](records/amm_ignore_minimum.log) |
| Independent mathematics | Z3 checked six claims over all positive mathematical integers plus two machine-range checks. | [Equations](math/quote.smt2), [results](records/math.log) |
| Optimized WASM | A narrow symbolic check verified the compiled quote's arithmetic and absence of overflow or division by zero in the supported domain. A fee mutation to 998 failed. | [Checker](math/wasm.py), [results](records/math.log) |
| Adapter and execution | 15,249 direct WASM calls, including 5,000 alternating trades with a binary-search price reference, plus a replay of 11 Bitcoin Core regtest blocks through the local Alkanes indexer. | [Host](tests/host.cjs), [chain assertions](tests/chain.cjs), [blocks](records/chain.json), [results](records/tests.log) |

The Rattle code implements quote and swap acceptance. The hand-written WebAssembly text adapter handles asset identity, amount validation, state changes and outgoing transfers. The proof assumes valid inputs, exact credit of the input, and exact debit of the output. The adapter and host receive execution tests. Their complete behavior, Bitcoin scripts, indexer, wallets, market prices, transaction ordering and economic security are outside the proof. Bitcoin Core validates Bitcoin transactions. A separate Alkanes indexer interprets asset movements. This experimental build has no independent security audit.

## What happened on regtest

Two deployments of the Aspane fixture provide distinct test assets at local IDs 2:1 and 2:2. The pool received ID 2:3 on this isolated chain only. Values are raw units. The test reads both the contract's reserve state and the independent asset ledger after each operation.

| Action | User received | A reserve | B reserve | Product |
|---|---|---:|---:|---:|
| Seed pool | No shares | 20,000,000 | 40,000,000 | 800,000,000,000,000 |
| Send 1,000,000 A, minimum 1,899,319 B | All 1,000,000 A refunded | 20,000,000 | 40,000,000 | 800,000,000,000,000 |
| Spend that same 1,000,000 A, minimum 1,899,318 B | 1,899,318 B | 21,000,000 | 38,100,682 | 800,114,322,000,000 |
| Send 2,000,000 B | 1,044,377 A | 19,955,623 | 40,100,682 | 800,234,092,034,886 |

The tested protostones route output and refund to output 0. Fees still apply to failed trades. With a target of 2 sat/vB and conservative signature budgeting, the recorded pool commit and two-input seed plus reveal cost 306 + 1,096 = 1,402 test sats. Each swap transaction cost 284 test sats, including the refunded attempt. These exclude preparing the two test tokens.

## Contract interface

Each context argument is a little-endian u128. The adapter accepts zero trailing padding. It checks high limbs before narrowing quantities. The positive raw amounts x, y, d, and minimum each have a 100,000,000-unit limit, and x + d must also be at most 100,000,000. With eight display decimals, this is a maximum of one displayed token per reserve. A swap that would exceed the limit aborts. This small domain keeps even the largest numerator inside unsigned 64-bit range.

| Opcode | Arguments after opcode | Incoming assets | Result |
|---:|---|---|---|
| 0 | none | Two distinct assets | One-time initialization in the order the host delivers the two assets. No LP mint. |
| 1 | minimum output | Exactly one of the pool assets | Direction follows the deposited asset. Transfer the quote or abort. |
| 2 | none | None | 96 bytes containing both reserve records |
| 3 | direction, amount in | None | 16-byte unsigned quote. Direction 0 spends the first asset, direction 1 spends the second. |

The key is `/pool`. Each 48-byte record contains the Alkane block, transaction index and quantity in three u128 fields. Always read the actual stored order. The adapter checks namespaces 2, 4 and 32 and rejects its own ID. The host determines which tokens were delivered. Initialization is permissionless and the test seeds in the deployment transaction. There is no deadline, oracle, administrator, fee withdrawal, or recovery method.

## Reproduce

With Node 24 and npm, run the following from the repository root to check the included module and replay all blocks locally. Only dependency installation requires network access.

    npm ci --ignore-scripts
    (cd amm/dist && sha256sum -c SHA256SUMS)
    npm run amm:test

The replay starts with an empty index and reads saved regtest blocks 106–116. It processes them at logical heights 880000–880010 to activate the protocol in the [pinned v2.1.7 indexer](https://github.com/kungfuflex/alkanes-rs/tree/ea38c878931ff4b6dd64dd011962f2203d6e0a35). It checks the embedded modules, commitments, mint splits, output balances and reserve storage. Funding coinbases precede the saved blocks. The replay assumes their 50 BTC amounts. To regenerate the records in a fresh copy with Bitcoin Core 29 on PATH, use `npm run amm:regtest`. The script starts a temporary regtest node with networking disabled, creates a disposable wallet and replaces records/chain.json.

The independent integer and optimized WASM checks require Python 3 and Z3 4.13.4 on PATH or a Z3 environment variable pointing to its executable. See [math setup](math/README.md).

    npm run amm:math

For the Rattle proof and source rebuild, use Linux x86-64 with AVX2, Python 3, Bash, Node 24.22.3 and the npm lockfile. [docker/Dockerfile.rattle](../docker/Dockerfile.rattle) installs both. Otherwise set RATTLE_HOME and RATTLE_WASM_HOME to the roots of these extracted releases, each containing its bin directory.

- [Rattle compiler distribution](https://github.com/mikamika06/rattleup/releases/tag/rattle-3237c1496), upstream commit [3237c1496](https://github.com/anthropics/rattle/tree/3237c1496bb7566637d2bacf51c67d8c984d4e56), x86-64 Linux archive SHA-256 `71fce15c5c67b74e81a5236d9e5d1a3018adb6ad7244cd82bafa6cd810b3d78f`
- [Community WASM backend v0.1.0](https://github.com/mikamika06/rattle-wasm/releases/tag/v0.1.0), x86-64 Linux archive SHA-256 `f850ab252b619847315a3323addbf1b80893e7372665dde3297132023f85b10e`

Run `npm run amm:prove` for only the native proof, or use the full sequence below. The build runs both rejection controls and extracts both compiled arithmetic functions into the adapter with WABT 1.0.39 and Binaryen 125. The resulting module must match the one in the saved reveal for the replay to pass. The demo builder also pins this hash. See [notices](../notices/) for third-party credits.

    npm run amm:build
    npm run amm:math
    npm run amm:test
    npm run amm:demo
