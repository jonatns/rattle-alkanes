use rattle_alkanes_vm::{AlkaneId, AlkaneTransfer, AlkaneVm, CallRequest, CallResult};

pub const ME: AlkaneId = AlkaneId { block: 2, tx: 3 };
pub const A: AlkaneId = AlkaneId {
    block: 2,
    tx: (1 << 112) + 103,
};
pub const B: AlkaneId = AlkaneId { block: 4, tx: 103 };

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

// Independent oracle: find the maximum payout satisfying the fee inequality.
pub fn quote(x: u128, y: u128, dx: u128) -> u128 {
    let (mut lo, mut hi) = (0, y);
    while lo + 1 < hi {
        let mid = (lo + hi) / 2;
        if (1_000 * x + 997 * dx) * (y - mid) >= 1_000 * x * y {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    lo
}
