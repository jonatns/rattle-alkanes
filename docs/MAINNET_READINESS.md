# Bitcoin mainnet readiness

**HOLD for all four paths.** A zero exit from [preflight](../tools/mainnet-preflight.mjs) means the local checks passed. A release owner must verify the external evidence below before authorizing even a small first spend. This repository provides [offline PSBT preparation for RT21](../DEPLOY.md) only.

## Status by artifact

| Candidate | Local evidence | What still blocks promotion |
| --- | --- | --- |
| [RT21 Token](../dist/abi.json) | [Supply model](../mcp/supply.smt2) with 3 `unsat` results. [Recorded tests](../records/tests.log) cover 21,000 mints, cap rejection, a three-block replay and PSBT checks. | Repeat on a fresh chain and the intended host. Public minting starts at initialization. No pause, rollback or per-wallet limit. |
| [Constant-Product AMM v1](../amm/README.md) | [Quote model](../amm/math/quote.smt2) with 8 `unsat` results and 1 `sat` control. [Recorded replay](../amm/records/tests.log) covers seeding, slippage refund and both swap directions over 11 blocks. | Seed liquidity is permanently locked. Reserves are capped at 100,000,000 raw units each. Verify custody and refunds with test assets. No production PSBT builder here. |
| [AMM v2 (u112 + LP)](../amm-v2/README.md) | [Integer model](../amm-v2/math/amm_v2.smt2) with 19 `unsat` and 3 `sat` controls, plus [15 bit-vector checks](../amm-v2/math/limbs.smt2). The [host suite](../amm-v2/tests/host.cjs) runs the WAT-built binary. | The Rattle specification and WAT are independent. Establish indexer compatibility, block replay, fuel limits, LP issuance, redemption and refund accounting before risking value. |
| `ra`-compiled `.rt` contracts | Project-specific WASM, ABI and synthesized `proof.smt2`. Run the CLI checks and pass the exact package as `--target`. | Each project needs its own requirements review, adversarial tests, replay, transaction builder and audit. A template inherits no deployment evidence from the examples. |

### Check host memory policy before funding

The [Alkanes VM at ea38c87](https://github.com/kungfuflex/alkanes-rs/blob/ea38c878931ff4b6dd64dd011962f2203d6e0a35/src/vm/instance.rs#L454-L466) asks the **host** to grow memory to 512 pages before contract execution. A declared maximum below 512 rejects that request. All shipped contracts (`dist/rt21.wasm`, `amm/dist/amm.wasm`, `amm-v2/dist/amm_v2.wasm`) and `ra`-compiled `.rt` outputs now declare a small initial footprint (1–16 pages) with host growth permitted (`>= 512` pages) while strictly forbidding guest `memory.grow` instructions. Still verify the exact indexer binary and configuration used on the intended network; do not infer live policy from a source revision alone.

## Promotion sequence

Keep a release record with the source commit, tool versions, raw and gzip hashes, ABI, proof inputs, verdicts and test logs. Run repository commands from the root. Keep wallet material and signed plans out of that record.

### 1. Audit the local build

For a project built by the Rust `ra` CLI, set `PROJECT` to its directory and `WASM` to the actual output name. The example assumes the counter template. Use the same compiler revision throughout.

```sh
PROJECT=/path/to/my-counter
WASM="$PROJECT/dist/verified_counter.wasm"
ra --version
ra build "$PROJECT"
ra audit "$PROJECT" --json
ra verify "$WASM" "$PROJECT"
```

`ra audit` recompiles twice, checks WASM structure, runs Z3 and exercises the embedded VM. Require `ok: true` and compare the reported hash with the built file. `ra verify` compares that file with a fresh compilation. Every opcode that pays out the contract's own tokens needs a [payout rule](../README.md#payout-rules), and the audit cannot judge whether that rule is strong enough. Inspect every obligation and its preconditions. An inconsistent domain can make a claim vacuously true. Add tests for invalid inputs, arithmetic limits, attached assets, reinitialization and reverts.

The three shipped releases have separate build paths. Follow the [RT21](RT21.md#rebuild-from-source), [v1](../amm/README.md#reproduce) or [v2](../amm-v2/README.md#reproduce) instructions in a clean checkout. Compare both artifacts and ABI to an independently trusted manifest. Do not overwrite the reference package with a similarly named `ra` template.

### 2. Run the automated gates

Use Node.js 24 and a trusted local Z3 executable. No npm installation is needed for this step. Set `Z3` to the executable's absolute path to pin the solver. The commands below run offline.

```sh
node --version
z3 --version
node tools/mainnet-preflight.mjs
node tools/mainnet-preflight.mjs --json
# For a separate project, also include its package.
node tools/mainnet-preflight.mjs --target "$WASM" --json
```

Each run includes all three releases. For a custom target, keep `name.wasm`, `name.wasm.gz`, `abi.json`, `proof.smt2` and `SHA256SUMS` together. A byte-identical copy of a shipped module uses that release's model. A lone binary cannot establish package integrity. The shared solver runner accepts a generated proof up to 64 KiB with 1–128 queries, all expected to be `unsat`.

Missing evidence, unsafe bytecode, ABI drift, a failed revert or an unexpected solver verdict returns a nonzero exit. The current complete release set yields **16 checks, 45 `unsat` and 4 expected `sat`**. If the optional limb file is absent, preflight reports the omission. Restore and run those checks for v2.

In JSON, check `passed` and the process exit code. Keep `automatedGates.contracts`, `notes` and `externalMainnetBlockers` with the release. `mainnetReady` always stays `false`.

**Read fee estimates by scope.** Each gzip byte contributes one witness weight unit. For v1, 1,063 bytes contribute 265.75 vB, rounded up to 266 vB for budgeting. The displayed rates are 1, 2, 5, 10, 25 and 50 sat/vB.

| Tool | Estimated or measured cost |
| --- | --- |
| `ra deploy-plan` | Reveal only. Adds 150 vB to the rounded payload. |
| `mainnet-preflight.mjs` | Shows rounded payload and [estimated commit plus reveal](../mcp/catalog.mjs). Adds 299 vB for RT21 or a generic target and 435 vB for a seeded AMM. The v2 estimate uses the v1 transaction shape. |
| RT21 `plan.json` | Fees of the prepared commit and reveal in sats. Check the finalized transactions independently. Postage, change and seed assets are separate. |

### 3. Replay on a fresh regtest chain

Use a disposable checkout on Linux with Node 24, npm, Bitcoin Core 29 (`bitcoind` and `bitcoin-cli` on `PATH`), Python 3 and Z3. The regtest scripts start isolated wallets and replace the recorded blocks. Keep the new block hashes, transaction IDs, indexer hash, height mapping and traces.

```sh
# RT21
npm ci --ignore-scripts
npm run regtest && npm test

# AMM v1
npm run amm:math && npm run amm:regtest && npm run amm:test

# AMM v2 host tests only
node amm-v2/tests/host.cjs
node amm-v2/tests/boundary.cjs
```

The bundled indexer replays historical fixtures at logical heights starting at 880000. Pin the intended mainnet indexer release, executable SHA-256, protocol activation, memory and fuel settings. Replay the candidate from an empty index under those rules. Reconcile CREATE, returned bytecode, storage, transfers, refunds and actual output balances. Local IDs such as `2:1` and `2:3` have no authority on another chain.

For v2 and custom contracts, supply a candidate-specific block harness before advancing. For v2, include LP mint and burn, the 1,000 unissued shares, excess refunds, expired deadlines, slippage failures and both reserve balances. Stop if an abort moves assets or if storage and ledger custody diverge.

### 4. Rehearse on Bitcoin signet

For a custom `.rt` project, prepare an offline estimate. The sample rate is illustrative.

```sh
ra deploy-plan "$PROJECT" --network signet --fee-rate 2 --json
```

Compare `sha256` and `gzip_sha256` with the preflight package. Check opcode 0, its arguments and required incoming assets. If `initializer` is null, the standard CREATE call will fail. Give the reviewed payload and instructions to the project's transaction builder. The CLI plan contains no PSBT and signs nothing.

Confirm a compatible signet Alkanes indexer is active and synchronized. Use only signet funds and a separate test wallet. For RT21 follow [deployment steps 2–5](../DEPLOY.md#2-prepare-a-deployment-without-broadcasting) with `NETWORK=signet`, `-chain=signet`, a fresh plan directory and the signet indexer endpoint. For offline JSON set `"network": "signet"`. Use the exact release payload and the intended signing device.

Verify admission and confirmation of commit and reveal, indexed success, the assigned ID, matching raw code, a successful call and an expected rejection. Record fees, balances and the indexer tip. If no compatible signet indexer is available, keep the blocker open until an equivalent testnet rehearsal is documented.

### 5. Obtain independent review

Give a third-party reviewer the frozen source, toolchain, binary hashes, proof assumptions, replay traces, transaction templates and recovery procedure. Include permissionless initialization, asset ordering, rounding, slippage, fee policy and wallet change handling. Recheck the [internal findings](SECURITY_REVIEW.md) against the release candidate. Resolve material findings and rerun affected steps. Bind the independent review outcome to the exact artifact hashes and indexer version.

### 6. Authorize one offline PSBT canary

- [ ] The release owner has the passing scorecard, fresh replay, pinned live indexer evidence, signet results and independent review for these bytes.
- [ ] Approve one minimal spend and write down a combined fee cap in sats, the maximum asset exposure and the required confirmation depth. For RT21 use a confirmed BTC-only P2WPKH or P2TR output. Verify asset cleanliness independently of Bitcoin Core.
- [ ] Follow the [RT21 preparation and backup procedure](../DEPLOY.md#3-protect-the-reveal-and-review-the-wallet-transaction). Protect the entire plan, especially the signed reveal. On the offline hardware wallet verify the funding outpoint, outputs and change. Check the hash, cellpack and combined fees independently. Stop if the device cannot verify the transaction.
- [ ] Check the finalized transaction and test mempool admission. Release the approved commit, wait for confirmation, then test and release its exact reveal. Keep the reveal if delayed. Replacing the commit can strand its output.
- [ ] After indexing, verify the CREATE trace, assigned ID, raw bytes, state and ledger balances against the approved plan. Stop further funding on any discrepancy. A confirmed Bitcoin transaction can still have a failed Alkanes execution.

A canary limits operator exposure. RT21 becomes publicly mintable at deployment and v1 seed liquidity cannot be withdrawn. Plan for those permanent effects before signing.

## What the evidence establishes

| Evidence | Scope | Remaining trust |
| --- | --- | --- |
| Checksums and decompression | The local files match the manifest and the exact gzip payload expands to the scanned bytes. | Provenance of the manifest and reproducibility of the compiler, adapter and optimizer. |
| WASM scan | Module validation and LEB128 parsing check allowed `env` signatures, exactly `memory`, `__meta` and `__execute`, memory limits, no start, tables, elements, mutable globals, indirect calls, floats or guest growth. Unsupported instructions fail closed. | Semantic correctness, pointer validity at runtime, termination, fuel cost and host behavior. |
| Live Z3 | [`runZ3`](../mcp/prove.mjs) checks the contract models. `unsat` excludes a counterexample within the asserted domain. The v1 rounding control and three v2 controls must be `sat`. The hash-pinned limb file runs directly with Z3 for its specialized tactic and longer timeout. | Model completeness, assumptions and correspondence to deployed instructions. The separate [v1 optimized quote check](../amm/math/README.md#checking-the-optimized-price-function) covers only that function. For `ra` contracts, the `compiled` claims cover helper functions, not opcodes, storage or transfers. |
| VM and host tests | The local [host](../mcp/host.mjs) decodes `__meta` and checks that opcode `999999` aborts with no visible effects. A second execution checks zero transfer and write counts in the raw response before host filtering. Project VM tests exercise other selected calls. | These checks use specific inputs and local host behavior. Real ledger rollback, refunds, ordering and custody require indexer replay. |
| Regtest and signet | Observed Bitcoin admission, block inclusion and indexer behavior for specific transactions and versions. | Future versions, reorgs, fee markets, public transaction ordering, wallet security and live settlement. |
