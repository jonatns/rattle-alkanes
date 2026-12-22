//! Arithmetic models for the atomic pool operations. The field, lock and fee
//! come from the same checked call as the Wasm. These claims cover the integer
//! transitions, not the limb implementation or the host's transfer settlement.
use super::*;
use crate::liquidity::{PoolOp, SCALE};

const BOUND: u128 = 1 << 112;

impl SmtEnv<'_> {
    pub(super) fn liquidity(&mut self, op: PoolOp) {
        let lock = self.checked.info.pools.lock.unwrap();
        for name in ["x", "y"] {
            self.declare(name, Type::U128);
            self.assume(None, &format!("(and (> {name} 0) (< {name} {BOUND}))"));
        }
        match op {
            PoolOp::Initialize(_) => {
                // Specify floor(sqrt(x*y)) by the two adjacent squares.
                self.declare("s", Type::U128);
                self.assume(
                    None,
                    "(and (>= s 0) (<= (* s s) (* x y)) (< (* x y) (* (+ s 1) (+ s 1))))",
                );
                self.emit(
                    "pool",
                    1,
                    "The initial supply fits in 112 bits",
                    &format!("(and (> s 0) (< s {BOUND}))"),
                );
                self.emit(
                    "pool",
                    2,
                    "The first provider receives shares exactly above the lock threshold",
                    &format!("(= (> s {lock}) (>= (* x y) (* (+ {lock} 1) (+ {lock} 1))))"),
                );
            }
            PoolOp::Swap(factor) | PoolOp::Quote(factor) => {
                self.declare("dx", Type::U128);
                self.assume(None, &format!("(and (> dx 0) (< (+ x dx) {BOUND}))"));
                let eff = format!("(* {factor} dx)");
                if let PoolOp::Swap(_) = op {
                    let quoted = self.checked.info.pools.quote_factor.unwrap();
                    self.emit(
                        "fee",
                        1,
                        "Swap and quote use the same effective input",
                        &format!("(= {eff} (* {quoted} dx))"),
                    );
                }
                let den = format!("(+ (* {SCALE} x) {eff})");
                self.emit(
                    "pool",
                    1,
                    "The scaled denominator fits in 128 bits",
                    &format!("(and (> {den} 0) (<= {den} {}))", u128::MAX),
                );
                self.declare("out", Type::U128);
                self.assume(None, &format!("(= out (div (* {eff} y) {den}))"));
                self.emit(
                    "pool",
                    2,
                    "The payout leaves a positive reserve",
                    "(and (>= out 0) (< out y))",
                );
                self.emit(
                    "pool",
                    3,
                    "The reserve product cannot decrease",
                    "(>= (* (+ x dx) (- y out)) (* x y))",
                );
                self.emit(
                    "pool",
                    4,
                    "One more unit would violate the fee-adjusted price",
                    &format!("(< (* {den} (- y out 1)) (* {SCALE} x y))"),
                );
            }
            PoolOp::Add | PoolOp::Remove | PoolOp::State => {
                self.declare("s", Type::U128);
                self.assume(None, &format!("(and (>= s {lock}) (< s {BOUND}))"));
                if op == PoolOp::State {
                    self.emit(
                        "pool",
                        1,
                        "Circulating shares are nonnegative and below total supply",
                        &format!("(and (>= (- s {lock}) 0) (< (- s {lock}) s))"),
                    );
                    return;
                }
                self.declare("shares", Type::U128);
                self.assume(None, "(> shares 0)");
                if op == PoolOp::Add {
                    self.assume(None, &format!("(< (+ s shares) {BOUND})"));
                    for side in ["x", "y"] {
                        self.declare(&format!("d{side}"), Type::U128);
                        self.assume(
                            None,
                            &format!("(and (> d{side} 0) (<= d{side} {}))", u128::MAX),
                        );
                    }
                    let a = "(div (* dx s) x)";
                    let b = "(div (* dy s) y)";
                    self.assume(None, &format!("(= shares (ite (< {a} {b}) {a} {b}))"));
                    for (i, side) in ["x", "y"].into_iter().enumerate() {
                        let used = format!("(div (+ (* shares {side}) (- s 1)) s)");
                        self.emit("pool", i+1, &format!("The {side} cost is covered and preserves backing per share"),
                            &format!("(and (> {used} 0) (<= {used} d{side}) (>= (* (+ {side} {used}) s) (* {side} (+ s shares))))"));
                    }
                } else {
                    self.assume(None, &format!("(<= shares (- s {lock}))"));
                    self.emit(
                        "pool",
                        1,
                        "Redemption preserves the share lock",
                        &format!("(>= (- s shares) {lock})"),
                    );
                    for (i, side) in ["x", "y"].into_iter().enumerate() {
                        let out = format!("(div (* shares {side}) s)");
                        self.emit("pool", i+2, &format!("Redemption leaves {side} solvent and preserves backing per share"),
                            &format!("(and (>= {out} 0) (< {out} {side}) (>= (* (- {side} {out}) s) (* {side} (- s shares))))"));
                    }
                }
            }
        }
    }
}
