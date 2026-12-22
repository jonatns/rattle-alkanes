# Rattle Alkanes

Rattle Alkanes is a language and compiler for smart contracts on [Alkanes](https://github.com/kungfuflex/alkanes-rs), a Bitcoin metaprotocol. Write the contract and its rules in one `.rt` file. Use the browser or the `ra` CLI to compile it to WebAssembly and ask Z3 to look for inputs that break a rule.

**Experimental and unaudited. Use test assets only.** See [mainnet readiness](docs/MAINNET_READINESS.md).

The language draws on [Anthropic's Rattle](https://github.com/anthropics/rattle). The two languages share the `.rt` file extension but have different syntax and proof systems. The Rattle Alkanes compiler cannot compile upstream Rattle files.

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

A token contract keeps a record of its supply, and separately tells Alkanes to pay tokens out. If those two disagree, the contract creates tokens it never recorded. State that they agree, once, for the whole contract:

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

`ra prove` and `ra audit` fail if an opcode calls `transfer_self` and no rule mentions `transferred_self()`. They cannot tell whether your rule is strong enough: `transferred_self() >= 0` is accepted and protects nothing. Prefer an exact `==` like the one above.

Swaps need no rule of their own. For each `pool::swap_with`, `ra` checks that the product of the two reserves never shrinks and that the pricing function is only called with values it allows.

## What `ra prove` checks

| Claim | Meaning |
| --- | --- |
| `ensures`, `contract_ensures`, `prove` | Your rules hold for every allowed input. |
| `payout_rule` | A payout has no rule. This claim fails whenever the payout can be nonzero. |
| `pool_product` | A swap never shrinks the reserve product. |
| `call_requires` | Each call meets the `requires` of the function it calls. |
| `no_overflow`, `no_underflow`, `no_div_zero` | Helper arithmetic stays within 64 bits. |
| `compiled` | The WebAssembly produced for a helper returns the value the other claims describe. |

Every claim should come back `unsat`, meaning no counterexample exists. Anything else is a failure, including a claim Z3 cannot settle in 20 seconds.

**Outside the proof:** the `compiled` check covers helper functions only, not opcodes, storage or transfers. `ra test` runs the finished contract in a small local VM, not a real Alkanes indexer. Neither replaces a replay against the indexer you will deploy to, or an independent audit.

## Reference contracts

Two finished contracts, built without `ra`, that the site and tests use.

| Contract | Written in | Arithmetic proof |
| --- | --- | --- |
| [RT21 token](contracts/token/README.md) | Real Rattle, with a WebAssembly adapter | Rattle and Z3 |
| [Constant-product AMM](contracts/amm/README.md) | WebAssembly text | Z3 |

Both were deployed and used on a private Bitcoin regtest chain, and `npm test` replays those blocks through a local Alkanes indexer.

## Browser and AI tools

`node web/serve.mjs` starts a local site with the compiler, the reference contracts and a byte-for-byte verifier. [Vercel](vercel.json) hosts the same site.

There are two MCP servers. `ra mcp` compiles, proves and runs your own `.rt` files. `node mcp/server.mjs`, also served by the site at `/mcp`, covers the reference contracts.

## Develop

```sh
cargo test --workspace --locked
npm ci --ignore-scripts && npm test
```

`npm run` lists the build, test and proof commands for each contract. After changing anything in `crates/`, run `tools/build-web.sh` to rebuild the browser compiler in `web/compiler/`.

| Folder | Contents |
| --- | --- |
| [`crates/`](crates) | The compiler, `ra` CLI, test VM and browser build |
| [`web/`](web), [`api/`](api), [`mcp/`](mcp) | Site, hosted API and reference contract tools |
| [`contracts/`](contracts) | The two reference contracts and their shared test indexer |
| [`docs/`](docs) | Mainnet readiness and security review |

See [notices](notices) for third-party credits.
