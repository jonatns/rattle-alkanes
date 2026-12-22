[Rattle Alkanes](../README.md) / Language guide

# Writing a contract

A `.rt` file defines one `alkane`. Its public operations are selected by number, called an **opcode**. Each operation can inspect its arguments, reject a request, update storage and return a value. A pure helper separates the calculation from those effects.

## A complete example

The meter tracks how much of a shared 100-unit allowance callers have spent. It must reject any request that would take the total over 100.

Paste this into the [compiler](https://rattle-alkanes.vercel.app/#compile/counter) or save it as `src/main.rt` in a [new project](CLI.md#run-a-project). Copy your existing work first. The editor recompiles as you type and clears simulated state.

```rust
alkane Meter {
    storage {
        used: u64 = "/used",
    }

    const LIMIT: u64 = 100;

    fn add(usage: u64, units: u64) -> u64
        requires { usage <= LIMIT }
        requires { units <= LIMIT - usage }
        ensures { result == usage + units }
        ensures { result <= LIMIT }
    {
        usage + units
    }

    #[opcode(1)]
    pub fn consume(units: u64) -> u64
        ensures { used == old(used) + units }
        ensures { result == used }
    {
        let before = storage::get(used);
        require!(before <= LIMIT, "invalid meter");
        require!(units <= LIMIT - before, "over limit");
        let after = add(before, units);
        storage::set(used, after);
        after
    }

    #[opcode(2)]
    pub fn read() -> u64 {
        storage::get(used)
    }
}
```

Select **Prove with Z3**. You should see eight checks pass. Switch to **Run**, choose each method in order and leave **Tokens sent in** empty. An empty scalar field reads as zero, so this simulation needs no initialization.

| Method | Input words | Expected result |
| --- | --- | --- |
| `read()` | `[2]` | `0` |
| `consume(70)` | `[1, 70]` | `70` |
| `consume(31)` | `[1, 31]` | Reverts with `over limit` |
| `read()` | `[2]` | Still `70` |
| `consume(30)` | `[1, 30]` | `100` |

The handler checks `before <= LIMIT` before subtracting. That order keeps `LIMIT - before` safe even if the stored value is corrupt. The helper has two preconditions, and the compiler generates a check at the call site for each one.

To see a failure, change only the helper body to `usage + units + 1`. A previous value of `70` and an input of `30` would produce `101`. The compiler can emit that calculation, but the result violates both helper rules. Restore the original line and rerun the proof.

## Language essentials

| Construct | Meaning |
| --- | --- |
| `#[opcode(1)] pub fn consume(...)` | Public entry point with a unique unsigned 32-bit opcode. Opcode `0` is used for creation in the shipped examples. |
| `#[incoming(2)]` | Require exactly two incoming transfers. The upper limit is 16. Omitting the attribute requires zero. |
| `fn add(...) -> u64` | Pure helper. It can call other helpers, with no recursion, storage operations or transfers. |
| `const LIMIT: u64 = 100;` | Unsigned 64-bit integer constant. |
| `let after = add(before, units);` | Local binding with an inferred type. The last expression without a semicolon supplies the return value. |
| `if condition { a } else { b }` | Conditional expression. Both branches must have the same type. |
| `block_height()` | Current block height as a `u64` in an opcode handler. |
| `#![total]` | Optional file marker included in compiler reports. It does not add runtime checks or guarantee a successful proof. |

Use `u64` for scalar values and `bool` for conditions. Arithmetic supports `+`, `-`, `*`, `/` and `%`. Integer division rounds down. Runtime overflow, underflow and division by zero revert the call. Use `==` for equality, `&&` for conjunction, `||` for disjunction, `!` for negation and `=>` for implication.

The lexer also accepts `≤`, `≥`, `≡`, `≠` and `→` for `<=`, `>=`, `==`, `!=` and `=>`. A line comment starts with `//`. The current [formatter](CLI.md#run-a-project) removes comments when it rewrites a file.

An opcode and its arguments travel as little-endian 128-bit words. Scalar arguments must fit in `u64`. The `u128` type in the [AMM](../contracts/amm/src/main.rt) is specific to liquidity operations. It preserves the entire input or result word. A `bytes` result can carry a pool snapshot.

## Storage and effects

Storage keys are unique strings of 1–64 bytes. A scalar uses a 16-byte little-endian word whose high 64 bits must be zero. `storage::is_empty(field)` distinguishes an absent field from a recorded zero. `storage::set(field, value)` stages a write for a successful call. On a revert the host receives no transfers or storage writes.

The two pool storage types serve different interfaces.

- `liquidity_pool` holds a 112-byte snapshot with both asset IDs, reserves and total shares. A handler forwards its arguments to one operation such as `pool::swap`. The [AMM guide](../contracts/amm/README.md#editing-the-example) explains the fee, lock and restrictions.
- `pool_pair` holds a 96-byte pair without share supply. It supports `pool::seed`, `pool::read_state`, `pool::quote_with` and `pool::swap_with` with a bounded `u64` pricing helper. See the [compiler test fixture](../crates/rattle-alkanes-compiler/tests/fixtures/bounded_pool.rt).

## Runtime checks and proof rules

| Form | When it matters |
| --- | --- |
| `require!(condition, "message");` | Runs in an opcode. A false condition aborts the call with that message. |
| `requires { condition }` | Assumption when proving a function. The compiler checks helper preconditions at call sites. Opcode preconditions also run on entry. |
| `ensures { condition }` | Describes a successful return. A function rule can use `result` when the function returns a value. A contract rule applies to every opcode. |
| `prove! { condition };` | Asks Z3 to check a fact at that exact point, using the guards already reached. |

A postcondition does not enforce itself at runtime. Keep the guards that make it true. For instance, removing the second `require!` from `consume` lets a caller violate `add`’s second precondition.

## Payout rules

The [token example](../contracts/token/src/main.rt) maintains a supply ledger and pays out the contract’s own asset with `transfer_self(amount)`. One contract-wide rule ties these effects together.

```rust
ensures { transferred_self() == supply - old(supply) }
```

`old(supply)` is the value at entry. `supply` is the value at return. `transferred_self()` totals all self-transfers in the call. These special expressions are valid in opcode and contract postconditions.

If a call pays out ten units and adds only one to the ledger, the equality fails. It also fails if another opcode resets a positive supply without accounting for it. The compiler flags a possible payout with no rule mentioning `transferred_self()`. A weak rule such as `transferred_self() >= 0` can still pass while proving nothing about the ledger.

## Reading a proof

`ra build` emits `dist/proof.smt2`. Each labeled query asks whether a rule **can fail**. `ra prove` runs those queries through Z3 and records the answers in `dist/proof-receipt.json`.

| Verdict | Interpretation |
| --- | --- |
| `unsat` | The solver ruled out a counterexample under the stated assumptions. |
| `sat` | The solver found that a violation is possible. Inspect the named rule and the inputs it permits. |
| `unknown` | The solver could not decide. The CLI allows 20 seconds per claim. |

All generated claims must return `unsat`, and the set must be nonempty. Some [independent AMM tests](../contracts/amm/math/amm.smt2) deliberately introduce mistakes and expect `sat`.

| Claim in the report | What it checks |
| --- | --- |
| `ensures`, `contract_ensures`, `prove` | A stated rule or inline fact holds. |
| `call_requires` | A helper receives arguments satisfying its preconditions. |
| `no_overflow`, `no_underflow`, `no_div_zero` | Pure helper arithmetic stays in range and divisors are positive. |
| `compiled` | Symbolic execution of a pure helper’s emitted WebAssembly agrees with its source result under the checked conditions. |
| `payout_rule` | An opcode without a payout rule cannot make a nonzero self-transfer. |
| `pool`, `fee`, `pool_product` | Pool arithmetic, fee agreement or the reserve product, depending on the operation. |

Contradictory assumptions can make a rule pass because there are no allowed inputs. Try a successful call, a boundary value and a rejection. The `compiled` claims cover pure scalar helpers. Check generated handlers, wide arithmetic, asset custody and indexer settlement separately with the [execution and replay tests](../CONTRIBUTING.md#run-the-checks).
