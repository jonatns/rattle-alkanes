mod common;

use common::*;
use rattle_alkanes_compiler::{compile, templates};
use rattle_alkanes_vm::{AlkaneId, AlkaneVm, CallRequest};

const BOUNDED_POOL_SOURCE: &str =
    include_str!("../../rattle-alkanes-compiler/tests/fixtures/bounded_pool.rt");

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
    let mut reserves = [(1u128 << 72) + 20_000_000, (1u128 << 73) + 40_000_000];
    let mut supply = isqrt_prod(reserves[0], reserves[1]);
    let assets = [A, B];
    let height = CallRequest::default().height;
    let deadline = u128::from(height);
    let expired = u128::from(height - 1);

    let init = request(&[0], &[transfer(A, reserves[0]), transfer(B, reserves[1])]);
    assert_eq!(
        success(&mut pool, init.clone()).outgoing_alkanes,
        [transfer(ME, supply - MIN_LIQUIDITY)]
    );

    let mut rng = 0xa1ca_5eed_7890_1234u64;
    let mut next = || {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        rng
    };
    let mut counts = [0; 12];

    for step in 0..6_000 {
        let action = next() as usize % counts.len();
        let dir = next() as usize % 2;
        let mut next_u128 = || (u128::from(next()) << 64) | u128::from(next());
        let dx_floor = (reserves[dir] / 1_000_000).max(10);
        let dx_span = (reserves[dir] / 64).max(1);
        let dx = dx_floor + (next_u128() % dx_span);
        let out = quote_wide(reserves[dir], reserves[1 - dir], dx);
        let incoming = [transfer(assets[dir], dx)];
        let old_k = mul_u128_wide(reserves[0], reserves[1]);
        counts[action] += 1;

        match action {
            0..=1 => {
                assert!(out > 0, "step {step}");
                let swap = success(&mut pool, request(&[1, out, deadline], &incoming));
                assert_eq!(swap.outgoing_alkanes, [transfer(assets[1 - dir], out)]);
                assert!(swap.return_data.is_empty());
                reserves[dir] += dx;
                reserves[1 - dir] -= out;
                assert!(mul_u128_wide(reserves[0], reserves[1]) >= old_k);
                assert_eq!(swap.raw_storage_writes.len(), 1);
                assert_eq!(swap.raw_storage_writes, *pool.storage());
            }
            2 => {
                let add_x =
                    (reserves[0] / 10_000).max(10) + (next_u128() % (reserves[0] / 128).max(1));
                let add_y =
                    (reserves[1] / 10_000).max(10) + (next_u128() % (reserves[1] / 128).max(1));
                let shares = mul_div_floor_sat(add_x, supply, reserves[0]).min(mul_div_floor_sat(
                    add_y,
                    supply,
                    reserves[1],
                ));
                let used_x = mul_div_ceil_sat(shares, reserves[0], supply);
                let used_y = mul_div_ceil_sat(shares, reserves[1], supply);
                assert!(shares > 0 && used_x <= add_x && used_y <= add_y);
                let pair = if dir == 0 {
                    [transfer(A, add_x), transfer(B, add_y)]
                } else {
                    [transfer(B, add_y), transfer(A, add_x)]
                };
                let mut expected_out = vec![transfer(ME, shares)];
                if add_x > used_x {
                    expected_out.push(transfer(A, add_x - used_x));
                }
                if add_y > used_y {
                    expected_out.push(transfer(B, add_y - used_y));
                }
                let old_x = reserves[0];
                let old_y = reserves[1];
                let old_s = supply;
                let res = success(&mut pool, request(&[4, shares, deadline], &pair));
                assert_eq!(res.outgoing_alkanes, expected_out);
                reserves[0] += used_x;
                reserves[1] += used_y;
                supply += shares;
                assert!(mul_u128_wide(reserves[0], old_s) >= mul_u128_wide(old_x, supply));
                assert!(mul_u128_wide(reserves[1], old_s) >= mul_u128_wide(old_y, supply));
            }
            3 => {
                let burn = 1 + (next_u128() % ((supply - MIN_LIQUIDITY) / 128).max(1));
                let out_a = mul_div_floor_sat(burn, reserves[0], supply);
                let out_b = mul_div_floor_sat(burn, reserves[1], supply);
                assert!(out_a > 0 && out_b > 0);
                let old_x = reserves[0];
                let old_y = reserves[1];
                let old_s = supply;
                let res = success(
                    &mut pool,
                    request(&[5, out_a, out_b, deadline], &[transfer(ME, burn)]),
                );
                assert_eq!(
                    res.outgoing_alkanes,
                    [transfer(A, out_a), transfer(B, out_b)]
                );
                reserves[0] -= out_a;
                reserves[1] -= out_b;
                supply -= burn;
                assert!(mul_u128_wide(reserves[0], old_s) >= mul_u128_wide(old_x, supply));
                assert!(mul_u128_wide(reserves[1], old_s) >= mul_u128_wide(old_y, supply));
            }
            4 => {
                let result = success(&mut pool, request(&[3, dir as u128, dx, 0, 0], &[]));
                assert_eq!(result.return_data, out.to_le_bytes());
                assert!(result.raw_storage_writes.is_empty() && result.outgoing_alkanes.is_empty());
            }
            5 => match step % 3 {
                0 => revert(
                    &mut pool,
                    request(&[1, out + 1, deadline], &incoming),
                    "slippage",
                ),
                1 => {
                    let add_x = (reserves[0] / 10_000).max(10);
                    let add_y = (reserves[1] / 10_000).max(10);
                    let shares = mul_div_floor_sat(add_x, supply, reserves[0])
                        .min(mul_div_floor_sat(add_y, supply, reserves[1]));
                    revert(
                        &mut pool,
                        request(
                            &[4, shares + 1, deadline],
                            &[transfer(A, add_x), transfer(B, add_y)],
                        ),
                        "slippage",
                    );
                }
                _ => {
                    let burn = (supply - MIN_LIQUIDITY) / 1000;
                    let out_a = mul_div_floor_sat(burn, reserves[0], supply);
                    let out_b = mul_div_floor_sat(burn, reserves[1], supply);
                    revert(
                        &mut pool,
                        request(&[5, out_a + 1, out_b, deadline], &[transfer(ME, burn)]),
                        "slippage",
                    );
                }
            },
            6 => match step % 3 {
                0 => revert(&mut pool, request(&[1, out, expired], &incoming), "expired"),
                1 => revert(
                    &mut pool,
                    request(
                        &[4, 1, expired],
                        &[transfer(A, 10_000), transfer(B, 10_000)],
                    ),
                    "expired",
                ),
                _ => revert(
                    &mut pool,
                    request(&[5, 1, 1, expired], &[transfer(ME, 10_000)]),
                    "expired",
                ),
            },
            7 => match step % 3 {
                0 => revert(
                    &mut pool,
                    request(&[1, out, deadline], &[transfer(ME, dx)]),
                    "invalid assets",
                ),
                1 => revert(
                    &mut pool,
                    request(
                        &[4, 1, deadline],
                        &[transfer(A, 10_000), transfer(A, 10_000)],
                    ),
                    "invalid assets",
                ),
                _ => revert(
                    &mut pool,
                    request(&[5, 1, 1, deadline], &[transfer(A, 10_000)]),
                    "invalid assets",
                ),
            },
            8 => revert(
                &mut pool,
                request(&[1, out, deadline], &[transfer(assets[dir], MAX_U112 + 1)]),
                "invalid amount",
            ),
            9 => {
                if dir == 0 {
                    revert(
                        &mut pool,
                        request(&[3, dir as u128, dx, HIGH], &[]),
                        "invalid input",
                    );
                } else {
                    revert(&mut pool, request(&[1, out], &incoming), "invalid input");
                }
            }
            10 => revert(&mut pool, init.clone(), "already initialized"),
            11 => {
                let state = success(&mut pool, request(&[2], &[]));
                assert_eq!(
                    state.return_data,
                    pool_lp_bytes(reserves[0], reserves[1], supply)
                );
                assert!(state.raw_storage_writes.is_empty() && state.outgoing_alkanes.is_empty());
            }
            _ => unreachable!(),
        }

        assert_eq!(pool.storage().len(), 1);
        assert_eq!(
            pool.storage()["/pool"],
            pool_lp_bytes(reserves[0], reserves[1], supply),
            "step {step}"
        );
    }
    assert!(counts.into_iter().all(|n| n > 300));
}

#[test]
fn rejects_invalid_assets_deadlines_u112_bounds_and_corrupt_state_on_amm() {
    let mut pool = vm(templates::AMM_TEMPLATE);
    let seed = |id, amount| request(&[0], &[transfer(A, 10_000), transfer(id, amount)]);

    // Namespace and self/duplicate asset rejection.
    for block in [0, 1, 3, 5, 31, 33, (1 << 32) + 2, HIGH + 4, u128::MAX] {
        revert(
            &mut pool,
            seed(AlkaneId { block, tx: 42 }, 10_000),
            "invalid assets",
        );
    }
    for id in [ME, A] {
        revert(&mut pool, seed(id, 10_000), "invalid assets");
    }

    // Lock threshold: first LP mint succeeds strictly above MIN_LIQUIDITY^2.
    let threshold = (MIN_LIQUIDITY + 1) * (MIN_LIQUIDITY + 1);
    for (x, y) in [
        (0, 10_000),
        (10_000, 0),
        (MIN_LIQUIDITY, MIN_LIQUIDITY),
        (1, threshold - 1),
        (threshold - 1, 1),
        (MAX_U112 + 1, 10_000),
        (10_000, u128::MAX),
    ] {
        revert(
            &mut pool,
            request(&[0], &[transfer(A, x), transfer(B, y)]),
            "invalid amount",
        );
    }

    // Alternate valid namespaces (4 and 32) with full u128 tx IDs succeed.
    let mut alt = vm(templates::AMM_TEMPLATE);
    let ns4 = AlkaneId {
        block: 4,
        tx: u128::MAX,
    };
    let ns32 = AlkaneId {
        block: 32,
        tx: u128::MAX,
    };
    assert_eq!(
        success(
            &mut alt,
            request(&[0], &[transfer(ns4, 10_000), transfer(ns32, 10_000)])
        )
        .outgoing_alkanes,
        [transfer(ME, 9_000)]
    );

    // Minimal seed (1001, 1001) mints 1 share; cannot burn locked 1000 shares.
    assert_eq!(
        success(
            &mut pool,
            request(&[0], &[transfer(A, 1_001), transfer(B, 1_001)])
        )
        .outgoing_alkanes,
        [transfer(ME, 1)]
    );
    revert(
        &mut pool,
        request(&[5, 0, 0, 0], &[transfer(ME, 2)]),
        "invalid amount",
    );
    assert_eq!(
        success(&mut pool, request(&[5, 1, 1, 0], &[transfer(ME, 1)])).outgoing_alkanes,
        [transfer(A, 1), transfer(B, 1)]
    );
    revert(
        &mut pool,
        request(&[5, 0, 0, 0], &[transfer(ME, 1)]),
        "invalid amount",
    );

    // Full u112 capacity, max burn, overflow guard, and extreme skew swaps.
    let mut full = vm(templates::AMM_TEMPLATE);
    assert_eq!(
        success(
            &mut full,
            request(&[0], &[transfer(A, MAX_U112), transfer(B, MAX_U112)])
        )
        .outgoing_alkanes,
        [transfer(ME, MAX_U112 - MIN_LIQUIDITY)]
    );
    revert(
        &mut full,
        request(&[4, 0, 0], &[transfer(A, 1), transfer(B, 1)]),
        "invalid amount",
    );
    assert_eq!(
        success(
            &mut full,
            request(
                &[5, MIN_LIQUIDITY, MIN_LIQUIDITY, 0],
                &[transfer(ME, MAX_U112 - MIN_LIQUIDITY)],
            )
        )
        .outgoing_alkanes,
        [
            transfer(A, MAX_U112 - MIN_LIQUIDITY),
            transfer(B, MAX_U112 - MIN_LIQUIDITY),
        ]
    );

    // Non-binding quotient exceeds u128 while binding side mints 1 share and refunds excess A.
    let mut wide_add = vm(templates::AMM_TEMPLATE);
    let scale = 1u128 << 50;
    wide_add
        .storage_mut()
        .insert("/pool".into(), pool_lp_bytes(1, scale * scale, scale));
    assert_eq!(
        success(
            &mut wide_add,
            request(&[4, 1, 0], &[transfer(B, scale), transfer(A, u128::MAX)])
        )
        .outgoing_alkanes,
        [transfer(ME, 1), transfer(A, u128::MAX - 1)]
    );

    // Rounding costs up refunds both A and B in a single reply.
    let mut refund_both = vm(templates::AMM_TEMPLATE);
    refund_both
        .storage_mut()
        .insert("/pool".into(), pool_lp_bytes(5_000, 5_000, 2_000));
    assert_eq!(
        success(
            &mut refund_both,
            request(&[4, 1, 0], &[transfer(B, 4), transfer(A, 4)])
        )
        .outgoing_alkanes,
        [transfer(ME, 1), transfer(A, 1), transfer(B, 1)]
    );
    assert_eq!(
        refund_both.storage()["/pool"],
        pool_lp_bytes(5_003, 5_003, 2_001)
    );

    // Extreme skew (1, MAX_U112) quote and swap up to exact u112 cap.
    let mut skew = vm(templates::AMM_TEMPLATE);
    let supply_skew = (1u128 << 56) - 1;
    skew.storage_mut()
        .insert("/pool".into(), pool_lp_bytes(1, MAX_U112, supply_skew));
    let dx = MAX_U112 - 1;
    let q = quote_wide(1, MAX_U112, dx);
    assert_eq!(
        success(&mut skew, request(&[3, 0, dx], &[])).return_data,
        q.to_le_bytes()
    );
    revert(&mut skew, request(&[3, 0, MAX_U112], &[]), "invalid amount");
    revert(
        &mut skew,
        request(&[1, q + 1, 0], &[transfer(A, dx)]),
        "slippage",
    );
    revert(
        &mut skew,
        request(&[1, 0, 0], &[transfer(A, 1)]),
        "invalid amount",
    );
    assert_eq!(
        success(&mut skew, request(&[1, q, 0], &[transfer(A, dx)])).outgoing_alkanes,
        [transfer(B, q)]
    );

    // Dust quote returns 0; dust swap reverts slippage.
    let mut dust = vm(templates::AMM_TEMPLATE);
    dust.storage_mut()
        .insert("/pool".into(), pool_lp_bytes(10_000, 10_000, 10_000));
    assert_eq!(
        success(&mut dust, request(&[3, 0, 1], &[])).return_data,
        [0; 16]
    );
    revert(
        &mut dust,
        request(&[1, 1, 0], &[transfer(A, 1)]),
        "slippage",
    );
    revert(&mut dust, request(&[3, 2, 1], &[]), "invalid input");

    // Deadlines at u64::MAX and > u64::MAX, plus missing deadlines on mutations.
    let mut dl = vm(templates::AMM_TEMPLATE);
    revert(
        &mut dl,
        request_at(
            u64::MAX,
            &[0, u128::from(u64::MAX) - 1],
            &[transfer(A, 10_000), transfer(B, 10_000)],
        ),
        "expired",
    );
    assert_eq!(
        success(
            &mut dl,
            request_at(
                u64::MAX,
                &[0, HIGH],
                &[transfer(A, 10_000), transfer(B, 10_000)],
            )
        )
        .outgoing_alkanes,
        [transfer(ME, 9_000)]
    );
    revert(
        &mut dl,
        request(&[1, 1], &[transfer(A, 100)]),
        "invalid input",
    );
    revert(
        &mut dl,
        request(&[4, 1], &[transfer(A, 100), transfer(B, 100)]),
        "invalid input",
    );
    revert(
        &mut dl,
        request(&[5, 1, 1], &[transfer(ME, 100)]),
        "invalid input",
    );
    for op in [6u128, 2 | (1 << 32), 2 | HIGH, u128::MAX] {
        revert(&mut dl, request(&[op], &[]), "unknown opcode");
    }

    // Corrupt storage detection.
    for bad in [
        pool_lp_bytes(0, 10_000, 10_000),
        pool_lp_bytes(10_000, 0, 10_000),
        pool_lp_bytes(MAX_U112 + 1, 10_000, 10_000),
        pool_lp_bytes(10_000, u128::MAX, 10_000),
    ] {
        dl.storage_mut().insert("/pool".into(), bad);
        revert(&mut dl, request(&[2], &[]), "invalid amount");
    }
    for bad in [
        pool_lp_bytes(10_000, 10_000, 0),
        pool_lp_bytes(10_000, 10_000, MIN_LIQUIDITY - 1),
        pool_lp_bytes(10_000, 10_000, MAX_U112 + 1),
        pool_lp_bytes(10_000, 10_000, u128::MAX),
        vec![0; 95],
        vec![0; 96],
        vec![0; 111],
        vec![0; 113],
    ] {
        dl.storage_mut().insert("/pool".into(), bad);
        revert(&mut dl, request(&[2], &[]), "invalid pool");
    }
}

#[test]
fn six_thousand_deterministic_mixed_operations_on_bounded_pool_pair() {
    let mut pool = vm(BOUNDED_POOL_SOURCE);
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
fn rejects_invalid_assets_self_trades_dust_and_corrupt_reserves_on_bounded_pool_pair() {
    let mut pool = vm(BOUNDED_POOL_SOURCE);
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

#[test]
fn liquidity_operations_follow_source_arguments_storage_and_opcodes() {
    // Use different names and opcodes, halve the effective input and
    // raise the lock. A precompiled template cannot pass this test.
    let source = templates::AMM_TEMPLATE
        .replace("alkane Amm", "alkane Exchange")
        .replace("pool: liquidity_pool", "vault: liquidity_pool")
        .replace("(pool", "(vault")
        .replace("\"/pool\"", "\"/reserves\"")
        .replace("fn swap(", "fn exchange(")
        .replace("fn initialize(", "fn open(")
        .replace("opcode(0)", "opcode(42)")
        .replace("opcode(1)", "opcode(77)")
        .replace("997;", "500;")
        .replace("1000;", "5000;");
    let mut pool = vm(&source);
    let seed = [transfer(A, 10_000), transfer(B, 10_000)];
    revert(&mut pool, request(&[0], &seed), "unknown opcode");
    let mint = success(&mut pool, request(&[42], &seed));
    assert_eq!(mint.outgoing_alkanes, [transfer(ME, 5000)]);
    assert_eq!(
        pool.storage()["/reserves"],
        pool_lp_bytes(10_000, 10_000, 10_000)
    );
    revert(
        &mut pool,
        request(&[5, 0, 0, 0], &[transfer(ME, 5001)]),
        "invalid amount",
    );
    let quote = success(&mut pool, request(&[3, 0, 20_000], &[]));
    assert_eq!(quote.return_data, 5000u128.to_le_bytes());
    let paid = success(&mut pool, request(&[77, 5000, 0], &[transfer(A, 20_000)]));
    assert_eq!(paid.outgoing_alkanes, [transfer(B, 5000)]);
    assert_eq!(
        pool.storage()["/reserves"],
        pool_lp_bytes(30_000, 5000, 10_000)
    );
}
