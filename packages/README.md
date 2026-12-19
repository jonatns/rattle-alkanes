# Rattle Alkanes CLI

Use Node 24.2 or newer, Python 3, Z3, WABT and Binaryen. The tools look in
`amm/node_modules/.bin`, then `node_modules/.bin`, then `PATH`. No additional Node
or Python packages are needed. From the repository root, run

```sh
packages/cli/ra.mjs new ./my-counter --template counter
packages/cli/ra.mjs build ./my-counter
packages/cli/ra.mjs prove ./my-counter
packages/cli/ra.mjs test ./my-counter
packages/cli/ra.mjs verify ./my-counter/dist/counter.wasm --dir ./my-counter
node packages/cli/test.mjs
```

Other templates are `token` (initialize, capped mint and total supply) and
`amm` (initialize, swap, state and quote). The fee estimate assumes 300 vB of
commit and reveal overhead plus one weight unit per compressed byte. Real
fees depend on transaction construction, inputs and the fee market.

## Manifest and outputs

Start with [the counter](compiler/examples/counter/alkane.json). Each storage
entry has a unique UTF-8 key and a fixed byte count. Methods specify a u32
opcode below 4294967295, a name, ordered u128 argument names, the exact incoming
transfer count, return type, dispatch mode and storage entry. Custom named
errors override UTF-8 messages. The compiler accepts these dispatch modes.

- `init` initializes zero bytes once. `state` reads the raw bytes as `Vec<u8>`.
- `get`, `view`, `update` and `mint` use 8- or 16-byte scalar storage. Scalar
  values, inputs and results are bounded by the slot's positive `max` (a JS
  safe integer). Kernels take the old value followed by method arguments.
  `update` writes the result. `mint` transfers the positive supply delta.
- `seed`, `quote` and `swap` use a 96-byte pool with reserves capped at
  100,000,000. They require two, zero and one incoming transfers respectively.
  All other modes reject deposits. Pool `state` validates both records.

Each kernel names its i64 parameters, an SMT-LIB Boolean domain (`requires`)
and an integer expression for its result (`ensures`). Domain and output
expressions use unsigned mathematical integers. Keep the declared domain
consistent with the adapter's accepted inputs. Put pure functions named
`$main::name` or `$name` in `kernel.wat` in dependency order. Arithmetic
kernels use only locals and integer operations. The verifier rejects
unsupported optimized instructions. Each `math/*.smt2` file should yield one
`unsat`, or list the exact expected verdicts in a sibling `.smt2.expected` file.

The build produces `dist/adapter.wat`, linked WAT, optimized WASM, gzip, the
ABI, a memory layout including the four-byte prefixes, build metadata, typed
bindings and SHA-256 checksums. Import `encode` and `decode` from
`dist/client.mjs`. For example, `encode.increment(42n)` returns the opcode and
argument as two little-endian 16-byte words. `decode.increment(data)` accepts
the reply's data field after the transfer list and storage map have been parsed.

## Verification scope

`ra prove` checks the math files and compares the actual optimized kernels to
their declared SMT expressions. It checks satisfiable input domains, all
intermediate u64 ranges and nonzero divisors. It records the project source
digest, binary digest, sizes, checks and native proof status in
`dist/proof-receipt.json`. The source digest hashes a sorted JSON list of
relative paths and SHA-256 digests for the manifest, WAT, Rattle, prelude
and math sources. A receipt is an unsigned local record. Use a trusted
reference build. Host behavior, adapter control flow and the correspondence
between Rattle source and fallback WAT remain outside the arithmetic proofs.

`ra verify` requires a receipt, compares bytes and SHA-256, checks the source
digest and reruns the math and symbolic checks. It accepts a binary file,
hex, base64 or a JSON fixture containing `hex`, `base64` or `wasm`. To create
a missing receipt after a successful comparison or to inspect the legacy
AMM's internal quote function directly, run

```sh
node packages/verifier/verify.mjs verify-deployed deployment.wasm --dir ./my-counter
node packages/verifier/verify.mjs amm/dist/amm.wasm
```

## Native Linux build

By default the CLI compiles the project's checked-in WAT and reports
`not_run_on_host` for native proofs (receipt value `unrun`). Set
`RATTLE_WASM_HOME` and `RATTLE_HOME` to build from `src/main.rt` and run
`rattle-run --proved`. A failed native run fails the command. From the
repository root, with Linux amd64 and AVX2 support, run

```sh
docker build --platform linux/amd64 -f docker/Dockerfile.rattle -t ra-rattle .
docker run --rm --platform linux/amd64 -v "$PWD/my-counter:/project" ra-rattle \
  sh -c 'ra build . && ra prove . && ra test .'
```

The Dockerfile pins the repository's compiler and backend releases and checks
both archives before extraction. Override the pairs `RATTLE_URL` and
`RATTLE_SHA256`, or `RATTLE_WASM_URL` and `RATTLE_WASM_SHA256`, for other
trusted releases. Some ARM64 emulators lack AVX2. Use an AVX2-capable
amd64 runner in that case.
