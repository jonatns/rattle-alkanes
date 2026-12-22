//! Reusable wide unsigned integer arithmetic (u128 / u256) emitted directly via `wasm-encoder`.
//!
//! All operands are pointers to little-endian 128-bit (or 256-bit for `mul` output) words in
//! linear memory 0. All scratch state lives inside
//! the caller-provided 128-byte `scratch` region with no static data segments or globals.

use wasm_encoder::{BlockType, CodeSection, Function, FunctionSection, Instruction as I, ValType};

use super::{FuncEmitter, TypeTable, mem};

/// Total number of WebAssembly functions emitted by [`Wide`] (10 public + 2 private helpers).
const WIDE_FN_COUNT: u32 = 12;

/// Function indices and scratch layout for emitted wide arithmetic helpers.
#[derive(Debug, Clone, Copy)]
pub(super) struct Wide {
    pub(super) nz: u32,
    pub(super) fits: u32,
    pub(super) amount: u32,
    pub(super) lt: u32,
    pub(super) add: u32,
    pub(super) sub: u32,
    pub(super) mul: u32,
    pub(super) floor: u32,
    pub(super) ceil: u32,
    pub(super) sqrt: u32,
    mul64: u32,
    cross: u32,
    scratch: u32,
}

impl Wide {
    /// Reserve function indices starting at `first`, using 128 bytes of non-reentrant scratch
    /// memory at `scratch`.
    pub(super) fn new(first: u32, scratch: u32) -> Self {
        Self {
            nz: first,
            fits: first + 1,
            amount: first + 2,
            lt: first + 3,
            add: first + 4,
            sub: first + 5,
            mul64: first + 6,
            cross: first + 7,
            mul: first + 8,
            floor: first + 9,
            ceil: first + 10,
            sqrt: first + 11,
            scratch,
        }
    }

    /// Total function count registered by [`Wide::emit`], including private helpers.
    pub(super) fn len(&self) -> u32 {
        WIDE_FN_COUNT
    }

    /// Register and emit all wide arithmetic functions starting at the `first` index passed to
    /// [`Wide::new`].
    pub(super) fn emit(
        &self,
        types: &mut TypeTable,
        funcs: &mut FunctionSection,
        code: &mut CodeSection,
    ) {
        let t_p1_i32 = types.intern(vec![ValType::I32], vec![ValType::I32]);
        let t_p2_i32 = types.intern(vec![ValType::I32, ValType::I32], vec![ValType::I32]);
        let t_p2_i64 = types.intern(vec![ValType::I32, ValType::I32], vec![ValType::I64]);
        let t_p3_void = types.intern(vec![ValType::I32; 3], vec![]);
        let t_mul64 = types.intern(vec![ValType::I32, ValType::I64, ValType::I64], vec![]);
        let t_p4_void = types.intern(vec![ValType::I32; 4], vec![]);

        let mut push = |ty: u32, body: Function| {
            funcs.function(ty);
            code.function(&body);
        };

        push(t_p1_i32, self.emit_nz());
        push(t_p1_i32, self.emit_fits());
        push(t_p1_i32, self.emit_amount());
        push(t_p2_i32, self.emit_lt());
        push(t_p2_i64, self.emit_add());
        push(t_p3_void, self.emit_sub());
        push(t_mul64, self.emit_mul64());
        push(t_mul64, self.emit_cross());
        push(t_p3_void, self.emit_mul());
        push(t_p4_void, self.emit_floor());
        push(t_p4_void, self.emit_ceil());
        push(t_p3_void, self.emit_sqrt());
    }

    // Non-overlapping scratch partitions within [scratch, scratch + 128):
    //   [+0,  +32): 256-bit product (low 128 at +0, high 128 / remainder at +16)
    //   [+32, +64): 256-bit radicand for sqrt (low 128 at +32, high 128 at +48)
    //   [+64, +80): 128-bit partial cross product
    //   [+80, +96): 128-bit constant 1 (initialized on demand in `ceil`)
    fn product(&self) -> u32 {
        self.scratch
    }

    fn rem(&self) -> u32 {
        self.scratch + 16
    }

    fn radicand(&self) -> u32 {
        self.scratch + 32
    }

    fn radicand_hi(&self) -> u32 {
        self.scratch + 48
    }

    fn partial(&self) -> u32 {
        self.scratch + 64
    }

    fn one(&self) -> u32 {
        self.scratch + 80
    }

    /// `(param $p i32) (result i32)` — returns 1 iff the u128 at `p` is non-zero.
    fn emit_nz(&self) -> Function {
        let mut e = FuncEmitter::new(1);
        load64(&mut e, 0, 0);
        load64(&mut e, 0, 8);
        e.emit(I::I64Or);
        e.emit(I::I64Const(0));
        e.emit(I::I64Ne);
        e.finish()
    }

    /// `(param $p i32) (result i32)` — returns 1 iff the u128 at `p` is strictly `< 2^112`.
    fn emit_fits(&self) -> Function {
        let mut e = FuncEmitter::new(1);
        e.emit(I::LocalGet(0));
        e.emit(I::I32Load16U(mem(14, 1)));
        e.emit(I::I32Eqz);
        e.finish()
    }

    /// `(param $p i32) (result i32)` — returns 1 iff the u128 at `p` is non-zero and `< 2^112`.
    fn emit_amount(&self) -> Function {
        let mut e = FuncEmitter::new(1);
        e.emit(I::LocalGet(0));
        e.emit(I::Call(self.nz));
        e.emit(I::LocalGet(0));
        e.emit(I::Call(self.fits));
        e.emit(I::I32And);
        e.finish()
    }

    /// `(param $a i32) (param $b i32) (result i32)` — unsigned 128-bit `a < b`.
    fn emit_lt(&self) -> Function {
        let mut e = FuncEmitter::new(2);
        let ah = e.alloc_local(ValType::I64);
        let bh = e.alloc_local(ValType::I64);

        load64(&mut e, 0, 8);
        e.emit(I::LocalSet(ah));
        load64(&mut e, 1, 8);
        e.emit(I::LocalSet(bh));

        load64(&mut e, 0, 0);
        load64(&mut e, 1, 0);
        e.emit(I::I64LtU);
        e.emit(I::LocalGet(ah));
        e.emit(I::LocalGet(bh));
        e.emit(I::I64LtU);
        e.emit(I::LocalGet(ah));
        e.emit(I::LocalGet(bh));
        e.emit(I::I64Eq);
        e.emit(I::Select);
        e.finish()
    }

    /// `(param $a i32) (param $b i32) (result i64)` — in-place `a += b (mod 2^128)`,
    /// returning the 1-bit carry out as `i64`. Safe when `a == b`.
    fn emit_add(&self) -> Function {
        let mut e = FuncEmitter::new(2);
        let a_lo = e.alloc_local(ValType::I64);
        let a_hi = e.alloc_local(ValType::I64);
        let lo = e.alloc_local(ValType::I64);
        let hi = e.alloc_local(ValType::I64);
        let carry = e.alloc_local(ValType::I64);
        let c = e.alloc_local(ValType::I32);

        load64(&mut e, 0, 0);
        e.emit(I::LocalTee(a_lo));
        load64(&mut e, 1, 0);
        e.emit(I::I64Add);
        e.emit(I::LocalTee(lo));
        e.emit(I::LocalGet(a_lo));
        e.emit(I::I64LtU);
        e.emit(I::I64ExtendI32U);
        e.emit(I::LocalSet(carry));

        load64(&mut e, 0, 8);
        e.emit(I::LocalTee(a_hi));
        load64(&mut e, 1, 8);
        e.emit(I::I64Add);
        e.emit(I::LocalTee(hi));
        e.emit(I::LocalGet(a_hi));
        e.emit(I::I64LtU);
        e.emit(I::LocalSet(c));

        e.emit(I::LocalGet(hi));
        e.emit(I::LocalGet(carry));
        e.emit(I::I64Add);
        e.emit(I::LocalSet(hi));

        e.emit(I::LocalGet(0));
        e.emit(I::LocalGet(lo));
        e.emit(I::I64Store(mem(0, 3)));
        e.emit(I::LocalGet(0));
        e.emit(I::LocalGet(hi));
        e.emit(I::I64Store(mem(8, 3)));

        e.emit(I::LocalGet(c));
        e.emit(I::LocalGet(hi));
        e.emit(I::LocalGet(carry));
        e.emit(I::I64LtU);
        e.emit(I::I32Or);
        e.emit(I::I64ExtendI32U);
        e.finish()
    }

    /// `(param $dst i32) (param $a i32) (param $b i32)` — wrapping `dst = a - b (mod 2^128)`.
    /// `dst` may alias `a` or `b`.
    fn emit_sub(&self) -> Function {
        let mut e = FuncEmitter::new(3);
        let a_lo = e.alloc_local(ValType::I64);
        let b_lo = e.alloc_local(ValType::I64);
        let lo = e.alloc_local(ValType::I64);
        let borrow = e.alloc_local(ValType::I64);

        load64(&mut e, 1, 0);
        e.emit(I::LocalTee(a_lo));
        load64(&mut e, 2, 0);
        e.emit(I::LocalTee(b_lo));
        e.emit(I::I64Sub);
        e.emit(I::LocalSet(lo));

        e.emit(I::LocalGet(a_lo));
        e.emit(I::LocalGet(b_lo));
        e.emit(I::I64LtU);
        e.emit(I::I64ExtendI32U);
        e.emit(I::LocalSet(borrow));

        e.emit(I::LocalGet(0));
        load64(&mut e, 1, 8);
        load64(&mut e, 2, 8);
        e.emit(I::I64Sub);
        e.emit(I::LocalGet(borrow));
        e.emit(I::I64Sub);
        e.emit(I::I64Store(mem(8, 3)));

        e.emit(I::LocalGet(0));
        e.emit(I::LocalGet(lo));
        e.emit(I::I64Store(mem(0, 3)));
        e.finish()
    }

    /// `(param $p i32) (param $a i64) (param $b i64)` — exact `u64 * u64 -> u128` stored at `p`.
    fn emit_mul64(&self) -> Function {
        let mut e = FuncEmitter::new(3);
        let a0 = e.alloc_local(ValType::I64);
        let a1 = e.alloc_local(ValType::I64);
        let b0 = e.alloc_local(ValType::I64);
        let b1 = e.alloc_local(ValType::I64);
        let ll = e.alloc_local(ValType::I64);
        let lh = e.alloc_local(ValType::I64);
        let hl = e.alloc_local(ValType::I64);
        let hh = e.alloc_local(ValType::I64);
        let mid = e.alloc_local(ValType::I64);

        lo32(&mut e, 1);
        e.emit(I::LocalSet(a0));
        hi32(&mut e, 1);
        e.emit(I::LocalSet(a1));
        lo32(&mut e, 2);
        e.emit(I::LocalSet(b0));
        hi32(&mut e, 2);
        e.emit(I::LocalSet(b1));

        for (lhs, rhs, dst) in [(a0, b0, ll), (a0, b1, lh), (a1, b0, hl), (a1, b1, hh)] {
            e.emit(I::LocalGet(lhs));
            e.emit(I::LocalGet(rhs));
            e.emit(I::I64Mul);
            e.emit(I::LocalSet(dst));
        }

        hi32(&mut e, ll);
        lo32(&mut e, lh);
        e.emit(I::I64Add);
        lo32(&mut e, hl);
        e.emit(I::I64Add);
        e.emit(I::LocalSet(mid));

        e.emit(I::LocalGet(0));
        lo32(&mut e, ll);
        e.emit(I::LocalGet(mid));
        e.emit(I::I64Const(32));
        e.emit(I::I64Shl);
        e.emit(I::I64Or);
        e.emit(I::I64Store(mem(0, 3)));

        e.emit(I::LocalGet(0));
        e.emit(I::LocalGet(hh));
        hi32(&mut e, mid);
        e.emit(I::I64Add);
        hi32(&mut e, lh);
        e.emit(I::I64Add);
        hi32(&mut e, hl);
        e.emit(I::I64Add);
        e.emit(I::I64Store(mem(8, 3)));
        e.finish()
    }

    /// `(param $p i32) (param $a i64) (param $b i64)` — add `(a * b) << 64` into 256-bit `p`.
    fn emit_cross(&self) -> Function {
        let mut e = FuncEmitter::new(3);
        e.emit(I::I32Const(self.partial() as i32));
        e.emit(I::LocalGet(1));
        e.emit(I::LocalGet(2));
        e.emit(I::Call(self.mul64));

        e.emit(I::LocalGet(0));
        load64(&mut e, 0, 24);
        e.emit(I::LocalGet(0));
        e.emit(I::I32Const(8));
        e.emit(I::I32Add);
        e.emit(I::I32Const(self.partial() as i32));
        e.emit(I::Call(self.add));
        e.emit(I::I64Add);
        e.emit(I::I64Store(mem(24, 3)));
        e.finish()
    }

    /// `(param $p i32) (param $a i32) (param $b i32)` — exact `u128 * u128 -> u256` stored at `p`.
    /// Safe when `p` aliases `a` or `b`.
    fn emit_mul(&self) -> Function {
        let mut e = FuncEmitter::new(3);
        let a0 = e.alloc_local(ValType::I64);
        let a1 = e.alloc_local(ValType::I64);
        let b0 = e.alloc_local(ValType::I64);
        let b1 = e.alloc_local(ValType::I64);

        load64(&mut e, 1, 0);
        e.emit(I::LocalSet(a0));
        load64(&mut e, 1, 8);
        e.emit(I::LocalSet(a1));
        load64(&mut e, 2, 0);
        e.emit(I::LocalSet(b0));
        load64(&mut e, 2, 8);
        e.emit(I::LocalSet(b1));

        e.emit(I::LocalGet(0));
        e.emit(I::LocalGet(a0));
        e.emit(I::LocalGet(b0));
        e.emit(I::Call(self.mul64));

        e.emit(I::LocalGet(0));
        e.emit(I::I32Const(16));
        e.emit(I::I32Add);
        e.emit(I::LocalGet(a1));
        e.emit(I::LocalGet(b1));
        e.emit(I::Call(self.mul64));

        e.emit(I::LocalGet(0));
        e.emit(I::LocalGet(a1));
        e.emit(I::LocalGet(b0));
        e.emit(I::Call(self.cross));

        e.emit(I::LocalGet(0));
        e.emit(I::LocalGet(a0));
        e.emit(I::LocalGet(b1));
        e.emit(I::Call(self.cross));
        e.finish()
    }

    /// `(param $dst i32) (param $a i32) (param $b i32) (param $d i32)` —
    /// `dst = min(floor(a * b / d), 2^128 - 1)`, leaving the remainder in `self.rem()`.
    /// Saturates to `u128::MAX` on overflow or `d == 0`.
    fn emit_floor(&self) -> Function {
        let mut e = FuncEmitter::new(4);
        let n = e.alloc_local(ValType::I32);
        let bit = e.alloc_local(ValType::I64);
        let carry = e.alloc_local(ValType::I32);
        let prod = self.product() as i32;
        let rem = self.rem() as i32;

        // product[0..32) = a * b (low 128 bits at `prod`, high 128 bits at `rem`).
        e.emit(I::I32Const(prod));
        e.emit(I::LocalGet(1));
        e.emit(I::LocalGet(2));
        e.emit(I::Call(self.mul));

        // If high 128 bits >= d (including d == 0), quotient >= 2^128 -> saturate.
        e.emit(I::I32Const(rem));
        e.emit(I::LocalGet(3));
        e.emit(I::Call(self.lt));
        e.emit(I::I32Eqz);
        e.emit(I::If(BlockType::Empty));
        fill16(&mut e, 0, 255);
        e.emit(I::Return);
        e.emit(I::End);

        // Long division: 128 iterations shifting quotient bits into `prod` and remainder in `rem`.
        // Preserving `carry` from doubling `rem` handles all non-zero u128 divisors (even >= 2^127).
        e.emit(I::I32Const(128));
        e.emit(I::LocalSet(n));
        e.emit(I::Loop(BlockType::Empty));

        e.emit(I::I32Const(prod));
        e.emit(I::I32Const(prod));
        e.emit(I::Call(self.add));
        e.emit(I::LocalSet(bit));

        e.emit(I::I32Const(rem));
        e.emit(I::I32Const(rem));
        e.emit(I::Call(self.add));
        e.emit(I::I32WrapI64);
        e.emit(I::LocalSet(carry));

        e.emit(I::I32Const(rem));
        e.emit(I::I32Const(rem));
        e.emit(I::I64Load(mem(0, 3)));
        e.emit(I::LocalGet(bit));
        e.emit(I::I64Or);
        e.emit(I::I64Store(mem(0, 3)));

        e.emit(I::LocalGet(carry));
        e.emit(I::I32Const(rem));
        e.emit(I::LocalGet(3));
        e.emit(I::Call(self.lt));
        e.emit(I::I32Eqz);
        e.emit(I::I32Or);
        e.emit(I::If(BlockType::Empty));
        e.emit(I::I32Const(rem));
        e.emit(I::I32Const(rem));
        e.emit(I::LocalGet(3));
        e.emit(I::Call(self.sub));
        e.emit(I::I32Const(prod));
        e.emit(I::I32Const(prod));
        e.emit(I::I64Load(mem(0, 3)));
        e.emit(I::I64Const(1));
        e.emit(I::I64Or);
        e.emit(I::I64Store(mem(0, 3)));
        e.emit(I::End);

        e.emit(I::LocalGet(n));
        e.emit(I::I32Const(1));
        e.emit(I::I32Sub);
        e.emit(I::LocalTee(n));
        e.emit(I::BrIf(0));
        e.emit(I::End);

        e.emit(I::LocalGet(0));
        e.emit(I::I32Const(prod));
        e.emit(I::I32Const(16));
        e.emit(I::MemoryCopy {
            src_mem: 0,
            dst_mem: 0,
        });
        e.finish()
    }

    /// `(param $dst i32) (param $a i32) (param $b i32) (param $d i32)` —
    /// `dst = min(ceil(a * b / d), 2^128 - 1)`. Saturates to `u128::MAX` on overflow or `d == 0`.
    fn emit_ceil(&self) -> Function {
        let mut e = FuncEmitter::new(4);
        let one = self.one() as i32;

        e.emit(I::LocalGet(0));
        e.emit(I::LocalGet(1));
        e.emit(I::LocalGet(2));
        e.emit(I::LocalGet(3));
        e.emit(I::Call(self.floor));

        e.emit(I::I32Const(self.rem() as i32));
        e.emit(I::Call(self.nz));
        e.emit(I::If(BlockType::Empty));
        // Initialize scratch `one = 1u128` on demand (no static data segments).
        e.emit(I::I32Const(one));
        e.emit(I::I64Const(1));
        e.emit(I::I64Store(mem(0, 3)));
        e.emit(I::I32Const(one));
        e.emit(I::I64Const(0));
        e.emit(I::I64Store(mem(8, 3)));

        e.emit(I::LocalGet(0));
        e.emit(I::I32Const(one));
        e.emit(I::Call(self.add));
        e.emit(I::I32WrapI64);
        e.emit(I::If(BlockType::Empty));
        fill16(&mut e, 0, 255);
        e.emit(I::End);
        e.emit(I::End);
        e.finish()
    }

    /// `(param $dst i32) (param $x i32) (param $y i32)` —
    /// `dst = min(floor(sqrt(x * y)), 2^112 - 1)` via 112 trial bits (`111..=0`).
    fn emit_sqrt(&self) -> Function {
        let mut e = FuncEmitter::new(3);
        let i = e.alloc_local(ValType::I32);
        let word = e.alloc_local(ValType::I32);
        let mask = e.alloc_local(ValType::I64);
        let prod = self.product() as i32;
        let rem = self.rem() as i32;
        let rad = self.radicand() as i32;
        let rad_hi = self.radicand_hi() as i32;

        e.emit(I::I32Const(rad));
        e.emit(I::LocalGet(1));
        e.emit(I::LocalGet(2));
        e.emit(I::Call(self.mul));

        fill16(&mut e, 0, 0);
        e.emit(I::I32Const(112));
        e.emit(I::LocalSet(i));

        e.emit(I::Loop(BlockType::Empty));
        e.emit(I::LocalGet(i));
        e.emit(I::I32Const(1));
        e.emit(I::I32Sub);
        e.emit(I::LocalSet(i));

        // word = dst + (i >= 64 ? 8 : 0)
        e.emit(I::LocalGet(0));
        e.emit(I::I32Const(8));
        e.emit(I::I32Const(0));
        e.emit(I::LocalGet(i));
        e.emit(I::I32Const(64));
        e.emit(I::I32GeU);
        e.emit(I::Select);
        e.emit(I::I32Add);
        e.emit(I::LocalSet(word));

        // WASM `i64.shl` reduces the shift count mod 64, selecting the bit within `word`.
        e.emit(I::I64Const(1));
        e.emit(I::LocalGet(i));
        e.emit(I::I64ExtendI32U);
        e.emit(I::I64Shl);
        e.emit(I::LocalSet(mask));

        // Tentatively set trial bit and square candidate.
        e.emit(I::LocalGet(word));
        load64(&mut e, word, 0);
        e.emit(I::LocalGet(mask));
        e.emit(I::I64Or);
        e.emit(I::I64Store(mem(0, 3)));

        e.emit(I::I32Const(prod));
        e.emit(I::LocalGet(0));
        e.emit(I::LocalGet(0));
        e.emit(I::Call(self.mul));

        // Clear bit iff candidate^2 > radicand (256-bit unsigned comparison).
        call_lt_const(&mut e, self.lt, rad_hi, rem);
        call_lt_const(&mut e, self.lt, rem, rad_hi);
        e.emit(I::I32Eqz);
        call_lt_const(&mut e, self.lt, rad, prod);
        e.emit(I::I32And);
        e.emit(I::I32Or);
        e.emit(I::If(BlockType::Empty));
        e.emit(I::LocalGet(word));
        load64(&mut e, word, 0);
        e.emit(I::LocalGet(mask));
        e.emit(I::I64Xor);
        e.emit(I::I64Store(mem(0, 3)));
        e.emit(I::End);

        e.emit(I::LocalGet(i));
        e.emit(I::BrIf(0));
        e.emit(I::End);
        e.finish()
    }
}

fn load64(e: &mut FuncEmitter, ptr_local: u32, offset: u64) {
    e.emit(I::LocalGet(ptr_local));
    e.emit(I::I64Load(mem(offset, 3)));
}

fn lo32(e: &mut FuncEmitter, local: u32) {
    e.emit(I::LocalGet(local));
    e.emit(I::I64Const(0xffff_ffff));
    e.emit(I::I64And);
}

fn hi32(e: &mut FuncEmitter, local: u32) {
    e.emit(I::LocalGet(local));
    e.emit(I::I64Const(32));
    e.emit(I::I64ShrU);
}

fn fill16(e: &mut FuncEmitter, dst_local: u32, byte: i32) {
    e.emit(I::LocalGet(dst_local));
    e.emit(I::I32Const(byte));
    e.emit(I::I32Const(16));
    e.emit(I::MemoryFill(0));
}

fn call_lt_const(e: &mut FuncEmitter, lt_fn: u32, a: i32, b: i32) {
    e.emit(I::I32Const(a));
    e.emit(I::I32Const(b));
    e.emit(I::Call(lt_fn));
}
