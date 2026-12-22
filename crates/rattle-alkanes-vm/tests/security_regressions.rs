//! Regression tests for every P0/P1/P2 finding in `docs/SECURITY_REVIEW.md`.

use std::path::Path;

use rattle_alkanes_compiler::{all_templates, compile, format_source};
use rattle_alkanes_vm::{AlkaneId, AlkaneTransfer, AlkaneVm, CallRequest, decode_u128_le};

#[test]
fn p0_1_templates_and_reference_contracts_permit_512_page_indexer_growth() {
    for tmpl in all_templates() {
        let out = compile(tmpl.source).unwrap();
        assert!(
            out.audit.passed,
            "audit failed for {}: {:?}",
            tmpl.id, out.audit
        );
        let vm = AlkaneVm::new(&out.wasm).unwrap();
        assert_eq!(
            vm.check_indexer_memory_growth(512).unwrap(),
            512,
            "template {} failed 512-page host growth",
            tmpl.id
        );
    }

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for rel in [
        "contracts/token/dist/token.wasm",
        "contracts/amm/dist/amm.wasm",
    ] {
        let bytes = std::fs::read(root.join(rel)).unwrap();
        let vm = AlkaneVm::new(&bytes).unwrap();
        assert_eq!(
            vm.check_indexer_memory_growth(512).unwrap(),
            512,
            "prebuilt {rel} failed 512-page host growth"
        );
    }
}

#[test]
fn p0_2_pure_helper_overflow_reverts_atomically_and_emits_call_requires() {
    let src = r#"
    #![total]
    alkane HelperGuard {
        storage { v: u64 = "/v", }
        fn inc(x: u64) -> u64
            requires { x < 18446744073709551615 }
            ensures { result > x }
        {
            x + 1
        }
        #[opcode(0)]
        pub fn run(x: u64) -> u64
            ensures { result > x }
        {
            storage::set(v, 99);
            inc(x)
        }
    }
    "#;
    let out = compile(src).unwrap();
    // Must emit call-site precondition check for `inc`.
    assert!(
        out.smt2.contains("CLAIM: run.call_requires.1"),
        "missing call_requires claim:\n{}",
        out.smt2
    );

    // At u64::MAX, the pure helper MUST revert cleanly with zero storage writes!
    let mut vm = AlkaneVm::new(&out.wasm).unwrap();
    let res = vm
        .execute(CallRequest {
            inputs: vec![0, u64::MAX as u128],
            ..Default::default()
        })
        .unwrap();
    assert!(res.aborted, "expected overflow abort, got {res:?}");
    assert_eq!(res.error_message.as_deref(), Some("arithmetic overflow"));
    assert!(res.storage_writes.is_empty());
    assert!(vm.storage().is_empty());
}

#[test]
fn p0_4_pool_swap_cannot_credit_same_incoming_deposit_twice() {
    let src = r#"
    #![total]
    alkane DoubleSwap {
        storage { pool: pool_pair = "/pool", }
        const MAX_RESERVE: u64 = 100000000;
        fn q(x: u64, y: u64, dx: u64) -> u64 {
            (997 * dx * y) / (1000 * x + 997 * dx)
        }
        #[opcode(0)]
        #[incoming(2)]
        pub fn seed() {
            pool::seed(pool, MAX_RESERVE);
        }
        #[opcode(1)]
        #[incoming(1)]
        pub fn double_swap(min_out: u64) {
            pool::swap_with(pool, min_out, MAX_RESERVE, q);
            pool::swap_with(pool, min_out, MAX_RESERVE, q);
        }
    }
    "#;
    let out = compile(src).unwrap();
    let mut vm = AlkaneVm::new(&out.wasm).unwrap();
    let a = AlkaneId { block: 2, tx: 1 };
    let b = AlkaneId { block: 2, tx: 2 };
    let seed = vm
        .execute(CallRequest {
            inputs: vec![0],
            incoming_alkanes: vec![
                AlkaneTransfer {
                    id: a,
                    value: 20_000_000,
                },
                AlkaneTransfer {
                    id: b,
                    value: 40_000_000,
                },
            ],
            ..Default::default()
        })
        .unwrap();
    assert!(seed.ok);

    let before = vm.storage().clone();
    let res = vm
        .execute(CallRequest {
            inputs: vec![1, 1],
            incoming_alkanes: vec![AlkaneTransfer {
                id: a,
                value: 1_000_000,
            }],
            ..Default::default()
        })
        .unwrap();
    assert!(res.aborted, "double swap must abort");
    assert_eq!(res.error_message.as_deref(), Some("invalid assets"));
    assert!(res.outgoing_alkanes.is_empty());
    assert_eq!(vm.storage(), &before);
}

#[test]
fn p1_6_opcode_requires_is_enforced_at_runtime() {
    let src = r#"
    #![total]
    alkane Precond {
        storage { x: u64 = "/x", }
        #[opcode(0)]
        pub fn run(n: u64) -> u64
            requires { n > 5 }
        {
            n
        }
    }
    "#;
    let out = compile(src).unwrap();
    let mut vm = AlkaneVm::new(&out.wasm).unwrap();
    let bad = vm
        .execute(CallRequest {
            inputs: vec![0, 3],
            ..Default::default()
        })
        .unwrap();
    assert!(bad.aborted);
    assert_eq!(bad.error_message.as_deref(), Some("precondition failed"));

    let ok = vm
        .execute(CallRequest {
            inputs: vec![0, 10],
            ..Default::default()
        })
        .unwrap();
    assert!(ok.ok);
    assert_eq!(decode_u128_le(&ok.return_data), Some(10));
}

#[test]
fn p1_7_formatter_preserves_right_hand_precedence_and_semantics() {
    let src = r#"#![total]

alkane PrecTest {
    storage { x: u64 = "/x", }

    #[opcode(0)]
    pub fn calc() -> u64 {
        2 * (3 / 2)
    }
}
"#;
    let formatted = format_source(src).unwrap();
    assert!(
        formatted.contains("2 * (3 / 2)"),
        "formatter dropped parens:\n{formatted}"
    );
    let out = compile(&formatted).unwrap();
    let mut vm = AlkaneVm::new(&out.wasm).unwrap();
    let res = vm
        .execute(CallRequest {
            inputs: vec![0],
            ..Default::default()
        })
        .unwrap();
    assert_eq!(decode_u128_le(&res.return_data), Some(2));
}

#[test]
fn p1_11_rejects_cycles_void_params_and_deep_nesting() {
    let cyclic = r#"
    alkane Cyc {
        fn a(x: u64) -> u64 { b(x) }
        fn b(x: u64) -> u64 { a(x) }
        #[opcode(0)]
        pub fn run(x: u64) -> u64 { a(x) }
    }
    "#;
    assert!(compile(cyclic).unwrap_err().message.contains("cyclic"));

    let unit_param = r#"
    alkane UnitParam {
        fn bad(u: ()) -> u64 { 1 }
        #[opcode(0)]
        pub fn run() -> u64 { 1 }
    }
    "#;
    assert!(compile(unit_param).is_err());

    let deep = format!(
        "alkane Deep {{ #[opcode(0)] pub fn run() -> u64 {{ {}1{} }} }}",
        "(".repeat(100),
        ")".repeat(100)
    );
    assert!(compile(&deep).unwrap_err().message.contains("depth"));
}

#[test]
fn p2_15_generated_client_ts_has_valid_commas_and_word_guards() {
    for tmpl in all_templates() {
        let out = compile(tmpl.source).unwrap();
        if tmpl.id == "counter" {
            assert!(out.client_ts.contains("export function toU64Word"));
        } else {
            assert!(
                out.client_ts.contains("export function toU64Word")
                    || out.client_ts.contains("export function toU128Word"),
                "missing word range guard in {}:\n{}",
                tmpl.id,
                out.client_ts
            );
        }
        assert!(
            !out.client_ts.contains(": void {}\n  "),
            "missing trailing comma after void decoder in {}:\n{}",
            tmpl.id,
            out.client_ts
        );
    }
}
