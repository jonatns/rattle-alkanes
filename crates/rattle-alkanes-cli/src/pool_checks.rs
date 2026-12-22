//! Exercise a liquidity pool through its compiled ABI in the local VM.
use rattle_alkanes_vm::{
    AlkaneId, AlkaneTransfer, AlkaneVm, CallRequest, CallResult, decode_u128_le,
};
use std::collections::HashMap;

const ME: AlkaneId = AlkaneId { block: 2, tx: 3 };
const A: AlkaneId = AlkaneId { block: 2, tx: 1 };
const B: AlkaneId = AlkaneId { block: 2, tx: 2 };

fn transfer(id: AlkaneId, value: u128) -> AlkaneTransfer {
    AlkaneTransfer { id, value }
}

fn rejected(call: &CallResult, message: &str) -> bool {
    call.aborted
        && call.error_message.as_deref() == Some(message)
        && call.outgoing_alkanes.is_empty()
        && call.raw_storage_writes.is_empty()
}

pub(super) fn run(
    vm: &mut AlkaneVm,
    wasm: &[u8],
    methods: &HashMap<&str, u32>,
    check: &mut impl FnMut(&str, bool) -> Result<(), String>,
) -> Result<(), String> {
    let op = |name: &str| u128::from(methods[name]);
    let [init, swap, quote, add, remove] = [
        "initialize",
        "swap",
        "quote",
        "add_liquidity",
        "remove_liquidity",
    ]
    .map(op);
    let deadline = u128::from(CallRequest::default().height);
    let expired = deadline - 1;
    let mut call = |inputs: &[u128], incoming: &[AlkaneTransfer]| {
        vm.execute(CallRequest {
            inputs: inputs.to_vec(),
            incoming_alkanes: incoming.to_vec(),
            ..Default::default()
        })
    };

    let seed = [transfer(A, 20_000_000), transfer(B, 45_000_000)];
    check(
        "expired initialization reverts",
        rejected(&call(&[init, expired], &seed)?, "expired"),
    )?;
    let minted = call(&[init], &seed)?;
    let issued = minted.outgoing_alkanes.first().map_or(0, |t| t.value);
    check(
        "initialization without a deadline mints shares and retains the lock",
        minted.ok
            && (1..30_000_000).contains(&issued)
            && minted.outgoing_alkanes == [transfer(ME, issued)],
    )?;
    check(
        "duplicate initialization reverts",
        rejected(&call(&[init], &seed)?, "already initialized"),
    )?;
    if let Some(&state) = methods.get("state") {
        let snapshot = call(&[u128::from(state)], &[])?;
        let data = &snapshot.return_data;
        check(
            "state includes both reserves and the full share supply",
            snapshot.ok
                && data.len() == 112
                && decode_u128_le(&data[32..48]) == Some(20_000_000)
                && decode_u128_le(&data[80..96]) == Some(45_000_000)
                && decode_u128_le(&data[96..112]) == Some(30_000_000),
        )?;
    }

    let deposit = [transfer(A, 2_000_000), transfer(B, 5_000_000)];
    check(
        "expired deposit reverts",
        rejected(&call(&[add, 1, expired], &deposit)?, "expired"),
    )?;
    check(
        "deposit below minimum shares reverts",
        rejected(&call(&[add, u128::MAX, deadline], &deposit)?, "slippage"),
    )?;
    let added = call(&[add, 1, deadline], &deposit)?;
    let shares = [transfer(ME, 3_000_000)];
    check(
        "deposit mints proportional shares and refunds excess",
        added.ok && added.outgoing_alkanes == [shares[0].clone(), transfer(B, 500_000)],
    )?;

    let price = call(&[quote, 0, 1_000_000], &[])?;
    let out = decode_u128_le(&price.return_data).unwrap_or(0);
    check(
        "quote returns a positive payout",
        price.ok && out > 0 && out < 49_500_000,
    )?;
    let trade = [transfer(A, 1_000_000)];
    check(
        "expired swap reverts",
        rejected(&call(&[swap, out, expired], &trade)?, "expired"),
    )?;
    check(
        "swap below minimum output reverts",
        rejected(&call(&[swap, out + 1, deadline], &trade)?, "slippage"),
    )?;
    let paid = call(&[swap, out, deadline], &trade)?;
    check(
        "swap pays the quoted output",
        paid.ok && paid.outgoing_alkanes == [transfer(B, out)],
    )?;

    check(
        "expired redemption reverts",
        rejected(&call(&[remove, 1, 1, expired], &shares)?, "expired"),
    )?;
    check(
        "redemption below minimum payout reverts",
        rejected(
            &call(&[remove, u128::MAX, 1, deadline], &shares)?,
            "slippage",
        ),
    )?;
    let redeemed = call(&[remove, 1, 1, deadline], &shares)?;
    check(
        "redemption pays both assets pro rata",
        redeemed.ok
            && redeemed.outgoing_alkanes
                == [
                    transfer(A, 23_000_000 / 11),
                    transfer(B, (49_500_000 - out) / 11),
                ],
    )?;

    // Repeat on a fresh pool using amounts above the scalar ABI range.
    let mut wide = AlkaneVm::new(wasm)?;
    let mut call = |inputs: Vec<u128>, incoming_alkanes: Vec<AlkaneTransfer>| {
        wide.execute(CallRequest {
            inputs,
            incoming_alkanes,
            height: u64::MAX,
        })
    };
    let high = u128::from(u64::MAX);
    let reserve = 1 << 70;
    let dx = 1 << 65;
    let amount = 1 << 66;
    let minted = call(
        vec![init, high],
        vec![transfer(A, reserve), transfer(B, reserve)],
    )?;
    let price = call(vec![quote, 0, dx], vec![])?;
    let out = decode_u128_le(&price.return_data).unwrap_or(0);
    let paid = call(vec![swap, out, 0], vec![transfer(A, dx)])?;
    let added = call(
        vec![add, 1, 0],
        vec![transfer(A, amount), transfer(B, amount)],
    )?;
    let redeemed = call(vec![remove, 1, 1, 0], vec![transfer(ME, amount)])?;
    let wide_shares = |result: &CallResult| {
        result.ok
            && result
                .outgoing_alkanes
                .first()
                .is_some_and(|t| t.id == ME && t.value > high)
    };
    check(
        "wide reserves, shares, quotes, swaps, deposits and redemptions",
        wide_shares(&minted)
            && price.ok
            && out > high
            && paid.ok
            && paid.outgoing_alkanes == [transfer(B, out)]
            && wide_shares(&added)
            && redeemed.ok
            && redeemed.outgoing_alkanes.len() == 2
            && redeemed.outgoing_alkanes.iter().all(|t| t.value > high),
    )
}
