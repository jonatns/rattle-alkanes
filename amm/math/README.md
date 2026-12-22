# Integer proof of the swap quote

Run `./check.sh` in this directory with Z3 on PATH, or pass the absolute executable path in `Z3`. Only the Z3 CLI, a POSIX shell and awk are needed. The check runs offline. [results.log](results.log) records the run with Z3 4.13.4 on Linux x86-64. To install that solver in a temporary Python environment and repeat the check from this directory, run

```sh
venv=$(mktemp -d)
python3 -m venv "$venv"
"$venv/bin/python" -m pip install z3-solver==4.13.4.0
Z3="$venv/bin/z3" ./check.sh
```

[quote.smt2](quote.smt2) is a standalone SMT-LIB file. Each of the first eight queries asks for a counterexample over mathematical integers. Z3 returns `unsat` for all eight. The ninth returns `sat` and shows a concrete bad trade. The script fails on any other sequence, including `unknown` or a timeout.

## Scope

The first six claims hold for all positive integer reserves x, y and positive input dx. Let x be the reserve on the input side, y the output reserve, and dx the exact amount received. All amounts are raw units. The pool retains the full input and quotes with a fee of 3/1000. The only rounding occurs at the final division.

```text
N = 997 · dx · y
D = 1000 · x + 997 · dx
q = floor(N / D)
r = N − q · D
X = x + dx
Y = y − q
```

- The remainder satisfies 0 ≤ r < D. The output reserve satisfies 0 < Y ≤ y. A small input can quote zero, precisely when N < D. A caller can reject that trade before mutating reserves.
- The fee-adjusted product satisfies D · Y = 1000 · x · y + r. For any integer payout t, D · (y − t) ≥ 1000 · x · y holds exactly when t ≤ q. Thus q is the largest fee-compliant payout.
- The actual product satisfies 1000 · (X · Y − x · y) = r + 3 · dx · Y. Since dx and Y are positive, the reserve product strictly increases under these updates.

Queries seven and eight add X ≤ 100,000,000 and y ≤ 100,000,000. They check unsigned 64-bit bounds for the quote operations, updated reserves and the listed product checks. The numerator may exceed the signed 64-bit maximum. The implementation must validate these preconditions before arithmetic, for example by checking x ≤ 100,000,000 and dx ≤ 100,000,000 − x before adding.

The last query replaces floor with ceiling at x = y = 1,000 and dx = 10. The correct payout of 9 increases the product from 1,000,000 to 1,000,910. Paying 10 reduces it to 999,900, even though both reserves stay positive.

This checks the stated mathematical model using Z3. Connecting it to a specific executable requires checking the implementation, compiler, input validation, transfers and storage separately. The model assumes the full dx reaches the pool and exactly q leaves it. It makes no claims about liquidity operations, transaction ordering or execution on a network.

## Checking the optimized price function

After installing the pinned npm dependencies, run `Z3=/path/to/z3 npm run amm:math` from the repository root. The second check, [wasm.py](wasm.py), disassembles the final module using WABT. It locates the single three-argument price function and checks that the entry point calls it in two places. It symbolically executes that function's straight-line unsigned arithmetic, failing on unsupported instructions. Z3 checks every intermediate for overflow and every division for a positive divisor, so the integer interpretation agrees with unsigned i64 operations on this domain. It then checks the result against the independent 997/1000 formula. Reassembling a copy with 998 in place of 997 gives a counterexample.

This narrow check trusts WABT, the translator, and Z3. It does not prove that both call sites always pass the correct arguments or that the adapter applies the state update correctly. The transaction replay and direct host tests exercise those paths. See [the log](../records/math.log).
