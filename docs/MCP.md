[Rattle Alkanes](../README.md) / MCP

# Connect an agent

Use the **hosted server** to inspect or simulate the published token and AMM. Use **`ra mcp`** to compile your own `.rt` source and run proofs locally. Both speak the Model Context Protocol (MCP). Neither server signs or sends transactions.

## Hosted examples

Try the tools on the [MCP page](https://rattle-alkanes.vercel.app/#mcp) without configuring a client. Open **Try a tool**, select `list_contracts` and run it with `{}`.

The endpoint accepts JSON requests over Streamable HTTP at `https://rattle-alkanes.vercel.app/mcp`. Arguments, including any bytecode or proof scripts you supply, go to the hosted service. Keep private material out of these requests.

For Claude Code, run the following command.

```sh
claude mcp add --transport http rattle-alkanes https://rattle-alkanes.vercel.app/mcp
```

For Codex, add this entry to `~/.codex/config.toml`.

```toml
[mcp_servers.rattle-alkanes]
url = "https://rattle-alkanes.vercel.app/mcp"
```

Try asking your agent to check the AMM.

> Read the AMM contract. Run its compiler checks, then its independent math model. Explain which three checks are supposed to find counterexamples and why.

| Tool | Arguments and result |
| --- | --- |
| `list_contracts` | `{}` returns the builds, hashes and interfaces. |
| `read_contract` | `{"contract":"amm"}` returns the source, ABI, proof scripts and test records. Use `"token"` for the capped token. |
| `prove_math` | `{"contract":"amm","kind":"compiler"}` runs 17 generated checks. Omitting `kind` runs the independent integer model with 19 checks and three deliberate failures. For a custom query, pass `smt2` alone. |
| `simulate_alkane` | Supply `contract` or `wasm_base64` and an array of `inputs`. Each request runs one call. |
| `verify_bytecode` | Set `reference` to a contract ID or pass `reference_base64`. Supply the raw candidate as `target_hex` or `target_base64`. The hosted server cannot read file paths. |

To simulate a mint, run `simulate_alkane` twice. Initialize the contract first.

```json
{"contract":"token","inputs":["0"]}
```

Copy the returned `storage` into the second request. The first mint sends `100000000000` raw units, or 1,000 tokens.

```json
{
  "contract": "token",
  "inputs": ["77"],
  "storage": {"/supply": "00000000000000000000000000000000"}
}
```

Use decimal strings for the opcode, arguments, block height and transfer amounts. The default height is `880000`. Storage values are hex-encoded bytes. For another call, use the latest returned storage.

To run the same [catalog tools](../mcp/tools.mjs) from a checkout, use `node mcp/server.mjs` over standard input and output, or `node mcp/server.mjs --http 4321` at `http://127.0.0.1:4321/mcp`. The [local site](../CONTRIBUTING.md#run-the-site) also serves that endpoint.

## Local compiler

[Install the CLI](CLI.md#install) and run `ra doctor` in the environment your client uses. The client launches `ra mcp` as a subprocess. The proof and audit tools need `z3` on its `PATH`.

For Claude Code, register the local command.

```sh
claude mcp add --transport stdio rattle-local -- ra mcp
```

For Codex, use a separate server name so you can keep both configurations.

```toml
[mcp_servers.rattle-local]
command = "ra"
args = ["mcp"]
```

The [local tools](../crates/rattle-alkanes-cli/src/mcp.rs) accept source text in `source`. To work with a file, have your client read it and pass its contents.

| Tool | Result |
| --- | --- |
| `list_templates` | Full source for `counter`, `token` and `amm`. |
| `compile_rattle` | WebAssembly in base64, ABI, TypeScript client, checks and SMT-LIB script. |
| `prove_rattle` | Local Z3 verdicts for the supplied source. |
| `audit_rattle` | Repeat compilation, module inspection, proofs and VM tests. |
| `verify_bytecode` | Byte comparison between a fresh compilation and `bytecode` in hex or base64. |
| `simulate_alkane` | A sequence of calls against `source` or `wasm_base64`. |

## Simulate a sequence

Pass the following arguments to the **local** `simulate_alkane` tool. The first call writes seven and the second reads it back.

```json
{
  "source": "alkane Box { storage { value: u64 = \"/value\", } #[opcode(1)] pub fn put(n: u64) { storage::set(value, n); } #[opcode(2)] pub fn get() -> u64 { storage::get(value) } }",
  "calls": [
    {"inputs": ["1", "7"]},
    {"inputs": ["2"]}
  ]
}
```

Each invocation starts a fresh VM. Calls within it share storage. The second result’s `return_data_hex` should be `07000000000000000000000000000000`, the little-endian representation of seven. Check `ok`, `aborted` and any `error_message` on **each result**. A successful tool invocation can include a rejected contract call.

For a rejection and retry, follow the [meter example](LANGUAGE.md#a-complete-example). For an operation that requires assets, include `incoming_alkanes` in that call, with a `block`, `tx` and `value` string for each transfer. See the [AMM interface](../contracts/amm/README.md#interface) for the required order.
