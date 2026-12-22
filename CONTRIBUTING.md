[Rattle Alkanes](README.md) / Contributing

# Working on Rattle Alkanes

For a first contract, follow the [quickstart](README.md#try-it-in-the-browser). This guide covers changes to the compiler, the example contracts and the site.

## Run the site

Use [Rust](https://rustup.rs/) 1.88 or newer, [Node.js](https://nodejs.org/) 22 or newer with npm, and [Z3](https://github.com/Z3Prover/z3) on your `PATH`. Run commands from the repository root.

```sh
git clone https://github.com/jonatns/rattle-alkanes.git
cd rattle-alkanes
npm ci --ignore-scripts
node web/serve.mjs --port 4321
```

Open [the local compiler](http://127.0.0.1:4321/#compile/counter). The browser uses the checked-in compiler from [web/compiler](web/compiler). The local server runs proofs with your `z3` executable. The [hosted API](api) uses the `z3-solver` package instead. Install its dependencies with `npm --prefix api ci --ignore-scripts` if you work on those handlers.

In a second terminal, run the CLI straight from the checkout. This uses the compiler you are editing even if a different `ra` is on your `PATH`.

```sh
cargo run --locked -p rattle-alkanes-cli --bin ra -- audit contracts/amm
```

## Where to make a change

Start at [`compile`](crates/rattle-alkanes-compiler/src/lib.rs). The CLI and the browser call the same Rust function. It returns a WebAssembly module, ABI, TypeScript client and checks for Z3. Running the solver is a separate step.

| Area | Files |
| --- | --- |
| Syntax and types | [Lexer](crates/rattle-alkanes-compiler/src/lexer.rs), [parser](crates/rattle-alkanes-compiler/src/parser.rs), [type checker](crates/rattle-alkanes-compiler/src/check.rs), [formatter](crates/rattle-alkanes-compiler/src/fmt.rs) |
| Alkanes interface and instructions | [WebAssembly generation](crates/rattle-alkanes-compiler/src/codegen.rs), [wide arithmetic](crates/rattle-alkanes-compiler/src/codegen/wide.rs), [module checks](crates/rattle-alkanes-compiler/src/audit.rs) |
| Proofs | [Rule translation](crates/rattle-alkanes-compiler/src/smt.rs), [liquidity model](crates/rattle-alkanes-compiler/src/smt/liquidity.rs), [symbolic execution of compiled helpers](crates/rattle-alkanes-compiler/src/compiled.rs) |
| CLI and simulation | [Commands](crates/rattle-alkanes-cli/src/lib.rs), [local VM](crates/rattle-alkanes-vm/src/lib.rs), [browser host](mcp/host.mjs) |
| Browser and agents | [WebAssembly bindings](crates/rattle-alkanes-wasm/src/lib.rs), [site](web), [hosted routes](api), [MCP servers](docs/MCP.md) |
| Examples | [Counter and template registry](crates/rattle-alkanes-compiler/src/templates.rs), [token](contracts/token/src/main.rt), [AMM](contracts/amm/src/main.rt) |

## Rebuild generated files

Edit each contract in its `src/main.rt`. The template registry includes those files directly. If a change affects a packaged contract, rebuild its `dist/` files with the corresponding command.

```sh
npm run token:build
npm run amm:build
```

After changing the compiler, browser bindings or embedded examples, rebuild the browser compiler. Match the `wasm-bindgen` version pinned in [Cargo.toml](Cargo.toml).

```sh
rustup target add wasm32-unknown-unknown
cargo install --locked --version 0.2.127 wasm-bindgen-cli
tools/build-web.sh
```

## Run the checks

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
npm test
npm run amm:math
node web/build-static.mjs --check
node tools/mainnet-preflight.mjs
```

- The Rust suites exercise the compiler, CLI and VM. For a new proof rule, include a valid example and a change that should produce a counterexample.
- `npm test` executes both contracts, replays recorded regtest blocks through the bundled indexer and tests the browser compiler and MCP tools. You can run `npm run token:test`, `npm run amm:test` or `npm run site:test` separately.
- `npm run amm:math` checks the independent integer and bit-vector models. The last three integer queries deliberately describe faulty behavior and must return `sat`.
- The static build check uses a temporary directory. [Preflight](tools/mainnet-preflight.mjs) rebuilds both examples in isolation, compares their files and checks the modules and proofs. A passing run leaves mainnet readiness on hold.

### Refresh a replay

The recorded blocks contain the deployed bytes. If those bytes change, use a disposable checkout with Bitcoin Core 29 (`bitcoind` and `bitcoin-cli`) on `PATH`. The following commands create isolated regtest chains and **replace tracked block fixtures**. The AMM replay deploys two copies of the token, so changes to the token can affect both recordings.

```sh
npm run token:regtest
npm run amm:regtest
npm test
```

Review the resulting hashes, transfers and logs against the [token](contracts/token/README.md#run-the-tests) and [AMM](contracts/amm/README.md#verification-scope) expectations. A normal test run reuses the recorded blocks and needs no Bitcoin node.

## Share a change

Describe the behavior you changed and the checks you ran. Include updated generated files when their inputs change. For changes to contract behavior, explain what the proof covers and which cases you checked by execution. Keep wallet files, credentials, signed transactions and local deployment plans out of commits.

See the [internal security review](docs/SECURITY_REVIEW.md) for historical findings and [mainnet readiness](docs/MAINNET_READINESS.md) for outstanding external checks.
