//! Embedded pure-Rust Alkanes WebAssembly execution VM built on `wasmi`.
//!
//! Executes any Alkanes-ABI `.wasm` contract directly in Rust (without Node
//! or an external runtime), implementing the Alkanes ArrayBuffer host imports:
//! `__request_context`, `__load_context`, `__request_storage`, `__load_storage`,
//! `__height`, and `abort`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use wasmi::{
    Caller, Config, Engine, Extern, Linker, Module, Store, StoreLimits, StoreLimitsBuilder,
};

const DEFAULT_FUEL_BUDGET: u64 = 50_000_000;
const MAX_VM_MEMORY_BYTES: usize = 64 * 1024 * 1024; // 64 MiB (>= 512 pages)
const MAX_MODULE_BYTES: usize = 512 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlkaneId {
    pub block: u128,
    pub tx: u128,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlkaneTransfer {
    pub id: AlkaneId,
    pub value: u128,
}

#[derive(Debug, Clone)]
pub struct CallRequest {
    pub inputs: Vec<u128>,
    pub incoming_alkanes: Vec<AlkaneTransfer>,
    /// Defaults to 880,000. An explicit zero represents genesis.
    pub height: u64,
}

impl Default for CallRequest {
    fn default() -> Self {
        Self {
            inputs: Vec::new(),
            incoming_alkanes: Vec::new(),
            height: 880_000,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallResult {
    pub ok: bool,
    pub aborted: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_message: Option<String>,
    pub outgoing_alkanes: Vec<AlkaneTransfer>,
    pub storage_writes: BTreeMap<String, String>,
    pub return_data_hex: String,
    #[serde(skip)]
    pub return_data: Vec<u8>,
    #[serde(skip)]
    pub raw_storage_writes: BTreeMap<String, Vec<u8>>,
}

struct HostState {
    context: Vec<u8>,
    storage: BTreeMap<String, Vec<u8>>,
    block_height: u64,
    aborted: bool,
    limits: StoreLimits,
}

pub struct AlkaneVm {
    engine: Engine,
    module: Module,
    myself: AlkaneId,
    caller_id: AlkaneId,
    storage: BTreeMap<String, Vec<u8>>,
}

pub fn decode_u128_le(bytes: &[u8]) -> Option<u128> {
    if bytes.len() < 16 {
        return None;
    }
    let arr: [u8; 16] = bytes[..16].try_into().ok()?;
    Some(u128::from_le_bytes(arr))
}

fn read_array_buffer(mem: &[u8], ptr: i32) -> Result<&[u8], String> {
    if ptr < 4 {
        return Err(format!("invalid Alkanes buffer pointer {ptr}"));
    }
    let p = ptr as usize;
    if p > mem.len() {
        return Err(format!("buffer pointer {p} out of memory bounds"));
    }
    let len = u32::from_le_bytes(mem[p - 4..p].try_into().unwrap()) as usize;
    if len > 262_144 {
        return Err(format!("host buffer length {len} exceeds 256 KiB"));
    }
    if p.checked_add(len).is_none_or(|end| end > mem.len()) {
        return Err(format!("buffer slice {p}..+{} out of memory bounds", len));
    }
    Ok(&mem[p..p + len])
}

fn write_array_buffer(mem: &mut [u8], ptr: i32, payload: &[u8]) -> Result<(), String> {
    if ptr < 4 {
        return Err(format!("invalid write buffer pointer {ptr}"));
    }
    let p = ptr as usize;
    if p > mem.len() {
        return Err(format!("write buffer pointer {p} out of memory bounds"));
    }
    let cap = u32::from_le_bytes(mem[p - 4..p].try_into().unwrap()) as usize;
    if payload.len() > cap
        || p.checked_add(payload.len())
            .is_none_or(|end| end > mem.len())
    {
        return Err(format!(
            "host write overflow: payload {} bytes, buffer capacity {} bytes",
            payload.len(),
            cap
        ));
    }
    mem[p..p + payload.len()].copy_from_slice(payload);
    Ok(())
}

fn encode_context(
    myself: AlkaneId,
    caller: AlkaneId,
    vout: u128,
    incoming: &[AlkaneTransfer],
    inputs: &[u128],
) -> Vec<u8> {
    let mut words = Vec::with_capacity(6 + incoming.len() * 3 + inputs.len());
    words.push(myself.block);
    words.push(myself.tx);
    words.push(caller.block);
    words.push(caller.tx);
    words.push(vout);
    words.push(incoming.len() as u128);
    for t in incoming {
        words.push(t.id.block);
        words.push(t.id.tx);
        words.push(t.value);
    }
    words.extend_from_slice(inputs);
    let mut out = Vec::with_capacity(words.len() * 16);
    for w in words {
        out.extend_from_slice(&w.to_le_bytes());
    }
    out
}

fn decode_response(bytes: &[u8], aborted: bool) -> Result<CallResult, String> {
    let mut pos = 0usize;
    let take = |pos: &mut usize, n: usize| -> Result<&[u8], String> {
        let end = pos
            .checked_add(n)
            .ok_or_else(|| "response offset overflow".to_string())?;
        let slice = bytes
            .get(*pos..end)
            .ok_or_else(|| "truncated Alkanes response".to_string())?;
        *pos = end;
        Ok(slice)
    };

    let out_count = u128::from_le_bytes(take(&mut pos, 16)?.try_into().unwrap());
    if out_count > 1024 {
        return Err(format!("too many outgoing transfers: {out_count}"));
    }
    let mut outgoing_alkanes = Vec::with_capacity(out_count as usize);
    for _ in 0..out_count {
        let block = u128::from_le_bytes(take(&mut pos, 16)?.try_into().unwrap());
        let tx = u128::from_le_bytes(take(&mut pos, 16)?.try_into().unwrap());
        let value = u128::from_le_bytes(take(&mut pos, 16)?.try_into().unwrap());
        outgoing_alkanes.push(AlkaneTransfer {
            id: AlkaneId { block, tx },
            value,
        });
    }

    let writes_count = u32::from_le_bytes(take(&mut pos, 4)?.try_into().unwrap());
    if writes_count > 1024 {
        return Err(format!("too many storage writes: {writes_count}"));
    }
    let mut raw_storage_writes = BTreeMap::new();
    let mut storage_writes = BTreeMap::new();
    for _ in 0..writes_count {
        let klen = u32::from_le_bytes(take(&mut pos, 4)?.try_into().unwrap()) as usize;
        let kbytes = take(&mut pos, klen)?;
        let key = std::str::from_utf8(kbytes)
            .map_err(|_| "non-UTF8 storage key in response".to_string())?
            .to_string();
        let vlen = u32::from_le_bytes(take(&mut pos, 4)?.try_into().unwrap()) as usize;
        let val = take(&mut pos, vlen)?.to_vec();
        storage_writes.insert(key.clone(), hex::encode(&val));
        raw_storage_writes.insert(key, val);
    }

    let data = bytes[pos..].to_vec();
    let error_message = if aborted {
        let err_slice = if data.len() >= 4 && data[..4] == [0x08, 0xc3, 0x79, 0xa0] {
            &data[4..]
        } else {
            &data[..]
        };
        Some(String::from_utf8_lossy(err_slice).to_string())
    } else {
        None
    };

    Ok(CallResult {
        ok: !aborted,
        aborted,
        error_message,
        outgoing_alkanes: if aborted {
            Vec::new()
        } else {
            outgoing_alkanes
        },
        storage_writes: if aborted {
            BTreeMap::new()
        } else {
            storage_writes
        },
        return_data_hex: hex::encode(&data),
        return_data: data,
        raw_storage_writes: if aborted {
            BTreeMap::new()
        } else {
            raw_storage_writes
        },
    })
}

impl AlkaneVm {
    pub fn new(wasm_bytes: &[u8]) -> Result<Self, String> {
        Self::with_self_id(wasm_bytes, AlkaneId { block: 2, tx: 3 })
    }

    pub fn with_self_id(wasm_bytes: &[u8], myself: AlkaneId) -> Result<Self, String> {
        if wasm_bytes.len() > MAX_MODULE_BYTES {
            return Err(format!(
                "WASM module size {} exceeds {MAX_MODULE_BYTES}-byte limit",
                wasm_bytes.len()
            ));
        }
        let mut config = Config::default();
        config.consume_fuel(true);
        let engine = Engine::new(&config);
        let module = Module::new(&engine, wasm_bytes)
            .map_err(|e| format!("failed to load WASM module: {e}"))?;
        Ok(Self {
            engine,
            module,
            myself,
            caller_id: AlkaneId { block: 2, tx: 12 },
            storage: BTreeMap::new(),
        })
    }

    pub fn storage(&self) -> &BTreeMap<String, Vec<u8>> {
        &self.storage
    }

    pub fn storage_mut(&mut self) -> &mut BTreeMap<String, Vec<u8>> {
        &mut self.storage
    }

    fn instantiate(&self, state: HostState) -> Result<(Store<HostState>, wasmi::Instance), String> {
        let mut store = Store::new(&self.engine, state);
        store.limiter(|s| &mut s.limits);
        store
            .set_fuel(DEFAULT_FUEL_BUDGET)
            .map_err(|e| format!("failed to set VM fuel: {e}"))?;
        let mut linker = Linker::<HostState>::new(&self.engine);

        linker
            .func_wrap(
                "env",
                "__request_context",
                |caller: Caller<'_, HostState>| -> i32 { caller.data().context.len() as i32 },
            )
            .map_err(|e| e.to_string())?;

        linker
            .func_wrap(
                "env",
                "__load_context",
                |mut caller: Caller<'_, HostState>, ptr: i32| -> i32 {
                    let Some(Extern::Memory(mem)) = caller.get_export("memory") else {
                        return -1;
                    };
                    let ctx = caller.data().context.clone();
                    let buf = mem.data_mut(&mut caller);
                    if write_array_buffer(buf, ptr, &ctx).is_err() {
                        return -1;
                    }
                    ptr
                },
            )
            .map_err(|e| e.to_string())?;

        linker
            .func_wrap(
                "env",
                "__request_storage",
                |caller: Caller<'_, HostState>, key_ptr: i32| -> i32 {
                    let Some(Extern::Memory(mem)) = caller.get_export("memory") else {
                        return 0;
                    };
                    let key = {
                        let data = mem.data(&caller);
                        match read_array_buffer(data, key_ptr)
                            .ok()
                            .and_then(|b| std::str::from_utf8(b).ok())
                        {
                            Some(s) => s.to_string(),
                            None => return 0,
                        }
                    };
                    caller
                        .data()
                        .storage
                        .get(&key)
                        .map(|v| v.len() as i32)
                        .unwrap_or(0)
                },
            )
            .map_err(|e| e.to_string())?;

        linker
            .func_wrap(
                "env",
                "__load_storage",
                |mut caller: Caller<'_, HostState>, key_ptr: i32, out_ptr: i32| -> i32 {
                    let Some(Extern::Memory(mem)) = caller.get_export("memory") else {
                        return -1;
                    };
                    let key = {
                        let data = mem.data(&caller);
                        match read_array_buffer(data, key_ptr)
                            .ok()
                            .and_then(|b| std::str::from_utf8(b).ok())
                        {
                            Some(s) => s.to_string(),
                            None => return -1,
                        }
                    };
                    let val = caller.data().storage.get(&key).cloned().unwrap_or_default();
                    let buf = mem.data_mut(&mut caller);
                    if write_array_buffer(buf, out_ptr, &val).is_err() {
                        return -1;
                    }
                    out_ptr
                },
            )
            .map_err(|e| e.to_string())?;

        linker
            .func_wrap(
                "env",
                "__height",
                |mut caller: Caller<'_, HostState>, out_ptr: i32| -> Result<(), wasmi::Error> {
                    let Some(Extern::Memory(mem)) = caller.get_export("memory") else {
                        return Err(wasmi::Error::new("missing memory for __height"));
                    };
                    let h = caller.data().block_height.to_le_bytes();
                    write_array_buffer(mem.data_mut(&mut caller), out_ptr, &h)
                        .map_err(wasmi::Error::new)
                },
            )
            .map_err(|e| e.to_string())?;

        linker
            .func_wrap(
                "env",
                "abort",
                |mut caller: Caller<'_, HostState>, _a: i32, _b: i32, _c: i32, _d: i32| {
                    caller.data_mut().aborted = true;
                },
            )
            .map_err(|e| e.to_string())?;

        let instance = linker
            .instantiate(&mut store, &self.module)
            .map_err(|e| format!("failed to instantiate WASM: {e}"))?
            .ensure_no_start(&mut store)
            .map_err(|_| "WASM start section is forbidden in Alkanes contracts".to_string())?;
        Ok((store, instance))
    }

    fn default_limits() -> StoreLimits {
        StoreLimitsBuilder::new()
            .memory_size(MAX_VM_MEMORY_BYTES)
            .tables(0)
            .instances(1)
            .build()
    }

    /// Verify the contract permits the 512-page (32 MiB) host-side memory growth
    /// performed by the pinned Alkanes runtime (`alkanes-rs` `ea38c87`).
    pub fn check_indexer_memory_growth(&self, target_pages: u64) -> Result<u64, String> {
        let state = HostState {
            context: Vec::new(),
            storage: BTreeMap::new(),
            block_height: 880_000,
            aborted: false,
            limits: Self::default_limits(),
        };
        let (mut store, instance) = self.instantiate(state)?;
        let mem = instance
            .get_memory(&store, "memory")
            .ok_or_else(|| "missing memory export".to_string())?;
        let cur = mem.size(&store);
        if target_pages > cur {
            mem.grow(&mut store, target_pages - cur)
                .map_err(|e| format!("host memory growth to {target_pages} pages failed: {e}"))?;
        }
        Ok(mem.size(&store))
    }

    pub fn meta_json(&self) -> Result<String, String> {
        let state = HostState {
            context: Vec::new(),
            storage: BTreeMap::new(),
            block_height: 880_000,
            aborted: false,
            limits: Self::default_limits(),
        };
        let (mut store, instance) = self.instantiate(state)?;
        let meta_fn = instance
            .get_typed_func::<(), i32>(&store, "__meta")
            .map_err(|e| format!("missing __meta export: {e}"))?;
        let ptr = meta_fn
            .call(&mut store, ())
            .map_err(|e| format!("__meta trapped: {e}"))?;
        let mem = instance
            .get_memory(&store, "memory")
            .ok_or_else(|| "missing memory export".to_string())?;
        let slice = read_array_buffer(mem.data(&store), ptr)?;
        String::from_utf8(slice.to_vec()).map_err(|e| format!("invalid UTF-8 in __meta: {e}"))
    }

    pub fn execute(&mut self, req: CallRequest) -> Result<CallResult, String> {
        let ctx = encode_context(
            self.myself,
            self.caller_id,
            0,
            &req.incoming_alkanes,
            &req.inputs,
        );
        let state = HostState {
            context: ctx,
            storage: self.storage.clone(),
            block_height: req.height,
            aborted: false,
            limits: Self::default_limits(),
        };
        let (mut store, instance) = self.instantiate(state)?;
        let exec_fn = instance
            .get_typed_func::<(), i32>(&store, "__execute")
            .map_err(|e| format!("missing __execute export: {e}"))?;
        let ptr = exec_fn
            .call(&mut store, ())
            .map_err(|e| format!("__execute trapped: {e}"))?;
        let aborted = store.data().aborted;
        let mem = instance
            .get_memory(&store, "memory")
            .ok_or_else(|| "missing memory export".to_string())?;
        let raw_reply = read_array_buffer(mem.data(&store), ptr)?.to_vec();
        let res = decode_response(&raw_reply, aborted)?;
        if res.ok {
            for (k, v) in &res.raw_storage_writes {
                self.storage.insert(k.clone(), v.clone());
            }
        }
        Ok(res)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rattle_alkanes_compiler::{compile, templates};

    #[test]
    fn executes_compiled_counter_end_to_end() {
        let compiled = compile(templates::COUNTER_TEMPLATE).unwrap();
        let mut vm = AlkaneVm::new(&compiled.wasm).unwrap();
        let meta: serde_json::Value = serde_json::from_str(&vm.meta_json().unwrap()).unwrap();
        assert_eq!(meta["contract"], "VerifiedCounter");

        // get before init reverts
        let r = vm
            .execute(CallRequest {
                inputs: vec![101],
                ..Default::default()
            })
            .unwrap();
        assert!(r.aborted);
        assert_eq!(r.error_message.as_deref(), Some("not initialized"));

        // initialize
        let r = vm
            .execute(CallRequest {
                inputs: vec![0],
                ..Default::default()
            })
            .unwrap();
        assert!(r.ok);

        // double init reverts
        let r = vm
            .execute(CallRequest {
                inputs: vec![0],
                ..Default::default()
            })
            .unwrap();
        assert!(r.aborted);
        assert_eq!(r.error_message.as_deref(), Some("already initialized"));

        // increment by 42
        let r = vm
            .execute(CallRequest {
                inputs: vec![1, 42],
                ..Default::default()
            })
            .unwrap();
        assert!(r.ok);
        assert_eq!(decode_u128_le(&r.return_data), Some(42));

        // decrement by 10 -> 32
        let r = vm
            .execute(CallRequest {
                inputs: vec![2, 10],
                ..Default::default()
            })
            .unwrap();
        assert!(r.ok);
        assert_eq!(decode_u128_le(&r.return_data), Some(32));

        // exceeding MAX_COUNT reverts without mutating state
        let r = vm
            .execute(CallRequest {
                inputs: vec![1, 1_000_000_000],
                ..Default::default()
            })
            .unwrap();
        assert!(r.aborted);
        assert_eq!(r.error_message.as_deref(), Some("counter cap exceeded"));

        // get still reads 32
        let r = vm
            .execute(CallRequest {
                inputs: vec![101],
                ..Default::default()
            })
            .unwrap();
        assert!(r.ok);
        assert_eq!(decode_u128_le(&r.return_data), Some(32));
    }

    #[test]
    fn executes_compiled_token_and_enforces_21m_cap() {
        let compiled = compile(templates::TOKEN_TEMPLATE).unwrap();
        let mut vm = AlkaneVm::new(&compiled.wasm).unwrap();
        let meta: serde_json::Value = serde_json::from_str(&vm.meta_json().unwrap()).unwrap();
        assert_eq!(meta["contract"], "Token");

        // No branding/metadata opcodes 99 or 100.
        for op in [99u128, 100] {
            let r = vm
                .execute(CallRequest {
                    inputs: vec![op],
                    ..Default::default()
                })
                .unwrap();
            assert!(r.aborted);
            assert_eq!(r.error_message.as_deref(), Some("unknown opcode"));
        }

        // Pre-initialize mint reverts.
        let pre = vm
            .execute(CallRequest {
                inputs: vec![77],
                ..Default::default()
            })
            .unwrap();
        assert!(pre.aborted);
        assert_eq!(pre.error_message.as_deref(), Some("not initialized"));

        assert!(
            vm.execute(CallRequest {
                inputs: vec![0],
                ..Default::default()
            })
            .unwrap()
            .ok
        );

        let mint1 = vm
            .execute(CallRequest {
                inputs: vec![77],
                ..Default::default()
            })
            .unwrap();
        assert!(mint1.ok);
        assert_eq!(mint1.outgoing_alkanes.len(), 1);
        assert_eq!(mint1.outgoing_alkanes[0].id, AlkaneId { block: 2, tx: 3 });
        assert_eq!(mint1.outgoing_alkanes[0].value, 100_000_000_000);

        for (op, expected) in [
            (101u128, 100_000_000_000u128),
            (102, 21_000),
            (103, 1),
            (104, 100_000_000_000),
            (105, 2_100_000_000_000_000),
        ] {
            let q = vm
                .execute(CallRequest {
                    inputs: vec![op],
                    ..Default::default()
                })
                .unwrap();
            assert!(q.ok);
            assert_eq!(decode_u128_le(&q.return_data), Some(expected));
        }

        // Synthetic full supply -> mint #21,001 MUST revert with zero outgoing transfers
        vm.storage_mut().insert(
            "/supply".to_string(),
            2_100_000_000_000_000u128.to_le_bytes().to_vec(),
        );
        let over_cap = vm
            .execute(CallRequest {
                inputs: vec![77],
                ..Default::default()
            })
            .unwrap();
        assert!(over_cap.aborted);
        assert_eq!(
            over_cap.error_message.as_deref(),
            Some("supply cap reached")
        );
        assert!(over_cap.outgoing_alkanes.is_empty());
    }

    #[test]
    fn executes_compiled_amm_lifecycle_deadlines_and_slippage() {
        let compiled = compile(templates::AMM_TEMPLATE).unwrap();
        let mut vm = AlkaneVm::new(&compiled.wasm).unwrap();
        let meta: serde_json::Value = serde_json::from_str(&vm.meta_json().unwrap()).unwrap();
        assert_eq!(meta["contract"], "Amm");

        let me = AlkaneId { block: 2, tx: 3 };
        let asset_a = AlkaneId { block: 2, tx: 1 };
        let asset_b = AlkaneId { block: 2, tx: 2 };

        // Expired initialize deadline reverts.
        let expired_init = vm
            .execute(CallRequest {
                inputs: vec![0, 879_999],
                incoming_alkanes: vec![
                    AlkaneTransfer {
                        id: asset_a,
                        value: 20_000_000,
                    },
                    AlkaneTransfer {
                        id: asset_b,
                        value: 45_000_000,
                    },
                ],
                ..Default::default()
            })
            .unwrap();
        assert!(expired_init.aborted);
        assert_eq!(expired_init.error_message.as_deref(), Some("expired"));

        // Initialize pool with omitted deadline: sqrt(20M * 45M) = 30M, minus 1000 lock.
        let init = vm
            .execute(CallRequest {
                inputs: vec![0],
                incoming_alkanes: vec![
                    AlkaneTransfer {
                        id: asset_a,
                        value: 20_000_000,
                    },
                    AlkaneTransfer {
                        id: asset_b,
                        value: 45_000_000,
                    },
                ],
                ..Default::default()
            })
            .unwrap();
        assert!(init.ok, "initialize failed: {:?}", init.error_message);
        assert_eq!(
            init.outgoing_alkanes,
            vec![AlkaneTransfer {
                id: me,
                value: 29_999_000,
            }]
        );

        // Double initialize reverts.
        let init2 = vm
            .execute(CallRequest {
                inputs: vec![0],
                incoming_alkanes: vec![
                    AlkaneTransfer {
                        id: asset_a,
                        value: 10_000,
                    },
                    AlkaneTransfer {
                        id: asset_b,
                        value: 10_000,
                    },
                ],
                ..Default::default()
            })
            .unwrap();
        assert!(init2.aborted);
        assert_eq!(init2.error_message.as_deref(), Some("already initialized"));

        // Add liquidity with excess B refunded.
        let add = vm
            .execute(CallRequest {
                inputs: vec![4, 3_000_000, 880_000],
                incoming_alkanes: vec![
                    AlkaneTransfer {
                        id: asset_a,
                        value: 2_000_000,
                    },
                    AlkaneTransfer {
                        id: asset_b,
                        value: 5_000_000,
                    },
                ],
                ..Default::default()
            })
            .unwrap();
        assert!(add.ok, "add_liquidity failed: {:?}", add.error_message);
        assert_eq!(
            add.outgoing_alkanes,
            vec![
                AlkaneTransfer {
                    id: me,
                    value: 3_000_000,
                },
                AlkaneTransfer {
                    id: asset_b,
                    value: 500_000,
                },
            ]
        );

        // Quote A -> B for 1,000,000 A (reserves are now 22M A / 49.5M B, S = 33M).
        let q = vm
            .execute(CallRequest {
                inputs: vec![3, 0, 1_000_000],
                ..Default::default()
            })
            .unwrap();
        assert!(q.ok);
        let expected_out =
            (997u128 * 1_000_000 * 49_500_000) / (1000 * 22_000_000 + 997 * 1_000_000);
        assert_eq!(decode_u128_le(&q.return_data), Some(expected_out));

        // Expired swap reverts.
        let swap_exp = vm
            .execute(CallRequest {
                inputs: vec![1, expected_out, 879_999],
                incoming_alkanes: vec![AlkaneTransfer {
                    id: asset_a,
                    value: 1_000_000,
                }],
                ..Default::default()
            })
            .unwrap();
        assert!(swap_exp.aborted);
        assert_eq!(swap_exp.error_message.as_deref(), Some("expired"));

        // Slippage check: min_out = expected_out + 1 MUST revert.
        let slip = vm
            .execute(CallRequest {
                inputs: vec![1, expected_out + 1, 880_000],
                incoming_alkanes: vec![AlkaneTransfer {
                    id: asset_a,
                    value: 1_000_000,
                }],
                ..Default::default()
            })
            .unwrap();
        assert!(slip.aborted);
        assert_eq!(slip.error_message.as_deref(), Some("slippage"));

        // Swap A -> B succeeds and preserves k monotonicity.
        let old_k = 22_000_000u128 * 49_500_000u128;
        let swap = vm
            .execute(CallRequest {
                inputs: vec![1, expected_out, 880_000],
                incoming_alkanes: vec![AlkaneTransfer {
                    id: asset_a,
                    value: 1_000_000,
                }],
                ..Default::default()
            })
            .unwrap();
        assert!(swap.ok, "swap failed: {:?}", swap.error_message);
        assert_eq!(swap.outgoing_alkanes.len(), 1);
        assert_eq!(swap.outgoing_alkanes[0].id, asset_b);
        assert_eq!(swap.outgoing_alkanes[0].value, expected_out);

        // Read 112-byte state and check reserves, LP supply, and k monotonicity.
        let st = vm
            .execute(CallRequest {
                inputs: vec![2],
                ..Default::default()
            })
            .unwrap();
        assert!(st.ok);
        assert_eq!(st.return_data.len(), 112);
        let new_a = decode_u128_le(&st.return_data[32..48]).unwrap();
        let new_b = decode_u128_le(&st.return_data[80..96]).unwrap();
        let supply = decode_u128_le(&st.return_data[96..112]).unwrap();
        assert_eq!(new_a, 23_000_000);
        assert_eq!(new_b, 49_500_000 - expected_out);
        assert_eq!(supply, 33_000_000);
        assert!(new_a * new_b >= old_k);

        // Remove liquidity returns proportional A and B.
        let exp_a = 3_000_000 * new_a / supply;
        let exp_b = 3_000_000 * new_b / supply;
        let rem = vm
            .execute(CallRequest {
                inputs: vec![5, exp_a, exp_b, 0],
                incoming_alkanes: vec![AlkaneTransfer {
                    id: me,
                    value: 3_000_000,
                }],
                ..Default::default()
            })
            .unwrap();
        assert!(rem.ok, "remove_liquidity failed: {:?}", rem.error_message);
        assert_eq!(
            rem.outgoing_alkanes,
            vec![
                AlkaneTransfer {
                    id: asset_a,
                    value: exp_a,
                },
                AlkaneTransfer {
                    id: asset_b,
                    value: exp_b,
                },
            ]
        );

        // Swap B -> A back.
        let swap_back = vm
            .execute(CallRequest {
                inputs: vec![1, 1, 0],
                incoming_alkanes: vec![AlkaneTransfer {
                    id: asset_b,
                    value: 500_000,
                }],
                ..Default::default()
            })
            .unwrap();
        assert!(swap_back.ok);
        assert_eq!(swap_back.outgoing_alkanes[0].id, asset_a);
        assert!(swap_back.outgoing_alkanes[0].value > 0);
    }
}
