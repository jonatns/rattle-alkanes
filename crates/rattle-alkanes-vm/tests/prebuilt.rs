//! Execute the repository's checked-in binaries directly and verify they match
//! the canonical compiler templates byte-for-byte.
mod common;

use std::path::{Path, PathBuf};

use common::*;
use rattle_alkanes_compiler::{compile, find_template, templates};
use rattle_alkanes_vm::AlkaneVm;

fn repo_path(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(rel)
}

fn load(path: &str) -> AlkaneVm {
    let artifact = repo_path(path);
    let bytes = std::fs::read(&artifact).unwrap();
    let vm = AlkaneVm::new(&bytes).unwrap();
    let expected: serde_json::Value =
        serde_json::from_slice(&std::fs::read(artifact.with_file_name("abi.json")).unwrap())
            .unwrap();
    let actual: serde_json::Value = serde_json::from_str(&vm.meta_json().unwrap()).unwrap();
    assert_eq!(actual, expected);
    vm
}

#[test]
fn token_mint_queries_and_last_issuance() {
    let mut vm = load("contracts/token/dist/token.wasm");
    const AMOUNT: u128 = 100_000_000_000;
    const CAP: u128 = AMOUNT * 21_000;

    let meta: serde_json::Value = serde_json::from_str(&vm.meta_json().unwrap()).unwrap();
    assert_eq!(meta["contract"], "Token");

    // Pre-initialization queries and mints revert cleanly.
    for op in [77u128, 101, 103] {
        revert(&mut vm, request(&[op], &[]), "not initialized");
    }
    // Generic unnamed token has no metadata/branding opcodes 99 or 100.
    for op in [99u128, 100] {
        revert(&mut vm, request(&[op], &[]), "unknown opcode");
    }

    success(&mut vm, request(&[0], &[]));
    revert(&mut vm, request(&[0], &[]), "already initialized");

    for _ in 0..2 {
        let r = success(&mut vm, request(&[77], &[]));
        assert_eq!(r.outgoing_alkanes, [transfer(ME, AMOUNT)]);
    }
    for (op, value) in [
        (101, 2 * AMOUNT),
        (102, 21_000),
        (103, 2),
        (104, AMOUNT),
        (105, CAP),
    ] {
        assert_eq!(
            success(&mut vm, request(&[op], &[])).return_data,
            value.to_le_bytes()
        );
    }

    vm.storage_mut()
        .insert("/supply".into(), (CAP - AMOUNT).to_le_bytes().to_vec());
    let last = success(&mut vm, request(&[77], &[]));
    assert_eq!(last.outgoing_alkanes, [transfer(ME, AMOUNT)]);
    assert_eq!(vm.storage()["/supply"], CAP.to_le_bytes());
    revert(&mut vm, request(&[77], &[]), "supply cap reached");
}

#[test]
fn amm_deadlines_liquidity_and_swaps() {
    let mut vm = load("contracts/amm/dist/amm.wasm");
    let deadline = u128::from(u64::MAX);
    let mut seed = request(
        &[0, deadline - 1],
        &[transfer(A, 1_000_000), transfer(B, 1_000_000)],
    );
    seed.height = u64::MAX;
    revert(&mut vm, seed.clone(), "expired");
    seed.inputs[1] = deadline;
    assert_eq!(
        success(&mut vm, seed).outgoing_alkanes,
        [transfer(ME, 999_000)]
    );
    let add = request(&[4, 50_000, 0], &[transfer(B, 60_000), transfer(A, 50_000)]);
    assert_eq!(
        success(&mut vm, add).outgoing_alkanes,
        [transfer(ME, 50_000), transfer(B, 10_000)]
    );
    let remove = request(&[5, 50_000, 50_000, 0], &[transfer(ME, 50_000)]);
    assert_eq!(
        success(&mut vm, remove).outgoing_alkanes,
        [transfer(A, 50_000), transfer(B, 50_000)]
    );
    let out = quote_wide(1_000_000, 1_000_000, 1234);
    assert_eq!(
        success(&mut vm, request(&[3, 0, 1234], &[])).return_data,
        out.to_le_bytes()
    );
    let incoming = [transfer(A, 1234)];
    revert(&mut vm, request(&[1, out, 879_999], &incoming), "expired");
    revert(
        &mut vm,
        request(&[1, out + 1, 880_000], &incoming),
        "slippage",
    );
    assert_eq!(
        success(&mut vm, request(&[1, out, 880_000], &incoming)).outgoing_alkanes,
        [transfer(B, out)]
    );
    let expected = pool_lp_bytes(1_001_234, 1_000_000 - out, 1_000_000);
    assert_eq!(success(&mut vm, request(&[2], &[])).return_data, expected);
    assert_eq!(vm.storage()["/pool"], expected);

    // Initialize also accepts omitted deadline on a fresh pool.
    let mut omitted = load("contracts/amm/dist/amm.wasm");
    assert_eq!(
        success(
            &mut omitted,
            request(&[0], &[transfer(A, 1_000_000), transfer(B, 1_000_000)])
        )
        .outgoing_alkanes,
        [transfer(ME, 999_000)]
    );
}

#[test]
fn token_template_matches_checked_in_dist() {
    let tmpl = find_template("token").expect("token template missing");
    assert_eq!(tmpl.title, "Capped Token");

    let compiled = compile(templates::TOKEN_TEMPLATE).unwrap();
    assert!(compiled.audit.passed, "{:?}", compiled.audit.checks);

    let dist_wasm = std::fs::read(repo_path("contracts/token/dist/token.wasm")).unwrap();
    assert_eq!(compiled.wasm, dist_wasm);

    let dist_abi: serde_json::Value =
        serde_json::from_slice(&std::fs::read(repo_path("contracts/token/dist/abi.json")).unwrap())
            .unwrap();
    let compiled_abi: serde_json::Value = serde_json::from_str(&compiled.abi_json).unwrap();
    assert_eq!(compiled_abi, dist_abi);
    assert_eq!(compiled_abi["contract"], "Token");

    let contract_src = std::fs::read_to_string(repo_path("contracts/token/src/main.rt")).unwrap();
    assert_eq!(compile(&contract_src).unwrap().wasm, dist_wasm);
}

#[test]
fn amm_template_matches_checked_in_dist() {
    let compiled = compile(templates::AMM_TEMPLATE).unwrap();
    assert!(compiled.audit.passed, "{:?}", compiled.audit.checks);

    let dist_wasm = std::fs::read(repo_path("contracts/amm/dist/amm.wasm")).unwrap();
    assert_eq!(compiled.wasm, dist_wasm);

    let dist_abi: serde_json::Value =
        serde_json::from_slice(&std::fs::read(repo_path("contracts/amm/dist/abi.json")).unwrap())
            .unwrap();
    let compiled_abi: serde_json::Value = serde_json::from_str(&compiled.abi_json).unwrap();
    assert_eq!(compiled_abi, dist_abi);
    assert_eq!(compiled_abi["contract"], "Amm");

    for method in compiled_abi["methods"].as_array().unwrap() {
        for param in method["params"].as_array().unwrap() {
            assert_eq!(param["type"], "u128", "param type must be u128: {method}");
        }
    }

    let contract_src = std::fs::read_to_string(repo_path("contracts/amm/src/main.rt")).unwrap();
    assert_eq!(compile(&contract_src).unwrap().wasm, dist_wasm);
}
