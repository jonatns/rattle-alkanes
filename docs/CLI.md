[Rattle Alkanes](../README.md) / CLI reference

# The `ra` command line

The CLI includes the Rust compiler and a local WebAssembly VM. Building and running simulations require no wallet, Bitcoin node or RPC service. Proofs use the `z3` executable on your `PATH`.

## Install

Use [Rust and Cargo](https://rustup.rs/) 1.88 or newer. Install [Z3](https://github.com/Z3Prover/z3) with `brew install z3` on macOS or `sudo apt install z3` on Debian and Ubuntu. The command below installs from GitHub.

```sh
cargo install --locked --git https://github.com/jonatns/rattle-alkanes rattle-alkanes-cli
ra doctor
```

From an existing checkout, use `cargo install --locked --path crates/rattle-alkanes-cli`. The package installs both `ra` and `rattle-alkanes`. Use the longer name if another tool already uses `ra`. For a reproducible installation, add `--rev` followed by a full commit SHA to the Git install command.

## Run a project

```sh
ra new example --template counter
cd example
ra build
ra prove
ra test
ra audit --json
ra verify dist/verified_counter.wasm
```

`ra new` expects a new or empty directory. It creates `src/main.rt`, `rattle-alkane.toml`, a README and a Git ignore rule for `dist/`. The compiler reads `src/main.rt`. The contract identifier determines the filename, so `alkane VerifiedCounter` produces `verified_counter.wasm` regardless of the folder name.

Most commands accept a project directory and default to the current directory. Run `ra --help` or `ra verify --help` for argument details.

| Command | What it does |
| --- | --- |
| `ra new DIR --template counter` | Start with `counter`, `token` or `amm`. The default is `counter`. |
| `ra build [DIR]` | Compile, check the WebAssembly structure and write the build files. The solver runs separately. |
| `ra prove [DIR]` | Rebuild, run Z3 and write a receipt. Unproved claims or an empty claim set fail the command. |
| `ra test [DIR]` | Rebuild and execute the module in the local VM. |
| `ra audit [DIR] --json` | Compare two compilations in memory, inspect the module, run Z3 and exercise the VM. Omit `--json` for a text report. |
| `ra verify TARGET [DIR]` | Compare candidate WebAssembly with a fresh compilation. Accepts a raw file, hex or base64. |
| `ra client [DIR]` | Regenerate only `dist/client.ts`. Use `ra build` to refresh the rest of the package and its checksums. |
| `ra fmt [DIR] --check` | Check canonical formatting without writing. **Without `--check` the formatter rewrites the file and drops comments.** |
| `ra deploy-plan [DIR] --network regtest --fee-rate 2` | Estimate reveal fees offline. Networks are `regtest`, `signet` and `mainnet`. The rate is a positive integer in sat/vB. |
| `ra doctor` | Show the installed CLI and available tools. `wasm-tools` and `bitcoin-cli` are optional for the quickstart. |
| `ra mcp` | Run the [local MCP server](MCP.md#local-compiler) over standard input and output. |

## Inspect the output

| Under `dist/` | Contents |
| --- | --- |
| `verified_counter.wasm` | The executable module, including the ABI in `__meta`. |
| `verified_counter.wasm.gz` | Gzip of the exact module. Pass the raw `.wasm` file to `ra verify`. |
| `abi.json` | Public method names, opcode numbers, parameter names and wire types. Check the source for incoming asset counts. |
| `client.ts` | Dependency-free TypeScript encoders and result decoders. |
| `proof.smt2` | The compiler’s labeled counterexample queries for Z3. |
| `SHA256SUMS` | Hashes of the five build outputs above. |
| `proof-receipt.json` | Solver version and individual verdicts from `ra prove`. Rerun it after edits to avoid reading an old receipt. |

The generated client prepares call words. For the counter, the first word selects `increment` and the second is its argument.

```ts
import { encode } from "./dist/client.ts";

const words = encode.increment(7n);  // [1n, 7n]
const inputs = words.map(String);    // ["1", "7"] for MCP
```

Use `bigint` for large values. The encoder rejects unsafe JavaScript numbers. The caller supplies the VM or transport and passes the returned bytes to the corresponding `decode` method.

## Interpret the results

- **Proofs.** A line such as `next_count.ensures.1` refers to the first postcondition on `next_count`. The [language guide](LANGUAGE.md#reading-a-proof) explains what each claim checks and how to investigate failures.
- **VM tests.** All projects get ABI and malformed input checks. The CLI recognizes method combinations on the templates and runs extra scenarios, including `increment(7)` on the counter. Add your own success and rejection cases for custom handlers. You can run a sequence with [MCP](MCP.md#simulate-a-sequence) or use the browser’s Run tab.
- **Audit.** `ok: true` means the local checks passed. `mainnet_ready` stays false. The [readiness checklist](MAINNET_READINESS.md) covers independent review and network testing.
- **Byte comparison.** `MATCH` establishes that the candidate is exactly what this source and compiler produced. To check an external build, keep it outside `dist/` so a rebuild cannot overwrite the evidence.

For example, from the repository root, compare both shipped modules without modifying them.

```sh
ra verify contracts/token/dist/token.wasm contracts/token
ra verify contracts/amm/dist/amm.wasm contracts/amm
```

## Troubleshooting

| Symptom | Check |
| --- | --- |
| Shell cannot find `ra` | Make sure Cargo’s binary directory, usually `$HOME/.cargo/bin`, is on `PATH`. Try `rattle-alkanes --version`. |
| `ra build` works but `ra prove` cannot find Z3 | Run `z3 --version` in the same shell. The CLI looks up the executable by name. |
| Cannot read `src/main.rt` | Run from the project directory or pass its path, for example `ra build contracts/amm` from the repository root. |
| `MISMATCH` | Check the source revision, compiler revision and raw versus compressed file. Compare the reported hashes before rebuilding anything. |
| The browser and CLI show different fee estimates | They can compress the same raw bytes differently. The CLI uses a 150 vB reveal allowance. Commit costs, postage and change are separate. |
