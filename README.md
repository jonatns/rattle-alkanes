# Rattle Alkanes

Rattle Alkanes is a language and compiler for smart contracts on [Alkanes](https://github.com/kungfuflex/alkanes-rs), a Bitcoin metaprotocol. Write the contract and its rules in one `.rt` file. Use the browser or the `ra` CLI to compile it to WebAssembly and ask Z3 to look for inputs that break a rule.

**Experimental and unaudited. Use test assets only.** See [mainnet readiness](docs/MAINNET_READINESS.md).

[Anthropic's Rattle](https://github.com/anthropics/rattle) inspired the language. Rattle Alkanes has its own syntax, proof rules and Rust compiler. The two languages use the same `.rt` extension and have separate toolchains.

## Start

You need Rust and [Z3](https://github.com/Z3Prover/z3).

```sh
cargo install --locked --path crates/rattle-alkanes-cli
ra new my-token --template token   # or counter, amm
cd my-token
ra build && ra prove && ra test
```

`ra audit` runs those checks together and compares two builds. `ra --help` lists the rest. `ra fmt` removes comments from the file it formats, so keep a copy if yours has any.

## Payout rules

A token contract keeps a record of its supply, and separately tells Alkanes to pay tokens out. If those two disagree, the contract creates tokens it never recorded. The contract can require both numbers to agree on every call.

```rust
alkane MyToken {
    storage { supply: u64 = "/supply", }

    ensures { transferred_self() == supply - old(supply) }
    // ...
}
```

- `transferred_self()` is how many of the contract's own tokens this call paid out with `transfer_self`.
- `old(field)` is a stored number as it was when the call began. An empty field counts as zero.
- An `ensures` in the contract body must hold after **every** opcode, so a `reset()` that clears the supply fails too. An `ensures` on one opcode covers only that opcode.

Both names work only inside `ensures`. Rules are checked before you deploy and add nothing to the contract's size.

`ra prove` and `ra audit` fail if an opcode calls `transfer_self` and no rule mentions `transferred_self()`. They accept weak rules such as `transferred_self() >= 0`, which protects nothing. Prefer an exact `==` like the one above.

The AMM uses `liquidity_pool`. Each handler calls one atomic operation. The compiler checks its incoming assets and parameter types and generates arithmetic claims for the operation. Only initialization and deposits can issue shares. See [the six operations](contracts/amm/README.md#interface).

## What `ra prove` checks

| Claim | Meaning |
| --- | --- |
| `ensures`, `contract_ensures`, `prove` | Your rules hold for every allowed input. |
| `payout_rule` | A payout has no rule. This claim fails whenever the payout can be nonzero. |
| `pool`, `fee` | The liquidity model checks reserve growth, share accounting, rounding and the agreement between swaps and quotes. |
| `pool_product` | A bounded `pool_pair` swap preserves the reserve product. |
| `call_requires` | Each call meets the `requires` of the function it calls. |
| `no_overflow`, `no_underflow`, `no_div_zero` | Helper arithmetic stays within 64 bits. |
| `compiled` | The WebAssembly produced for a helper returns the value the other claims describe. |

Every claim should come back `unsat`, meaning no counterexample exists. Anything else is a failure, including a claim Z3 cannot settle in 20 seconds.

The `compiled` check covers pure scalar helpers. The AMM proofs cover the integer model. The generated handlers, wide arithmetic, storage writes and transfers need separate execution tests. `ra test` runs the finished contract in a local VM. Replay against the intended indexer and get an independent audit before risking funds.

## Example contracts

The CLI templates, browser compiler and checked-in builds use the same two source files.

| Example | Source | Behavior |
| --- | --- | --- |
| [Capped token](contracts/token/README.md) | [token/src/main.rt](contracts/token/src/main.rt) | Fixed-size mints up to a cap. No name or ticker. |
| [Constant-product AMM](contracts/amm/README.md) | [amm/src/main.rt](contracts/amm/src/main.rt) | Two assets, a 0.3% swap fee, liquidity shares, refunds and deadlines. |

Run these from the repository root to reproduce the examples with the workspace compiler.

```sh
npm run token:build
npm run amm:build
node tools/mainnet-preflight.mjs
```

Each build writes WebAssembly, gzip, the ABI, a TypeScript client, a Z3 script and checksums to its own `dist/`. Preflight rebuilds both in temporary directories and compares every file. `npm test` replays the private Bitcoin regtest blocks through the bundled Alkanes indexer.

## Browser and AI tools

`node web/serve.mjs` starts a local site with the compiler, the examples and a byte-for-byte verifier. [Vercel](vercel.json) hosts the same site.

There are two MCP servers. `ra mcp` compiles, proves and runs your own `.rt` files. `node mcp/server.mjs`, also served by the site at `/mcp`, covers the examples.

## Develop

```sh
cargo test --workspace --locked
npm ci --ignore-scripts && npm test
```

`npm run` lists the build, test and proof commands for each contract. After changing anything in `crates/`, run `tools/build-web.sh` to rebuild the browser compiler in `web/compiler/`.

| Folder | Contents |
| --- | --- |
| [`crates/`](crates) | The compiler, `ra` CLI, test VM and browser build |
| [`web/`](web), [`api/`](api), [`mcp/`](mcp) | Site, hosted API and example contract tools |
| [`contracts/`](contracts) | The two examples and their shared test indexer |
| [`docs/`](docs) | Mainnet readiness and security review |

See [notices](notices) for third-party credits.
