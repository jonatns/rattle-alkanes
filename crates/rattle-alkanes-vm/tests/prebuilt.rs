//! Execute the repository's checked-in binaries directly, independent of codegen.
mod common;

use std::path::Path;

use common::*;
use rattle_alkanes_vm::AlkaneVm;

fn load(path: &str) -> AlkaneVm {
    let artifact = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path);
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
fn rt21_metadata_mint_and_last_issuance() {
    let mut vm = load("dist/rt21.wasm");
    const AMOUNT: u128 = 100_000_000_000;
    const CAP: u128 = AMOUNT * 21_000;
    revert(&mut vm, request(&[77], &[]), "missing supply");
    success(&mut vm, request(&[0], &[]));
    revert(&mut vm, request(&[0], &[]), "already initialized");
    for (op, text) in [(99, "Rattle 21"), (100, "RT21")] {
        assert_eq!(
            success(&mut vm, request(&[op], &[])).return_data,
            text.as_bytes()
        );
    }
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
    revert(&mut vm, request(&[77], &[]), "cap reached");
}

#[test]
fn amm_v1_quotes_swaps_and_storage_match_the_oracle() {
    let mut vm = load("amm/dist/amm.wasm");
    let (mut x, mut y) = (1_000_000, 2_000_000);
    let seed = request(&[0], &[transfer(A, x), transfer(B, y)]);
    success(&mut vm, seed.clone());
    revert(&mut vm, seed, "already initialized");
    for (dir, dx) in [(0, 10_000), (1, 9000)] {
        let (src, dst, out) = if dir == 0 {
            (A, B, quote(x, y, dx))
        } else {
            (B, A, quote(y, x, dx))
        };
        assert_eq!(
            success(&mut vm, request(&[3, dir, dx], &[])).return_data,
            out.to_le_bytes()
        );
        revert(
            &mut vm,
            request(&[1, out + 1], &[transfer(src, dx)]),
            "slippage",
        );
        let r = success(&mut vm, request(&[1, out], &[transfer(src, dx)]));
        assert_eq!(r.outgoing_alkanes, [transfer(dst, out)]);
        if dir == 0 {
            x += dx;
            y -= out;
        } else {
            x -= out;
            y += dx;
        }
        let state = success(&mut vm, request(&[2], &[]));
        assert_eq!(state.return_data, pool_bytes(x, y));
        assert_eq!(vm.storage()["/pool"], state.return_data);
    }
}

#[test]
fn amm_v2_deadlines_liquidity_and_swaps() {
    let mut vm = load("amm-v2/dist/amm_v2.wasm");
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
    let out = quote(1_000_000, 1_000_000, 1234);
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
    let mut expected = pool_bytes(1_001_234, 1_000_000 - out);
    expected.extend_from_slice(&1_000_000u128.to_le_bytes());
    assert_eq!(success(&mut vm, request(&[2], &[])).return_data, expected);
    assert_eq!(vm.storage()["/pool"], expected);
}
