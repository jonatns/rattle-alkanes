# Fixed-Cap Alkanes Token

[Rattle Alkanes](../../README.md) · [Open in compiler](https://rattle-alkanes.vercel.app/#compile/token) · [Try a mint](https://rattle-alkanes.vercel.app/#playground/token)

This [example](src/main.rt) starts at zero and mints 1,000 tokens per call until the supply reaches 21 million. The compiler builds the same source in the browser and with `ra build contracts/token`. The package includes the [WebAssembly](dist/token.wasm), an offline Bitcoin PSBT builder and a local regtest deployment.

**Experimental and unaudited.** Z3 checks the source-level supply claims and compiled helper equivalence, while the host ABI, indexer replay, and Bitcoin transaction tools are tested separately. No public token has been issued by this example.

[Deployment guide](DEPLOY.md) · [Contract ABI](dist/abi.json) · [Test results](records/tests.log) · [Checksums](dist/SHA256SUMS)

## Token rules

| Rule | Value |
| --- | --- |
| Initial supply | Zero |
| Mint access | Public from initialization |
| Mint size | 1,000 tokens per successful call (100,000,000,000 raw units) |
| Cap | 21,000 successful calls, 21,000,000 tokens |
| Display convention | 8 decimals, so 1 token is 100,000,000 raw units |
| Supply in raw units at cap | 2,100,000,000,000,000 |
| Name / symbol metadata | None (example omits branding opcodes) |
| Administrator | None |
| Upgrade, pause, burn or supply reset | No such methods |

The limit applies to a single deployed Alkane ID. Anyone may deploy another copy. Publish the confirmed ID and reveal transaction ID for any deployment you intend to identify. Anyone can mint repeatedly, including multiple calls in a single transaction. There is no per-address, per-block or per-transaction throttle. Minting only costs the Bitcoin transaction fee.

## Run the tests

Use Node.js (>= 22) with npm. Run these commands from the repository root.

    npm ci --ignore-scripts
    npm run token:test

The replay is offline after dependency installation. It checks the exact WASM checksums, all 21,000 sequential mints and cap rejection in a direct WASM host, trailing zero-padding acceptance, high-word and malformed-context rejection, three mined regtest blocks against the bundled Alkanes indexer, invalid inputs, and offline Bitcoin PSBT preparation. Only the boundary simulations insert artificial near-cap or corrupted storage. The block replay begins with an empty index and reads the contract from the reveal witness. See [records/tests.log](records/tests.log) and [records/blocks.json](records/blocks.json).

For a fresh, signed local deployment, put Bitcoin Core `bitcoind` and `bitcoin-cli` on `PATH`, then run:

    npm run token:regtest
    npm run token:test

This uses a new temporary data directory, loopback RPC, disabled P2P networking, a disposable wallet, and coins mined on regtest. It regenerates [records/blocks.json](records/blocks.json). The three blocks start at actual regtest height 105. The test feeds their bytes to the bundled mainnet-configured indexer at logical heights 880000–880002 to enable Alkanes. The pinned indexer gives the deployment local ID `2:1`. That ID is not a prediction for any other chain. The first mint was credited at output zero. At a test fee rate of 2 sat/vB the deployment cost 1,332 test sats in fees (306 sat commit + 1,026 sat reveal), and minting cost 338 test sats. Figures exclude the returned postage and are not live fee estimates.

## Interfaces

The deployment cellpack is `[1,0,0]` and each mint uses `[2,N,77]`, where `N` comes from the indexed CREATE trace. Standard transfers happen through the Alkanes output ledger. The contract rejects attached assets, unknown opcodes, oversized high-word opcodes, and nonzero extra arguments. It accepts trailing zero padding from the protostone encoding. Minting emits the running contract's own ID, never a hardcoded ID.

| Opcode | Method | Result |
| ---: | --- | --- |
| 0 | `initialize` | One-time, records zero, no transfers |
| 77 | `mint` | Transfers exactly 100,000,000,000 units or reverts |
| 101 | `total_supply` | Current issuance in raw units |
| 102 | `cap` | 21,000 calls |
| 103 | `minted` | Successful call count |
| 104 | `mint_amount` | 100,000,000,000 units |
| 105 | `max_supply` | 2,100,000,000,000,000 units |

Numeric queries return 16-byte little-endian integers (`u128`). The storage key is `/supply`. ABI metadata is available via `__meta` and [dist/abi.json](dist/abi.json). The contract intentionally omits name, symbol, and arbitrary data opcodes. Display raw balances with the [Alkanes SDK convention of eight decimals](https://github.com/kungfuflex/alkanes-rs/blob/ea38c878931ff4b6dd64dd011962f2203d6e0a35/ts-sdk/src/utils/amounts.ts), and check your wallet's display before any live deployment.

## What the proofs cover

The [contract source](src/main.rt) models supply in `u64` while the compiler's emitted WASM rejects malformed contexts, nonzero high 64-bit limbs in storage (`invalid storage`), oversized opcodes (`unknown opcode`), nonzero trailing calldata (`invalid input`), and out-of-range or misaligned values (`invalid supply`).

- `ra prove contracts/token` discharges 19 Z3 (`QF_NIA`) obligations synthesized into [dist/proof.smt2](dist/proof.smt2), covering `next_supply` overflow freedom, cap postconditions, compiled WASM helper equivalence (`next_supply.compiled.1`), `initialize` and `mint` postconditions, and the contract-wide conservation rule `transferred_self() == supply - old(supply)`.
- [math/supply.smt2](math/supply.smt2) provides a small independent `QF_LIA` integer check of the supply transition.

These proofs do **not** extend through the Bitcoin scripts, indexer, runtime host, or wallet. Review the complete package and test against your current indexer before putting value at risk.

## Rebuild from source

Prebuilt binaries in `dist/` are sufficient to test and prepare plans. To rebuild directly with the workspace Rust compiler (`ra`) and verify proofs and tests from the repository root:

    npm run token:build
    cargo run --locked -p rattle-alkanes-cli --bin ra -- prove contracts/token
    cargo run --locked -p rattle-alkanes-cli --bin ra -- test contracts/token
    z3 -smt2 contracts/token/math/supply.smt2
    (cd contracts/token/dist && shasum -a 256 -c SHA256SUMS)
    npm run token:test

Changing the contract changes its hash, so regenerate the local deployment with `npm run token:regtest` before replaying tests and prepare a fresh deployment plan. Existing deployments are immutable.

## Sources

- [Alkanes source and protocol](https://github.com/kungfuflex/alkanes-rs/tree/ea38c878931ff4b6dd64dd011962f2203d6e0a35). The included historical indexer is `prod_indexer/alkanes_v2.1.7_mainnet.wasm`, renamed [../shared/fixtures/indexer.wasm](../shared/fixtures/indexer.wasm). Its hash is pinned in [../shared/engine.cjs](../shared/engine.cjs).
- [Free-mint interface](https://github.com/kungfuflex/free-mint). This token uses a fixed public mint amount with no transaction-level quota.
- See [notices](../../notices) for third-party credits and license information.
