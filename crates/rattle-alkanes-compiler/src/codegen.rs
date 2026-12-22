//! Direct pure-Rust WebAssembly codegen targeting the Alkanes binary ABI.
//!
//! Emits a standalone, minimal `.wasm` binary directly via `wasm-encoder`
//! with embedded `__meta` ABI JSON, checked context/storage decoding,
//! atomic revert handling, scalar storage, `transfer_self`, and constant-product
//! pool intrinsics. Zero external tools (no LLVM, Node, Python, or WAT).

mod liquidity;
mod wide;

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};
use wasm_encoder::{
    BlockType, CodeSection, ConstExpr, DataSection, EntityType, ExportKind, ExportSection,
    Function, FunctionSection, ImportSection, Instruction as I, MemArg, MemorySection, MemoryType,
    Module, TypeSection, ValType,
};

use crate::ast::*;
use crate::audit::{SecurityAudit, audit_wasm};
use crate::check::CheckedContract;

pub(crate) const PURE_ERR_PTR: u32 = 4;
const REPLY_LEN_PTR: u32 = 252;
const REPLY_PTR: u32 = 256;
const MIN_REPLY_LEN: u32 = 768;
const MAX_CTX_LEN: u32 = 4096;
const MAX_OUTGOING: u32 = 8;
const MAX_INCOMING: u32 = 16;
const HEIGHT_IMPORT: u32 = 5;

// Built-in error messages (stable Alkanes revert strings).
const ERR_INVALID_INPUT: &str = "invalid input";
const ERR_INVALID_ASSETS: &str = "invalid assets";
const ERR_INVALID_AMOUNT: &str = "invalid amount";
const ERR_ALREADY_INIT: &str = "already initialized";
const ERR_INVALID_POOL: &str = "invalid pool";
const ERR_SLIPPAGE: &str = "slippage";
const ERR_UNKNOWN_OPCODE: &str = "unknown opcode";
const ERR_INVALID_STORAGE: &str = "invalid storage";
const ERR_OVERFLOW: &str = "arithmetic overflow";
const ERR_UNDERFLOW: &str = "arithmetic underflow";
const ERR_DIV_ZERO: &str = "division by zero";
const ERR_TOO_MANY_TRANSFERS: &str = "too many transfers";
const ERR_PRECONDITION: &str = "precondition failed";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AbiParam {
    #[serde(rename = "type")]
    pub ty: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AbiMethod {
    pub name: String,
    pub opcode: u32,
    pub params: Vec<AbiParam>,
    pub returns: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContractAbi {
    pub contract: String,
    pub methods: Vec<AbiMethod>,
}

pub fn build_abi(contract: &Contract) -> ContractAbi {
    let methods = contract
        .functions
        .iter()
        .filter_map(|f| {
            let opcode = f.opcode?;
            Some(AbiMethod {
                name: f.name.clone(),
                opcode,
                params: f
                    .params
                    .iter()
                    .map(|(n, t, _)| AbiParam {
                        ty: t.abi_name().to_string(),
                        name: n.clone(),
                    })
                    .collect(),
                returns: f.ret.abi_name().to_string(),
            })
        })
        .collect();
    ContractAbi {
        contract: contract.name.clone(),
        methods,
    }
}

struct TypeTable {
    entries: Vec<(Vec<ValType>, Vec<ValType>)>,
}

impl TypeTable {
    fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    fn intern(&mut self, params: Vec<ValType>, results: Vec<ValType>) -> u32 {
        if let Some(pos) = self
            .entries
            .iter()
            .position(|(p, r)| *p == params && *r == results)
        {
            return pos as u32;
        }
        let idx = self.entries.len() as u32;
        self.entries.push((params, results));
        idx
    }

    fn encode(&self) -> TypeSection {
        let mut sec = TypeSection::new();
        for (p, r) in &self.entries {
            sec.ty().function(p.iter().copied(), r.iter().copied());
        }
        sec
    }
}

#[derive(Debug, Clone)]
struct StorageLayout {
    field: StorageField,
    key_ptr: u32,
    key_len: u32,
    val_len_ptr: u32,
    val_ptr: u32,
}

struct Arena {
    cursor: u32,
    segments: Vec<(u32, Vec<u8>)>,
}

impl Arena {
    fn new(start: u32) -> Self {
        Self {
            cursor: start,
            segments: Vec::new(),
        }
    }

    fn align(&mut self, align: u32) {
        let rem = self.cursor % align;
        if rem != 0 {
            self.cursor += align - rem;
        }
    }

    /// Allocate `4 + bytes.len()` bytes where the first 4 bytes are the LE u32 length,
    /// returning `(len_ptr, data_ptr)`.
    fn alloc_prefixed(&mut self, bytes: &[u8]) -> (u32, u32) {
        self.align(4);
        let len_ptr = self.cursor;
        let mut buf = Vec::with_capacity(4 + bytes.len());
        buf.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        buf.extend_from_slice(bytes);
        self.segments.push((len_ptr, buf));
        self.cursor += 4 + bytes.len() as u32;
        (len_ptr, len_ptr + 4)
    }

    /// Reserve a zero-initialized buffer with a 4-byte LE length prefix stored in static data.
    fn alloc_zero_buffer(&mut self, byte_len: u32) -> (u32, u32) {
        self.align(8);
        // Place len_ptr at 8*k + 4 so data_ptr = len_ptr + 4 is 8-byte aligned!
        self.cursor += 4;
        let len_ptr = self.cursor;
        self.segments
            .push((len_ptr, byte_len.to_le_bytes().to_vec()));
        let data_ptr = len_ptr + 4;
        self.cursor = data_ptr + byte_len;
        (len_ptr, data_ptr)
    }
}

struct FuncEmitter {
    param_count: u32,
    locals: Vec<ValType>,
    insns: Vec<I<'static>>,
}

impl FuncEmitter {
    fn new(param_count: u32) -> Self {
        Self {
            param_count,
            locals: Vec::new(),
            insns: Vec::new(),
        }
    }

    fn alloc_local(&mut self, ty: ValType) -> u32 {
        let idx = self.param_count + self.locals.len() as u32;
        self.locals.push(ty);
        idx
    }

    fn emit(&mut self, insn: I<'static>) {
        self.insns.push(insn);
    }

    fn finish(mut self) -> Function {
        self.insns.push(I::End);
        let mut grouped: Vec<(u32, ValType)> = Vec::new();
        for ty in self.locals {
            if let Some((count, last_ty)) = grouped.last_mut()
                && *last_ty == ty
            {
                *count += 1;
                continue;
            }
            grouped.push((1, ty));
        }
        let mut func = Function::new(grouped);
        for insn in self.insns {
            func.instruction(&insn);
        }
        func
    }
}

fn mem(offset: u64, align: u32) -> MemArg {
    MemArg {
        offset,
        align,
        memory_index: 0,
    }
}

fn val_type(ty: Type) -> ValType {
    match ty {
        Type::U64 => ValType::I64,
        Type::Bool | Type::Bytes | Type::U128 => ValType::I32,
        Type::Void => unreachable!("void has no Wasm ValType"),
    }
}

struct CodegenCtx<'a> {
    checked: &'a CheckedContract,
    meta_ptr: u32,
    ctx_ptr: u32,
    ctx_len_ptr: u32,
    memory_pages: u64,
    reply_len: u32,
    height_ptr: Option<u32>,
    has_pool: bool,
    liquidity: Option<liquidity::Layout>,
    storage_layouts: Vec<StorageLayout>,
    storage_index: HashMap<String, usize>,
    err_ptrs: BTreeMap<String, u32>,
    // Fixed import indices
    fn_ctx_size: u32,
    fn_ctx_load: u32,
    fn_storage_size: u32,
    fn_storage_load: u32,
    fn_abort: u32,
    // Internal helper indices
    fn_meta: u32,
    fn_reply: u32,
    fn_fail: u32,
    fn_fits_u64: u32,
    fn_fits_u32: u32,
    fn_same_id: Option<u32>,
    fn_valid_asset: Option<u32>,
    // User pure functions & opcode handlers
    pure_fn_indices: HashMap<String, u32>,
    handler_fn_indices: HashMap<String, u32>,
    fn_execute: u32,
}

fn collect_error_strings(checked: &CheckedContract) -> impl Iterator<Item = String> {
    let mut errors = checked.info.errors.clone();
    for builtin in [
        ERR_INVALID_INPUT,
        ERR_INVALID_ASSETS,
        ERR_INVALID_AMOUNT,
        ERR_ALREADY_INIT,
        ERR_INVALID_POOL,
        ERR_SLIPPAGE,
        ERR_UNKNOWN_OPCODE,
        ERR_INVALID_STORAGE,
        ERR_OVERFLOW,
        ERR_UNDERFLOW,
        ERR_DIV_ZERO,
        ERR_TOO_MANY_TRANSFERS,
        ERR_PRECONDITION,
    ] {
        errors.insert(builtin.to_string());
    }
    errors.into_iter()
}

pub(crate) struct Emitted {
    pub wasm: Vec<u8>,
    pub abi: ContractAbi,
    pub abi_json: String,
    pub audit: SecurityAudit,
    /// Function index of each pure helper in `wasm`.
    pub helpers: HashMap<String, u32>,
}

pub(crate) fn emit_audited_wasm(checked: &CheckedContract) -> Result<Emitted, Diagnostic> {
    let abi = build_abi(&checked.contract);
    let abi_json = serde_json::to_string(&abi).map_err(|e| {
        Diagnostic::new(
            checked.contract.span,
            format!("failed to serialize ABI JSON: {e}"),
        )
    })?;

    // Size the reply for the worst case: transfer count, all transfers,
    // write count, every key/value with lengths, and the largest pool result.
    // A long key or many dirty fields must never overwrite the static arena.
    let max_reply = 20
        + MAX_OUTGOING as usize * 48
        + StorageType::LiquidityPool.byte_len() as usize
        + checked
            .contract
            .storage
            .iter()
            .map(|field| 8 + field.key.len() + field.ty.byte_len() as usize)
            .sum::<usize>();
    if max_reply > 262_144 || checked.contract.storage.len() > 1024 {
        return Err(Diagnostic::new(
            checked.contract.span,
            "worst-case reply exceeds Alkanes host limits",
        ));
    }
    let reply_len = MIN_REPLY_LEN.max(max_reply as u32);
    let mut arena = Arena::new(REPLY_PTR + reply_len);
    let height_ptr = checked
        .info
        .uses_height
        .then(|| arena.alloc_zero_buffer(8).1);
    let (_, meta_ptr) = arena.alloc_prefixed(abi_json.as_bytes());

    let mut storage_layouts = Vec::new();
    let mut storage_index = HashMap::new();
    let mut has_pool = false;
    for (idx, field) in checked.contract.storage.iter().enumerate() {
        if matches!(field.ty, StorageType::PoolPair | StorageType::LiquidityPool) {
            has_pool = true;
        }
        let (_, key_ptr) = arena.alloc_prefixed(field.key.as_bytes());
        let (val_len_ptr, val_ptr) = arena.alloc_zero_buffer(field.ty.byte_len());
        storage_index.insert(field.name.clone(), idx);
        storage_layouts.push(StorageLayout {
            field: field.clone(),
            key_ptr,
            key_len: field.key.len() as u32,
            val_len_ptr,
            val_ptr,
        });
    }

    let mut err_ptrs = BTreeMap::new();
    for msg in collect_error_strings(checked) {
        let (len_ptr, _) = arena.alloc_prefixed(msg.as_bytes());
        err_ptrs.insert(msg, len_ptr);
    }

    let pool_memory = checked
        .info
        .pools
        .lock
        .map(|lock| liquidity::Memory::reserve(&mut arena, checked, lock));
    let ctx_base = (arena.cursor + 64).max(4096);
    let ctx_ptr = (ctx_base + 15) & !15;
    let ctx_len_ptr = ctx_ptr - 4;
    let memory_pages = ((ctx_ptr + MAX_CTX_LEN) as u64).div_ceil(65536);

    // Assign function indices.
    let fn_ctx_size = 0;
    let fn_ctx_load = 1;
    let fn_storage_size = 2;
    let fn_storage_load = 3;
    let fn_abort = 4;

    let mut next_fn = HEIGHT_IMPORT + u32::from(height_ptr.is_some());
    let fn_meta = next_fn;
    next_fn += 1;
    let fn_reply = next_fn;
    next_fn += 1;
    let fn_fail = next_fn;
    next_fn += 1;
    let fn_fits_u64 = next_fn;
    next_fn += 1;
    let fn_fits_u32 = next_fn;
    next_fn += 1;
    let (fn_same_id, fn_valid_asset) = if has_pool {
        let s = next_fn;
        next_fn += 1;
        let v = next_fn;
        next_fn += 1;
        (Some(s), Some(v))
    } else {
        (None, None)
    };

    let liquidity = pool_memory.map(|memory| {
        let wide = wide::Wide::new(next_fn, memory.scratch);
        next_fn += wide.len();
        liquidity::Layout { memory, wide }
    });

    let pure_fns: Vec<&FnDef> = checked
        .contract
        .functions
        .iter()
        .filter(|f| f.opcode.is_none())
        .collect();
    let opcode_fns: Vec<&FnDef> = checked
        .contract
        .functions
        .iter()
        .filter(|f| f.opcode.is_some())
        .collect();

    let mut pure_fn_indices = HashMap::new();
    for f in &pure_fns {
        pure_fn_indices.insert(f.name.clone(), next_fn);
        next_fn += 1;
    }
    let mut handler_fn_indices = HashMap::new();
    for f in &opcode_fns {
        handler_fn_indices.insert(f.name.clone(), next_fn);
        next_fn += 1;
    }
    let fn_execute = next_fn;

    let ctx = CodegenCtx {
        checked,
        meta_ptr,
        ctx_ptr,
        ctx_len_ptr,
        memory_pages,
        reply_len,
        height_ptr,
        has_pool,
        liquidity,
        storage_layouts,
        storage_index,
        err_ptrs,
        fn_ctx_size,
        fn_ctx_load,
        fn_storage_size,
        fn_storage_load,
        fn_abort,
        fn_meta,
        fn_reply,
        fn_fail,
        fn_fits_u64,
        fn_fits_u32,
        fn_same_id,
        fn_valid_asset,
        pure_fn_indices,
        handler_fn_indices,
        fn_execute,
    };

    // Build type, import, function, memory, export, code, and data sections.
    let mut types = TypeTable::new();
    let t_v_i32 = types.intern(vec![], vec![ValType::I32]);
    let t_i32_i32 = types.intern(vec![ValType::I32], vec![ValType::I32]);
    let t_i32_i32_i32 = types.intern(vec![ValType::I32, ValType::I32], vec![ValType::I32]);
    let t_abort = types.intern(
        vec![ValType::I32, ValType::I32, ValType::I32, ValType::I32],
        vec![],
    );

    let mut imports = ImportSection::new();
    imports.import("env", "__request_context", EntityType::Function(t_v_i32));
    imports.import("env", "__load_context", EntityType::Function(t_i32_i32));
    imports.import("env", "__request_storage", EntityType::Function(t_i32_i32));
    imports.import("env", "__load_storage", EntityType::Function(t_i32_i32_i32));
    imports.import("env", "abort", EntityType::Function(t_abort));
    if height_ptr.is_some() {
        let t_height = types.intern(vec![ValType::I32], vec![]);
        imports.import("env", "__height", EntityType::Function(t_height));
    }

    let mut funcs = FunctionSection::new();
    let mut code = CodeSection::new();

    // 1. __meta
    funcs.function(t_v_i32);
    code.function(&emit_meta(&ctx));
    // 2. $reply
    funcs.function(t_i32_i32);
    code.function(&emit_reply(&ctx));
    // 3. $fail
    funcs.function(t_i32_i32);
    code.function(&emit_fail(&ctx));
    // 4. $u128_fits_u64
    funcs.function(t_i32_i32);
    code.function(&emit_fits_u64());
    // 5. $u128_fits_u32
    funcs.function(t_i32_i32);
    code.function(&emit_fits_u32());
    // 6-7. Pool helpers if needed
    if ctx.has_pool {
        funcs.function(t_i32_i32_i32);
        code.function(&emit_same_id());
        funcs.function(t_i32_i32);
        code.function(&emit_valid_asset(&ctx));
    }

    if let Some(lp) = &ctx.liquidity {
        lp.wide.emit(&mut types, &mut funcs, &mut code);
    }

    // Pure helpers
    for f in &pure_fns {
        let ptypes: Vec<ValType> = f.params.iter().map(|(_, t, _)| val_type(*t)).collect();
        let rtypes = vec![val_type(f.ret)];
        let ty_idx = types.intern(ptypes, rtypes);
        funcs.function(ty_idx);
        code.function(&emit_pure_fn(&ctx, f)?);
    }

    // Opcode handlers
    for f in &opcode_fns {
        let ptypes: Vec<ValType> = f.params.iter().map(|(_, ty, _)| val_type(*ty)).collect();
        let ty_idx = types.intern(ptypes, vec![ValType::I32]);
        funcs.function(ty_idx);
        code.function(&emit_opcode_handler(&ctx, f)?);
    }

    // __execute
    funcs.function(t_v_i32);
    code.function(&emit_execute(&ctx, &opcode_fns));

    let mut memories = MemorySection::new();
    // Keep initial memory small while allowing host-side growth to >= 512 pages
    // (required by alkanes-rs ea38c87); guest memory.grow remains forbidden.
    memories.memory(MemoryType {
        minimum: ctx.memory_pages,
        maximum: None,
        memory64: false,
        shared: false,
        page_size_log2: None,
    });

    let mut exports = ExportSection::new();
    exports.export("memory", ExportKind::Memory, 0);
    exports.export("__meta", ExportKind::Func, ctx.fn_meta);
    exports.export("__execute", ExportKind::Func, ctx.fn_execute);

    let mut data = DataSection::new();
    for (offset, bytes) in arena.segments {
        data.active(0, &ConstExpr::i32_const(offset as i32), bytes);
    }

    let mut module = Module::new();
    module.section(&types.encode());
    module.section(&imports);
    module.section(&funcs);
    module.section(&memories);
    module.section(&exports);
    module.section(&code);
    module.section(&data);

    let wasm = module.finish();
    let audit = audit_wasm(&wasm);
    if let Some(check) = audit
        .checks
        .iter()
        .find(|c| c.name == "validation" && !c.passed)
    {
        return Err(Diagnostic::new(
            checked.contract.span,
            format!(
                "internal codegen error: emitted invalid WASM ({})",
                check.detail
            ),
        ));
    }
    Ok(Emitted {
        wasm,
        abi,
        abi_json,
        audit,
        helpers: ctx.pure_fn_indices,
    })
}

fn emit_meta(ctx: &CodegenCtx) -> Function {
    let mut e = FuncEmitter::new(0);
    e.emit(I::I32Const(ctx.meta_ptr as i32));
    e.finish()
}

fn emit_reply(_ctx: &CodegenCtx) -> Function {
    let mut e = FuncEmitter::new(1);
    e.emit(I::I32Const(REPLY_LEN_PTR as i32));
    e.emit(I::LocalGet(0));
    e.emit(I::I32Store(mem(0, 2)));
    e.emit(I::I32Const(REPLY_PTR as i32));
    e.finish()
}

fn emit_fail(ctx: &CodegenCtx) -> Function {
    // param 0: err_len_ptr (4-byte LE len followed by UTF-8 message)
    let mut e = FuncEmitter::new(1);
    let len = e.alloc_local(ValType::I32);

    // Zero reply header [256..280) so abort always has 0 outgoing transfers and 0 storage writes.
    e.emit(I::I32Const(REPLY_PTR as i32));
    e.emit(I::I32Const(0));
    e.emit(I::I32Const(24));
    e.emit(I::MemoryFill(0));

    // Load message length, clamp to 256 for safety.
    e.emit(I::LocalGet(0));
    e.emit(I::I32Load(mem(0, 2)));
    e.emit(I::LocalTee(len));
    e.emit(I::I32Const(256));
    e.emit(I::I32GtU);
    e.emit(I::If(BlockType::Empty));
    e.emit(I::I32Const(256));
    e.emit(I::LocalSet(len));
    e.emit(I::End);

    // Write Solidity/Alkanes revert selector 0x08c379a0 (LE: 0xa079c308) at REPLY_PTR + 20 = 276.
    e.emit(I::I32Const((REPLY_PTR + 20) as i32));
    e.emit(I::I32Const(0xa079_c308_u32 as i32));
    e.emit(I::I32Store(mem(0, 2)));

    // Copy UTF-8 revert string to REPLY_PTR + 24 = 280.
    e.emit(I::I32Const((REPLY_PTR + 24) as i32));
    e.emit(I::LocalGet(0));
    e.emit(I::I32Const(4));
    e.emit(I::I32Add);
    e.emit(I::LocalGet(len));
    e.emit(I::MemoryCopy {
        src_mem: 0,
        dst_mem: 0,
    });

    // Notify host via env.abort(0, 0, 0, 0) and return reply pointer.
    e.emit(I::I32Const(0));
    e.emit(I::I32Const(0));
    e.emit(I::I32Const(0));
    e.emit(I::I32Const(0));
    e.emit(I::Call(ctx.fn_abort));

    e.emit(I::I32Const(24));
    e.emit(I::LocalGet(len));
    e.emit(I::I32Add);
    e.emit(I::Call(ctx.fn_reply));
    e.finish()
}

fn emit_fits_u64() -> Function {
    // param 0: ptr to 16-byte LE u128 -> returns 1 if high 64 bits == 0
    let mut e = FuncEmitter::new(1);
    e.emit(I::LocalGet(0));
    e.emit(I::I64Load(mem(8, 3)));
    e.emit(I::I64Eqz);
    e.finish()
}

fn emit_fits_u32() -> Function {
    // param 0: ptr to 16-byte LE u128 -> returns 1 if upper 96 bits == 0
    let mut e = FuncEmitter::new(1);
    e.emit(I::LocalGet(0));
    e.emit(I::I64Load(mem(8, 3)));
    e.emit(I::I64Eqz);
    e.emit(I::LocalGet(0));
    e.emit(I::I32Load(mem(4, 2)));
    e.emit(I::I32Eqz);
    e.emit(I::I32And);
    e.finish()
}

fn emit_same_id() -> Function {
    // params: (a: i32, b: i32) -> i32 (1 if 32 bytes match)
    let mut e = FuncEmitter::new(2);
    for (idx, off) in [0u64, 8, 16, 24].into_iter().enumerate() {
        e.emit(I::LocalGet(0));
        e.emit(I::I64Load(mem(off, 3)));
        e.emit(I::LocalGet(1));
        e.emit(I::I64Load(mem(off, 3)));
        e.emit(I::I64Eq);
        if idx > 0 {
            e.emit(I::I32And);
        }
    }
    e.finish()
}

fn emit_valid_asset(ctx: &CodegenCtx) -> Function {
    // param 0: ptr to 32-byte AlkaneId (block: u128, tx: u128)
    let mut e = FuncEmitter::new(1);
    let blk = e.alloc_local(ValType::I32);

    // Reject myself (pool cannot trade its own ID).
    e.emit(I::LocalGet(0));
    e.emit(I::I32Const(ctx.ctx_ptr as i32));
    e.emit(I::Call(ctx.fn_same_id.unwrap()));
    e.emit(I::If(BlockType::Empty));
    e.emit(I::I32Const(0));
    e.emit(I::Return);
    e.emit(I::End);

    // Block must fit in u32 and belong to Alkanes deployed namespaces {2, 4, 32}.
    e.emit(I::LocalGet(0));
    e.emit(I::Call(ctx.fn_fits_u32));
    e.emit(I::I32Eqz);
    e.emit(I::If(BlockType::Empty));
    e.emit(I::I32Const(0));
    e.emit(I::Return);
    e.emit(I::End);

    e.emit(I::LocalGet(0));
    e.emit(I::I32Load(mem(0, 2)));
    e.emit(I::LocalTee(blk));
    e.emit(I::I32Const(2));
    e.emit(I::I32Eq);

    e.emit(I::LocalGet(blk));
    e.emit(I::I32Const(4));
    e.emit(I::I32Eq);
    e.emit(I::I32Or);

    e.emit(I::LocalGet(blk));
    e.emit(I::I32Const(32));
    e.emit(I::I32Eq);
    e.emit(I::I32Or);
    e.finish()
}

struct Scope {
    locals: HashMap<String, (u32, Type)>,
    // Handler-only state
    is_handler: bool,
    fn_ret: Type,
    bytes_len: u32,
    out_count: u32,
    pool_consumed: u32,
    dirty_locals: Vec<u32>,
    scalar_val_locals: Vec<Option<u32>>,
}

impl Scope {
    fn expr_type(&self, ctx: &CodegenCtx, expr: &Expr) -> Type {
        match expr {
            Expr::Int(_, _)
            | Expr::BlockHeight(_)
            | Expr::Old { .. }
            | Expr::TransferredSelf(_) => Type::U64,
            Expr::Bool(_, _) => Type::Bool,
            Expr::Ident(n, _) => {
                if let Some((_, ty)) = self.locals.get(n) {
                    *ty
                } else {
                    Type::U64
                }
            }
            Expr::Unary { .. } => Type::Bool,
            Expr::Binary { op, .. } => match op {
                BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Rem => Type::U64,
                _ => Type::Bool,
            },
            Expr::If { span, .. } => ctx.checked.info.types[&span.offset],
            Expr::Call { name, .. } => ctx
                .checked
                .fn_sigs
                .get(name)
                .map(|(_, r, _)| *r)
                .unwrap_or(Type::U64),
            Expr::StorageGet { .. } => Type::U64,
            Expr::StorageIsEmpty { .. } => Type::Bool,
            Expr::PoolSeed { .. } => Type::Void,
            Expr::PoolReadState { .. } => Type::Bytes,
            Expr::PoolSwapWith { .. } | Expr::PoolQuoteWith { .. } => Type::U64,
        }
    }
}

fn emit_pure_fn(ctx: &CodegenCtx, f: &FnDef) -> Result<Function, Diagnostic> {
    let mut e = FuncEmitter::new(f.params.len() as u32);
    let mut locals = HashMap::new();
    for (idx, (name, ty, _)) in f.params.iter().enumerate() {
        locals.insert(name.clone(), (idx as u32, *ty));
    }
    let mut scope = Scope {
        locals,
        is_handler: false,
        fn_ret: f.ret,
        bytes_len: StorageType::PoolPair.byte_len(),
        out_count: 0,
        pool_consumed: 0,
        dirty_locals: Vec::new(),
        scalar_val_locals: Vec::new(),
    };
    emit_block(ctx, &mut e, &mut scope, &f.body, true)?;
    Ok(e.finish())
}

fn emit_opcode_handler(ctx: &CodegenCtx, f: &FnDef) -> Result<Function, Diagnostic> {
    let mut e = FuncEmitter::new(f.params.len() as u32);
    let mut locals = HashMap::new();
    for (idx, (name, ty, _)) in f.params.iter().enumerate() {
        locals.insert(name.clone(), (idx as u32, *ty));
    }
    let out_count = e.alloc_local(ValType::I32);
    let pool_consumed = e.alloc_local(ValType::I32);
    let mut dirty_locals = Vec::with_capacity(ctx.storage_layouts.len());
    let mut scalar_val_locals = Vec::with_capacity(ctx.storage_layouts.len());
    for sl in &ctx.storage_layouts {
        dirty_locals.push(e.alloc_local(ValType::I32));
        if sl.field.ty == StorageType::U64 {
            scalar_val_locals.push(Some(e.alloc_local(ValType::I64)));
        } else {
            scalar_val_locals.push(None);
        }
    }
    let mut scope = Scope {
        locals,
        is_handler: true,
        fn_ret: f.ret,
        bytes_len: StorageType::PoolPair.byte_len(),
        out_count,
        pool_consumed,
        dirty_locals,
        scalar_val_locals,
    };

    if let Some(call) = ctx.checked.info.pools.calls.get(&f.name) {
        scope.bytes_len = StorageType::LiquidityPool.byte_len();
        let result = liquidity::emit(ctx, &mut e, &scope, call);
        emit_finalize_reply(ctx, &mut e, &scope, f.ret, result);
        return Ok(e.finish());
    }

    // Enforce declared opcode preconditions at runtime so SMT assumptions match execution.
    for req in &f.requires {
        emit_expr(ctx, &mut e, &mut scope, req)?;
        e.emit(I::I32Eqz);
        e.emit(I::If(BlockType::Empty));
        emit_fail_return(ctx, &mut e, ERR_PRECONDITION);
        e.emit(I::End);
    }

    let produces_value = f.body.tail.is_some();
    emit_block(ctx, &mut e, &mut scope, &f.body, produces_value)?;

    if produces_value {
        let ret_local = match f.ret {
            Type::Void => None,
            ty => {
                let l = e.alloc_local(val_type(ty));
                e.emit(I::LocalSet(l));
                Some(l)
            }
        };
        emit_finalize_reply(ctx, &mut e, &scope, f.ret, ret_local);
    } else if f.ret == Type::Void {
        emit_finalize_reply(ctx, &mut e, &scope, Type::Void, None);
    } else {
        // Handler ended after explicit `return` statement; satisfy validator with unreachable.
        e.emit(I::Unreachable);
    }
    Ok(e.finish())
}

fn emit_fail_return(ctx: &CodegenCtx, e: &mut FuncEmitter, msg: &str) {
    let ptr = ctx.err_ptrs[msg];
    e.emit(I::I32Const(ptr as i32));
    e.emit(I::Call(ctx.fn_fail));
    e.emit(I::Return);
}

fn emit_checked_fail(ctx: &CodegenCtx, e: &mut FuncEmitter, scope: &Scope, msg: &str) {
    if scope.is_handler {
        emit_fail_return(ctx, e, msg);
    } else {
        let ptr = ctx.err_ptrs[msg];
        e.emit(I::I32Const(PURE_ERR_PTR as i32));
        e.emit(I::I32Const(ptr as i32));
        e.emit(I::I32Store(mem(0, 2)));
        match scope.fn_ret {
            Type::U64 => e.emit(I::I64Const(0)),
            _ => e.emit(I::I32Const(0)),
        }
        e.emit(I::Return);
    }
}

fn emit_propagate_pure_err(ctx: &CodegenCtx, e: &mut FuncEmitter, scope: &Scope, callee_ret: Type) {
    let saved = e.alloc_local(val_type(callee_ret));
    let err = e.alloc_local(ValType::I32);
    e.emit(I::LocalSet(saved));
    e.emit(I::I32Const(PURE_ERR_PTR as i32));
    e.emit(I::I32Load(mem(0, 2)));
    e.emit(I::LocalTee(err));
    e.emit(I::If(BlockType::Empty));
    if scope.is_handler {
        e.emit(I::LocalGet(err));
        e.emit(I::Call(ctx.fn_fail));
        e.emit(I::Return);
    } else {
        match scope.fn_ret {
            Type::U64 => e.emit(I::I64Const(0)),
            _ => e.emit(I::I32Const(0)),
        }
        e.emit(I::Return);
    }
    e.emit(I::End);
    e.emit(I::LocalGet(saved));
}

fn emit_finalize_reply(
    ctx: &CodegenCtx,
    e: &mut FuncEmitter,
    scope: &Scope,
    ret_ty: Type,
    ret_local: Option<u32>,
) {
    let cursor = e.alloc_local(ValType::I32);
    let write_count = e.alloc_local(ValType::I32);

    // 1. Outgoing transfers count (low 32 bits of 16-byte LE u128 at REPLY_PTR; upper bytes are 0).
    e.emit(I::I32Const(REPLY_PTR as i32));
    e.emit(I::LocalGet(scope.out_count));
    e.emit(I::I32Store(mem(0, 2)));

    // cursor = REPLY_PTR + 16 + out_count * 48
    e.emit(I::I32Const((REPLY_PTR + 16) as i32));
    e.emit(I::LocalGet(scope.out_count));
    e.emit(I::I32Const(48));
    e.emit(I::I32Mul);
    e.emit(I::I32Add);
    e.emit(I::LocalSet(cursor));

    // 2. Count dirty storage fields and write storage_writes.len() (u32 LE).
    e.emit(I::I32Const(0));
    for dirty in &scope.dirty_locals {
        e.emit(I::LocalGet(*dirty));
        e.emit(I::I32Add);
    }
    e.emit(I::LocalSet(write_count));

    e.emit(I::LocalGet(cursor));
    e.emit(I::LocalGet(write_count));
    e.emit(I::I32Store(mem(0, 2)));
    e.emit(I::LocalGet(cursor));
    e.emit(I::I32Const(4));
    e.emit(I::I32Add);
    e.emit(I::LocalSet(cursor));

    // 3. Emit each dirty storage write: u32(key_len) | key | u32(val_len) | val
    for (idx, sl) in ctx.storage_layouts.iter().enumerate() {
        e.emit(I::LocalGet(scope.dirty_locals[idx]));
        e.emit(I::If(BlockType::Empty));

        // key_len + key
        e.emit(I::LocalGet(cursor));
        e.emit(I::I32Const(sl.key_len as i32));
        e.emit(I::I32Store(mem(0, 0)));
        e.emit(I::LocalGet(cursor));
        e.emit(I::I32Const(4));
        e.emit(I::I32Add);
        e.emit(I::I32Const(sl.key_ptr as i32));
        e.emit(I::I32Const(sl.key_len as i32));
        e.emit(I::MemoryCopy {
            src_mem: 0,
            dst_mem: 0,
        });
        e.emit(I::LocalGet(cursor));
        e.emit(I::I32Const((4 + sl.key_len) as i32));
        e.emit(I::I32Add);
        e.emit(I::LocalSet(cursor));

        // val_len + val
        match sl.field.ty {
            StorageType::U64 => {
                let vloc = scope.scalar_val_locals[idx].unwrap();
                e.emit(I::LocalGet(cursor));
                e.emit(I::I32Const(16));
                e.emit(I::I32Store(mem(0, 0)));
                e.emit(I::LocalGet(cursor));
                e.emit(I::LocalGet(vloc));
                e.emit(I::I64Store(mem(4, 0)));
                e.emit(I::LocalGet(cursor));
                e.emit(I::I64Const(0));
                e.emit(I::I64Store(mem(12, 0)));
                e.emit(I::LocalGet(cursor));
                e.emit(I::I32Const(20));
                e.emit(I::I32Add);
                e.emit(I::LocalSet(cursor));
            }
            StorageType::PoolPair | StorageType::LiquidityPool => {
                let size = sl.field.ty.byte_len() as i32;
                e.emit(I::LocalGet(cursor));
                e.emit(I::I32Const(size));
                e.emit(I::I32Store(mem(0, 0)));
                e.emit(I::LocalGet(cursor));
                e.emit(I::I32Const(4));
                e.emit(I::I32Add);
                e.emit(I::I32Const(sl.val_ptr as i32));
                e.emit(I::I32Const(size));
                e.emit(I::MemoryCopy {
                    src_mem: 0,
                    dst_mem: 0,
                });
                e.emit(I::LocalGet(cursor));
                e.emit(I::I32Const(4 + size));
                e.emit(I::I32Add);
                e.emit(I::LocalSet(cursor));
            }
        }

        e.emit(I::End);
    }

    // 4. Append return data bytes.
    match ret_ty {
        Type::Void => {}
        Type::U64 => {
            let rl = ret_local.unwrap();
            e.emit(I::LocalGet(cursor));
            e.emit(I::LocalGet(rl));
            e.emit(I::I64Store(mem(0, 0)));
            e.emit(I::LocalGet(cursor));
            e.emit(I::I64Const(0));
            e.emit(I::I64Store(mem(8, 0)));
            e.emit(I::LocalGet(cursor));
            e.emit(I::I32Const(16));
            e.emit(I::I32Add);
            e.emit(I::LocalSet(cursor));
        }
        Type::Bool => {
            let rl = ret_local.unwrap();
            e.emit(I::LocalGet(cursor));
            e.emit(I::LocalGet(rl));
            e.emit(I::I64ExtendI32U);
            e.emit(I::I64Store(mem(0, 0)));
            e.emit(I::LocalGet(cursor));
            e.emit(I::I64Const(0));
            e.emit(I::I64Store(mem(8, 0)));
            e.emit(I::LocalGet(cursor));
            e.emit(I::I32Const(16));
            e.emit(I::I32Add);
            e.emit(I::LocalSet(cursor));
        }
        Type::U128 | Type::Bytes => {
            let size = if ret_ty == Type::U128 {
                16
            } else {
                scope.bytes_len as i32
            };
            let rl = ret_local.unwrap();
            e.emit(I::LocalGet(cursor));
            e.emit(I::LocalGet(rl));
            e.emit(I::I32Const(size));
            e.emit(I::MemoryCopy {
                src_mem: 0,
                dst_mem: 0,
            });
            e.emit(I::LocalGet(cursor));
            e.emit(I::I32Const(size));
            e.emit(I::I32Add);
            e.emit(I::LocalSet(cursor));
        }
    }

    // Return $reply(cursor - REPLY_PTR)
    e.emit(I::LocalGet(cursor));
    e.emit(I::I32Const(REPLY_PTR as i32));
    e.emit(I::I32Sub);
    e.emit(I::Call(ctx.fn_reply));
    e.emit(I::Return);
}

fn emit_block(
    ctx: &CodegenCtx,
    e: &mut FuncEmitter,
    scope: &mut Scope,
    block: &Block,
    keep_tail: bool,
) -> Result<(), Diagnostic> {
    let saved_locals = scope.locals.clone();
    for stmt in &block.stmts {
        match stmt {
            Stmt::Let { name, value, span } => {
                let ty = ctx.checked.info.types[&span.offset];
                emit_expr(ctx, e, scope, value)?;
                let l = e.alloc_local(val_type(ty));
                e.emit(I::LocalSet(l));
                scope.locals.insert(name.clone(), (l, ty));
            }
            Stmt::Require { cond, message, .. } => {
                emit_expr(ctx, e, scope, cond)?;
                e.emit(I::I32Eqz);
                e.emit(I::If(BlockType::Empty));
                emit_fail_return(ctx, e, message);
                e.emit(I::End);
            }
            Stmt::Prove { .. } => {
                // Static proof obligation only; zero runtime bytecode overhead.
            }
            Stmt::StorageSet { field, value, .. } => {
                let idx = ctx.storage_index[field];
                let vloc = scope.scalar_val_locals[idx].unwrap();
                emit_expr(ctx, e, scope, value)?;
                e.emit(I::LocalSet(vloc));
                e.emit(I::I32Const(1));
                e.emit(I::LocalSet(scope.dirty_locals[idx]));
            }
            Stmt::TransferSelf { amount, .. } => {
                let amt = e.alloc_local(ValType::I64);
                let dst = e.alloc_local(ValType::I32);
                emit_expr(ctx, e, scope, amount)?;
                e.emit(I::LocalSet(amt));

                e.emit(I::LocalGet(scope.out_count));
                e.emit(I::I32Const(MAX_OUTGOING as i32));
                e.emit(I::I32GeU);
                e.emit(I::If(BlockType::Empty));
                emit_fail_return(ctx, e, ERR_TOO_MANY_TRANSFERS);
                e.emit(I::End);

                // dst = REPLY_PTR + 16 + out_count * 48
                e.emit(I::I32Const((REPLY_PTR + 16) as i32));
                e.emit(I::LocalGet(scope.out_count));
                e.emit(I::I32Const(48));
                e.emit(I::I32Mul);
                e.emit(I::I32Add);
                e.emit(I::LocalTee(dst));

                // Copy 32-byte `myself` AlkaneId from CTX_PTR.
                e.emit(I::I32Const(ctx.ctx_ptr as i32));
                e.emit(I::I32Const(32));
                e.emit(I::MemoryCopy {
                    src_mem: 0,
                    dst_mem: 0,
                });

                // Write 16-byte LE u128 amount at dst + 32.
                e.emit(I::LocalGet(dst));
                e.emit(I::LocalGet(amt));
                e.emit(I::I64Store(mem(32, 3)));
                e.emit(I::LocalGet(dst));
                e.emit(I::I64Const(0));
                e.emit(I::I64Store(mem(40, 3)));

                e.emit(I::LocalGet(scope.out_count));
                e.emit(I::I32Const(1));
                e.emit(I::I32Add);
                e.emit(I::LocalSet(scope.out_count));
            }
            Stmt::Return { value, .. } => {
                if scope.is_handler {
                    let ret_local = match value {
                        Some(expr) => {
                            let ty = scope.fn_ret;
                            emit_expr(ctx, e, scope, expr)?;
                            if ty == Type::Void {
                                None
                            } else {
                                let l = e.alloc_local(val_type(ty));
                                e.emit(I::LocalSet(l));
                                Some(l)
                            }
                        }
                        None => None,
                    };
                    emit_finalize_reply(ctx, e, scope, scope.fn_ret, ret_local);
                } else {
                    if let Some(expr) = value {
                        emit_expr(ctx, e, scope, expr)?;
                    }
                    e.emit(I::Return);
                }
            }
            Stmt::Expr { expr, .. } => {
                let ty = scope.expr_type(ctx, expr);
                emit_expr(ctx, e, scope, expr)?;
                if ty != Type::Void {
                    e.emit(I::Drop);
                }
            }
        }
    }
    if let Some(tail) = &block.tail {
        let ty = scope.expr_type(ctx, tail);
        emit_expr(ctx, e, scope, tail)?;
        if !keep_tail && ty != Type::Void {
            e.emit(I::Drop);
        }
    }
    scope.locals = saved_locals;
    Ok(())
}

fn emit_expr(
    ctx: &CodegenCtx,
    e: &mut FuncEmitter,
    scope: &mut Scope,
    expr: &Expr,
) -> Result<(), Diagnostic> {
    match expr {
        Expr::Int(v, _) => e.emit(I::I64Const(*v as i64)),
        Expr::Bool(b, _) => e.emit(I::I32Const(if *b { 1 } else { 0 })),
        Expr::Ident(name, span) => {
            if let Some((idx, _)) = scope.locals.get(name) {
                e.emit(I::LocalGet(*idx));
            } else if let Some(val) = ctx.checked.consts_by_name.get(name) {
                e.emit(I::I64Const(*val as i64));
            } else if scope.is_handler && ctx.storage_index.contains_key(name) {
                emit_expr(
                    ctx,
                    e,
                    scope,
                    &Expr::StorageGet {
                        field: name.clone(),
                        span: *span,
                    },
                )?;
            } else {
                return Err(Diagnostic::new(
                    *span,
                    format!("unknown identifier `{name}`"),
                ));
            }
        }
        Expr::Unary {
            op: UnaryOp::Not,
            expr,
            ..
        } => {
            emit_expr(ctx, e, scope, expr)?;
            e.emit(I::I32Eqz);
        }
        Expr::Binary { op, lhs, rhs, .. } => match op {
            BinOp::And => {
                emit_expr(ctx, e, scope, lhs)?;
                e.emit(I::If(BlockType::Result(ValType::I32)));
                emit_expr(ctx, e, scope, rhs)?;
                e.emit(I::Else);
                e.emit(I::I32Const(0));
                e.emit(I::End);
            }
            BinOp::Or => {
                emit_expr(ctx, e, scope, lhs)?;
                e.emit(I::If(BlockType::Result(ValType::I32)));
                e.emit(I::I32Const(1));
                e.emit(I::Else);
                emit_expr(ctx, e, scope, rhs)?;
                e.emit(I::End);
            }
            BinOp::Implies => {
                emit_expr(ctx, e, scope, lhs)?;
                e.emit(I::If(BlockType::Result(ValType::I32)));
                emit_expr(ctx, e, scope, rhs)?;
                e.emit(I::Else);
                e.emit(I::I32Const(1));
                e.emit(I::End);
            }
            BinOp::Add => {
                let l = e.alloc_local(ValType::I64);
                let r = e.alloc_local(ValType::I64);
                let sum = e.alloc_local(ValType::I64);
                emit_expr(ctx, e, scope, lhs)?;
                e.emit(I::LocalSet(l));
                emit_expr(ctx, e, scope, rhs)?;
                e.emit(I::LocalSet(r));
                e.emit(I::LocalGet(l));
                e.emit(I::LocalGet(r));
                e.emit(I::I64Add);
                e.emit(I::LocalTee(sum));
                e.emit(I::LocalGet(l));
                e.emit(I::I64LtU);
                e.emit(I::If(BlockType::Empty));
                emit_checked_fail(ctx, e, scope, ERR_OVERFLOW);
                e.emit(I::End);
                e.emit(I::LocalGet(sum));
            }
            BinOp::Sub => {
                let l = e.alloc_local(ValType::I64);
                let r = e.alloc_local(ValType::I64);
                emit_expr(ctx, e, scope, lhs)?;
                e.emit(I::LocalSet(l));
                emit_expr(ctx, e, scope, rhs)?;
                e.emit(I::LocalSet(r));
                e.emit(I::LocalGet(l));
                e.emit(I::LocalGet(r));
                e.emit(I::I64LtU);
                e.emit(I::If(BlockType::Empty));
                emit_checked_fail(ctx, e, scope, ERR_UNDERFLOW);
                e.emit(I::End);
                e.emit(I::LocalGet(l));
                e.emit(I::LocalGet(r));
                e.emit(I::I64Sub);
            }
            BinOp::Mul => {
                let l = e.alloc_local(ValType::I64);
                let r = e.alloc_local(ValType::I64);
                let prod = e.alloc_local(ValType::I64);
                emit_expr(ctx, e, scope, lhs)?;
                e.emit(I::LocalSet(l));
                emit_expr(ctx, e, scope, rhs)?;
                e.emit(I::LocalSet(r));
                e.emit(I::LocalGet(l));
                e.emit(I::LocalGet(r));
                e.emit(I::I64Mul);
                e.emit(I::LocalSet(prod));
                e.emit(I::LocalGet(r));
                e.emit(I::I64Const(0));
                e.emit(I::I64Ne);
                e.emit(I::If(BlockType::Empty));
                e.emit(I::LocalGet(prod));
                e.emit(I::LocalGet(r));
                e.emit(I::I64DivU);
                e.emit(I::LocalGet(l));
                e.emit(I::I64Ne);
                e.emit(I::If(BlockType::Empty));
                emit_checked_fail(ctx, e, scope, ERR_OVERFLOW);
                e.emit(I::End);
                e.emit(I::End);
                e.emit(I::LocalGet(prod));
            }
            BinOp::Div | BinOp::Rem => {
                let l = e.alloc_local(ValType::I64);
                let r = e.alloc_local(ValType::I64);
                emit_expr(ctx, e, scope, lhs)?;
                e.emit(I::LocalSet(l));
                emit_expr(ctx, e, scope, rhs)?;
                e.emit(I::LocalTee(r));
                e.emit(I::I64Eqz);
                e.emit(I::If(BlockType::Empty));
                emit_checked_fail(ctx, e, scope, ERR_DIV_ZERO);
                e.emit(I::End);
                e.emit(I::LocalGet(l));
                e.emit(I::LocalGet(r));
                e.emit(if matches!(op, BinOp::Div) {
                    I::I64DivU
                } else {
                    I::I64RemU
                });
            }
            _ => {
                let lt = scope.expr_type(ctx, lhs);
                emit_expr(ctx, e, scope, lhs)?;
                emit_expr(ctx, e, scope, rhs)?;
                match op {
                    BinOp::Eq => e.emit(if lt == Type::Bool { I::I32Eq } else { I::I64Eq }),
                    BinOp::Ne => e.emit(if lt == Type::Bool { I::I32Ne } else { I::I64Ne }),
                    BinOp::Lt => e.emit(I::I64LtU),
                    BinOp::Le => e.emit(I::I64LeU),
                    BinOp::Gt => e.emit(I::I64GtU),
                    BinOp::Ge => e.emit(I::I64GeU),
                    BinOp::Add
                    | BinOp::Sub
                    | BinOp::Mul
                    | BinOp::Div
                    | BinOp::Rem
                    | BinOp::And
                    | BinOp::Or
                    | BinOp::Implies => unreachable!(),
                }
            }
        },
        Expr::If {
            cond,
            then_branch,
            else_branch,
            ..
        } => {
            let ty = scope.expr_type(ctx, expr);
            let bt = match ty {
                Type::Void => BlockType::Empty,
                other => BlockType::Result(val_type(other)),
            };
            emit_expr(ctx, e, scope, cond)?;
            e.emit(I::If(bt));
            emit_block(ctx, e, scope, then_branch, ty != Type::Void)?;
            if let Some(eb) = else_branch {
                e.emit(I::Else);
                emit_block(ctx, e, scope, eb, ty != Type::Void)?;
            }
            e.emit(I::End);
        }
        Expr::Call { name, args, .. } => {
            for arg in args {
                emit_expr(ctx, e, scope, arg)?;
            }
            let target = ctx.pure_fn_indices[name];
            let ret_ty = ctx.checked.fn_sigs[name].1;
            e.emit(I::Call(target));
            emit_propagate_pure_err(ctx, e, scope, ret_ty);
        }
        Expr::Old { span, .. } | Expr::TransferredSelf(span) => {
            return Err(Diagnostic::new(
                *span,
                "rule vocabulary has no runtime value",
            ));
        }
        Expr::BlockHeight(_) => {
            // alloc_zero_buffer embeds the 4-byte LE capacity (8) at ptr - 4.
            let ptr = ctx
                .height_ptr
                .expect("height buffer allocated for intrinsic");
            e.emit(I::I32Const(ptr as i32));
            e.emit(I::Call(HEIGHT_IMPORT));
            e.emit(I::I32Const(ptr as i32));
            e.emit(I::I64Load(mem(0, 3)));
        }
        Expr::StorageIsEmpty { field, .. } => {
            let idx = ctx.storage_index[field];
            let sl = &ctx.storage_layouts[idx];
            e.emit(I::LocalGet(scope.dirty_locals[idx]));
            e.emit(I::If(BlockType::Result(ValType::I32)));
            e.emit(I::I32Const(0));
            e.emit(I::Else);
            e.emit(I::I32Const(sl.key_ptr as i32));
            e.emit(I::Call(ctx.fn_storage_size));
            e.emit(I::I32Eqz);
            e.emit(I::End);
        }
        Expr::StorageGet { field, .. } => {
            let idx = ctx.storage_index[field];
            let sl = &ctx.storage_layouts[idx];
            let vloc = scope.scalar_val_locals[idx].unwrap();
            let sz = e.alloc_local(ValType::I32);

            e.emit(I::LocalGet(scope.dirty_locals[idx]));
            e.emit(I::If(BlockType::Result(ValType::I64)));
            e.emit(I::LocalGet(vloc));
            e.emit(I::Else);
            e.emit(I::I32Const(sl.key_ptr as i32));
            e.emit(I::Call(ctx.fn_storage_size));
            e.emit(I::LocalTee(sz));
            e.emit(I::I32Eqz);
            e.emit(I::If(BlockType::Result(ValType::I64)));
            e.emit(I::I64Const(0));
            e.emit(I::Else);
            e.emit(I::LocalGet(sz));
            e.emit(I::I32Const(16));
            e.emit(I::I32Ne);
            e.emit(I::If(BlockType::Empty));
            emit_fail_return(ctx, e, ERR_INVALID_STORAGE);
            e.emit(I::End);
            emit_storage_load(ctx, e, sl, ERR_INVALID_STORAGE);
            e.emit(I::I32Const(sl.val_ptr as i32));
            e.emit(I::Call(ctx.fn_fits_u64));
            e.emit(I::I32Eqz);
            e.emit(I::If(BlockType::Empty));
            emit_fail_return(ctx, e, ERR_INVALID_STORAGE);
            e.emit(I::End);
            e.emit(I::I32Const(sl.val_ptr as i32));
            e.emit(I::I64Load(mem(0, 3)));
            e.emit(I::End);
            e.emit(I::End);
        }
        Expr::PoolSeed {
            field, max_reserve, ..
        } => {
            emit_pool_seed(ctx, e, scope, field, max_reserve)?;
        }
        Expr::PoolReadState { field, .. } => {
            emit_pool_read_state(ctx, e, scope, field);
        }
        Expr::PoolQuoteWith {
            field,
            dir,
            amount_in,
            max_reserve,
            quote_fn,
            ..
        } => {
            emit_pool_quote(ctx, e, scope, field, dir, amount_in, max_reserve, quote_fn)?;
        }
        Expr::PoolSwapWith {
            field,
            min_out,
            max_reserve,
            quote_fn,
            ..
        } => {
            emit_pool_swap(ctx, e, scope, field, min_out, max_reserve, quote_fn)?;
        }
    }
    Ok(())
}

fn emit_pool_validate_reserves(
    ctx: &CodegenCtx,
    e: &mut FuncEmitter,
    val_ptr: u32,
    max_reserve_local: Option<u32>,
) {
    let same_id = ctx.fn_same_id.unwrap();
    let valid_asset = ctx.fn_valid_asset.unwrap();

    // Distinct assets, both in allowed Alkanes namespaces, neither is `myself`.
    e.emit(I::I32Const(val_ptr as i32));
    e.emit(I::I32Const((val_ptr + 48) as i32));
    e.emit(I::Call(same_id));
    e.emit(I::I32Const(val_ptr as i32));
    e.emit(I::Call(valid_asset));
    e.emit(I::I32Const((val_ptr + 48) as i32));
    e.emit(I::Call(valid_asset));
    e.emit(I::I32And);
    e.emit(I::I32Eqz);
    e.emit(I::I32Or);
    e.emit(I::If(BlockType::Empty));
    emit_fail_return(ctx, e, ERR_INVALID_ASSETS);
    e.emit(I::End);

    // Check both reserves fit in u64, are > 0, and (if bounded) <= max_reserve.
    for amt_off in [32u32, 80u32] {
        let amt_ptr = val_ptr + amt_off;
        e.emit(I::I32Const(amt_ptr as i32));
        e.emit(I::Call(ctx.fn_fits_u64));
        e.emit(I::I32Eqz);
        e.emit(I::I32Const(amt_ptr as i32));
        e.emit(I::I64Load(mem(0, 3)));
        e.emit(I::I64Eqz);
        e.emit(I::I32Or);
        if let Some(max_loc) = max_reserve_local {
            e.emit(I::I32Const(amt_ptr as i32));
            e.emit(I::I64Load(mem(0, 3)));
            e.emit(I::LocalGet(max_loc));
            e.emit(I::I64GtU);
            e.emit(I::I32Or);
        }
        e.emit(I::If(BlockType::Empty));
        emit_fail_return(ctx, e, ERR_INVALID_AMOUNT);
        e.emit(I::End);
    }
}

// The host must fill the requested buffer and preserve its length. Re-arm
// the length on every load, including after a rejected call on the same VM.
fn emit_storage_load(ctx: &CodegenCtx, e: &mut FuncEmitter, sl: &StorageLayout, error: &str) {
    let size = sl.field.ty.byte_len() as i32;
    e.insns.extend([
        I::I32Const(sl.val_len_ptr as i32),
        I::I32Const(size),
        I::I32Store(mem(0, 2)),
        I::I32Const(sl.key_ptr as i32),
        I::I32Const(sl.val_ptr as i32),
        I::Call(ctx.fn_storage_load),
        I::I32Const(sl.val_ptr as i32),
        I::I32Ne,
        I::I32Const(sl.val_len_ptr as i32),
        I::I32Load(mem(0, 2)),
        I::I32Const(size),
        I::I32Ne,
        I::I32Or,
        I::If(BlockType::Empty),
    ]);
    emit_fail_return(ctx, e, error);
    e.emit(I::End);
}

fn emit_pool_load(
    ctx: &CodegenCtx,
    e: &mut FuncEmitter,
    scope: &Scope,
    idx: usize,
    max_reserve_local: Option<u32>,
) {
    let sl = &ctx.storage_layouts[idx];
    e.emit(I::LocalGet(scope.dirty_locals[idx]));
    e.emit(I::I32Eqz);
    e.emit(I::If(BlockType::Empty));
    e.emit(I::I32Const(sl.key_ptr as i32));
    e.emit(I::Call(ctx.fn_storage_size));
    e.emit(I::I32Const(96));
    e.emit(I::I32Ne);
    e.emit(I::If(BlockType::Empty));
    emit_fail_return(ctx, e, ERR_INVALID_POOL);
    e.emit(I::End);
    emit_storage_load(ctx, e, sl, ERR_INVALID_POOL);
    e.emit(I::End);
    emit_pool_validate_reserves(ctx, e, sl.val_ptr, max_reserve_local);
}

fn emit_pool_seed(
    ctx: &CodegenCtx,
    e: &mut FuncEmitter,
    scope: &mut Scope,
    field: &str,
    max_reserve: &Expr,
) -> Result<(), Diagnostic> {
    let idx = ctx.storage_index[field];
    let sl = &ctx.storage_layouts[idx];
    let max_loc = e.alloc_local(ValType::I64);
    emit_expr(ctx, e, scope, max_reserve)?;
    e.emit(I::LocalSet(max_loc));

    // Prevent double-crediting incoming assets across multiple pool ops in one call.
    e.emit(I::LocalGet(scope.pool_consumed));
    e.emit(I::If(BlockType::Empty));
    emit_fail_return(ctx, e, ERR_INVALID_ASSETS);
    e.emit(I::End);

    // Must receive exactly 2 incoming alkanes.
    e.emit(I::I32Const((ctx.ctx_ptr + 80) as i32));
    e.emit(I::I32Load(mem(0, 2)));
    e.emit(I::I32Const(2));
    e.emit(I::I32Ne);
    e.emit(I::If(BlockType::Empty));
    emit_fail_return(ctx, e, ERR_INVALID_ASSETS);
    e.emit(I::End);

    // Must not already be initialized.
    e.emit(I::LocalGet(scope.dirty_locals[idx]));
    e.emit(I::I32Const(sl.key_ptr as i32));
    e.emit(I::Call(ctx.fn_storage_size));
    e.emit(I::I32Or);
    e.emit(I::If(BlockType::Empty));
    emit_fail_return(ctx, e, ERR_ALREADY_INIT);
    e.emit(I::End);

    // Copy both 48-byte incoming transfer records into pool buffer.
    e.emit(I::I32Const(sl.val_ptr as i32));
    e.emit(I::I32Const((ctx.ctx_ptr + 96) as i32));
    e.emit(I::I32Const(96));
    e.emit(I::MemoryCopy {
        src_mem: 0,
        dst_mem: 0,
    });

    emit_pool_validate_reserves(ctx, e, sl.val_ptr, Some(max_loc));
    e.emit(I::I32Const(1));
    e.emit(I::LocalSet(scope.dirty_locals[idx]));
    e.emit(I::I32Const(1));
    e.emit(I::LocalSet(scope.pool_consumed));
    Ok(())
}

fn emit_pool_read_state(ctx: &CodegenCtx, e: &mut FuncEmitter, scope: &Scope, field: &str) {
    let idx = ctx.storage_index[field];
    let sl = &ctx.storage_layouts[idx];
    emit_pool_load(ctx, e, scope, idx, None);
    e.emit(I::I32Const(sl.val_ptr as i32));
}

#[allow(clippy::too_many_arguments)]
fn emit_pool_quote(
    ctx: &CodegenCtx,
    e: &mut FuncEmitter,
    scope: &mut Scope,
    field: &str,
    dir_expr: &Expr,
    dx_expr: &Expr,
    max_reserve_expr: &Expr,
    quote_fn: &str,
) -> Result<(), Diagnostic> {
    let idx = ctx.storage_index[field];
    let sl = &ctx.storage_layouts[idx];
    let dir = e.alloc_local(ValType::I64);
    let dx = e.alloc_local(ValType::I64);
    let max_loc = e.alloc_local(ValType::I64);
    let src = e.alloc_local(ValType::I32);
    let dst = e.alloc_local(ValType::I32);
    let x = e.alloc_local(ValType::I64);
    let y = e.alloc_local(ValType::I64);
    let out = e.alloc_local(ValType::I64);

    emit_expr(ctx, e, scope, dir_expr)?;
    e.emit(I::LocalSet(dir));
    emit_expr(ctx, e, scope, dx_expr)?;
    e.emit(I::LocalSet(dx));
    emit_expr(ctx, e, scope, max_reserve_expr)?;
    e.emit(I::LocalSet(max_loc));

    emit_pool_load(ctx, e, scope, idx, Some(max_loc));

    // dir must be 0 or 1.
    e.emit(I::LocalGet(dir));
    e.emit(I::I64Const(1));
    e.emit(I::I64GtU);
    e.emit(I::If(BlockType::Empty));
    emit_fail_return(ctx, e, ERR_INVALID_INPUT);
    e.emit(I::End);

    // Select source and destination reserves.
    e.emit(I::I32Const((sl.val_ptr + 48) as i32));
    e.emit(I::I32Const(sl.val_ptr as i32));
    e.emit(I::LocalGet(dir));
    e.emit(I::I32WrapI64);
    e.emit(I::Select);
    e.emit(I::LocalSet(src));

    e.emit(I::I32Const(sl.val_ptr as i32));
    e.emit(I::I32Const((sl.val_ptr + 48) as i32));
    e.emit(I::LocalGet(dir));
    e.emit(I::I32WrapI64);
    e.emit(I::Select);
    e.emit(I::LocalSet(dst));

    e.emit(I::LocalGet(src));
    e.emit(I::I64Load(mem(32, 3)));
    e.emit(I::LocalSet(x));
    e.emit(I::LocalGet(dst));
    e.emit(I::I64Load(mem(32, 3)));
    e.emit(I::LocalSet(y));

    // Validate dx > 0, dx <= max, x + dx does not wrap, x + dx <= max.
    e.emit(I::LocalGet(dx));
    e.emit(I::I64Eqz);
    e.emit(I::LocalGet(dx));
    e.emit(I::LocalGet(max_loc));
    e.emit(I::I64GtU);
    e.emit(I::I32Or);
    e.emit(I::LocalGet(x));
    e.emit(I::LocalGet(dx));
    e.emit(I::I64Add);
    e.emit(I::LocalGet(x));
    e.emit(I::I64LtU);
    e.emit(I::I32Or);
    e.emit(I::LocalGet(x));
    e.emit(I::LocalGet(dx));
    e.emit(I::I64Add);
    e.emit(I::LocalGet(max_loc));
    e.emit(I::I64GtU);
    e.emit(I::I32Or);
    e.emit(I::If(BlockType::Empty));
    emit_fail_return(ctx, e, ERR_INVALID_AMOUNT);
    e.emit(I::End);

    // Invoke compiled Rattle pure quote_math(x, y, dx).
    e.emit(I::LocalGet(x));
    e.emit(I::LocalGet(y));
    e.emit(I::LocalGet(dx));
    e.emit(I::Call(ctx.pure_fn_indices[quote_fn]));
    emit_propagate_pure_err(ctx, e, scope, Type::U64);
    e.emit(I::LocalTee(out));
    e.emit(I::LocalGet(y));
    e.emit(I::I64GeU);
    e.emit(I::If(BlockType::Empty));
    emit_fail_return(ctx, e, ERR_INVALID_POOL);
    e.emit(I::End);

    e.emit(I::LocalGet(out));
    Ok(())
}

fn emit_pool_swap(
    ctx: &CodegenCtx,
    e: &mut FuncEmitter,
    scope: &mut Scope,
    field: &str,
    min_out_expr: &Expr,
    max_reserve_expr: &Expr,
    quote_fn: &str,
) -> Result<(), Diagnostic> {
    let idx = ctx.storage_index[field];
    let sl = &ctx.storage_layouts[idx];
    let same_id = ctx.fn_same_id.unwrap();
    let min_out = e.alloc_local(ValType::I64);
    let max_loc = e.alloc_local(ValType::I64);
    let dir = e.alloc_local(ValType::I32);
    let src = e.alloc_local(ValType::I32);
    let dst = e.alloc_local(ValType::I32);
    let x = e.alloc_local(ValType::I64);
    let y = e.alloc_local(ValType::I64);
    let dx = e.alloc_local(ValType::I64);
    let out = e.alloc_local(ValType::I64);
    let out_ptr = e.alloc_local(ValType::I32);

    emit_expr(ctx, e, scope, min_out_expr)?;
    e.emit(I::LocalSet(min_out));
    emit_expr(ctx, e, scope, max_reserve_expr)?;
    e.emit(I::LocalSet(max_loc));

    // Prevent double-crediting the incoming deposit across multiple swaps in one call.
    e.emit(I::LocalGet(scope.pool_consumed));
    e.emit(I::If(BlockType::Empty));
    emit_fail_return(ctx, e, ERR_INVALID_ASSETS);
    e.emit(I::End);

    // Must receive exactly 1 incoming alkane.
    e.emit(I::I32Const((ctx.ctx_ptr + 80) as i32));
    e.emit(I::I32Load(mem(0, 2)));
    e.emit(I::I32Const(1));
    e.emit(I::I32Ne);
    e.emit(I::If(BlockType::Empty));
    emit_fail_return(ctx, e, ERR_INVALID_ASSETS);
    e.emit(I::End);

    emit_pool_load(ctx, e, scope, idx, Some(max_loc));

    // Incoming asset determines swap direction: matches B -> dir=1, matches A -> dir=0.
    e.emit(I::I32Const((ctx.ctx_ptr + 96) as i32));
    e.emit(I::I32Const((sl.val_ptr + 48) as i32));
    e.emit(I::Call(same_id));
    e.emit(I::LocalTee(dir));
    e.emit(I::I32Const((ctx.ctx_ptr + 96) as i32));
    e.emit(I::I32Const(sl.val_ptr as i32));
    e.emit(I::Call(same_id));
    e.emit(I::I32Or);
    e.emit(I::I32Eqz);
    e.emit(I::If(BlockType::Empty));
    emit_fail_return(ctx, e, ERR_INVALID_ASSETS);
    e.emit(I::End);

    // min_out must be > 0 and <= max_reserve.
    e.emit(I::LocalGet(min_out));
    e.emit(I::I64Eqz);
    e.emit(I::LocalGet(min_out));
    e.emit(I::LocalGet(max_loc));
    e.emit(I::I64GtU);
    e.emit(I::I32Or);
    e.emit(I::If(BlockType::Empty));
    emit_fail_return(ctx, e, ERR_INVALID_AMOUNT);
    e.emit(I::End);

    // Load incoming dx at CTX_PTR + 96 + 32 = CTX_PTR + 128.
    e.emit(I::I32Const((ctx.ctx_ptr + 128) as i32));
    e.emit(I::Call(ctx.fn_fits_u64));
    e.emit(I::I32Eqz);
    e.emit(I::If(BlockType::Empty));
    emit_fail_return(ctx, e, ERR_INVALID_AMOUNT);
    e.emit(I::End);
    e.emit(I::I32Const((ctx.ctx_ptr + 128) as i32));
    e.emit(I::I64Load(mem(0, 3)));
    e.emit(I::LocalSet(dx));

    e.emit(I::I32Const((sl.val_ptr + 48) as i32));
    e.emit(I::I32Const(sl.val_ptr as i32));
    e.emit(I::LocalGet(dir));
    e.emit(I::Select);
    e.emit(I::LocalSet(src));

    e.emit(I::I32Const(sl.val_ptr as i32));
    e.emit(I::I32Const((sl.val_ptr + 48) as i32));
    e.emit(I::LocalGet(dir));
    e.emit(I::Select);
    e.emit(I::LocalSet(dst));

    e.emit(I::LocalGet(src));
    e.emit(I::I64Load(mem(32, 3)));
    e.emit(I::LocalSet(x));
    e.emit(I::LocalGet(dst));
    e.emit(I::I64Load(mem(32, 3)));
    e.emit(I::LocalSet(y));

    // Validate dx > 0, dx <= max, x + dx no wrap and <= max.
    e.emit(I::LocalGet(dx));
    e.emit(I::I64Eqz);
    e.emit(I::LocalGet(dx));
    e.emit(I::LocalGet(max_loc));
    e.emit(I::I64GtU);
    e.emit(I::I32Or);
    e.emit(I::LocalGet(x));
    e.emit(I::LocalGet(dx));
    e.emit(I::I64Add);
    e.emit(I::LocalGet(x));
    e.emit(I::I64LtU);
    e.emit(I::I32Or);
    e.emit(I::LocalGet(x));
    e.emit(I::LocalGet(dx));
    e.emit(I::I64Add);
    e.emit(I::LocalGet(max_loc));
    e.emit(I::I64GtU);
    e.emit(I::I32Or);
    e.emit(I::If(BlockType::Empty));
    emit_fail_return(ctx, e, ERR_INVALID_AMOUNT);
    e.emit(I::End);

    // Compute payout with compiled Rattle quote_math(x, y, dx).
    e.emit(I::LocalGet(x));
    e.emit(I::LocalGet(y));
    e.emit(I::LocalGet(dx));
    e.emit(I::Call(ctx.pure_fn_indices[quote_fn]));
    emit_propagate_pure_err(ctx, e, scope, Type::U64);
    e.emit(I::LocalTee(out));
    e.emit(I::LocalGet(y));
    e.emit(I::I64GeU);
    e.emit(I::If(BlockType::Empty));
    emit_fail_return(ctx, e, ERR_INVALID_POOL);
    e.emit(I::End);

    // Slippage check: out >= min_out.
    e.emit(I::LocalGet(out));
    e.emit(I::LocalGet(min_out));
    e.emit(I::I64LtU);
    e.emit(I::If(BlockType::Empty));
    emit_fail_return(ctx, e, ERR_SLIPPAGE);
    e.emit(I::End);

    // Update reserves in pool buffer and mark dirty.
    e.emit(I::LocalGet(src));
    e.emit(I::LocalGet(x));
    e.emit(I::LocalGet(dx));
    e.emit(I::I64Add);
    e.emit(I::I64Store(mem(32, 3)));

    e.emit(I::LocalGet(dst));
    e.emit(I::LocalGet(y));
    e.emit(I::LocalGet(out));
    e.emit(I::I64Sub);
    e.emit(I::I64Store(mem(32, 3)));

    e.emit(I::I32Const(1));
    e.emit(I::LocalSet(scope.dirty_locals[idx]));

    // Emit outgoing transfer of output asset.
    e.emit(I::LocalGet(scope.out_count));
    e.emit(I::I32Const(MAX_OUTGOING as i32));
    e.emit(I::I32GeU);
    e.emit(I::If(BlockType::Empty));
    emit_fail_return(ctx, e, ERR_TOO_MANY_TRANSFERS);
    e.emit(I::End);

    e.emit(I::I32Const((REPLY_PTR + 16) as i32));
    e.emit(I::LocalGet(scope.out_count));
    e.emit(I::I32Const(48));
    e.emit(I::I32Mul);
    e.emit(I::I32Add);
    e.emit(I::LocalTee(out_ptr));

    e.emit(I::LocalGet(dst));
    e.emit(I::I32Const(32));
    e.emit(I::MemoryCopy {
        src_mem: 0,
        dst_mem: 0,
    });

    e.emit(I::LocalGet(out_ptr));
    e.emit(I::LocalGet(out));
    e.emit(I::I64Store(mem(32, 3)));
    e.emit(I::LocalGet(out_ptr));
    e.emit(I::I64Const(0));
    e.emit(I::I64Store(mem(40, 3)));

    e.emit(I::LocalGet(scope.out_count));
    e.emit(I::I32Const(1));
    e.emit(I::I32Add);
    e.emit(I::LocalSet(scope.out_count));
    e.emit(I::I32Const(1));
    e.emit(I::LocalSet(scope.pool_consumed));

    e.emit(I::LocalGet(out));
    Ok(())
}

fn emit_execute(ctx: &CodegenCtx, opcode_fns: &[&FnDef]) -> Function {
    let mut e = FuncEmitter::new(0);
    let len = e.alloc_local(ValType::I32);
    let end = e.alloc_local(ValType::I32);
    let inc_count = e.alloc_local(ValType::I32);
    let args = e.alloc_local(ValType::I32);
    let op = e.alloc_local(ValType::I32);
    let scan = e.alloc_local(ValType::I32);

    // Clear pure-helper error slot and full reply buffer before each call.
    e.emit(I::I32Const(PURE_ERR_PTR as i32));
    e.emit(I::I32Const(0));
    e.emit(I::I32Store(mem(0, 2)));
    e.emit(I::I32Const(REPLY_PTR as i32));
    e.emit(I::I32Const(0));
    e.emit(I::I32Const(ctx.reply_len as i32));
    e.emit(I::MemoryFill(0));

    // Request and validate context length: multiple of 16, in [112, MAX_CTX_LEN].
    e.emit(I::Call(ctx.fn_ctx_size));
    e.emit(I::LocalTee(len));
    e.emit(I::I32Const(15));
    e.emit(I::I32And);
    e.emit(I::LocalGet(len));
    e.emit(I::I32Const(112));
    e.emit(I::I32LtU);
    e.emit(I::I32Or);
    e.emit(I::LocalGet(len));
    e.emit(I::I32Const(MAX_CTX_LEN as i32));
    e.emit(I::I32GtU);
    e.emit(I::I32Or);
    e.emit(I::If(BlockType::Empty));
    emit_fail_return(ctx, &mut e, ERR_INVALID_INPUT);
    e.emit(I::End);

    // Load context at CTX_PTR (prefix length at CTX_LEN_PTR).
    e.emit(I::I32Const(ctx.ctx_len_ptr as i32));
    e.emit(I::LocalGet(len));
    e.emit(I::I32Store(mem(0, 2)));
    e.emit(I::I32Const(ctx.ctx_ptr as i32));
    e.emit(I::Call(ctx.fn_ctx_load));
    e.emit(I::I32Const(ctx.ctx_ptr as i32));
    e.emit(I::I32Ne);
    e.emit(I::I32Const(ctx.ctx_len_ptr as i32));
    e.emit(I::I32Load(mem(0, 2)));
    e.emit(I::LocalGet(len));
    e.emit(I::I32Ne);
    e.emit(I::I32Or);
    e.emit(I::If(BlockType::Empty));
    emit_fail_return(ctx, &mut e, ERR_INVALID_INPUT);
    e.emit(I::End);

    e.emit(I::I32Const(ctx.ctx_ptr as i32));
    e.emit(I::LocalGet(len));
    e.emit(I::I32Add);
    e.emit(I::LocalSet(end));

    // Read incoming_alkanes.len() at CTX_PTR + 80.
    e.emit(I::I32Const((ctx.ctx_ptr + 80) as i32));
    e.emit(I::Call(ctx.fn_fits_u32));
    e.emit(I::I32Eqz);
    e.emit(I::If(BlockType::Empty));
    emit_fail_return(ctx, &mut e, ERR_INVALID_ASSETS);
    e.emit(I::End);

    e.emit(I::I32Const((ctx.ctx_ptr + 80) as i32));
    e.emit(I::I32Load(mem(0, 2)));
    e.emit(I::LocalTee(inc_count));
    e.emit(I::I32Const(MAX_INCOMING as i32));
    e.emit(I::I32GtU);
    e.emit(I::If(BlockType::Empty));
    emit_fail_return(ctx, &mut e, ERR_INVALID_ASSETS);
    e.emit(I::End);

    // args = CTX_PTR + 96 + inc_count * 48
    e.emit(I::I32Const((ctx.ctx_ptr + 96) as i32));
    e.emit(I::LocalGet(inc_count));
    e.emit(I::I32Const(48));
    e.emit(I::I32Mul);
    e.emit(I::I32Add);
    e.emit(I::LocalTee(args));

    // Must contain at least 16 bytes for the opcode word.
    e.emit(I::I32Const(16));
    e.emit(I::I32Add);
    e.emit(I::LocalGet(end));
    e.emit(I::I32GtU);
    e.emit(I::If(BlockType::Empty));
    emit_fail_return(ctx, &mut e, ERR_INVALID_INPUT);
    e.emit(I::End);

    // Opcode must fit in u32.
    e.emit(I::LocalGet(args));
    e.emit(I::Call(ctx.fn_fits_u32));
    e.emit(I::I32Eqz);
    e.emit(I::If(BlockType::Empty));
    emit_fail_return(ctx, &mut e, ERR_UNKNOWN_OPCODE);
    e.emit(I::End);

    e.emit(I::LocalGet(args));
    e.emit(I::I32Load(mem(0, 2)));
    e.emit(I::LocalSet(op));

    // Dispatch to matching opcode handler.
    for f in opcode_fns {
        let opcode = f.opcode.unwrap();
        let expected_inc = f.incoming.unwrap_or(0);
        let nparams = f.params.len() as u32;
        let handler_idx = ctx.handler_fn_indices[&f.name];

        e.emit(I::LocalGet(op));
        e.emit(I::I32Const(opcode as i32));
        e.emit(I::I32Eq);
        e.emit(I::If(BlockType::Empty));

        // Verify exact incoming asset count.
        e.emit(I::LocalGet(inc_count));
        e.emit(I::I32Const(expected_inc as i32));
        e.emit(I::I32Ne);
        e.emit(I::If(BlockType::Empty));
        emit_fail_return(ctx, &mut e, ERR_INVALID_ASSETS);
        e.emit(I::End);

        // Verify exact parameter byte length and zero trailing padding.
        let required_bytes = 16 + 16 * nparams;
        e.emit(I::LocalGet(args));
        e.emit(I::I32Const(required_bytes as i32));
        e.emit(I::I32Add);
        e.emit(I::LocalTee(scan));
        e.emit(I::LocalGet(end));
        e.emit(I::I32GtU);
        e.emit(I::If(BlockType::Empty));
        if ctx
            .checked
            .info
            .pools
            .calls
            .get(&f.name)
            .is_some_and(|call| matches!(call.op, crate::liquidity::PoolOp::Initialize(_)))
        {
            // A CREATE with just the initializer opcode omits the optional
            // deadline. Its one missing word fits in the reserved context.
            e.emit(I::LocalGet(end));
            e.emit(I::I32Const(0));
            e.emit(I::I32Const(16));
            e.emit(I::MemoryFill(0));
            e.emit(I::LocalGet(end));
            e.emit(I::LocalSet(scan));
        } else {
            emit_fail_return(ctx, &mut e, ERR_INVALID_INPUT);
        }
        e.emit(I::End);

        e.emit(I::Block(BlockType::Empty));
        e.emit(I::Loop(BlockType::Empty));
        e.emit(I::LocalGet(scan));
        e.emit(I::LocalGet(end));
        e.emit(I::I32Eq);
        e.emit(I::BrIf(1));
        e.emit(I::LocalGet(scan));
        e.emit(I::I64Load(mem(0, 3)));
        e.emit(I::I64Const(0));
        e.emit(I::I64Ne);
        e.emit(I::If(BlockType::Empty));
        emit_fail_return(ctx, &mut e, ERR_INVALID_INPUT);
        e.emit(I::End);
        e.emit(I::LocalGet(scan));
        e.emit(I::I32Const(8));
        e.emit(I::I32Add);
        e.emit(I::LocalSet(scan));
        e.emit(I::Br(0));
        e.emit(I::End);
        e.emit(I::End);

        // Scalar arguments must fit u64. Liquidity operations receive a
        // pointer to the full, bounds-checked 16-byte calldata word.
        for (p, (_, ty, _)) in f.params.iter().enumerate() {
            if *ty == Type::U128 {
                continue;
            }
            let arg_off = 16 + 16 * p;
            e.emit(I::LocalGet(args));
            e.emit(I::I32Const(arg_off as i32));
            e.emit(I::I32Add);
            e.emit(I::Call(ctx.fn_fits_u64));
            e.emit(I::I32Eqz);
            e.emit(I::If(BlockType::Empty));
            emit_fail_return(ctx, &mut e, ERR_INVALID_INPUT);
            e.emit(I::End);
        }
        for (p, (_, ty, _)) in f.params.iter().enumerate() {
            let arg_off = 16 + 16 * p;
            e.emit(I::LocalGet(args));
            if *ty == Type::U128 {
                e.emit(I::I32Const(arg_off as i32));
                e.emit(I::I32Add);
            } else {
                e.emit(I::I64Load(mem(arg_off as u64, 3)));
            }
        }

        e.emit(I::Call(handler_idx));
        e.emit(I::Return);
        e.emit(I::End);
    }

    emit_fail_return(ctx, &mut e, ERR_UNKNOWN_OPCODE);
    e.finish()
}
