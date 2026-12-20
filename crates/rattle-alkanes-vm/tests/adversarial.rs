mod common;

use common::*;
use rattle_alkanes_compiler::{compile, templates};
use rattle_alkanes_vm::{AlkaneId, AlkaneVm, CallRequest};

fn vm(source: &str) -> AlkaneVm {
    let out = compile(source).unwrap();
    assert!(out.audit.passed, "{:?}", out.audit.checks);
    AlkaneVm::new(&out.wasm).unwrap()
}

const HIGH: u128 = 1 << 64;
const MAX: u128 = u64::MAX as u128;

#[test]
fn six_thousand_deterministic_mixed_operations_against_independent_model() {
    let mut pool = vm(templates::AMM_TEMPLATE);
    let mut reserves = [20_000_000, 40_000_000];
    let assets = [A, B];
    let seed = request(&[0], &[transfer(A, reserves[0]), transfer(B, reserves[1])]);
    success(&mut pool, seed.clone());
    let mut rng = 0xa1ca_5eed_7890_1234u64;
    let mut next = || {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        rng
    };
    let mut counts = [0; 10];
    for step in 0..6_000 {
        let action = next() as usize % counts.len();
        let dir = next() as usize % 2;
        let dx = 10 + u128::from(next() % 10_000);
        let out = quote(reserves[dir], reserves[1 - dir], dx);
        let incoming = [transfer(assets[dir], dx)];
        let old_k = reserves[0] * reserves[1];
        counts[action] += 1;
        match action {
            0..=2 => {
                let swap = success(&mut pool, request(&[1, out], &incoming));
                assert_eq!(swap.outgoing_alkanes, [transfer(assets[1 - dir], out)]);
                assert!(swap.return_data.is_empty());
                reserves[dir] += dx;
                reserves[1 - dir] -= out;
                assert!(reserves[0] * reserves[1] >= old_k);
                assert_eq!(swap.raw_storage_writes.len(), 1);
                assert_eq!(swap.raw_storage_writes, *pool.storage());
            }
            3 => {
                let result = success(&mut pool, request(&[3, dir as u128, dx, 0, 0], &[]));
                assert_eq!(result.return_data, out.to_le_bytes());
                assert!(result.raw_storage_writes.is_empty() && result.outgoing_alkanes.is_empty());
            }
            4 => revert(&mut pool, request(&[1, out + 1], &incoming), "slippage"),
            5 => revert(
                &mut pool,
                request(&[1, out], &[transfer(ME, dx)]),
                "invalid assets",
            ),
            6 => revert(
                &mut pool,
                request(&[1, out], &[transfer(assets[dir], dx | HIGH)]),
                "invalid amount",
            ),
            7 => revert(
                &mut pool,
                request(&[3, dir as u128, dx, HIGH], &[]),
                "invalid input",
            ),
            8 => revert(&mut pool, seed.clone(), "already initialized"),
            9 => {
                let state = success(&mut pool, request(&[2], &[]));
                assert_eq!(state.return_data, pool_bytes(reserves[0], reserves[1]));
                assert!(state.raw_storage_writes.is_empty() && state.outgoing_alkanes.is_empty());
            }
            _ => unreachable!(),
        }
        assert_eq!(pool.storage().len(), 1);
        assert_eq!(
            pool.storage()["/pool"],
            pool_bytes(reserves[0], reserves[1]),
            "step {step}"
        );
    }
    assert!(counts.into_iter().all(|n| n > 400));
}

#[test]
fn malformed_words_storage_and_context_boundaries() {
    let mut token = vm(templates::TOKEN_TEMPLATE);
    success(&mut token, request(&[0], &[]));
    revert(&mut token, request(&[0], &[]), "already initialized");
    for extra in [1, MAX, HIGH, 1 << 127, u128::MAX] {
        revert(&mut token, request(&[77, 0, extra], &[]), "invalid input");
    }
    for op in [77 | (1 << 32), 77 | HIGH, 77 | (1 << 127)] {
        revert(&mut token, request(&[op], &[]), "unknown opcode");
    }
    revert(&mut token, request(&[], &[]), "invalid input");
    revert(
        &mut token,
        request(&[77], &vec![transfer(A, 1); 17]),
        "invalid assets",
    );
    let mut padded = vec![0; 250]; // 6 header words + 250 input words = 4096 bytes.
    padded[0] = 77;
    success(&mut token, request(&padded, &[]));
    padded.push(0);
    revert(&mut token, request(&padded, &[]), "invalid input");
    for data in [
        vec![0; 15],
        vec![0; 17],
        HIGH.to_le_bytes().to_vec(),
        u128::MAX.to_le_bytes().to_vec(),
    ] {
        token.storage_mut().insert("/supply".into(), data);
        revert(&mut token, request(&[77], &[]), "invalid storage");
    }
    let mut counter = vm(templates::COUNTER_TEMPLATE);
    success(&mut counter, request(&[0], &[]));
    for delta in [0, MAX] {
        revert(
            &mut counter,
            request(&[1, delta], &[]),
            "counter cap exceeded",
        );
    }
    for delta in [HIGH, HIGH + 1, u128::MAX] {
        revert(&mut counter, request(&[1, delta], &[]), "invalid input");
    }
    success(&mut counter, request(&[1, 1_000_000_000], &[]));
    revert(&mut counter, request(&[1, 1], &[]), "counter cap exceeded");
    success(&mut counter, request(&[2, 1_000_000_000], &[]));
    revert(&mut counter, request(&[2, 1], &[]), "underflow");
}

#[test]
fn rejects_invalid_assets_self_trades_dust_and_corrupt_reserves() {
    let mut pool = vm(templates::AMM_TEMPLATE);
    let seed = |id, amount| request(&[0], &[transfer(A, 99_999_999), transfer(id, amount)]);
    for block in [0, 1, 3, 5, 31, 33, (1 << 32) + 2, HIGH + 4, u128::MAX] {
        revert(
            &mut pool,
            seed(AlkaneId { block, tx: 42 }, 2),
            "invalid assets",
        );
    }
    for id in [ME, A] {
        revert(&mut pool, seed(id, 2), "invalid assets");
    }
    for amount in [0, 100_000_001, MAX, HIGH + 1, u128::MAX] {
        revert(&mut pool, seed(B, amount), "invalid amount");
    }
    success(&mut pool, seed(B, 1));
    let dust = success(&mut pool, request(&[3, 0, 1], &[]));
    assert_eq!(dust.return_data, [0; 16]);
    revert(&mut pool, request(&[1, 1], &[transfer(A, 1)]), "slippage");
    revert(
        &mut pool,
        request(&[1, 0], &[transfer(A, 1)]),
        "invalid amount",
    );
    revert(
        &mut pool,
        request(&[1, 1], &[transfer(A, 2)]),
        "invalid amount",
    );
    revert(&mut pool, request(&[3, 2, 1], &[]), "invalid input");
    for id in [ME, AlkaneId { block: 2, tx: 103 }] {
        revert(
            &mut pool,
            request(&[1, 1], &[transfer(id, 1)]),
            "invalid assets",
        );
    }
    for amount in [0, MAX, HIGH + 1, u128::MAX] {
        revert(
            &mut pool,
            request(&[1, 1], &[transfer(B, amount)]),
            "invalid amount",
        );
    }
    for bad in [
        pool_bytes(1, HIGH + 1),
        pool_bytes(0, 1),
        pool_bytes(MAX, 1),
    ] {
        pool.storage_mut().insert("/pool".into(), bad);
        revert(&mut pool, request(&[3, 0, 1], &[]), "invalid amount");
    }
    pool.storage_mut().insert("/pool".into(), vec![0; 95]);
    revert(&mut pool, request(&[2], &[]), "invalid pool");
}

#[test]
fn checked_arithmetic_and_mid_call_reverts_discard_all_effects() {
    let mut contract = vm(r#"alkane Atomic {
        storage { count: u64 = "/count", other: u64 = "/other", }
        #[opcode(0)] pub fn run(x: u64, mode: u64) -> u64 {
            storage::set(count, x);
            transfer_self(x);
            storage::set(other, 42);
            transfer_self(42);
            if mode == 0 { x }
            else if mode == 1 { require!(false, "late revert"); x }
            else if mode == 2 { x + 1 }
            else if mode == 3 { x * 2 }
            else if mode == 4 { x - 1 }
            else { 10 / x }
        }
    }"#);
    let first = success(&mut contract, request(&[0, 7, 0], &[]));
    assert_eq!(first.outgoing_alkanes, [transfer(ME, 7), transfer(ME, 42)]);
    assert_eq!(first.raw_storage_writes.len(), 2);
    for (x, mode, error) in [
        (42, 1, "late revert"),
        (MAX, 2, "arithmetic overflow"),
        (MAX, 3, "arithmetic overflow"),
        (0, 4, "arithmetic underflow"),
        (0, 5, "division by zero"),
    ] {
        revert(&mut contract, request(&[0, x, mode], &[]), error);
        assert_eq!(contract.storage()["/count"], 7u128.to_le_bytes());
    }
    let last = success(&mut contract, request(&[0, MAX, 0], &[]));
    assert_eq!(last.return_data, MAX.to_le_bytes());
    assert_eq!(last.outgoing_alkanes, [transfer(ME, MAX), transfer(ME, 42)]);
}

#[test]
fn height_roundtrips_zero_high_bits_and_all_branches() {
    let mut clock = vm(r#"alkane Clock {
        #[opcode(0)] pub fn read() -> u64 {
            if block_height() == 0 { 17 }
            else if block_height() < 10 { 23 }
            else if block_height() == 10 { 31 }
            else { block_height() }
        }
    }"#);
    for (height, expected) in [(0, 17u128), (1, 23), (10, 31), (11, 11), (u64::MAX, MAX)] {
        let r = success(
            &mut clock,
            CallRequest {
                height,
                ..request(&[0], &[])
            },
        );
        assert_eq!(r.return_data, expected.to_le_bytes());
    }
}

#[test]
fn maximum_transfers_and_many_dirty_fields_do_not_clobber_static_data() {
    let fields = (0..48)
        .map(|i| format!("v{i}: u64 = \"/value{i}\","))
        .collect::<String>();
    let writes = (0..48)
        .map(|i| format!("storage::set(v{i}, {i});"))
        .collect::<String>();
    let mut large = vm(&format!(
        r#"alkane Large {{
        storage {{ {fields} }}
        #[opcode(0)] pub fn run(extra: u64) -> u64 {{
            {writes}
            {}
            if extra > 0 {{ transfer_self(9); }}
            block_height()
        }}
    }}"#,
        "transfer_self(1);".repeat(8)
    ));
    revert(&mut large, request(&[0, 1], &[]), "too many transfers");
    let r = success(&mut large, request(&[0, 0], &[]));
    assert_eq!(r.outgoing_alkanes, vec![transfer(ME, 1); 8]);
    assert_eq!(r.return_data, 880_000u128.to_le_bytes());
    assert_eq!(r.raw_storage_writes.len(), 48);
    for i in 0u128..48 {
        assert_eq!(large.storage()[&format!("/value{i}")], i.to_le_bytes());
    }
}

#[test]
fn early_return_exits_the_enclosing_handler_and_its_pure_helper() {
    let mut contract = vm(r#"alkane Early {
        storage { v: u64 = "/v", }
        fn choose(x: u64) -> u64 {
            if x == 0 { return 17; } else if x == 1 { return 42; }
            8 / x
        }
        #[opcode(0)] pub fn run(x: u64) -> u64 {
            if x == 0 { storage::set(v, 1); return choose(x); }
            else if x == 1 { storage::set(v, 2); return choose(x); }
            storage::set(v, 3);
            choose(x)
        }
    }"#);
    for (x, value) in [(0, 17u128), (1, 42), (2, 4)] {
        let result = success(&mut contract, request(&[0, x], &[]));
        assert_eq!(result.return_data, value.to_le_bytes());
        assert_eq!(contract.storage()["/v"], (x + 1).to_le_bytes());
    }
}
