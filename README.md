# rattle-alkanes

## Pure-Rust CLI & Browser Compiler (`ra`)

Install the single-binary Rattle Alkanes toolchain (zero LLVM, zero Node, zero handwritten WAT required) directly from source via Cargo:

```sh
cargo install --locked --path crates/rattle-alkanes-cli
ra new my-amm --template amm
cd my-amm
ra build && ra prove && ra test
```

Workspace crates:
- [`crates/rattle-alkanes-compiler`](crates/rattle-alkanes-compiler): Pure-Rust `.rt` → Alkanes `.wasm` compiler, automatic Z3 `QF_NIA` `.smt2` synthesizer, canonical formatter, and TypeScript `client.ts` generator (compiles to both native and `wasm32-unknown-unknown`).
- [`crates/rattle-alkanes-vm`](crates/rattle-alkanes-vm): Embedded pure-Rust Alkanes WASM VM built on `wasmi`.
- [`crates/rattle-alkanes-wasm`](crates/rattle-alkanes-wasm): `wasm-bindgen` browser bindings powering live in-browser `.rt` → `.wasm` compilation in the local Playground (`node web/serve.mjs` → `#compile`).
- [`crates/rattle-alkanes-cli`](crates/rattle-alkanes-cli): Installable `ra` / `rattle-alkanes` binary (`new`, `build`, `prove`, `test`, `verify`, `client`, `fmt`, `doctor`, and built-in stdio `mcp` server).

**Verification boundary:** `ra prove` runs local Z3 (`QF_NIA`) over the auto-synthesized mathematical proof obligations (`requires`/`ensures`/`prove!` and `u64` overflow/underflow/div-zero checks), while `ra test` executes the compiled `.wasm` in the embedded Alkanes VM. Neither proves host/indexer equivalence or replaces an independent audit.

## Constant-product AMM

The [AMM example](amm/README.md) uses Rattle to check the 0.3% fee calculation, integer rounding, reserve product and minimum output. It includes an [offline swap demo](amm/demo/amm-demo.html), [proof note](amm/math/AMM-proof.pdf) and [Bitcoin regtest replay](amm/tests/replay.cjs). Use test assets only. Seed liquidity is permanently locked.

## Rattle 21 token

Build and test an Alkanes token on Bitcoin using a supply rule proved in [Rattle](contract/src/main.rt). The first example, **Rattle 21 (RT21)**, includes the [compiled WASM](dist/rt21.wasm), an [Alkanes adapter](contract/adapter.wat), an offline Bitcoin transaction builder, and a reproducible regtest deployment.

**Experimental and unaudited.** The proof covers the supply rule. The WASM toolchain and adapter are tested separately. No public token has been issued by this experiment.

[Deployment guide](DEPLOY.md) · [Contract ABI](dist/abi.json) · [Test results](records/tests.log) · [Checksums](dist/SHA256SUMS)

## Token rules

| Rule | Value |
| --- | --- |
| Initial supply | Zero |
| Mint access | Public from initialization |
| Mint size | 1,000 RT21 per successful call |
| Cap | 21,000 successful calls, 21,000,000 RT21 |
| Display convention | 8 decimals, so 1 RT21 is 100,000,000 units |
| Supply in raw units at cap | 2,100,000,000,000,000 |
| Administrator | None |
| Upgrade, pause, burn or supply reset | No such methods |

The limit applies to a single deployed Alkane ID. Anyone may deploy another copy with the same name and symbol. Publish the confirmed ID and reveal transaction ID. Anyone can mint repeatedly, including multiple calls in a single transaction. There is no per-address, per-block or per-transaction throttle. The contract charges no mint price. Bitcoin transaction fees apply.

## Run the tests

Use Node.js 24 with npm. Run these commands from the repository root.

    npm ci --ignore-scripts
    npm test

The replay is offline after dependency installation. It checks the exact wasm, all 21,000 sequential mints and cap rejection in a direct WASM host, three mined regtest blocks against the bundled Alkanes indexer, metadata, invalid inputs, and Bitcoin transaction preparation. Only the boundary simulations insert artificial near-cap storage. The block replay begins with an empty index and reads the contract from the reveal witness. See records/tests.log and records/blocks.json.

For a fresh, signed local deployment, put the Bitcoin Core 29 binaries bitcoind and bitcoin-cli on PATH on Linux, then run

    npm run regtest
    npm test

This uses a new temporary data directory, loopback RPC, disabled P2P networking, a disposable wallet, and coins mined on regtest. It regenerates records/blocks.json. The three blocks start at actual regtest height 105. The test feeds their bytes to the bundled mainnet-configured indexer at logical heights 880000–880002 to enable Alkanes. The pinned indexer gives the deployment local ID 2:1. That ID is not a prediction for any other chain. The first mint was credited at output zero. At a test fee rate of 2 sat/vB the deployment cost 1,074 test sats in fees, and minting cost 338 test sats. Figures exclude the returned postage and are not live fee estimates.

## Interfaces

The deployment cellpack is [1,0,0] and each mint uses [2,N,77], where N comes from the indexed CREATE trace. Standard transfers happen through the Alkanes output ledger. The contract rejects attached assets, unknown opcodes and nonzero extra arguments. It accepts trailing zero padding from the protostone encoding. Minting emits the running contract's own ID, never a hardcoded ID.

| Opcode | Method | Result |
| ---: | --- | --- |
| 0 | initialize | One-time, records zero, no transfers |
| 77 | mint_tokens | Transfers exactly 100,000,000,000 units or reverts |
| 99 / 100 | get_name / get_symbol | ASCII strings |
| 101 | get_total_supply | Current issuance in raw units |
| 102 | get_cap | 21,000 calls |
| 103 | get_minted | Successful call count |
| 104 | get_value_per_mint | 100,000,000,000 units |
| 105 | get_max_supply | 2,100,000,000,000,000 units |
| 1000 | get_data | Empty byte array |

Numeric queries return 16-byte little-endian integers. The storage key is /supply. Metadata is available via __meta and dist/abi.json. The pinned protorune balance response contains a generic divisibility field equal to 1. Display these raw balances with the [Alkanes SDK convention of eight decimals](https://github.com/kungfuflex/alkanes-rs/blob/ea38c878931ff4b6dd64dd011962f2203d6e0a35/ts-sdk/src/utils/amounts.ts). Check your wallet's display before a public launch.

## What the proof covers

The [Rattle source](contract/src/main.rt) uses u64 for the state transition. The adapter rejects nonzero high limbs and invalid or misaligned values before narrowing from u128. Rattle's native prover checked three properties for every input supply at or below the cap. The result stays under or at the cap, increases by exactly one mint when there is room, and otherwise stays unchanged. The adapter converts an unchanged result to a revert. The proof also rejects a deliberate overmint mutation. See records/proof.log and records/negative.log.

The community backend generates a separate WASM module. tools/link.py extracts the compiled state transition and its pure arithmetic helper, then links them to contract/adapter.wat. The adapter implements the host ABI, validation, storage, errors, metadata and issuance. The source proof does **not** extend through this backend, adapter, optimizer, Bitcoin scripts, indexer or wallet. These are experimental tools and have not undergone an independent audit. Review the complete package and test against your current indexer before putting value at risk.

## Rebuild from source

Prebuilt binaries in dist are sufficient to run and deploy. For a rebuild use Linux x86-64 with AVX2, Bash, Python 3, sha256sum, Node 24.22.3 and the npm lockfile. Install the pinned independent releases into separate directories. The hashes below are of the release archives used here.

- [Rattle compiler rattle-3237c1496](https://github.com/mikamika06/rattleup/releases/tag/rattle-3237c1496), rattle-x86_64-linux.tar.zst, SHA-256 71fce15c5c67b74e81a5236d9e5d1a3018adb6ad7244cd82bafa6cd810b3d78f
- [Rattle WASM backend v0.1.0](https://github.com/mikamika06/rattle-wasm/releases/tag/v0.1.0), rattle-wasm-v0.1.0-x86_64-linux.tar.gz, SHA-256 f850ab252b619847315a3323addbf1b80893e7372665dde3297132023f85b10e

Set RATTLE_HOME to the extracted directory containing bin/rattle-run and RATTLE_WASM_HOME to the directory containing bin/rattle-wasm-build. Use isolated tooling with trusted source and caches.

    npm ci --ignore-scripts
    npm run build
    (cd dist && sha256sum -c SHA256SUMS)
    npm test

To rename the token edit contract/token.json before rebuilding. File names stay the same. Changing the contract changes its hash, so regenerate the local deployment with npm run regtest before replaying tests and prepare a fresh plan. Existing deployments are immutable.

## Sources

- [Anthropic Rattle research preview](https://github.com/anthropics/rattle/tree/3237c1496bb7566637d2bacf51c67d8c984d4e56)
- [Alkanes source and protocol](https://github.com/kungfuflex/alkanes-rs/tree/ea38c878931ff4b6dd64dd011962f2203d6e0a35). The included historical indexer is prod_indexer/alkanes_v2.1.7_mainnet.wasm, renamed fixtures/indexer.wasm. Its hash is pinned in tests/engine.cjs.
- [Free-mint interface](https://github.com/kungfuflex/free-mint). RT21 uses a fixed public mint amount with no transaction-level quota.
- See notices/ for third-party credits and license information.
