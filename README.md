# Rattle Alkanes

Rattle Alkanes is a language and compiler for smart contracts on [Alkanes](https://github.com/kungfuflex/alkanes-rs), a Bitcoin metaprotocol. Write a contract and its rules in one `.rt` file. For example, the [token](contracts/token/src/main.rt) requires every payout to equal the increase in recorded supply.

The browser and the `ra` CLI share a [Rust compiler](crates/rattle-alkanes-compiler/src/lib.rs) for this [Rattle-inspired language](#relationship-to-rattle). It produces WebAssembly and [turns the rules into queries](crates/rattle-alkanes-compiler/src/smt.rs). [Z3](https://github.com/Z3Prover/z3) looks for inputs that would break a rule.

[Open the compiler](https://rattle-alkanes.vercel.app/#compile/counter) · [Try the playground](https://rattle-alkanes.vercel.app/#playground/amm) · [Verify a build](https://rattle-alkanes.vercel.app/#verify/token) · [Connect an agent](docs/MCP.md)

**Experimental and unaudited. Use test assets only.** The browser examples need no wallet and send no Bitcoin transactions.

## Try it in the browser

Open the [counter](https://rattle-alkanes.vercel.app/#compile/counter). Its `next_count` helper has two rules. An increment must add exactly the amount requested and the result must stay within the cap.

```rust
fn next_count(current: u64, delta: u64) -> u64
    requires { current <= MAX_COUNT }
    requires { delta > 0 && delta <= MAX_COUNT - current }
    ensures { result == current + delta }
    ensures { result <= MAX_COUNT }
{
    current + delta
}
```

1. Select **Prove with Z3**. All ten checks should pass.
2. Select **Test faulty version**. The editor adds an extra `1` to the result and reruns the checks. Now incrementing 999,999,999 by one would return 1,000,000,001. That breaks both rules.
3. Select **Reset**, then the **Run** tab. Run `initialize` once, choose `increment`, set `delta` to `7` and run it. The contract returns `7`.

Compilation and simulation run in your browser. **Prove with Z3** sends the generated proof script to the server. Use the CLI to keep checks local.

## Install the CLI

Install [Rust](https://rustup.rs/) 1.88 or newer and put `z3` on your `PATH`. On macOS use `brew install z3`. On Debian or Ubuntu use `sudo apt install z3`.

```sh
cargo install --locked --git https://github.com/jonatns/rattle-alkanes rattle-alkanes-cli
ra new my-counter --template counter
cd my-counter
ra build
ra prove
ra test
ra verify dist/verified_counter.wasm
```

Look for `10/10` claims proved, six VM checks passed and `MATCH` on the unmodified example. Edit `src/main.rt` and repeat the last four commands. The [CLI reference](docs/CLI.md) covers the build files, solver results and troubleshooting.

## Examples

| Contract | What to try | Source |
| --- | --- | --- |
| [Counter](https://rattle-alkanes.vercel.app/#compile/counter) | Check an increment, then try to subtract more than the stored count. | [Counter template](crates/rattle-alkanes-compiler/src/templates.rs) |
| [Capped token](https://rattle-alkanes.vercel.app/#compile/token) | Test the last mint and check that every payout increases supply by the same amount. | [Source](contracts/token/src/main.rt) · [Interface](contracts/token/README.md) |
| [Automated market maker (AMM)](https://rattle-alkanes.vercel.app/#compile/amm) | Compare a quote with a swap, deposit two assets and redeem liquidity shares. | [Source](contracts/amm/src/main.rt) · [Interface](contracts/amm/README.md) |

The token and AMM are unbranded examples. The CLI, browser and checked-in builds use the same sources. The repository includes the [token replay](contracts/token/records/tests.log) and [AMM replay](contracts/amm/records/tests.log) from isolated Bitcoin regtest chains.

## What the checks cover

`ra prove` asks whether an allowed input can violate a rule. For pure helpers it also checks the emitted WebAssembly against the source calculation. Pool checks cover an integer model. `ra test` executes the compiled module in a local VM. `ra audit` combines these checks with a repeat build and bytecode inspection.

A passing run depends on the rules and assumptions you wrote. It cannot establish that a wallet, indexer or live network will settle funds correctly. See [proof limits](docs/LANGUAGE.md#reading-a-proof) and [mainnet readiness](docs/MAINNET_READINESS.md).

## Relationship to Rattle

The first prototypes used [Anthropic’s Rattle](https://github.com/anthropics/rattle) to check the [token supply calculation](https://github.com/jonatns/rattle-alkanes/blob/b0ef16e263984634ea93fdfac52dc33df59cb475/tools/build.sh) and [AMM quote and swap rules](https://github.com/jonatns/rattle-alkanes/blob/8e4e631d4d115a39f8ff0fd7281e0a714bbfb45d/amm/records/proof.log). Separate WebAssembly adapters handled storage and transfers.

Today the Rattle Alkanes compiler generates those operations directly from the contract. The language shares the `.rt` extension with Rattle and has its own syntax and proof rules. The `ra` CLI runs independently of the upstream Rattle toolchain.

## Documentation

- [Language guide](docs/LANGUAGE.md) — write a complete contract, add storage and check payout rules.
- [CLI reference](docs/CLI.md) — build, test, inspect and reproduce a contract.
- [MCP setup](docs/MCP.md) — connect Codex or Claude Code and simulate calls.
- [Contributing](CONTRIBUTING.md) — run the site locally, find the compiler code and reproduce the tests.
- [Security review](docs/SECURITY_REVIEW.md) — historical findings, fixes and outstanding checks.

The [Rust workspace](Cargo.toml) declares [Apache-2.0](notices/Apache-2.0.txt). See [third-party notices](notices) for the bundled assets and fixtures.
