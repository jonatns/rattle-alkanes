mod common;

use common::failed;
use rattle_alkanes_compiler::{compile, templates::AMM_TEMPLATE as SOURCE};

fn replace(from: &str, to: &str) -> String {
    assert!(SOURCE.contains(from));
    SOURCE.replacen(from, to, 1)
}

#[test]
fn swap_fee_must_match_the_quote_in_the_same_source() {
    let changed = replace("min_out, deadline, FEE_FACTOR", "min_out, deadline, 998");
    let clean = compile(SOURCE).unwrap();
    let broken = compile(&changed).unwrap();
    assert_ne!(clean.wasm, broken.wasm);
    assert_ne!(clean.smt2, broken.smt2);
    if let Some(claims) = failed(&changed) {
        assert_eq!(claims, ["swap.fee.1"]);
    }
    // Setting both fees together is valid, including a zero-fee pool.
    for factor in ["1", "995", "1000"] {
        let source = replace("997;", &format!("{factor};"));
        assert_ne!(clean.sha256, compile(&source).unwrap().sha256);
        if let Some(claims) = failed(&source) {
            assert!(claims.is_empty(), "{claims:?}");
        }
    }
}

#[test]
fn invalid_pool_signatures_and_unchecked_effects_are_rejected() {
    for (from, to, error) in [
        ("incoming(2)", "incoming(1)", "incoming transfers"),
        (
            "pool: liquidity_pool",
            "pool: pool_pair",
            "liquidity_pool field",
        ),
        ("min_a: u128", "min_a: u64", "forward all u128"),
        (
            "min_a, min_b, deadline",
            "min_b, min_a, deadline",
            "declaration order",
        ),
        ("dir, dx, FEE_FACTOR", "dir, dx", "calldata words"),
        ("-> bytes", "-> u128", "bytes result"),
        ("997;", "1001;", "fee factor"),
        ("997;", "0;", "positive u64 constant"),
        ("1000;", "0;", "positive u64 constant"),
        (
            "deadline, LOCKED_SHARES",
            "deadline, deadline",
            "positive u64 constant",
        ),
        ("min_out: u128", "deadline: u128", "declaration order"),
        ("pool::state(pool)", "pool::state(pool);", "bytes result"),
        (
            "pool::initialize",
            "transfer_self(1); pool::initialize",
            "single liquidity",
        ),
        (
            "#[opcode(0)]",
            "ensures { false } #[opcode(0)]",
            "additional proof clauses",
        ),
        (
            "fn swap(min_out: u128, deadline: u128) {",
            "fn swap(min_out: u128, deadline: u128) requires { false } {",
            "additional proof clauses",
        ),
        (
            "#[opcode(0)]",
            "#[opcode(10)] pub fn extra() { transfer_self(1); } #[opcode(0)]",
            "only liquidity operations",
        ),
        (
            "storage {",
            "storage { more: liquidity_pool = \"/other\",",
            "only one liquidity pool",
        ),
    ] {
        let result = compile(&replace(from, to)).unwrap_err();
        assert!(
            result.message.contains(error),
            "replacing {from} with {to}: {result}"
        );
    }
    for source in [
        "alkane A { #[opcode(0)] pub fn f(x: u128) -> u128 { x } }",
        "alkane A { #[opcode(0)] pub fn f() -> u128 { 1 } }",
        "alkane A { storage { a: liquidity_pool = \"/a\", } #[opcode(0)] pub fn f() -> bytes { pool::state(a) } }",
    ] {
        assert!(compile(source).is_err(), "{source}");
    }
}
