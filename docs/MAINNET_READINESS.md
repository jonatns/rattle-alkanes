# Bitcoin mainnet readiness

**HOLD for every contract here.** A zero exit from [preflight](../tools/mainnet-preflight.mjs) means the local checks passed. A release owner must verify the external evidence below before authorizing even a small first spend. This repository provides [offline PSBT preparation for the fixed-cap token](../contracts/token/DEPLOY.md) only (scripts under `contracts/token/tools/`).

## Status by artifact

| Candidate | Local evidence | What still blocks promotion |
| --- | --- | --- |
| [Capped Token (`token`)](../contracts/token/README.md) | `contracts/token/src/main.rt` (`Token`) compiled via `ra build` to `dist/token.wasm` with generated `dist/proof.smt2` obligations verified by Z3, plus the independent [supply model](../contracts/token/math/supply.smt2) (3 `unsat`). [Recorded tests](../contracts/token/records/tests.log) cover 21,000 mints, cap rejection, a fresh regtest block replay, and offline PSBT checks. | Repeat on a fresh chain and the intended live host. Public minting starts at initialization with no metadata, pause, rollback, or per-wallet limit. |
| [Constant-Product AMM (`amm`)](../contracts/amm/README.md) | `contracts/amm/src/main.rt` (`Amm`) compiled via `ra build` to `dist/amm.wasm` with generated `dist/proof.smt2` obligations verified by Z3, plus the independent [integer model](../contracts/amm/math/amm.smt2) (19 `unsat` and 3 `sat` controls) and [15 bit-vector checks](../contracts/amm/math/limbs.smt2). Host tests and the [recorded replay](../contracts/amm/records/tests.log) cover all six opcodes (seeding with locked LP shares, swaps in both directions, state, quote, adding and removing liquidity, deadlines, and refunds). | Establish live indexer compatibility and fuel limits before risking value. Generated helper checks and independent math models do not prove end-to-end indexer settlement. No production PSBT builder here. |
| Custom `ra`-compiled `.rt` contracts | Project-specific `dist/*.wasm`, `abi.json`, `proof.smt2`, `client.ts`, and `SHA256SUMS`. Run the CLI checks and pass the built `.wasm` as `--target`. | Each project needs its own requirements review, adversarial tests, indexer replay, transaction builder, and audit. A template inherits no deployment evidence from the reference contracts. |

### Check host memory policy before funding

The [Alkanes VM at ea38c87](https://github.com/kungfuflex/alkanes-rs/blob/ea38c878931ff4b6dd64dd011962f2203d6e0a35/src/vm/instance.rs#L454-L466) asks the **host** to grow memory to 512 pages before contract execution. A declared maximum below 512 rejects that request. Both shipped contracts and custom `ra`-compiled `.rt` outputs declare a small initial footprint (1–16 pages) with host growth permitted (`>= 512` pages) while strictly forbidding guest `memory.grow` instructions. Still verify the exact indexer binary and configuration used on the intended network; do not infer live policy from a source revision alone.

## Promotion sequence

Keep a release record with the source commit, tool versions, raw and gzip hashes, ABI, proof inputs, verdicts, and test logs. Run repository commands from the root. Keep wallet material and signed plans out of that record.

### 1. Audit the local build

Both shipped contracts (`contracts/token` and `contracts/amm`) and custom `.rt` projects build through the same pure-Rust `ra` CLI. Set `PROJECT` to the contract directory and `WASM` to the output binary. Use the same pinned compiler revision throughout.

```sh
PROJECT=contracts/token   # or contracts/amm, or /path/to/my-contract
WASM="$PROJECT/dist/token.wasm"  # use amm.wasm for contracts/amm
ra --version
ra build "$PROJECT"
ra audit "$PROJECT" --json
ra verify "$WASM" "$PROJECT"
```

`ra audit` recompiles twice, checks WASM structure, runs Z3, and exercises the embedded VM. Require `ok: true` and compare the reported hash with the built file. `ra verify` compares that file with a fresh compilation. Every `transfer_self` payout needs a [payout rule](../README.md#payout-rules). Pool operations have built-in arithmetic claims. Review whether the rules are strong enough. Inspect every obligation and its preconditions. An inconsistent domain can make a claim vacuously true. Add tests for invalid inputs, arithmetic limits, attached assets, reinitialization, and reverts.

For a clean containerized build environment with pinned Rust (`ra` installed via `cargo install --locked`), Node.js 24, and Z3, build [docker/Dockerfile](../docker/Dockerfile) from the repository root:

```sh
docker build -f docker/Dockerfile -t rattle-alkanes .
docker run --rm --network=none -e CARGO_TARGET_DIR=/tmp/build -v "$PWD:/project:ro" rattle-alkanes node tools/mainnet-preflight.mjs
```

### 2. Run the automated gates

Use Rust (`cargo` >= 1.88 with the repository's `Cargo.lock`), Node.js 24, and a trusted local Z3 executable. No npm installation is needed for this step. Set `Z3` and `CARGO` to absolute executable paths to pin the toolchain. Once locked Rust dependencies are cached locally, the commands below run offline.

```sh
cargo --version
node --version
z3 --version
node tools/mainnet-preflight.mjs
node tools/mainnet-preflight.mjs --json
# For a separate project, also include its package.
node tools/mainnet-preflight.mjs --target "$WASM" --json
```

Each run checks both shipped releases (`token` and `amm`):
- **Artifact integrity:** checks `.wasm`, `.wasm.gz`, and `abi.json` against `SHA256SUMS` and confirms `.wasm.gz` expands to the exact scanned `.wasm`.
- **Source provenance:** builds the pinned `ra` binary via `cargo build --locked`, compiles `contracts/{token,amm}/src/main.rt` in an isolated staging directory, and verifies byte-for-byte equality for `.wasm`, `.wasm.gz`, `abi.json`, `proof.smt2`, `client.ts`, and `SHA256SUMS`.
- **Static WASM safety and isolated execution:** validates imports, exports, memory limits, and integer-only instructions, then checks `__meta` against `abi.json` and opcode `999999` atomic revert (including raw serialized effects header inspection) in bounded child processes.
- **Generated and independent Z3 proofs:** solves each release's manifest-pinned `dist/proof.smt2` (all obligations must be `unsat`), plus the independent math models (`contracts/token/math/supply.smt2`: 3 `unsat`; `contracts/amm/math/amm.smt2`: 19 `unsat` and 3 `sat` controls; `contracts/amm/math/limbs.smt2`: 15 `unsat` hash-pinned bit-vector checks).

For a custom `--target`, keep `name.wasm`, `name.wasm.gz`, `abi.json`, `proof.smt2`, and `SHA256SUMS` together. A lone binary cannot establish package integrity. A custom `--target` runs integrity, static WASM safety, isolated `__meta` and revert checks, and `Z3 proof.smt2` (plus the independent model checks if byte-identical to a shipped module). The shared solver runner accepts a generated proof up to 64 KiB with 1–128 queries, all expected to be `unsat`.

Missing evidence, provenance drift, unsafe bytecode, ABI drift, a failed revert, or an unexpected solver verdict returns a nonzero exit. The complete shipped release set runs **15 automated gates** (7 for `token`, 8 for `amm`), discharging all compiler-generated obligations alongside the **37 `unsat` and 3 expected `sat`** independent math checks. If the optional limb file is absent, preflight reports the omission; restore and run those checks for the AMM.

In JSON, check `passed` and the process exit code. Keep `automatedGates.contracts`, `notes`, and `externalMainnetBlockers` with the release. `mainnetReady` always stays `false`.

**Read fee estimates by scope.** Each gzip byte contributes one witness weight unit (`0.25 vB`), rounded up to whole virtual bytes for budgeting. The displayed rates are 1, 2, 5, 10, 25, and 50 sat/vB.

| Tool | Estimated or measured cost |
| --- | --- |
| `ra deploy-plan` | Reveal only. Adds 150 vB to the rounded payload. |
| `mainnet-preflight.mjs` | Shows rounded payload and [estimated commit plus reveal](../mcp/catalog.mjs). Adds 299 vB for `token` or a generic `--target` and 436 vB for a seeded `amm`. |
| Token `plan.json` (`contracts/token/tools/`) | Exact fees of the prepared commit and reveal in sats. Check the finalized transactions independently. Postage, change, and seed assets are separate. |

### 3. Replay on a fresh regtest chain

Use a disposable checkout with Node.js 24, npm, Bitcoin Core 29 (`bitcoind` and `bitcoin-cli` on `PATH`), and Z3. The regtest scripts start isolated wallets and replace the recorded blocks. Keep the new block hashes, transaction IDs, indexer hash, height mapping, and traces.

```sh
# Token
npm ci --ignore-scripts
npm run token:regtest && npm run token:test

# AMM
npm run amm:math && npm run amm:regtest && npm run amm:test
```

The bundled indexer is v2.1.7, and the replays use logical heights starting at 880000. Mainnet moved to v3 at block 972,000, so a pass here does not establish current mainnet behavior. Pin the intended mainnet indexer release, executable SHA-256, protocol activation, memory, and fuel settings. Replay the candidate from an empty index under those rules. Reconcile CREATE, returned bytecode, storage, transfers, refunds, and actual output balances. Local IDs such as `2:1` and `2:3` have no authority on another chain.

For custom contracts, supply a candidate-specific block harness before advancing. The [AMM scenario](../contracts/amm/tests/chain.cjs) is a starting point. Stop if an abort moves assets or if storage and ledger custody diverge.

### 4. Rehearse on Bitcoin signet

For any `.rt` project, prepare an offline estimate. The sample rate is illustrative.

```sh
ra deploy-plan "$PROJECT" --network signet --fee-rate 2 --json
```

Compare `sha256` and `gzip_sha256` with the preflight package. Check opcode 0, its arguments, and required incoming assets. If `initializer` is null, the standard CREATE call will fail. Give the reviewed payload and instructions to the project's transaction builder. The CLI plan contains no PSBT and signs nothing.

Confirm a compatible signet Alkanes indexer is active and synchronized. Use only signet funds and a separate test wallet. For the reference `token` contract, follow [deployment steps 2–5](../contracts/token/DEPLOY.md#2-prepare-a-deployment-without-broadcasting) using the scripts in `contracts/token/tools/` (`core.cjs` or `prepare.cjs`, `check.cjs`, and `verify.cjs`) with `NETWORK=signet`, `-chain=signet`, a fresh plan directory, and the signet indexer endpoint. For offline JSON set `"network": "signet"`. Use the exact release payload and the intended signing device.

Verify admission and confirmation of commit and reveal, indexed success, the assigned ID, matching raw code, a successful call, and an expected rejection. Record fees, balances, and the indexer tip. If no compatible signet indexer is available, keep the blocker open until an equivalent testnet rehearsal is documented.

### 5. Obtain independent review

Give a third-party reviewer the frozen source, pinned toolchain, binary hashes, proof assumptions, replay traces, transaction templates, and recovery procedure. Include permissionless initialization, asset ordering, rounding, slippage, fee policy, and wallet change handling. Recheck the [internal findings](SECURITY_REVIEW.md) against the release candidate. Resolve material findings and rerun affected steps. Bind the independent review outcome to the exact artifact hashes and indexer version.

### 6. Authorize one offline PSBT canary

- [ ] The release owner has the passing scorecard, fresh replay, pinned live indexer evidence, signet results, and independent review for these bytes.
- [ ] Approve one minimal spend and write down a combined fee cap in sats, the maximum asset exposure, and the required confirmation depth. For the reference token, use a confirmed BTC-only P2WPKH or P2TR output. Verify asset cleanliness independently of Bitcoin Core.
- [ ] Follow the [token preparation and backup procedure](../contracts/token/DEPLOY.md#3-protect-the-reveal-and-review-the-wallet-transaction) with `contracts/token/tools/`. Protect the entire plan, especially the signed reveal. On the offline hardware wallet verify the funding outpoint, outputs, and change. Check the hash, cellpack, and combined fees independently. Stop if the device cannot verify the transaction.
- [ ] Check the finalized transaction and test mempool admission. Release the approved commit, wait for confirmation, then test and release its exact reveal. Keep the reveal if delayed. Replacing the commit can strand its output.
- [ ] After indexing, verify the CREATE trace, assigned ID, raw bytes, state, and ledger balances against the approved plan. Stop further funding on any discrepancy. A confirmed Bitcoin transaction can still have a failed Alkanes execution.

A canary limits operator exposure. The reference `Token` becomes publicly mintable at deployment, and 1,000 of the `Amm`'s seed LP shares stay permanently locked. Plan for those permanent effects before signing.

## What the evidence establishes

| Evidence | Scope | Remaining trust |
| --- | --- | --- |
| Checksums and decompression | The local files match `SHA256SUMS` and the exact gzip payload expands to the scanned bytes. | Integrity of the local checkout and signing workflow. |
| Source provenance | Rebuilds `ra` with `cargo build --locked`, compiles `contracts/{token,amm}/src/main.rt` cleanly in a temporary directory, and verifies byte-for-byte equality of `.wasm`, `.wasm.gz`, `abi.json`, `proof.smt2`, `client.ts`, and `SHA256SUMS`. | Rust toolchain, locked dependencies, and `ra` compiler soundness. |
| WASM scan | Module validation and LEB128 parsing check allowed `env` signatures, exactly `memory`, `__meta`, and `__execute`, memory limits, no start, tables, elements, mutable globals, indirect calls, floats, or guest growth. Unsupported instructions fail closed. | Semantic correctness, pointer validity at runtime, termination, fuel cost, and host behavior. |
| Live Z3 | [`runZ3`](../mcp/prove.mjs) checks each manifest-pinned `dist/proof.smt2` (all `unsat`) and the independent contract models. `unsat` excludes a counterexample within the asserted domain. The AMM's three negative controls must be `sat`. The hash-pinned limb file runs directly with Z3 for its specialized tactic and longer timeout. | Model completeness, assumptions, and correspondence to deployed instructions. Compiler `compiled` claims cover pure helpers, not opcodes, storage, or transfers. |
| VM and host tests | The local [host](../mcp/host.mjs) decodes `__meta` and checks that opcode `999999` aborts with no visible effects. A second execution checks zero transfer and write counts in the raw response before host filtering. Project VM and host suites exercise other selected calls. | These checks use specific inputs and local host behavior. Real ledger rollback, refunds, ordering, and custody require indexer replay. |
| Regtest and signet | Observed Bitcoin admission, block inclusion, and indexer behavior for specific transactions and versions. | Future versions, reorgs, fee markets, public transaction ordering, wallet security, and live settlement. |
