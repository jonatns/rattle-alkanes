# Rattle Alkanes security review

> **Where things are now:** this review covers an older commit and keeps its historical names and file paths (including the earlier upstream Rattle token adapter and hand-written AMM WAT). Both reference contracts have since migrated to pure `.rt` sources (`contracts/token/src/main.rt` and `contracts/amm/src/main.rt`) compiled with `ra build`. AMM v1 and its folder were removed.

> **Remediation status (post-review update):** Every internal P0, P1, and P2 engineering blocker identified below has been fixed and covered by regression tests (`crates/rattle-alkanes-vm/tests/security_regressions.rs`, `contracts/amm/tests/boundary.cjs --indexer-memory`, `tools/mainnet-preflight.mjs`, and concurrent `api/_lib.mjs` tests):
> - **P0 #1 (512-page host memory growth):** Fixed in `contracts/amm/amm.wat`, `codegen.rs`, `audit.rs`, and `tools/mainnet-preflight.mjs`. Verified via `node contracts/amm/tests/boundary.cjs --indexer-memory` (146/146 PASS) and `AlkaneVm::check_indexer_memory_growth(512)`.
> - **P0 #2 (Pure helper overflow & call-site `requires`):** Fixed via uniform checked arithmetic across pure helpers and handlers (propagating failures atomically through low-memory error slot `PURE_ERR_PTR = 4`) and call-site `call_requires` Z3 obligations in `smt.rs`.
> - **P0 #3 (SMT control flow, shadowing, storage emptiness):** Fixed via path-guarded `live_guard`, `returns` merging, separated `vars`/`storage`/`empty` maps, typed `CheckedInfo`, and runtime enforcement of opcode `requires` clauses.
> - **P0 #4 (Pool double consumption):** Fixed via per-handler `pool_consumed` guard in `emit_pool_seed` and `emit_pool_swap`.
> - **P1 #5–#11 & P2 #12–#15:** Fixed worst-case reply buffer sizing, `fmt.rs` right-hand parentheses (`2 * (3 / 2)`), `wasmi` fuel/store limits & `ensure_no_start` & `checked_add`, cycle/depth/unit-param compiler rejections, `client.rs` missing commas + `toU64Word` validation, and hosted `api/_lib.mjs` Z3 mutex serialization + pre-instantiation WASM safety gate + content-type/size checks.
> - **Payouts and compiled helpers (found after this review):** `ra prove` accepted a token that paid out 1,000 times what it recorded, and one that recorded nothing. Payouts now need a [rule](../README.md#payout-rules), and each helper's WebAssembly is checked against its claims. Covered by `crates/rattle-alkanes-compiler/tests/payouts.rs` and `src/compiled.rs`.
> - **External mainnet gates still required:** Independent third-party audit, live mainnet indexer replay, signet rehearsal, hardware-wallet PSBT review, and small-value canary launch remain mandatory before mainnet value is risked.

**Original review baseline (`f335f78`):** **Recommendation — hold mainnet deployment.** The pinned Alkanes host cannot initialize the reviewed AMM v2 or generated templates. Several compiler proofs also accept properties contradicted by the emitted Wasm. The independent AMM v2 arithmetic models and the direct Node host tests passed.

**Scope and evidence.** Repository citations refer to `f335f788d0756b1a7bd0f3acbe86e99898451398` on `feat/rattle-alkanes-platform`, except for the new boundary suite and explicitly identified working-tree notes. The reviewed `amm-v2/dist/amm_v2.wasm` has SHA-256 `90df6ede7c4bc28b64ef7157fee32b4a54038a0382e24fecdd6a28c09b2e7d6d`. Compiler observations used the checked-in browser compiler (`web/compiler/rattle_alkanes_wasm_bg.wasm`, Git blob `8df47fd`), Z3 5.4.1 and Node 26.13.1. Rust VM findings are from source review. No Cargo build or live deployment was performed. Recorded regtest replays covered RT21 and v1. AMM v2 indexer replay, fuel measurement and custody reconciliation remain open. This is an internal review.

## P0 Mainnet Blocker

### 1. The pinned host rejects the one-page maximum before calling the contract

`amm-v2/contract/amm_v2.wat:8` declares one initial and one maximum page. `crates/rattle-alkanes-compiler/src/codegen.rs:376-379` and `crates/rattle-alkanes-compiler/src/codegen.rs:525-532` set both limits to the minimum needed by the compiler. The host pinned in `amm-v2/README.md:61-66` calls [finish_instance at ea38c87, src/vm/instance.rs:445-469](https://github.com/kungfuflex/alkanes-rs/blob/ea38c878931ff4b6dd64dd011962f2203d6e0a35/src/vm/instance.rs#L445-L469), which grows memory to 512 pages (32 MiB) and propagates a failed grow. This affects both execution and metadata lookup.

Reproduced the same host-side growth on the distributed modules. AMM v2 and the generated counter, token and AMM failed with `Maximum memory size exceeded`. Both legacy adapters permitted the grow (`contract/adapter.wat:7`, `amm/contract/adapter.wat:7`). The local Rust and JS simulators skip this step (`crates/rattle-alkanes-vm/src/lib.rs:354-359`, `mcp/host.mjs:69-80`).

Confirm the actual deployment indexer version. For the pinned version, keep the small initial allocation, permit a host growth to 512 pages, and continue forbidding guest `memory.grow`. Align binary audits, preflight checks and simulator policies with this distinction. Rebuild the release, regenerate hashes and replay initialization, transfers, refunds, LP redemption, deadline failures and aborts against the intended indexer. The additional memory test below covers only the growth step.

### 2. Unchecked helpers can violate a proved postcondition

`crates/rattle-alkanes-compiler/src/codegen.rs:1168-1259` checks arithmetic only in handlers. Pure functions wrap on add, subtract and multiply, and trap on zero divisors. Direct calls at `crates/rattle-alkanes-compiler/src/codegen.rs:1290-1296` and quote callbacks at `crates/rattle-alkanes-compiler/src/codegen.rs:1594-1604` and `crates/rattle-alkanes-compiler/src/codegen.rs:1727-1737` do not enforce the callee's `requires`. `crates/rattle-alkanes-compiler/src/smt.rs:154-168`, `crates/rattle-alkanes-compiler/src/smt.rs:343` and `crates/rattle-alkanes-compiler/src/smt.rs:438-457` assume those conditions in the helper proof and inline the body as integer arithmetic without establishing the conditions at the call site.

A helper computing `x + 1` with `requires { x < 18446744073709551615 }` and an unrestricted handler promising `result > x` produced two `unsat` verdicts. At the maximum u64 the Wasm returned success with zero. Compilation itself only generates the script (`crates/rattle-alkanes-compiler/src/lib.rs:41-46`).

Generate guarded call-site obligations for every precondition, including pool callbacks. Make checked arithmetic uniform across helpers and handlers, with failure propagated through every caller to a zero-effect revert. Test maximum plus one, zero minus one, overflowing products and zero divisors through nested helpers.

### 3. Control flow, storage and name binding can produce false proofs

`crates/rattle-alkanes-compiler/src/smt.rs:130-152`, `crates/rattle-alkanes-compiler/src/smt.rs:186-218`, `crates/rattle-alkanes-compiler/src/smt.rs:347-381` and `crates/rattle-alkanes-compiler/src/smt.rs:499-589` lose effects in branch blocks, keep evaluating after returns, and skip expression statements. `crates/rattle-alkanes-compiler/src/codegen.rs:1070-1110` returns immediately. The following independent examples all gave `unsat` for a false postcondition in the reviewed compiler.

| Behavior | Claimed by the model | Observed Wasm result |
| --- | --- | --- |
| Return 1 followed by a tail expression of 2 | Result is 2 | Returned 1 |
| Store 1, return from a true branch, then store 2 | Final value is 2 | Stored 1 |
| Store 1, then store 2 inside a true branch | Final value is 1 | Stored 2 |
| Shadow input `x` with local 1 and return it | Result equals input `x` | Input 5 returned 1 |
| Require empty storage, set it, then require nonempty | Any result, including 42 | Succeeded with 1 |

The last case asserts both `is_empty_n` and its negation. The model never updates the flag (`crates/rattle-alkanes-compiler/src/smt.rs:173-182`, `crates/rattle-alkanes-compiler/src/smt.rs:508-515`, `crates/rattle-alkanes-compiler/src/smt.rs:541-551`), while a dirty field is nonempty at runtime (`crates/rattle-alkanes-compiler/src/codegen.rs:1297-1307`). Storage, parameters and locals share a map, and postconditions see the body's last bindings. Pool expressions are replaced by zero, which can certify a false quote.

Give lexical variables, entry parameters and versioned storage distinct identities. Carry path conditions, emptiness and writes through branches. Collect a separate post-state at every function exit and exclude returned paths from later statements. Model pool effects or reject claims depending on unsupported semantics. Check that the assumptions for each proof are satisfiable and report unreachable claims separately. Keep these examples as negative controls.

### 4. Generated pool operations can credit the same incoming assets more than once

`crates/rattle-alkanes-compiler/src/check.rs:491-552` validates each intrinsic independently. `crates/rattle-alkanes-compiler/src/codegen.rs:1470-1499` always seeds from the same two transfers. Each swap at `crates/rattle-alkanes-compiler/src/codegen.rs:1638-1647`, `crates/rattle-alkanes-compiler/src/codegen.rs:1674-1683` and `crates/rattle-alkanes-compiler/src/codegen.rs:1747-1797` reuses the original transfer while mutating reserves and appending a payout. Dirty state prevents a second seed of the same field, but there is no per-call consumption marker. Two swaps in one execution can therefore credit one deposit twice. This concerns custom handlers. The bundled template invokes each mutation once (`crates/rattle-alkanes-compiler/src/templates.rs:175-185`).

Reject multiple consuming operations on a reachable path or track consumption in a shared handler local and abort a second use before crediting it. Cover repeated calls, nested expressions and distinct pool fields. The callback signature check at `crates/rattle-alkanes-compiler/src/check.rs:586-599` also leaves the pricing rule to the author. Require an appropriate product and fee proof for contracts presented as constant-product pools.

## P1 High

### 5. A valid reply can overwrite ABI metadata

`crates/rattle-alkanes-compiler/src/codegen.rs:20-26`, `crates/rattle-alkanes-compiler/src/codegen.rs:348-359` and `crates/rattle-alkanes-compiler/src/codegen.rs:846-990` leave 768 bytes before the static arena. The transfer limit does not bound the total serialized size. A void handler with eight transfers and five scalar writes using distinct 64-byte keys needs `20 + 8×48 + 5×(8+64+16) = 844` bytes. In a local compiler test all writes and transfers decoded, but the next `__meta` on that instance failed with `Host buffer exceeds 256 KiB`. This is corruption inside guest linear memory. A fresh instance discards it.

Size the region before placing any static data. Include both counts, transfers, all key and value prefixes, the maximum return payload and the largest revert. Use checked size arithmetic and reject layouts beyond host limits. Regression-test metadata and repeated calls across the old 768-byte boundary.

### 6. Proof coverage and solver failures can be misreported as success

- `crates/rattle-alkanes-compiler/src/smt.rs:392-419`, `crates/rattle-alkanes-compiler/src/smt.rs:450-457` and `crates/rattle-alkanes-compiler/src/smt.rs:499-527` only ask for a counterexample under assumptions. An opcode's `requires` is not a runtime guard. With `requires { false }`, Z3 accepted a postcondition of three for a handler returning zero. Distinguish conditional proofs, impossible entry domains and unreachable success paths. Check satisfiability separately, and enforce or explicitly discharge public preconditions.
- `crates/rattle-alkanes-compiler/src/smt.rs:258-260`, `crates/rattle-alkanes-compiler/src/smt.rs:343`, `crates/rattle-alkanes-compiler/src/smt.rs:371-375` and `crates/rattle-alkanes-compiler/src/smt.rs:499-505` skip handler arithmetic, some argument or statement arithmetic and nested assertions. A lone nested `prove! { false }` generated zero obligations. The old traversal also checked short-circuited right operands unconditionally. A helper testing `x > 0 && 1 / x == 1` generated a spurious division counterexample at zero. Match `crates/rattle-alkanes-compiler/src/codegen.rs:1143-1167` with path guards. Visit every executable expression, including intrinsic arguments, or report unsupported coverage.
- `crates/rattle-alkanes-compiler/src/smt.rs:195-200`, `crates/rattle-alkanes-compiler/src/smt.rs:356-361` and `crates/rattle-alkanes-compiler/src/smt.rs:534-539` declare Boolean locals as integers. Z3 reported a sort error on a negated local. `crates/rattle-alkanes-cli/src/lib.rs:296-323` and `crates/rattle-alkanes-cli/src/lib.rs:325-368` allow nonzero process exit with stdout and treat zero obligations as a successful report. Use checked sorts and unique symbols, require successful exit and exactly one ordered verdict per expected label, reject solver diagnostics and mark an empty proof as unverified. Bound solver memory, wall time and output, and drain pipes while feeding stdin.

### 7. Formatting changes executable integer arithmetic

`crates/rattle-alkanes-compiler/src/fmt.rs:231-250` drops equal-precedence right-hand parentheses except under subtraction, division and remainder. The parser folds left (`crates/rattle-alkanes-compiler/src/parser.rs:471-483`, `crates/rattle-alkanes-compiler/src/parser.rs:541-581`). The bundled compiler changed `2 * (3 / 2)` from 2 to 3 after formatting. Reassociation also changes checked intermediate overflows and implication grouping.

Preserve equal-precedence right subtrees for left-associative operators. Test syntax tree, Wasm and proof equivalence across every operator pair, including checked arithmetic. The template round trips in `crates/rattle-alkanes-compiler/src/lib.rs:102-121` miss this case.

### 8. Hosted verification and simulation execute caller-supplied Wasm without per-job limits

`api/verify.mjs:9-11`, `api/mcp.mjs:13-15`, `api/_lib.mjs:112-118`, `api/_lib.mjs:137-146` and `api/_lib.mjs:172-187` reach `mcp/host.mjs:69-80` and `mcp/host.mjs:93-95` in the request process. Instantiation may execute a start function. Reading metadata and simulating both invoke guest code. The 256 KiB limits on bytes and exported buffers do not constrain instruction count, declared memory, tables or growth. `vercel.json:7-11` limits the whole function, leaving other requests in the same process exposed to stalled work.

Keep byte comparison and hashing independent of execution. Obtain trusted metadata from a manifest or use a metered, separately terminable runtime for optional metadata and simulation. Reject start functions, cap module resources before instantiation and enforce a wall deadline, output cap and concurrency limit. The local process boundary in `mcp/tools.mjs:70-89` is a useful starting point. A JavaScript timer cannot interrupt synchronous guest code on the same thread.

### 9. The Rust VM has no fuel or store limiter

`crates/rattle-alkanes-vm/src/lib.rs:223-226`, `crates/rattle-alkanes-vm/src/lib.rs:244-246`, `crates/rattle-alkanes-vm/src/lib.rs:354-358`, `crates/rattle-alkanes-vm/src/lib.rs:369-375` and `crates/rattle-alkanes-vm/src/lib.rs:397-403` use the default engine, run start functions and call exports without a budget. This is reachable from supplied modules in `crates/rattle-alkanes-cli/src/mcp.rs:241-256`. Response limits apply only after execution.

Enable wasmi fuel, load it before instantiation, attach store limits for memory and tables, reject start sections as the pinned host does, and bound module size, request size, call count and aggregate storage. Charge host copying and terminate jobs externally if a wall deadline expires.

### 10. Hosted Z3 calls conflict and lack an aggregate deadline

`api/_lib.mjs:17-24` and `api/_lib.mjs:71-89` share one solver runtime. Two trivial queries completed serially with the expected `unsat` and `sat`. Concurrent calls on the same module returned `Incomplete Z3 response` and a Z3 error prohibiting simultaneous async calls. Independent contexts do not isolate the wrapper's async executor. A solver timeout of 5,000 ms per check also cannot guarantee a five-second job across up to 128 queries (`api/_lib.mjs:65-66`, `mcp/tools.mjs:26-28`).

Serialize the complete context lifecycle per runtime or use a bounded worker pool with one runtime per worker. Impose a total queue and execution deadline, memory budget, response cap and backpressure. Test parallel valid requests and correct recovery after cancellation.

### 11. Compiler inputs can hit unbounded recursion or panic branches

`crates/rattle-alkanes-compiler/src/check.rs:48-124` and `crates/rattle-alkanes-compiler/src/check.rs:420-454` permit helper cycles. `crates/rattle-alkanes-compiler/src/smt.rs:154-168` recursively expands calls, including during ordinary compilation. `crates/rattle-alkanes-compiler/src/parser.rs:584-625` also has unbounded expression recursion. `crates/rattle-alkanes-compiler/src/parser.rs:264-269` and `crates/rattle-alkanes-compiler/src/parser.rs:317-328` accept unit parameters for helpers, which reach `unreachable!` at `crates/rattle-alkanes-compiler/src/codegen.rs:232-237` and `crates/rattle-alkanes-compiler/src/codegen.rs:505-508`. The old error-string walk at `crates/rattle-alkanes-compiler/src/codegen.rs:288-331` skips nested requirement conditions and pool arguments, while `crates/rattle-alkanes-compiler/src/codegen.rs:829-833` indexes the resulting map directly.

Reject cyclic call graphs, limit syntax depth and expansion work, constrain pure parameters to supported scalar sorts, and return diagnostics for missing resources. Test nested requirements, branches returning Booleans and explicit returns in branches. Use the checker's types instead of inferring a branch solely from its tail (`crates/rattle-alkanes-compiler/src/codegen.rs:739-759`, `crates/rattle-alkanes-compiler/src/codegen.rs:1276-1286`).

## P2 Medium

### 12. Host error handling and length semantics differ across implementations

`crates/rattle-alkanes-compiler/src/codegen.rs:1332-1346`, `crates/rattle-alkanes-compiler/src/codegen.rs:1446-1454` and `crates/rattle-alkanes-compiler/src/codegen.rs:1833-1839`, `contract/adapter.wat:33-38` and `contract/adapter.wat:54-57`, and `amm/contract/adapter.wat:86-88` and `amm/contract/adapter.wat:128-130` discard load results. The token also accepts partial zero-padded words. A short or failed load may leave zeros or previous-call bytes in a simulator. The [pinned linker, src/vm/instance.rs:29-54 and 78-99](https://github.com/kungfuflex/alkanes-rs/blob/ea38c878931ff4b6dd64dd011962f2203d6e0a35/src/vm/instance.rs#L29-L99) independently marks host failures for rollback. The Rust VM returns zero or −1 for several errors without setting its abort flag (`crates/rattle-alkanes-vm/src/lib.rs:256-328`). Its height import ignores failed writes and rewrites explicit height zero to 880,000 (`crates/rattle-alkanes-vm/src/lib.rs:330-340`, `crates/rattle-alkanes-vm/src/lib.rs:394`).

Match the v2 pointer, length and alignment checks at `amm-v2/contract/amm_v2.wat:323-331` and `amm-v2/contract/amm_v2.wat:375-379`. Propagate import errors or mark the whole call failed. The Rust and JS writers at `crates/rattle-alkanes-vm/src/lib.rs:88-109` and `mcp/host.mjs:58-67` should also update the u32 length after a shorter successful write, as in the [reference send_to_arraybuffer, src/vm/utils.rs:606-616](https://github.com/kungfuflex/alkanes-rs/blob/ea38c878931ff4b6dd64dd011962f2203d6e0a35/src/vm/utils.rs#L606-L616). Retain destination bounds checks.

### 13. Response lengths can overflow a 32-bit cursor

`crates/rattle-alkanes-vm/src/lib.rs:138-146` adds `pos + n` before checking the slice. The guest controls u32 key and value lengths at `crates/rattle-alkanes-vm/src/lib.rs:171-177`. On 32-bit targets this can overflow or panic on an invalid slice, even with the outer buffer capped. The sum fits on the reviewed 64-bit target. Use `checked_add` followed by `bytes.get(start..end)` and return a decoding error. Test truncated prefixes and u32 maximum lengths without committing state.

### 14. Hosted input limits depend on the request path

`api/_lib.mjs:190-204` applies the 1 MiB cap only to streams. Preparsed strings and objects bypass it. `api/prove.mjs:3-14`, `api/verify.mjs:3-14` and `api/mcp.mjs:74-94` lack a shared JSON content-type check. Hosted MCP dispatch at `api/mcp.mjs:41-50` skips the local tool argument checks at `mcp/tools.mjs:114-124`. The advertised schema includes a local path that hosted verification rejects. `mcp/host.mjs:84-92` constructs the complete flattened context before checking its size and decodes all storage values without an aggregate budget.

Bound raw bytes before parsing on every route, validate a plain JSON object against one shared schema, publish a hosted schema without local paths, validate browser origins for hosted MCP, and cap array lengths, key lengths and decoded storage before allocation. Keep the exact hosted byte comparisons and path rejection.

### 15. Generated TypeScript clients fail to parse and permit precision loss

`crates/rattle-alkanes-compiler/src/client.rs:110-126` omits the comma following a void decoder. Node's TypeScript parser rejected all three generated template clients. `crates/rattle-alkanes-compiler/src/client.rs:85-104` converts a JavaScript number to BigInt after precision may already be lost. The ABI uses a u128 wire word for u64 (`crates/rattle-alkanes-compiler/src/ast.rs:59-65`) but runtime parameters reject the upper half. `crates/rattle-alkanes-compiler/src/client.rs:27-39` also allows a negative offset to address bytes preceding a subview.

Emit a separator after every method and compile generated clients in CI. Accept bigint or safe integer input only, check the u64 domain, validate nonnegative integer offsets against the view, and handle reserved TypeScript names.

## P3 Low / Informational

- **Uncallable signatures.** `crates/rattle-alkanes-compiler/src/parser.rs:222-246` accepts any u32 incoming count. `crates/rattle-alkanes-compiler/src/codegen.rs:1816-1831`, `crates/rattle-alkanes-compiler/src/codegen.rs:1854-1861` and `crates/rattle-alkanes-compiler/src/codegen.rs:1912-1922` impose 16 incoming transfers and 4,096 bytes. Reject counts above 16 and signatures for which `112 + 48×incoming + 16×parameters > 4096`.
- **Storage key fidelity.** The [reference storage map, crates/alkanes-support/src/storage.rs:11-12](https://github.com/kungfuflex/alkanes-rs/blob/ea38c878931ff4b6dd64dd011962f2203d6e0a35/crates/alkanes-support/src/storage.rs#L11-L12) accepts arbitrary bytes. `crates/rattle-alkanes-vm/src/lib.rs:171-179` and `mcp/host.mjs:3`, `mcp/host.mjs:42-45` and `mcp/host.mjs:68` assume UTF-8. The JS decoder also strips a leading byte-order mark, potentially merging distinct keys. Preserve raw bytes in storage or specify a strict canonical UTF-8 subset across hosts.
- **Model boundaries.** `amm-v2/math/amm_v2.smt2:151-168` and `amm-v2/math/amm_v2.smt2:173-214` establish separate division and multiplication lemmas. `amm-v2/math/limbs.smt2:72-78` checks the top bits of a 128-bit result. The independent integer bound at `amm-v2/math/amm_v2.smt2:51-64` supports the accepted swap domain. Compare a widened sum directly with the narrowed value and add executable equivalence checks against optimized Wasm. Arithmetic lemmas alone cannot establish custody, compiler correctness or transaction settlement.

## Verified Solid

No defect was found in the following specific properties within the stated scope.

- **AMM v2 reply layout and rollback.** At most three transfers plus one pool write use `16 + 3×48 + 129 = 289` bytes of the 320-byte reply. Scratch begins at 608, beyond the reply ending at 576. Validation precedes serialization and each call clears the reply (`amm-v2/contract/amm_v2.wat:22-38`, `amm-v2/contract/amm_v2.wat:153-169`, `amm-v2/contract/amm_v2.wat:194-207`, `amm-v2/contract/amm_v2.wat:284-291`, `amm-v2/contract/amm_v2.wat:319-323`). The new suite checks both counts at abort, the entire returned frame and unused bytes on a reused instance (`amm-v2/tests/boundary.cjs:75-107`).
- **AMM v2 arithmetic and calldata.** Full-width ID comparisons, namespace and self checks, positive u112 reserves, square-root threshold, floor pricing, ceiling deposit costs, refunds, redemption lock and inclusive deadlines matched the tested cases (`amm-v2/contract/amm_v2.wat:45-56`, `amm-v2/contract/amm_v2.wat:108-147`, `amm-v2/contract/amm_v2.wat:171-192`, `amm-v2/contract/amm_v2.wat:209-251`, `amm-v2/contract/amm_v2.wat:263-314`, `amm-v2/contract/amm_v2.wat:323-393`). Full u128 excess deposits and deadlines above u64 are intentional. Only fields with a narrower domain require zero upper bits.
- **Legacy arithmetic guards.** `contract/adapter.wat:58-73` enforces the supply upper limb, cap and mint alignment. `amm/contract/adapter.wat:36-64`, `amm/contract/adapter.wat:132-139` and `amm/contract/adapter.wat:145-186` validate both IDs, positive bounded amounts, remaining capacity and payout bounds. No withdrawal path is implemented in v1.
- **Compiler and VM checks.** `crates/rattle-alkanes-compiler/src/lexer.rs:148-165` rejects overflowing u64 literals. `crates/rattle-alkanes-compiler/src/codegen.rs:165-175`, `crates/rattle-alkanes-compiler/src/codegen.rs:633-653` and `crates/rattle-alkanes-compiler/src/codegen.rs:1880-1961` align storage values, reject high opcode and argument limbs, and scan padding. Packed reply stores are valid unaligned Wasm accesses. Handler checks at `crates/rattle-alkanes-compiler/src/codegen.rs:1168-1249` handle zero factors and divisors. A staged transfer and write followed by a failed requirement produced an empty effects header. `crates/rattle-alkanes-vm/src/lib.rs:70-109`, `crates/rattle-alkanes-vm/src/lib.rs:194-215` and `crates/rattle-alkanes-vm/src/lib.rs:404-415` check guest buffer bounds, suppress effects after abort and apply storage only after successful decoding.
- **Proof arithmetic.** `crates/rattle-alkanes-compiler/src/smt.rs:104-117` and `crates/rattle-alkanes-compiler/src/smt.rs:289-308` uniquely constrain quotient and remainder for nonnegative dividends and positive divisors. Outside that domain the terms are unconstrained, so the caller must separately prove definedness. Both v2 model suites had satisfiable premises when the final counterexample assertion was removed from each query in memory.
- **Local transport and JS maps.** `web/serve.mjs:7-38` uses fixed routes and sends CSP, nosniff and no-store on local web responses. `mcp/server.mjs:62-86` checks loopback Host and supplied Origin, JSON and streamed size. `vercel.json:20-28` sets global CSP and nosniff. `mcp/tools.mjs:62-68` resolves real paths and limits HTTP reads to the repository root, which includes a trailing separator (`mcp/catalog.mjs:7`). `mcp/host.mjs:24`, `mcp/host.mjs:42-53` and `mcp/host.mjs:92` use a Map and a null-prototype write accumulator. Object spread creates own properties. No prototype mutation was identified.
- **SMT input handling.** `mcp/prove.mjs:7-68` and `api/_lib.mjs:10-15`, `api/_lib.mjs:26-89` allowlist commands, extract echo labels, count verdicts and bound inputs. Both accepted ordinary constraints and rejected unsupported options, model extraction, NUL input and 129 queries in local checks. Native MCP also limits process duration, memory and output. Keep the filters shared and regression-tested.

## Test record

These checks used the reviewed artifacts from the repository root.

| Check | Observed result |
| --- | --- |
| `node amm-v2/tests/boundary.cjs` | PASS — 146 direct calls, including 112 expected atomic reverts |
| `node amm-v2/tests/boundary.cjs --indexer-memory` | **FAIL — P0 #1** at `amm-v2/tests/boundary.cjs:86`, before any call. The host cannot grow the exported memory. |
| `node amm-v2/tests/host.cjs` | PASS — 22,918 calls, 8,751 expected rejections, 4,096 exhaustive small quote triples and 8,192 mixed operations |
| `sh amm-v2/math/check.sh` | PASS — 19 integer and 15 bit-vector counterexample queries were unsatisfiable. All three negative controls were satisfiable. |
| `(cd amm-v2/dist && shasum -a 256 -c SHA256SUMS)` | PASS — Wasm, gzip and ABI match their manifest |
| `node tests/token.cjs` | PASS — 21,000 mints, cap rejection, three recorded regtest blocks and indexer simulations |
| `(cd amm && node tests/host.cjs && node tests/replay.cjs)` | PASS — 15,249 direct calls and 11 recorded blocks including the slippage refund and both swap directions |
| `node mcp/test.mjs` | PASS — local stdio and loopback HTTP lifecycle, resources, tools, Wasm and Z3 |

Separate in-memory checks used the browser compiler, local Wasm host and native Z3. The three templates generated 7, 9 and 9 successful claims respectively. The discrepancies in findings 2, 3, 5, 6, 7 and 15 came from small additional compiler tests. Both native MCP and the hosted proof library run locally returned the expected 3, 9 and 22 catalog verdicts in serial calls. The v2 catalog points to the integer model only (`mcp/catalog.mjs:15-16`). Run the limb checks separately.

## Concurrent working-tree changes

These source observations cover edits in progress during review. Rerun the negative controls against rebuilt native and browser artifacts before closing findings.

- `crates/rattle-alkanes-cli/src/lib.rs:346-353`, `crates/rattle-alkanes-cli/src/lib.rs:394` and `crates/rattle-alkanes-cli/src/lib.rs:427-429` now reject solver errors and empty proof reports.
- `crates/rattle-alkanes-compiler/src/codegen.rs:308-320` now computes worst-case reply capacity. `crates/rattle-alkanes-compiler/src/check.rs:232-253` and `crates/rattle-alkanes-compiler/src/check.rs:420` collect types, errors and nested proof sites. These changes address the observed overlap and several compiler failure paths.
- `crates/rattle-alkanes-compiler/src/smt.rs:133-148`, `crates/rattle-alkanes-compiler/src/smt.rs:189-216` and `crates/rattle-alkanes-compiler/src/smt.rs:220-264` now guard short-circuit operations, scope locals, track conditional scalar writes and update emptiness. A return still exits only the current symbolic block. At `crates/rattle-alkanes-compiler/src/smt.rs:178-187` its caller treats the result as a branch value, allowing the outer block to keep executing. The helper inliner at `crates/rattle-alkanes-compiler/src/smt.rs:189-198` still does not discharge preconditions. Pool results are fresh u64 values, but intrinsic arguments and state changes still need explicit coverage.
- `crates/rattle-alkanes-vm/src/lib.rs:33-36`, `crates/rattle-alkanes-vm/src/lib.rs:340-348` and `crates/rattle-alkanes-vm/src/lib.rs:402` now preserve an explicit height of zero and propagate height write errors.
- `crates/rattle-alkanes-compiler/src/audit.rs:115-120` requires a fixed memory size. `tools/mainnet-preflight.mjs:165-170` and `tools/mainnet-preflight.mjs:213-216` limit new modules to 16 pages. The warning at `tools/mainnet-preflight.mjs:377-383` records the known mismatch. For a host requiring 512 pages, test the actual growth requirement independently of whether guest instructions can grow memory.
