//! Lower checked liquidity operations to Alkanes handlers. Every amount is a
//! pointer to a complete LE word. Only the in-memory copy of the pool changes
//! until the handler has satisfied all guards and serializes its reply.
use super::*;
use crate::liquidity::{PoolCall, PoolOp, SCALE};
use wide::Wide;

pub(super) struct Layout {
    pub memory: Memory,
    pub wide: Wide,
}

pub(super) struct Memory {
    pub scratch: u32,
    constants: BTreeMap<u64, u32>,
    lock: u32,
    tmp: u32,
}

impl Memory {
    pub fn reserve(arena: &mut Arena, checked: &CheckedContract, lock: u64) -> Self {
        let mut constants = BTreeMap::from([(SCALE, 0), (lock, 0)]);
        for call in checked.info.pools.calls.values() {
            if let PoolOp::Swap(factor) | PoolOp::Quote(factor) = call.op {
                constants.insert(factor, 0);
            }
        }
        // Stable data offsets independent of hash iteration order.
        arena.align(16);
        for (&value, ptr) in &mut constants {
            *ptr = arena.cursor;
            arena.segments.push((*ptr, value.to_le_bytes().to_vec()));
            arena.cursor += 16;
        }
        let scratch = arena.cursor;
        let tmp = scratch + 128;
        // Four u128 temporaries. A trade uses the first two as one u256.
        arena.cursor = tmp + 64;
        Self {
            scratch,
            lock: constants[&lock],
            constants,
            tmp,
        }
    }
}

#[derive(Clone, Copy)]
enum Ptr {
    Addr(u32),
    Local(u32),
}
use Ptr::{Addr, Local};

impl Ptr {
    fn get(self) -> I<'static> {
        match self {
            Addr(ptr) => I::I32Const(ptr as i32),
            Local(index) => I::LocalGet(index),
        }
    }
}

struct Pool<'a> {
    ctx: &'a CodegenCtx<'a>,
    e: &'a mut FuncEmitter,
    w: Wide,
    out_count: u32,
}

impl Pool<'_> {
    fn call(&mut self, func: u32, args: &[Ptr]) {
        self.e.insns.extend(args.iter().map(|arg| arg.get()));
        self.e.emit(I::Call(func));
    }

    fn reject_if(&mut self, error: &str) {
        self.e.emit(I::If(BlockType::Empty));
        emit_fail_return(self.ctx, self.e, error);
        self.e.emit(I::End);
    }

    fn require(&mut self, func: u32, args: &[Ptr], error: &str) {
        self.call(func, args);
        self.e.emit(I::I32Eqz);
        self.reject_if(error);
    }

    fn at_least(&mut self, value: Ptr, minimum: Ptr, error: &str) {
        self.call(self.w.lt, &[value, minimum]);
        self.reject_if(error);
    }

    fn select(&mut self, condition: u32, yes: Ptr, no: Ptr) -> Ptr {
        let local = self.e.alloc_local(ValType::I32);
        self.e.insns.extend([
            yes.get(),
            no.get(),
            I::LocalGet(condition),
            I::Select,
            I::LocalSet(local),
        ]);
        Local(local)
    }

    fn copy(&mut self, dst: Ptr, src: Ptr, bytes: i32) {
        self.e.insns.extend([
            dst.get(),
            src.get(),
            I::I32Const(bytes),
            I::MemoryCopy {
                src_mem: 0,
                dst_mem: 0,
            },
        ]);
    }

    fn deadline(&mut self, arg: Ptr) {
        let height = self.ctx.height_ptr.unwrap();
        self.call(self.w.nz, &[arg]);
        // Heights are u64. A nonzero upper limb on the deadline always
        // puts it beyond the current height, but the host must still succeed.
        self.e.insns.extend([
            I::If(BlockType::Empty),
            Addr(height - 4).get(),
            I::I32Const(8),
            I::I32Store(mem(0, 2)),
            Addr(height).get(),
            I::Call(HEIGHT_IMPORT),
            Addr(height - 4).get(),
            I::I32Load(mem(0, 2)),
            I::I32Const(8),
            I::I32Ne,
            arg.get(),
            I::I64Load(mem(8, 3)),
            I::I64Eqz,
            arg.get(),
            I::I64Load(mem(0, 3)),
            Addr(height).get(),
            I::I64Load(mem(0, 3)),
            I::I64LtU,
            I::I32And,
            I::I32Or,
        ]);
        self.reject_if("expired");
        self.e.emit(I::End);
    }

    fn increase(&mut self, balance: Ptr, delta: Ptr) {
        // Both terms fit in 112 bits, including on a rejected transition.
        self.require(self.w.amount, &[delta], ERR_INVALID_AMOUNT);
        self.call(self.w.add, &[balance, delta]);
        self.e.emit(I::Drop);
        self.require(self.w.fits, &[balance], ERR_INVALID_AMOUNT);
    }

    // At most three transfers (mint and two refunds). The checker forbids
    // composing a pool mutation with any other effects.
    fn pay(&mut self, id: Ptr, amount: Ptr) {
        let dst = self.e.alloc_local(ValType::I32);
        let count = self.out_count;
        self.e.insns.extend([
            Addr(REPLY_PTR + 16).get(),
            I::LocalGet(count),
            I::I32Const(48),
            I::I32Mul,
            I::I32Add,
            I::LocalSet(dst),
        ]);
        self.copy(Local(dst), id, 32);
        self.e.insns.extend([
            I::LocalGet(dst),
            I::I32Const(32),
            I::I32Add,
            amount.get(),
            I::I32Const(16),
            I::MemoryCopy {
                src_mem: 0,
                dst_mem: 0,
            },
            I::LocalGet(count),
            I::I32Const(1),
            I::I32Add,
            I::LocalSet(count),
        ]);
    }

    fn refund(&mut self, id: Ptr, sent: Ptr, used: Ptr) {
        self.call(self.w.lt, &[used, sent]);
        self.e.emit(I::If(BlockType::Empty));
        self.call(self.w.sub, &[used, sent, used]);
        self.pay(id, used);
        self.e.emit(I::End);
    }
}

pub(super) fn emit(
    ctx: &CodegenCtx,
    e: &mut FuncEmitter,
    scope: &Scope,
    call: &PoolCall,
) -> Option<u32> {
    let Layout { wide: w, memory: m } = ctx.liquidity.as_ref().unwrap();
    let idx = ctx.storage_index[&call.field];
    let sl = &ctx.storage_layouts[idx];
    let same = ctx.fn_same_id.unwrap();
    let valid = ctx.fn_valid_asset.unwrap();
    let me = Addr(ctx.ctx_ptr);
    let first = Addr(ctx.ctx_ptr + 96);
    let second = Addr(ctx.ctx_ptr + 144);
    let sent1 = Addr(ctx.ctx_ptr + 128);
    let sent2 = Addr(ctx.ctx_ptr + 176);
    let [a, x, b, y, supply] = [0, 32, 48, 80, 96].map(|n| Addr(sl.val_ptr + n));
    let [shares, other, ax, ay] = [0, 16, 32, 48].map(|n| Addr(m.tmp + n));
    let lock = Addr(m.lock);
    let mut p = Pool {
        ctx,
        e,
        w: *w,
        out_count: scope.out_count,
    };

    if call.op.mutates() {
        p.deadline(Local(p.e.param_count - 1));
    }
    let initialize = matches!(call.op, PoolOp::Initialize(_));
    p.call(ctx.fn_storage_size, &[Addr(sl.key_ptr)]);
    if initialize {
        p.reject_if(ERR_ALREADY_INIT);
        p.copy(a, first, 96);
    } else {
        p.e.emit(I::I32Const(sl.field.ty.byte_len() as i32));
        p.e.emit(I::I32Ne);
        p.reject_if(ERR_INVALID_POOL);
        emit_storage_load(ctx, p.e, sl, ERR_INVALID_POOL);
    }
    p.call(same, &[a, b]);
    p.reject_if(ERR_INVALID_ASSETS);
    for asset in [a, b] {
        p.require(valid, &[asset], ERR_INVALID_ASSETS);
    }
    for reserve in [x, y] {
        p.require(w.amount, &[reserve], ERR_INVALID_AMOUNT);
    }
    if !initialize {
        p.at_least(supply, lock, ERR_INVALID_POOL);
        p.require(w.fits, &[supply], ERR_INVALID_POOL);
    }

    let result = match call.op {
        PoolOp::Initialize(_) => {
            p.call(w.sqrt, &[supply, x, y]);
            p.require(w.lt, &[lock, supply], ERR_INVALID_AMOUNT);
            p.call(w.sub, &[shares, supply, lock]);
            p.pay(me, shares);
            None
        }
        PoolOp::State => Some(a),
        PoolOp::Quote(factor) | PoolOp::Swap(factor) => {
            let quote = matches!(call.op, PoolOp::Quote(_));
            let dir = p.e.alloc_local(ValType::I32);
            let dx = if quote {
                p.require(ctx.fn_fits_u32, &[Local(0)], ERR_INVALID_INPUT);
                p.e.insns.extend([
                    I::LocalGet(0),
                    I::I32Load(mem(0, 2)),
                    I::LocalTee(dir),
                    I::I32Const(1),
                    I::I32GtU,
                ]);
                p.reject_if(ERR_INVALID_INPUT);
                Local(1)
            } else {
                p.call(same, &[first, b]);
                p.e.emit(I::LocalTee(dir));
                p.call(same, &[first, a]);
                p.e.insns.extend([I::I32Or, I::I32Eqz]);
                p.reject_if(ERR_INVALID_ASSETS);
                p.require(w.nz, &[Local(0)], ERR_INVALID_AMOUNT);
                sent1
            };
            let src = p.select(dir, y, x);
            let dst = p.select(dir, x, y);
            p.require(w.amount, &[dx], ERR_INVALID_AMOUNT);
            // With u112 reserves and factors up to 1000 both scaled terms
            // and their sum fit in u128. The final numerator needs u256.
            let (product, den, effective) = (shares, ax, ay);
            p.call(w.mul, &[product, src, Addr(m.constants[&SCALE])]);
            p.copy(den, product, 16);
            p.call(w.mul, &[product, dx, Addr(m.constants[&factor])]);
            p.copy(effective, product, 16);
            p.call(w.add, &[den, effective]);
            p.e.emit(I::Drop);
            p.increase(src, dx);
            let out = shares;
            p.call(w.floor, &[out, effective, dst, den]);
            p.require(w.lt, &[out, dst], ERR_INVALID_POOL);
            if quote {
                Some(out)
            } else {
                p.at_least(out, Local(0), ERR_SLIPPAGE);
                p.call(w.sub, &[dst, dst, out]);
                let asset = p.select(dir, a, b);
                p.pay(asset, out);
                None
            }
        }
        PoolOp::Add => {
            let rev = p.e.alloc_local(ValType::I32);
            p.call(same, &[first, b]);
            p.e.emit(I::LocalSet(rev));
            let id1 = p.select(rev, b, a);
            let id2 = p.select(rev, a, b);
            p.require(same, &[first, id1], ERR_INVALID_ASSETS);
            p.require(same, &[second, id2], ERR_INVALID_ASSETS);
            let dx = p.select(rev, sent2, sent1);
            let dy = p.select(rev, sent1, sent2);
            // The non-binding deposit can exceed u112. Saturating either
            // candidate at u128::MAX preserves every accepted minimum.
            for (candidate, sent, reserve) in [(shares, dx, x), (other, dy, y)] {
                p.require(w.nz, &[sent], ERR_INVALID_AMOUNT);
                p.call(w.floor, &[candidate, sent, supply, reserve]);
            }
            p.call(w.lt, &[other, shares]);
            p.e.emit(I::If(BlockType::Empty));
            p.copy(shares, other, 16);
            p.e.emit(I::End);
            p.require(w.amount, &[shares], ERR_INVALID_AMOUNT);
            p.at_least(shares, Local(0), ERR_SLIPPAGE);
            for (used, reserve, sent) in [(ax, x, dx), (ay, y, dy)] {
                p.call(w.ceil, &[used, shares, reserve, supply]);
                p.at_least(sent, used, ERR_INVALID_AMOUNT);
                p.increase(reserve, used);
            }
            p.increase(supply, shares);
            p.pay(me, shares);
            p.refund(a, dx, ax);
            p.refund(b, dy, ay);
            None
        }
        PoolOp::Remove => {
            p.require(same, &[first, me], ERR_INVALID_ASSETS);
            p.call(w.sub, &[shares, supply, lock]);
            p.require(w.nz, &[sent1], ERR_INVALID_AMOUNT);
            p.at_least(shares, sent1, ERR_INVALID_AMOUNT);
            for (out, reserve) in [(ax, x), (ay, y)] {
                p.call(w.floor, &[out, sent1, reserve, supply]);
                p.require(w.nz, &[out], ERR_INVALID_AMOUNT);
                p.require(w.lt, &[out, reserve], ERR_INVALID_AMOUNT);
            }
            p.at_least(ax, Local(0), ERR_SLIPPAGE);
            p.at_least(ay, Local(1), ERR_SLIPPAGE);
            for (balance, amount) in [(x, ax), (y, ay), (supply, sent1)] {
                p.call(w.sub, &[balance, balance, amount]);
            }
            p.pay(a, ax);
            p.pay(b, ay);
            None
        }
    };
    if call.op.mutates() {
        p.e.insns
            .extend([I::I32Const(1), I::LocalSet(scope.dirty_locals[idx])]);
    }
    result.map(|ptr| {
        let local = p.e.alloc_local(ValType::I32);
        p.e.insns.extend([ptr.get(), I::LocalSet(local)]);
        local
    })
}
