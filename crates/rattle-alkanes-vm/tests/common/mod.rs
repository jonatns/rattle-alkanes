#![allow(dead_code)]

use rattle_alkanes_vm::{AlkaneId, AlkaneTransfer, AlkaneVm, CallRequest, CallResult};

pub const ME: AlkaneId = AlkaneId { block: 2, tx: 3 };
pub const A: AlkaneId = AlkaneId {
    block: 2,
    tx: (1 << 112) + 103,
};
pub const B: AlkaneId = AlkaneId { block: 4, tx: 103 };
pub const MAX_U112: u128 = (1u128 << 112) - 1;
pub const MIN_LIQUIDITY: u128 = 1_000;

pub fn transfer(id: AlkaneId, value: u128) -> AlkaneTransfer {
    AlkaneTransfer { id, value }
}

pub fn request(inputs: &[u128], incoming: &[AlkaneTransfer]) -> CallRequest {
    CallRequest {
        inputs: inputs.to_vec(),
        incoming_alkanes: incoming.to_vec(),
        ..Default::default()
    }
}

pub fn request_at(height: u64, inputs: &[u128], incoming: &[AlkaneTransfer]) -> CallRequest {
    CallRequest {
        inputs: inputs.to_vec(),
        incoming_alkanes: incoming.to_vec(),
        height,
    }
}

#[track_caller]
pub fn success(vm: &mut AlkaneVm, req: CallRequest) -> CallResult {
    let result = vm.execute(req).unwrap();
    assert!(
        result.ok && !result.aborted && result.error_message.is_none(),
        "{result:?}"
    );
    result
}

#[track_caller]
pub fn revert(vm: &mut AlkaneVm, req: CallRequest, message: &str) {
    let before = vm.storage().clone();
    let result = vm.execute(req).unwrap();
    assert!(!result.ok && result.aborted, "{result:?}");
    assert_eq!(result.error_message.as_deref(), Some(message));
    assert_eq!(
        result.return_data,
        [&[0x08, 0xc3, 0x79, 0xa0], message.as_bytes()].concat()
    );
    assert!(result.outgoing_alkanes.is_empty());
    assert!(result.storage_writes.is_empty());
    assert!(result.raw_storage_writes.is_empty());
    assert_eq!(vm.storage(), &before);
}

pub fn pool_bytes(x: u128, y: u128) -> Vec<u8> {
    [A.block, A.tx, x, B.block, B.tx, y]
        .into_iter()
        .flat_map(u128::to_le_bytes)
        .collect()
}

pub fn pool_lp_bytes(x: u128, y: u128, supply: u128) -> Vec<u8> {
    [A.block, A.tx, x, B.block, B.tx, y, supply]
        .into_iter()
        .flat_map(u128::to_le_bytes)
        .collect()
}

/// Exact 128x128 -> 256-bit product as `(hi, lo)`.
pub fn mul_u128_wide(a: u128, b: u128) -> (u128, u128) {
    let (al, ah) = (a & u64::MAX as u128, a >> 64);
    let (bl, bh) = (b & u64::MAX as u128, b >> 64);
    let ll = al * bl;
    let lh = al * bh;
    let hl = ah * bl;
    let hh = ah * bh;
    let (lo, c1) = ll.overflowing_add(lh << 64);
    let (lo, c2) = lo.overflowing_add(hl << 64);
    let hi = hh + (lh >> 64) + (hl >> 64) + u128::from(c1) + u128::from(c2);
    (hi, lo)
}

/// Independent 256-bit oracle: floor(sqrt(x * y)) for x, y <= u112::MAX.
pub fn isqrt_prod(x: u128, y: u128) -> u128 {
    let prod = mul_u128_wide(x, y);
    let (mut lo, mut hi) = (0u128, MAX_U112 + 1);
    while lo + 1 < hi {
        let mid = lo + (hi - lo) / 2;
        if mul_u128_wide(mid, mid) <= prod {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    assert!(mul_u128_wide(lo, lo) <= prod);
    assert!(mul_u128_wide(lo + 1, lo + 1) > prod);
    lo
}

/// Independent 256-bit oracle: floor(a * b / d), saturating at u128::MAX.
pub fn mul_div_floor_sat(a: u128, b: u128, d: u128) -> u128 {
    assert!(d > 0);
    let prod = mul_u128_wide(a, b);
    if mul_u128_wide(u128::MAX, d) <= prod {
        return u128::MAX;
    }
    let (mut lo, mut hi) = (0u128, u128::MAX);
    while lo + 1 < hi {
        let mid = lo + (hi - lo) / 2;
        if mul_u128_wide(mid, d) <= prod {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    lo
}

/// Independent 256-bit oracle: ceil(a * b / d), saturating at u128::MAX.
pub fn mul_div_ceil_sat(a: u128, b: u128, d: u128) -> u128 {
    let q = mul_div_floor_sat(a, b, d);
    if mul_u128_wide(q, d) < mul_u128_wide(a, b) {
        q.saturating_add(1)
    } else {
        q
    }
}

/// Independent 256-bit oracle: maximum payout satisfying the 0.3% fee inequality
/// across the full u112 reserve domain.
pub fn quote_wide(x: u128, y: u128, dx: u128) -> u128 {
    let lhs_scale = 1_000 * x + 997 * dx;
    let rhs = mul_u128_wide(1_000 * x, y);
    let (mut lo, mut hi) = (0u128, y);
    while lo + 1 < hi {
        let mid = lo + (hi - lo) / 2;
        if mul_u128_wide(lhs_scale, y - mid) >= rhs {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    lo
}

// Independent oracle: find the maximum payout satisfying the fee inequality.
pub fn quote(x: u128, y: u128, dx: u128) -> u128 {
    quote_wide(x, y, dx)
}
