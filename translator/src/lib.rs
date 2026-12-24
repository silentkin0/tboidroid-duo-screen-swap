//! x86-32 -> native, one function at a time, with the contract of the port's recompiled code:
//! `extern "C" fn(*mut CpuState)`, guest registers in the state at every call and return, the return address on the
//! guest stack. Guest memory is `base + address`.
use cranelift_codegen::ir::condcodes::{FloatCC, IntCC};
use cranelift_codegen::ir::{types::*, AbiParam, Block, InstBuilder, MachMemFlags, SigRef, Signature, Type, UserFuncName, Value};
use cranelift_codegen::isa::{CallConv, TargetIsa};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_codegen::Context;
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Switch, Variable};
use iced_x86::{ConditionCode, Decoder, DecoderOptions, FlowControl, Instruction, Mnemonic as M, OpKind, Register as R};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

pub mod ffi;
pub mod game;

/// The program: isaac.segs.bin.
pub struct Image { pub data: Vec<u8>, pub segs: Vec<(u32, usize, usize)> }
impl Image {
    pub fn new(data: Vec<u8>) -> Self {
        let r = |o: usize| u32::from_le_bytes(data[o..o + 4].try_into().unwrap());
        let (n, mut at) = (r(8) as usize, 0);
        let segs = (0..n).map(|i| { let s = (r(16 + 8 * i), r(20 + 8 * i) as usize, 16 + 8 * n + at); at += s.1; s }).collect();
        Image { data, segs }
    }
    pub fn bytes(&self, va: u32, max: usize) -> &[u8] {
        for s in &self.segs { if va >= s.0 && ((va - s.0) as usize) < s.1 { let o = (va - s.0) as usize; return &self.data[s.2 + o..s.2 + s.1.min(o + max)]; } }
        &[]
    }
    pub fn segments(&self) -> impl Iterator<Item = (u32, &[u8])> { self.segs.iter().map(|s| (s.0, &self.data[s.2..s.2 + s.1])) }
    fn u32(&self, va: u32) -> Option<u32> { self.bytes(va, 4).try_into().ok().map(u32::from_le_bytes) }
}

/// The addresses the generated code needs, put in when it is loaded (`patch`), so that it can be kept in a file.
#[derive(Clone, Copy)]
#[repr(u32)]
pub enum Sym { Base = 0, Slots = 1, Call = 2, Jump = 3, Hook = 4, Trap = 5 }
pub type Syms = [u64; 6];
pub fn patch(code: &mut [u8], relocs: &[(u32, u8)], syms: &Syms) { for &(o, id) in relocs { code[o as usize..o as usize + 8].copy_from_slice(&syms[id as usize].to_le_bytes()); } }

/// What the translator is told: where functions start, a slot for each function called directly, and the hooks: at that
/// address the port's own `hook(state, address)` runs first; if it gives something other than 0, the code goes on at the
/// other address (0: it returns, the hook has already done what the function would).
pub trait Host: Sync { fn is_start(&self, va: u32) -> bool; fn slot(&self, va: u32) -> Option<u32>; fn hook(&self, va: u32) -> Option<u32>; }

// CpuState (recomp_state.h)
const FS_OFFSET: i32 = 44; const DF: i32 = 62; const EIP: i32 = 80; const FCW: i32 = 560; const FSW: i32 = 562; const ST: i32 = 580; const ZMM: i32 = 692;

pub fn isa(triple: Option<&str>) -> Arc<dyn TargetIsa> {
    let mut f = settings::builder();
    f.set("opt_level", "speed").unwrap();
    f.set("is_pic", "false").unwrap();
    f.set("enable_verifier", if cfg!(debug_assertions) { "true" } else { "false" }).unwrap();
    let t = triple.map(|t| t.parse().unwrap()).unwrap_or(target_lexicon::Triple::host());
    let mut b = cranelift_codegen::isa::lookup(t).expect("isa");
    if triple.is_none() && cfg!(target_arch = "x86_64") { for x in ["has_sse41", "has_ssse3", "has_popcnt"] { let _ = b.enable(x); } }
    b.finish(settings::Flags::new(f)).expect("isa")
}

/// The last thing that set the flags, to compare directly instead of through them.
#[derive(Clone, Copy)]
enum Lazy { None, Sub(Value, Value), Res(Value), F(Value, Value) }

struct Tr<'a, 'b> {
    b: &'a mut FunctionBuilder<'b>,
    h: &'a dyn Host, sig2: SigRef, sig_hook: SigRef, sym: [cranelift_codegen::ir::GlobalValue; 6], slots: Variable,
    st: Value, base: Value,
    g: [Variable; 8], x: [Variable; 8],
    used: Used,
    cf: Variable, pf: Variable, af: Variable, zf: Variable, sf: Variable, of: Variable,
    lazy: Lazy,
    blocks: HashMap<u32, Block>,
}
/// Registers a function touches: read or written (loaded on entry and after calls), and written (stored before them).
#[derive(Clone, Copy, Default)]
struct Used { g: u8, gw: u8, x: u8, xw: u8 }

fn mf() -> MachMemFlags { MachMemFlags::new().with_notrap() }
fn stf() -> MachMemFlags { MachMemFlags::trusted() }
fn gpr(r: R) -> (usize, u32, bool) {                                  // index, bytes, high byte
    let f = r.full_register32() as u32 - R::EAX as u32;
    match r.size() { 1 => { let n = r as u32 - R::AL as u32; if n < 4 { (n as usize, 1, false) } else { ((n - 4) as usize, 1, true) } } s => (f as usize, s as u32, false) }
}
fn ity(n: u32) -> Type { match n { 1 => I8, 2 => I16, 4 => I32, _ => I64 } }
type E = Result<(), String>;

impl<'a, 'b> Tr<'a, 'b> {
    fn c(&mut self, t: Type, v: i64) -> Value { let v = if t == I32 { v as i32 as i64 } else if t == I16 { v as i16 as i64 } else if t == I8 { v as i8 as i64 } else { v }; self.b.ins().iconst(t, if t == I64 { v } else { v & ((1i64 << t.bits()) - 1) }) }
    fn c32(&mut self, v: u32) -> Value { self.c(I32, v as i64) }
    fn get(&mut self, i: usize) -> Value { let v = self.g[i]; self.b.use_var(v) }
    fn set(&mut self, i: usize, v: Value) { let r = self.g[i]; self.b.def_var(r, v) }
    fn rd(&mut self, r: R) -> Value {
        let (i, n, hi) = gpr(r);
        let v = self.get(i);
        match (n, hi) { (4, _) => v, (1, true) => { let s = self.b.ins().ushr_imm_s(v, 8); self.b.ins().ireduce(I8, s) } _ => self.b.ins().ireduce(ity(n), v) }
    }
    fn wr(&mut self, r: R, v: Value) {
        let (i, n, hi) = gpr(r);
        if n == 4 { return self.set(i, v); }
        let old = self.get(i);
        let w = self.b.ins().uextend(I32, v);
        let (w, keep) = if hi { (self.b.ins().ishl_imm_s(w, 8), 0xffff00ffu32) } else if n == 1 { (w, 0xffffff00) } else { (w, 0xffff0000) };
        let k = self.c32(keep);
        let o = self.b.ins().band(old, k);
        let r = self.b.ins().bor(o, w);
        self.set(i, r)
    }
    /// The guest address of a memory operand.
    fn ea(&mut self, i: &Instruction) -> Value {
        let mut a = self.c32(i.memory_displacement32());
        let zero = i.memory_displacement32() == 0;
        let mut some = !zero;
        if i.memory_index() != R::None {
            let x = self.rd(i.memory_index());
            let x = if i.memory_index_scale() > 1 { self.b.ins().ishl_imm_s(x, i.memory_index_scale().trailing_zeros() as i64) } else { x };
            a = if some { self.b.ins().iadd(x, a) } else { x };
            some = true;
        }
        if i.memory_base() != R::None { let b = self.rd(i.memory_base()); a = if some { self.b.ins().iadd(b, a) } else { b }; }
        if matches!(i.memory_segment(), R::FS) { let f = self.b.ins().load(I32, stf(), self.st, FS_OFFSET); a = self.b.ins().iadd(a, f); }
        a
    }
    fn host(&mut self, a: Value) -> Value { let w = self.b.ins().uextend(I64, a); self.b.ins().iadd(self.base, w) }
    fn load(&mut self, t: Type, a: Value) -> Value { let h = self.host(a); self.b.ins().load(t, mf(), h, 0) }
    fn store(&mut self, v: Value, a: Value) { let h = self.host(a); self.b.ins().store(mf(), v, h, 0); }
    fn mem_t(i: &Instruction) -> Type { ity(i.memory_size().size() as u32) }
    fn src(&mut self, i: &Instruction, n: u32) -> Result<Value, String> {
        Ok(match i.op_kind(n) {
            OpKind::Register => { let r = i.op_register(n); if !r.is_gpr() { return Err(format!("{:?} con {r:?}", i.mnemonic())); } self.rd(r) }
            OpKind::Memory => { let a = self.ea(i); self.load(Self::mem_t(i), a) }
            k => { let t = if i.op_kind(0) == OpKind::Register { ity(i.op0_register().size() as u32) } else if i.op_kind(0) == OpKind::Memory { Self::mem_t(i) } else { I32 };
                   if format!("{k:?}").starts_with("Immediate") { self.c(t, i.immediate(n) as i64) } else { return Err(format!("operando {k:?}")) } }
        })
    }
    /// Read-modify-write: the address is worked out once.
    fn dst(&mut self, i: &Instruction) -> (Value, Option<Value>) {
        if i.op0_kind() == OpKind::Memory { let a = self.ea(i); (self.load(Self::mem_t(i), a), Some(a)) } else { (self.rd(i.op0_register()), None) }
    }
    fn put(&mut self, i: &Instruction, a: Option<Value>, v: Value) { match a { Some(a) => self.store(v, a), None => self.wr(i.op0_register(), v) } }

    /* flags */
    fn sf_zf_pf(&mut self, r: Value) {
        let t = self.b.func.dfg.value_type(r);
        let z = self.b.ins().icmp_imm_s(IntCC::Equal, r, 0); self.b.def_var(self.zf, z);
        let s = self.b.ins().icmp_imm_s(IntCC::SignedLessThan, r, 0); self.b.def_var(self.sf, s);
        let l = if t == I8 { r } else { self.b.ins().ireduce(I8, r) };
        let p = self.b.ins().popcnt(l); let p = self.b.ins().band_imm_s(p, 1); let p = self.b.ins().icmp_imm_s(IntCC::Equal, p, 0); self.b.def_var(self.pf, p);
    }
    fn af3(&mut self, a: Value, b: Value, r: Value) {
        let x = self.b.ins().bxor(a, b); let x = self.b.ins().bxor(x, r); let x = self.b.ins().band_imm_s(x, 16);
        let f = self.b.ins().icmp_imm_s(IntCC::NotEqual, x, 0); self.b.def_var(self.af, f);
    }
    fn flags_add(&mut self, a: Value, b: Value, r: Value, carry: Option<Value>) {
        let c1 = self.b.ins().icmp(IntCC::UnsignedLessThan, r, a);
        let c = match carry { None => c1, Some(cy) => { let e = self.b.ins().icmp(IntCC::Equal, r, a); let e = self.b.ins().band(e, cy); self.b.ins().bor(c1, e) } };
        self.b.def_var(self.cf, c);
        let x = self.b.ins().bxor(a, r); let y = self.b.ins().bxor(b, r); let o = self.b.ins().band(x, y);
        let o = self.b.ins().icmp_imm_s(IntCC::SignedLessThan, o, 0); self.b.def_var(self.of, o);
        self.af3(a, b, r); self.sf_zf_pf(r); self.lazy = Lazy::Res(r);
    }
    fn flags_sub(&mut self, a: Value, b: Value, r: Value, borrow: Option<Value>) {
        let c1 = self.b.ins().icmp(IntCC::UnsignedLessThan, a, b);
        let c = match borrow { None => c1, Some(cy) => { let e = self.b.ins().icmp(IntCC::Equal, a, b); let e = self.b.ins().band(e, cy); self.b.ins().bor(c1, e) } };
        self.b.def_var(self.cf, c);
        let x = self.b.ins().bxor(a, b); let y = self.b.ins().bxor(a, r); let o = self.b.ins().band(x, y);
        let o = self.b.ins().icmp_imm_s(IntCC::SignedLessThan, o, 0); self.b.def_var(self.of, o);
        self.af3(a, b, r); self.sf_zf_pf(r);
        self.lazy = if borrow.is_none() { Lazy::Sub(a, b) } else { Lazy::Res(r) };
    }
    fn flags_logic(&mut self, r: Value) {
        let z = self.c(I8, 0);
        self.b.def_var(self.cf, z); self.b.def_var(self.of, z); self.b.def_var(self.af, z);
        self.sf_zf_pf(r);
        let t = self.b.func.dfg.value_type(r); let zero = self.c(t, 0); self.lazy = Lazy::Sub(r, zero);
    }
    fn not(&mut self, v: Value) -> Value { self.b.ins().bxor_imm_s(v, 1) }
    fn v(&mut self, f: Variable) -> Value { self.b.use_var(f) }
    fn cond(&mut self, cc: ConditionCode) -> Value {
        use ConditionCode as C;
        if let Lazy::Sub(a, b) = self.lazy {
            let i = match cc { C::e => Some(IntCC::Equal), C::ne => Some(IntCC::NotEqual), C::b => Some(IntCC::UnsignedLessThan), C::ae => Some(IntCC::UnsignedGreaterThanOrEqual),
                C::be => Some(IntCC::UnsignedLessThanOrEqual), C::a => Some(IntCC::UnsignedGreaterThan), C::l => Some(IntCC::SignedLessThan), C::ge => Some(IntCC::SignedGreaterThanOrEqual),
                C::le => Some(IntCC::SignedLessThanOrEqual), C::g => Some(IntCC::SignedGreaterThan), _ => None };
            if let Some(i) = i { return self.b.ins().icmp(i, a, b); }
        }
        if let Lazy::F(a, b) = self.lazy {
            let f = match cc { C::a => Some(FloatCC::GreaterThan), C::ae => Some(FloatCC::GreaterThanOrEqual), C::b => Some(FloatCC::UnorderedOrLessThan), C::be => Some(FloatCC::UnorderedOrLessThanOrEqual),
                C::p => Some(FloatCC::Unordered), C::np => Some(FloatCC::Ordered), C::e => Some(FloatCC::UnorderedOrEqual), C::ne => Some(FloatCC::OrderedNotEqual), _ => None };
            if let Some(f) = f { return self.b.ins().fcmp(f, a, b); }
        }
        let (cf, pf, zf, sf, of) = (self.cf, self.pf, self.zf, self.sf, self.of);
        match cc {
            C::o => self.v(of), C::no => { let v = self.v(of); self.not(v) }
            C::b => self.v(cf), C::ae => { let v = self.v(cf); self.not(v) }
            C::e => self.v(zf), C::ne => { let v = self.v(zf); self.not(v) }
            C::be | C::a => { let (a, b) = (self.v(cf), self.v(zf)); let r = self.b.ins().bor(a, b); if cc == C::be { r } else { self.not(r) } }
            C::s => self.v(sf), C::ns => { let v = self.v(sf); self.not(v) }
            C::p => self.v(pf), C::np => { let v = self.v(pf); self.not(v) }
            C::l | C::ge => { let (a, b) = (self.v(sf), self.v(of)); let r = self.b.ins().bxor(a, b); if cc == C::l { r } else { self.not(r) } }
            _ => { let (a, b, z) = (self.v(sf), self.v(of), self.v(zf)); let r = self.b.ins().bxor(a, b); let r = self.b.ins().bor(r, z); if cc == C::le { r } else { self.not(r) } }
        }
    }

    /* the state, at calls and returns */
    fn spill(&mut self) {
        for i in 0..8 { if self.used.gw >> i & 1 == 1 { let v = self.get(i); self.b.ins().store(stf(), v, self.st, 4 * i as i32); } }
        for i in 0..8 { if self.used.xw >> i & 1 == 1 { let v = self.b.use_var(self.x[i]); self.b.ins().store(mf(), v, self.st, ZMM + 64 * i as i32); } }
    }
    fn reload(&mut self) {
        for i in 0..8 { if self.used.g >> i & 1 == 1 { let v = self.b.ins().load(I32, stf(), self.st, 4 * i as i32); self.set(i, v); } }
        for i in 0..8 { if self.used.x >> i & 1 == 1 { let v = self.b.ins().load(I32X4, mf(), self.st, ZMM + 64 * i as i32); self.b.def_var(self.x[i], v); } }
        self.lazy = Lazy::None;
    }
    fn leave(&mut self, f: Sym, target: Value) { self.spill(); let p = self.b.ins().symbol_value(I64, self.sym[f as usize]); self.b.ins().call_indirect(self.sig2, p, &[self.st, target]); }
    /// An instruction the translator does not know: `trap(state, address)` does it (something other than 0) or stops the game.
    fn trap(&mut self, ip: u32) {
        self.spill(); let p = self.b.ins().symbol_value(I64, self.sym[Sym::Trap as usize]); let a = self.c32(ip);
        let c = self.b.ins().call_indirect(self.sig_hook, p, &[self.st, a]); let r = self.b.inst_results(c)[0]; self.reload();
        let (y, n) = (self.b.create_block(), self.b.create_block()); self.b.ins().brif(r, y, &[], n, &[]);
        self.b.switch_to_block(n); self.b.ins().return_(&[]); self.b.switch_to_block(y);
    }
    /// To a known address: through its slot, when it has one.
    fn leave_to(&mut self, f: Sym, va: u32) {
        let t = self.c32(va);
        match self.h.slot(va) {
            Some(n) => { self.spill(); let s = self.b.use_var(self.slots); let p = self.b.ins().load(I64, stf(), s, 8 * n as i32); self.b.ins().call_indirect(self.sig2, p, &[self.st, t]); }
            None => self.leave(f, t),
        }
    }
    fn push(&mut self, v: Value) { let sp = self.get(4); let sp = self.b.ins().iadd_imm_s(sp, -4); self.store(v, sp); self.set(4, sp); }
    fn pop(&mut self) -> Value { let sp = self.get(4); let v = self.load(I32, sp); let n = self.b.ins().iadd_imm_s(sp, 4); self.set(4, n); v }
    fn go(&mut self, va: u32) {
        if let Some(&b) = self.blocks.get(&va) { self.b.ins().jump(b, &[]); } else { self.leave_to(Sym::Jump, va); self.b.ins().return_(&[]); }
    }

    /* xmm: each register is an I32X4 */
    fn xr(&mut self, r: R) -> Value { let i = r as usize - R::XMM0 as usize; self.b.use_var(self.x[i]) }
    fn xw(&mut self, r: R, v: Value) { let t = self.b.func.dfg.value_type(v); let v = if t == I32X4 { v } else { self.b.ins().bitcast(I32X4, MachMemFlags::new().with_endianness(cranelift_codegen::ir::Endianness::Little), v) }; let i = r as usize - R::XMM0 as usize; self.b.def_var(self.x[i], v); }
    fn cast(&mut self, t: Type, v: Value) -> Value { if self.b.func.dfg.value_type(v) == t { v } else { self.b.ins().bitcast(t, MachMemFlags::new().with_endianness(cranelift_codegen::ir::Endianness::Little), v) } }
    /// A 128-bit source as `t`.
    fn xs(&mut self, i: &Instruction, n: u32, t: Type) -> Value { let v = if i.op_kind(n) == OpKind::Register { self.xr(i.op_register(n)) } else { let a = self.ea(i); self.load(t, a) }; self.cast(t, v) }
    /// A scalar source: F32 or F64.
    fn fs(&mut self, i: &Instruction, n: u32, t: Type) -> Value {
        if i.op_kind(n) == OpKind::Register { let r = i.op_register(n); self.lane(r, t) } else { let a = self.ea(i); self.load(t, a) }
    }
    fn lane(&mut self, r: R, t: Type) -> Value { let v = self.xr(r); let v = self.cast(if t == F32 { F32X4 } else { F64X2 }, v); self.b.ins().extractlane(v, 0) }
    fn set_lane(&mut self, r: R, v: Value) { let t = self.b.func.dfg.value_type(v); let x = self.xr(r); let x = self.cast(if t == F32 { F32X4 } else { F64X2 }, x); let x = self.b.ins().insertlane(x, v, 0); self.xw(r, x); }
    fn zero_x(&mut self, v: Value) -> Value { let t = self.b.func.dfg.value_type(v); self.b.ins().scalar_to_vector(match t { F32 => F32X4, F64 => F64X2, I32 => I32X4, _ => I64X2 }, v) }

    /* x87: ST0..ST7 as doubles, moved in the state as the port's code does */
    fn sto(i: u32) -> i32 { ST + 10 * i as i32 }
    fn fget(&mut self, i: u32) -> Value { self.b.ins().load(F64, mf(), self.st, Self::sto(i)) }
    fn fset(&mut self, i: u32, v: Value) { self.b.ins().store(mf(), v, self.st, Self::sto(i)); let z = self.c(I16, 0); self.b.ins().store(mf(), z, self.st, Self::sto(i) + 8); }
    fn fmove(&mut self, up: bool) {
        let v: Vec<_> = (0..8).map(|i| (self.b.ins().load(I64, mf(), self.st, Self::sto(i)), self.b.ins().load(I16, mf(), self.st, Self::sto(i) + 8))).collect();
        for i in 0..8usize { let s = if up { (i + 7) % 8 } else { (i + 1) % 8 }; if !up && i == 7 { /* the port leaves ST7 as it was */ }
            let (a, b) = v[if !up && i == 7 { 7 } else { s }];
            self.b.ins().store(mf(), a, self.st, Self::sto(i as u32)); self.b.ins().store(mf(), b, self.st, Self::sto(i as u32) + 8); }
    }
    fn fpush(&mut self, v: Value) { self.fmove(true); self.fset(0, v); }
    fn fpop(&mut self) { self.fmove(false); }
    /// round to nearest: the way the control word is left by the game
    fn f2i(&mut self, v: Value, t: Type) -> Value {
        // x86 gives 0x80000000.. for what does not fit
        let r = self.b.ins().fcvt_to_sint_sat(t, v);
        let (ft, lim) = (self.b.func.dfg.value_type(v), if t == I32 { 2147483648.0f64 } else { 9223372036854775808.0 });
        let l = if ft == F32 { self.b.ins().f32const(lim as f32) } else { self.b.ins().f64const(lim) };
        let bad = self.b.ins().fcmp(FloatCC::UnorderedOrGreaterThanOrEqual, v, l);
        let m = if t == I32 { self.c(I32, i32::MIN as i64) } else { self.b.ins().iconst(I64, i64::MIN) };
        self.b.ins().select(bad, m, r)
    }

    fn shift(&mut self, i: &Instruction, m: M) -> E {
        let (a, at) = self.dst(i);
        let t = self.b.func.dfg.value_type(a); let bits = t.bits() as i64;
        let n = match i.op1_kind() { OpKind::Register => self.rd(R::CL), _ => { let k = (i.immediate(1) & 31) as i64; self.c(I8, k) } };
        let konst = i.op1_kind() != OpKind::Register;
        let k = (i.immediate(if konst { 1 } else { 0 }.min(1)) & 31) as i64;
        if konst && k == 0 { return Ok(()); }
        let n32 = { let w = self.b.ins().uextend(I32, n); self.b.ins().band_imm_s(w, 31) };
        // in 64 bits, so that counts past the operand's size come out as on x86
        let wide = |s: &mut Self, v: Value, signed: bool| if signed { s.b.ins().sextend(I64, v) } else { s.b.ins().uextend(I64, v) };
        let (r, c) = match m {
            M::Shl | M::Sal => { let w = wide(self, a, false); let r = self.b.ins().ishl(w, n32); let c = self.b.ins().ushr_imm_s(r, bits); (self.b.ins().ireduce(t, r), c) }
            M::Shr | M::Sar => { let w = wide(self, a, m == M::Sar); let r = if m == M::Sar { self.b.ins().sshr(w, n32) } else { self.b.ins().ushr(w, n32) };
                let n1 = self.b.ins().iadd_imm_s(n32, -1); let c = if m == M::Sar { self.b.ins().sshr(w, n1) } else { self.b.ins().ushr(w, n1) }; (self.b.ins().ireduce(t, r), c) }
            _ => { // rol, ror
                let r = if m == M::Rol { self.b.ins().rotl(a, n32) } else { self.b.ins().rotr(a, n32) };
                let c = if m == M::Rol { self.b.ins().band_imm_s(r, 1) } else { self.b.ins().ushr_imm_s(r, bits - 1) };
                let c = self.b.ins().icmp_imm_s(IntCC::NotEqual, c, 0);
                if !konst { let z = self.b.ins().icmp_imm_s(IntCC::Equal, n32, 0); let o = self.v(self.cf); let c = self.b.ins().select(z, o, c); self.b.def_var(self.cf, c); } else { self.b.def_var(self.cf, c); }
                self.put(i, at, r); self.lazy = Lazy::None; return Ok(());
            }
        };
        let c = self.b.ins().band_imm_s(c, 1); let c = self.b.ins().ireduce(I8, c);
        let top = |s: &mut Self, v: Value| s.b.ins().icmp_imm_s(IntCC::SignedLessThan, v, 0);
        let o = match m { M::Sar => self.c(I8, 0), M::Shr => top(self, a), _ => { let s = top(self, r); self.b.ins().bxor(s, c) } };
        let (oc, oo, oz, os, op) = (self.v(self.cf), self.v(self.of), self.v(self.zf), self.v(self.sf), self.v(self.pf));
        self.sf_zf_pf(r); self.b.def_var(self.cf, c); self.b.def_var(self.of, o);
        if !konst {                                                  // a count of zero leaves the flags alone
            let z = self.b.ins().icmp_imm_s(IntCC::Equal, n32, 0);
            for (f, old) in [(self.cf, oc), (self.of, oo), (self.zf, oz), (self.sf, os), (self.pf, op)] { let v = self.v(f); let v = self.b.ins().select(z, old, v); self.b.def_var(f, v); }
            self.lazy = Lazy::None;
        } else { self.lazy = Lazy::Res(r); }
        self.put(i, at, r);
        Ok(())
    }

    fn string(&mut self, i: &Instruction, n: u32, movs: bool) -> E {
        let t = ity(n);
        let df = self.b.ins().load(I8, stf(), self.st, DF); let back = self.b.ins().icmp_imm_s(IntCC::NotEqual, df, 0);
        let (p, m) = (self.c32(n), self.c32((n as i32).wrapping_neg() as u32)); let step = self.b.ins().select(back, m, p);
        let one = |s: &mut Self| {
            let d = s.get(7);
            let v = if movs { let a = s.get(6); let v = s.load(t, a); let a = s.b.ins().iadd(a, step); s.set(6, a); v } else { s.rd(match n { 1 => R::AL, 2 => R::AX, _ => R::EAX }) };
            s.store(v, d); let d = s.b.ins().iadd(d, step); s.set(7, d);
        };
        if !i.has_rep_prefix() { one(self); return Ok(()); }
        let (head, body, end) = (self.b.create_block(), self.b.create_block(), self.b.create_block());
        self.b.ins().jump(head, &[]); self.b.switch_to_block(head);
        let c = self.get(1); self.b.ins().brif(c, body, &[], end, &[]);
        self.b.switch_to_block(body); one(self); let c = self.get(1); let c = self.b.ins().iadd_imm_s(c, -1); self.set(1, c); self.b.ins().jump(head, &[]);
        self.b.switch_to_block(end);
        Ok(())
    }

    /// One instruction that does not change the flow.
    fn ins(&mut self, i: &Instruction) -> E {
        let m = i.mnemonic();
        let vf = |t| if t == F32 { F32X4 } else { F64X2 };
        match m {
            M::Nop | M::Wait | M::Prefetcht2 | M::Endbr32 | M::Pause | M::Emms | M::Fnclex => {}
            M::Mov => {
                if matches!(i.op0_register(), R::FS | R::DS | R::ES | R::SS | R::GS) || matches!(i.op1_register(), R::FS | R::DS | R::ES | R::SS | R::GS | R::CS) { return Err("segmento".into()); }
                let v = self.src(i, 1)?; if i.op0_kind() == OpKind::Memory { let a = self.ea(i); self.store(v, a) } else { self.wr(i.op0_register(), v) }
            }
            M::Lea => { let a = self.ea(i); let a = if i.op0_register().size() == 2 { self.b.ins().ireduce(I16, a) } else { a }; self.wr(i.op0_register(), a) }
            M::Movzx | M::Movsx => { let v = self.src(i, 1)?; let t = ity(i.op0_register().size() as u32); let v = if m == M::Movzx { self.b.ins().uextend(t, v) } else { self.b.ins().sextend(t, v) }; self.wr(i.op0_register(), v) }
            M::Push => { let v = self.src(i, 0)?; if self.b.func.dfg.value_type(v) != I32 { return Err("push 16".into()); } self.push(v) }
            M::Pop => { let v = self.pop(); if i.op0_kind() == OpKind::Memory { let a = self.ea(i); self.store(v, a) } else { if i.op0_register().size() != 4 { return Err("pop 16".into()); } self.wr(i.op0_register(), v) } }
            M::Leave => { let v = self.get(5); self.set(4, v); let v = self.pop(); self.set(5, v) }
            M::Xchg => { let (a, at) = self.dst(i); let b = self.rd(i.op1_register()); self.put(i, at, b); self.wr(i.op1_register(), a) }
            M::Xadd => { let (a, at) = self.dst(i); let b = self.rd(i.op1_register()); let r = self.b.ins().iadd(a, b); self.wr(i.op1_register(), a); self.put(i, at, r); self.flags_add(a, b, r, None) }
            M::Cmpxchg => { let (a, at) = self.dst(i); let n = self.rd(i.op1_register()); let t = self.b.func.dfg.value_type(a); if t != I32 { return Err("cmpxchg".into()); }
                let e = self.get(0); let r = self.b.ins().isub(e, a); let q = self.b.ins().icmp(IntCC::Equal, e, a); let w = self.b.ins().select(q, n, a); self.put(i, at, w); let v = self.b.ins().select(q, e, a); self.set(0, v); self.flags_sub(e, a, r, None) }
            M::Add | M::Adc => { let (a, at) = self.dst(i); let b = self.src(i, 1)?; let r = self.b.ins().iadd(a, b);
                if m == M::Adc { let c = self.v(self.cf); let t = self.b.func.dfg.value_type(a); let w = if t == I8 { c } else { self.b.ins().uextend(t, c) }; let r = self.b.ins().iadd(r, w); self.put(i, at, r); self.flags_add(a, b, r, Some(c)) } else { self.put(i, at, r); self.flags_add(a, b, r, None) } }
            M::Sub | M::Sbb | M::Cmp => { let (a, at) = self.dst(i); let b = self.src(i, 1)?; let r = self.b.ins().isub(a, b);
                if m == M::Sbb { let c = self.v(self.cf); let t = self.b.func.dfg.value_type(a); let w = if t == I8 { c } else { self.b.ins().uextend(t, c) }; let r = self.b.ins().isub(r, w); self.put(i, at, r); self.flags_sub(a, b, r, Some(c)) } else { if m == M::Sub { self.put(i, at, r); } self.flags_sub(a, b, r, None) } }
            M::And | M::Or | M::Xor | M::Test => {
                if m == M::Xor && i.op0_kind() == OpKind::Register && i.op1_kind() == OpKind::Register && i.op0_register() == i.op1_register() { let z = self.c(ity(i.op0_register().size() as u32), 0); self.wr(i.op0_register(), z); self.flags_logic(z); return Ok(()); }
                let (a, at) = self.dst(i); let b = self.src(i, 1)?; let r = match m { M::Or => self.b.ins().bor(a, b), M::Xor => self.b.ins().bxor(a, b), _ => self.b.ins().band(a, b) }; if m != M::Test { self.put(i, at, r); } self.flags_logic(r) }
            M::Inc | M::Dec => { let c = self.v(self.cf); let (a, at) = self.dst(i); let t = self.b.func.dfg.value_type(a); let one = self.c(t, 1);
                if m == M::Inc { let r = self.b.ins().iadd(a, one); self.put(i, at, r); self.flags_add(a, one, r, None) } else { let r = self.b.ins().isub(a, one); self.put(i, at, r); self.flags_sub(a, one, r, None); }
                self.b.def_var(self.cf, c); self.lazy = Lazy::None }
            M::Neg => { let (a, at) = self.dst(i); let t = self.b.func.dfg.value_type(a); let z = self.c(t, 0); let r = self.b.ins().isub(z, a); self.put(i, at, r); self.flags_sub(z, a, r, None) }
            M::Not => { let (a, at) = self.dst(i); let r = self.b.ins().bnot(a); self.put(i, at, r) }
            M::Shl | M::Sal | M::Shr | M::Sar | M::Rol | M::Ror => self.shift(i, m)?,
            M::Shld | M::Shrd if i.op2_kind() != OpKind::Register => { let (a, at) = self.dst(i); if self.b.func.dfg.value_type(a) != I32 || i.op2_kind() == OpKind::Register { return Err("shrd".into()); } let k = (i.immediate(2) & 31) as i64; if k == 0 { return Ok(()); } let s = self.rd(i.op1_register());
                let (x, y) = if m == M::Shld { (self.b.ins().ishl_imm_s(a, k), self.b.ins().ushr_imm_s(s, 32 - k)) } else { (self.b.ins().ushr_imm_s(a, k), self.b.ins().ishl_imm_s(s, 32 - k)) }; let r = self.b.ins().bor(x, y);
                let c = self.b.ins().ushr_imm_s(a, if m == M::Shld { 32 - k } else { k - 1 }); let c = self.b.ins().band_imm_s(c, 1); let c = self.b.ins().ireduce(I8, c); self.b.def_var(self.cf, c); self.sf_zf_pf(r); self.lazy = Lazy::Res(r); self.put(i, at, r) }
            M::Bt | M::Bts | M::Btr | M::Btc => { if i.op0_kind() == OpKind::Memory && i.op1_kind() == OpKind::Register { return Err("bt mem".into()); } let (a, at) = self.dst(i); let t = self.b.func.dfg.value_type(a); let b = self.src(i, 1)?; let b = self.b.ins().band_imm_s(b, t.bits() as i64 - 1);
                let s = self.b.ins().ushr(a, b); let c = self.b.ins().band_imm_s(s, 1); let c = if t == I8 { c } else { self.b.ins().ireduce(I8, c) }; self.b.def_var(self.cf, c); self.lazy = Lazy::None;
                if m != M::Bt { let o = self.c(t, 1); let k = self.b.ins().ishl(o, b); let r = match m { M::Bts => self.b.ins().bor(a, k), M::Btr => self.b.ins().band_not(a, k), _ => self.b.ins().bxor(a, k) }; self.put(i, at, r) } }
            M::Imul => {
                let (a, b) = match i.op_count() { 1 => return self.mul1(i, true), 2 => (self.rd(i.op0_register()), self.src(i, 1)?), _ => { let s = self.src(i, 1)?; let t = self.b.func.dfg.value_type(s); (s, self.c(t, i.immediate(2) as i64)) } };
                let r = self.b.ins().imul(a, b); let t = self.b.func.dfg.value_type(a); let w = ity(t.bytes() * 2);
                let (x, y) = (self.b.ins().sextend(w, a), self.b.ins().sextend(w, b)); let f = self.b.ins().imul(x, y); let s = self.b.ins().sextend(w, r); let o = self.b.ins().icmp(IntCC::NotEqual, f, s);
                self.b.def_var(self.cf, o); self.b.def_var(self.of, o); self.lazy = Lazy::None; self.wr(i.op0_register(), r) }
            M::Mul => return self.mul1(i, false),
            M::Div | M::Idiv => { let (d, _) = self.dst(i); if self.b.func.dfg.value_type(d) != I32 { return Err("div 8/16".into()); } let sg = m == M::Idiv;
                let (lo, hi) = (self.get(0), self.get(2)); let n = { let (l, h) = (self.b.ins().uextend(I64, lo), self.b.ins().uextend(I64, hi)); let h = self.b.ins().ishl_imm_s(h, 32); self.b.ins().bor(l, h) }; let w = if sg { self.b.ins().sextend(I64, d) } else { self.b.ins().uextend(I64, d) };
                // the port gives 0 where x86 would stop
                let z = self.b.ins().icmp_imm_s(IntCC::Equal, w, 0); let one = self.b.ins().iconst(I64, 1); let zero = self.b.ins().iconst(I64, 0); let safe = self.b.ins().select(z, one, w);
                let safe = if sg { let m1 = self.b.ins().icmp_imm_s(IntCC::Equal, safe, -1); let mn = self.b.ins().iconst(I64, i64::MIN); let e = self.b.ins().icmp(IntCC::Equal, n, mn); let e = self.b.ins().band(e, m1); self.b.ins().select(e, one, safe) } else { safe };
                let (q, r) = if sg { (self.b.ins().sdiv(n, safe), self.b.ins().srem(n, safe)) } else { (self.b.ins().udiv(n, safe), self.b.ins().urem(n, safe)) };
                let q = self.b.ins().select(z, zero, q); let r = self.b.ins().select(z, zero, r); let q = self.b.ins().ireduce(I32, q); let r = self.b.ins().ireduce(I32, r); self.set(0, q); self.set(2, r); self.lazy = Lazy::None }
            M::Cdq => { let a = self.get(0); let s = self.b.ins().sshr_imm_s(a, 31); self.set(2, s) }
            M::Cwde => { let a = self.rd(R::AX); let s = self.b.ins().sextend(I32, a); self.set(0, s) }
            M::Bsr | M::Bsf => { let s = self.src(i, 1)?; if self.b.func.dfg.value_type(s) != I32 { return Err("bsr".into()); } let z = self.b.ins().icmp_imm_s(IntCC::Equal, s, 0); let o = self.rd(i.op0_register());
                let r = if m == M::Bsf { self.b.ins().ctz(s) } else { let c = self.b.ins().clz(s); self.b.ins().bxor_imm_s(c, 31) }; let r = self.b.ins().select(z, o, r); self.b.def_var(self.zf, z); self.lazy = Lazy::None; self.wr(i.op0_register(), r) }
            M::Lahf => { let f = [(self.cf, 0), (self.pf, 2), (self.af, 4), (self.zf, 6), (self.sf, 7)]; let mut r = self.c(I8, 2); for (v, k) in f { let v = self.v(v); let v = self.b.ins().ishl_imm_s(v, k); r = self.b.ins().bor(r, v); } self.wr(R::AH, r) }
            M::Cld | M::Std => { let v = self.c(I8, (m == M::Std) as i64); self.b.ins().store(stf(), v, self.st, DF); }
            M::Clc | M::Stc => { let v = self.c(I8, (m == M::Stc) as i64); self.b.def_var(self.cf, v); self.lazy = Lazy::None }
            M::Cmc => { let c = self.v(self.cf); let c = self.b.ins().bxor_imm_s(c, 1); self.b.def_var(self.cf, c); self.lazy = Lazy::None }
            M::Lodsb | M::Lodsd | M::Scasb | M::Scasd if !i.has_rep_prefix() && !i.has_repne_prefix() => {
                let n = if matches!(m, M::Lodsb | M::Scasb) { 1u32 } else { 4 }; let lod = matches!(m, M::Lodsb | M::Lodsd); let k = if lod { 6 } else { 7 };
                let df = self.b.ins().load(I8, stf(), self.st, DF); let back = self.b.ins().icmp_imm_s(IntCC::NotEqual, df, 0); let (p, q) = (self.c32(n), self.c32((n as i32).wrapping_neg() as u32)); let step = self.b.ins().select(back, q, p);
                let a = self.get(k); let v = self.load(ity(n), a); let a = self.b.ins().iadd(a, step); self.set(k, a); let acc = if n == 1 { R::AL } else { R::EAX };
                if lod { self.wr(acc, v) } else { let x = self.rd(acc); let r = self.b.ins().isub(x, v); self.flags_sub(x, v, r, None) } }
            M::Rcr if i.op1_kind() != OpKind::Register && i.immediate(1) & 31 == 1 => { let c = self.v(self.cf); let (a, at) = self.dst(i); let t = self.b.func.dfg.value_type(a); let w = if t == I8 { c } else { self.b.ins().uextend(t, c) };
                let h = self.b.ins().ishl_imm_s(w, t.bits() as i64 - 1); let l = self.b.ins().ushr_imm_s(a, 1); let r = self.b.ins().bor(h, l); let n = self.b.ins().band_imm_s(a, 1); let n = if t == I8 { n } else { self.b.ins().ireduce(I8, n) };
                self.b.def_var(self.cf, n); self.lazy = Lazy::None; self.put(i, at, r) }
            M::Cmpxchg8b => { let a = self.ea(i); let o = self.load(I64, a); let j = |s: &mut Self, l: usize, h: usize| { let (l, h) = (s.get(l), s.get(h)); let (l, h) = (s.b.ins().uextend(I64, l), s.b.ins().uextend(I64, h)); let h = s.b.ins().ishl_imm_s(h, 32); s.b.ins().bor(l, h) };
                let (e, n) = (j(self, 0, 2), j(self, 3, 1)); let q = self.b.ins().icmp(IntCC::Equal, e, o); let w = self.b.ins().select(q, n, o); self.store(w, a);
                let l = self.b.ins().ireduce(I32, o); let h = self.b.ins().ushr_imm_s(o, 32); let h = self.b.ins().ireduce(I32, h); self.set(0, l); self.set(2, h); self.b.def_var(self.zf, q); self.lazy = Lazy::None }
            M::Shld | M::Shrd if i.op2_kind() == OpKind::Register => { let (a, at) = self.dst(i); if self.b.func.dfg.value_type(a) != I32 { return Err("shrd 16".into()); } let s = self.rd(i.op1_register()); let n = self.rd(R::CL); let n = self.b.ins().band_imm_s(n, 31); let n = self.b.ins().uextend(I32, n);
                let (hi, lo) = if m == M::Shld { (a, s) } else { (s, a) }; let (hi, lo) = (self.b.ins().uextend(I64, hi), self.b.ins().uextend(I64, lo)); let hi = self.b.ins().ishl_imm_s(hi, 32); let w = self.b.ins().bor(hi, lo);
                let n1 = self.b.ins().iadd_imm_s(n, -1); let (r, c) = if m == M::Shld { let r = self.b.ins().ishl(w, n); let r = self.b.ins().ushr_imm_s(r, 32); let c = self.b.ins().ishl(w, n1); (r, self.b.ins().ushr_imm_s(c, 63)) } else { (self.b.ins().ushr(w, n), self.b.ins().ushr(w, n1)) };
                let r = self.b.ins().ireduce(I32, r); let c = self.b.ins().band_imm_s(c, 1); let c = self.b.ins().ireduce(I8, c); let z = self.b.ins().icmp_imm_s(IntCC::Equal, n, 0);
                let old = [self.v(self.cf), self.v(self.zf), self.v(self.sf), self.v(self.pf)]; self.sf_zf_pf(r); self.b.def_var(self.cf, c); for (f, o) in [self.cf, self.zf, self.sf, self.pf].into_iter().zip(old) { let v = self.v(f); let v = self.b.ins().select(z, o, v); self.b.def_var(f, v); }
                self.lazy = Lazy::None; self.put(i, at, r) }
            M::Stosb => self.string(i, 1, false)?, M::Stosw => self.string(i, 2, false)?, M::Stosd => self.string(i, 4, false)?,
            M::Movsb => self.string(i, 1, true)?, M::Movsw => self.string(i, 2, true)?,
            M::Movsd if i.op0_kind() != OpKind::Register && i.op1_kind() != OpKind::Register => self.string(i, 4, true)?,
            _ => return self.sse(i, m, vf),
        }
        Ok(())
    }
    fn mul1(&mut self, i: &Instruction, sg: bool) -> E {
        let (d, _) = self.dst(i); if self.b.func.dfg.value_type(d) != I32 { return Err("mul 8/16".into()); } let a = self.get(0);
        let (x, y) = if sg { (self.b.ins().sextend(I64, a), self.b.ins().sextend(I64, d)) } else { (self.b.ins().uextend(I64, a), self.b.ins().uextend(I64, d)) };
        let p = self.b.ins().imul(x, y); let lo = self.b.ins().ireduce(I32, p); let h = self.b.ins().ushr_imm_s(p, 32); let hi = self.b.ins().ireduce(I32, h);
        let o = if sg { let s = self.b.ins().sextend(I64, lo); self.b.ins().icmp(IntCC::NotEqual, s, p) } else { self.b.ins().icmp_imm_s(IntCC::NotEqual, hi, 0) };
        self.set(0, lo); self.set(2, hi); self.b.def_var(self.cf, o); self.b.def_var(self.of, o); self.lazy = Lazy::None; Ok(())
    }

    fn sse(&mut self, i: &Instruction, m: M, vf: impl Fn(Type) -> Type) -> E {
        let cc = i.condition_code();
        if cc != ConditionCode::None {
            if i.op_count() == 1 { let c = self.cond(cc); if i.op0_kind() == OpKind::Memory { let a = self.ea(i); self.store(c, a) } else { self.wr(i.op0_register(), c) } return Ok(()); }   // setcc
            let c = self.cond(cc); let s = self.src(i, 1)?; let o = self.rd(i.op0_register()); let r = self.b.ins().select(c, s, o); self.wr(i.op0_register(), r); return Ok(());                    // cmovcc
        }
        let d = i.op0_register();
        if (0..i.op_count()).any(|k| i.op_kind(k) == OpKind::Register && (i.op_register(k).is_mm() || i.op_register(k).is_ymm())) { return Err(format!("{m:?} mmx/avx")); }
        match m {
            M::Movss | M::Movsd => { let t = if m == M::Movss { F32 } else { F64 };
                if i.op0_kind() == OpKind::Memory { let v = self.lane(i.op1_register(), t); let a = self.ea(i); self.store(v, a) }
                else if i.op1_kind() == OpKind::Register { let v = self.lane(i.op1_register(), t); self.set_lane(d, v) }
                else { let a = self.ea(i); let v = self.load(t, a); let v = self.zero_x(v); self.xw(d, v) } }
            M::Movaps | M::Movups | M::Movapd | M::Movupd | M::Movdqa | M::Movdqu => if i.op0_kind() == OpKind::Memory { let v = self.xr(i.op1_register()); let a = self.ea(i); self.store(v, a) } else { let v = self.xs(i, 1, I32X4); self.xw(d, v) },
            M::Movd => if d.is_xmm() { let v = self.src(i, 1)?; let v = self.zero_x(v); self.xw(d, v) } else { let v = self.xr(i.op1_register()); let v = self.b.ins().extractlane(v, 0); if i.op0_kind() == OpKind::Memory { let a = self.ea(i); self.store(v, a) } else { self.wr(d, v) } },
            M::Movq | M::Movlpd | M::Movlps => {
                if i.op0_kind() == OpKind::Memory { let v = self.lane(i.op1_register(), F64); let a = self.ea(i); self.store(v, a) }
                else { let v = self.fs(i, 1, F64); if m == M::Movq { let v = self.zero_x(v); self.xw(d, v) } else { self.set_lane(d, v) } } }
            M::Movhps | M::Movhpd => if i.op0_kind() == OpKind::Memory { let v = self.xr(i.op1_register()); let v = self.cast(F64X2, v); let v = self.b.ins().extractlane(v, 1); let a = self.ea(i); self.store(v, a) } else { let a = self.ea(i); let v = self.load(F64, a); let x = self.xr(d); let x = self.cast(F64X2, x); let x = self.b.ins().insertlane(x, v, 1); self.xw(d, x) },
            M::Addss | M::Subss | M::Mulss | M::Divss | M::Minss | M::Maxss | M::Addsd | M::Subsd | M::Mulsd | M::Divsd | M::Minsd | M::Maxsd => {
                let t = if matches!(m, M::Addss | M::Subss | M::Mulss | M::Divss | M::Minss | M::Maxss) { F32 } else { F64 };
                let (a, b) = (self.lane(d, t), self.fs(i, 1, t)); let r = self.farith(m, a, b); self.set_lane(d, r) }
            M::Addps | M::Subps | M::Mulps | M::Divps | M::Minps | M::Maxps | M::Addpd | M::Subpd | M::Mulpd | M::Divpd => {
                let t = vf(if matches!(m, M::Addpd | M::Subpd | M::Mulpd | M::Divpd) { F64 } else { F32 }); let a = self.xr(d); let a = self.cast(t, a); let b = self.xs(i, 1, t); let r = self.farith(m, a, b); self.xw(d, r) }
            M::Sqrtss | M::Sqrtsd => { let v = self.fs(i, 1, if m == M::Sqrtss { F32 } else { F64 }); let r = self.b.ins().sqrt(v); self.set_lane(d, r) }
            M::Xorps | M::Pxor | M::Xorpd => if i.op1_kind() == OpKind::Register && i.op1_register() == d { let z = self.c32(0); let v = self.b.ins().splat(I32X4, z); self.xw(d, v) } else { let (a, b) = (self.xr(d), self.xs(i, 1, I32X4)); let r = self.b.ins().bxor(a, b); self.xw(d, r) },
            M::Andps | M::Pand | M::Andpd => { let (a, b) = (self.xr(d), self.xs(i, 1, I32X4)); let r = self.b.ins().band(a, b); self.xw(d, r) }
            M::Andnps | M::Pandn | M::Andnpd => { let (a, b) = (self.xr(d), self.xs(i, 1, I32X4)); let r = self.b.ins().band_not(b, a); self.xw(d, r) }
            M::Orps | M::Por | M::Orpd => { let (a, b) = (self.xr(d), self.xs(i, 1, I32X4)); let r = self.b.ins().bor(a, b); self.xw(d, r) }
            M::Paddb | M::Paddw | M::Paddd | M::Psubb | M::Psubw | M::Psubd | M::Pmulld | M::Pmullw | M::Pcmpeqb | M::Pcmpeqw | M::Pcmpeqd | M::Pcmpgtb | M::Pcmpgtd | M::Paddsw | M::Paddusb | M::Psubusb | M::Pmaxsd | M::Pminsd | M::Pminud => {
                let t = match m { M::Paddb | M::Psubb | M::Pcmpeqb | M::Pcmpgtb | M::Paddusb | M::Psubusb => I8X16, M::Paddw | M::Psubw | M::Pmullw | M::Pcmpeqw | M::Paddsw => I16X8, _ => I32X4 };
                let a = self.xr(d); let a = self.cast(t, a); let b = self.xs(i, 1, t); let n = self.b.ins();
                let r = match m { M::Paddb | M::Paddw | M::Paddd => n.iadd(a, b), M::Psubb | M::Psubw | M::Psubd => n.isub(a, b), M::Pmulld | M::Pmullw => n.imul(a, b), M::Pcmpeqb | M::Pcmpeqw | M::Pcmpeqd => n.icmp(IntCC::Equal, a, b), M::Pcmpgtb | M::Pcmpgtd => n.icmp(IntCC::SignedGreaterThan, a, b),
                    M::Paddsw => n.sadd_sat(a, b), M::Paddusb => n.uadd_sat(a, b), M::Psubusb => n.usub_sat(a, b), M::Pmaxsd => n.smax(a, b), M::Pminsd => n.smin(a, b), _ => n.umin(a, b) }; self.xw(d, r) }
            M::Psrldq | M::Pslldq => { let k = i.immediate(1).min(16) as u8; let v = self.xr(d); let v = self.cast(I8X16, v); let z0 = self.c(I8, 0); let z = self.b.ins().splat(I8X16, z0);
                let mask: Vec<u8> = (0..16u8).map(|n| if m == M::Psrldq { if n + k < 16 { n + k } else { 16 } } else if n >= k { n - k } else { 16 }).collect(); let r = self.shuf(v, z, &mask); self.xw(d, r) }
            M::Pshufd | M::Shufps | M::Pshuflw | M::Pshufhw | M::Unpcklps | M::Punpckldq | M::Punpckhdq | M::Unpckhps | M::Punpcklbw | M::Punpckhbw | M::Punpcklwd | M::Punpckhwd | M::Punpcklqdq | M::Punpckhqdq | M::Unpcklpd | M::Unpckhpd | M::Movlhps | M::Movhlps => {
                let a = self.xr(d); let a = self.cast(I8X16, a); let b = self.xs(i, 1, I8X16); let im = if i.op_count() == 3 { i.immediate(2) as u8 } else { 0 };
                let d4 = |l: [u8; 4]| -> Vec<u8> { l.iter().flat_map(|n| (0..4).map(move |k| n * 4 + k)).collect() }; let q = |n: u8| im >> (2 * n) & 3;
                let inter = |w: u8, hi: bool| -> Vec<u8> { let half = 8 / w; let s = if hi { 8 } else { 0 }; (0..half).flat_map(|n| (0..w).map(move |k| s + n * w + k).chain((0..w).map(move |k| 16 + s + n * w + k))).collect() };
                let mask = match m { M::Pshufd => d4([4 + q(0), 4 + q(1), 4 + q(2), 4 + q(3)]), M::Shufps => d4([q(0), q(1), 4 + q(2), 4 + q(3)]),
                    M::Pshuflw => (0..4).flat_map(|n| [16 + q(n) * 2, 17 + q(n) * 2]).chain(24..32).collect(), M::Pshufhw => (16..24).chain((0..4).flat_map(|n| [24 + q(n) * 2, 25 + q(n) * 2])).collect(),
                    M::Unpcklps | M::Punpckldq => inter(4, false), M::Unpckhps | M::Punpckhdq => inter(4, true), M::Punpcklbw => inter(1, false), M::Punpckhbw => inter(1, true), M::Punpcklwd => inter(2, false), M::Punpckhwd => inter(2, true),
                    M::Unpcklpd | M::Punpcklqdq | M::Movlhps => inter(8, false), M::Unpckhpd | M::Punpckhqdq => inter(8, true), _ => (24..32).chain(8..16).collect() };
                let r = self.shuf(a, b, &mask); self.xw(d, r) }
            M::Psraw | M::Psrad | M::Pslld | M::Psrlw | M::Psllw | M::Psrlq | M::Psrld | M::Psllq if i.op1_kind() != OpKind::Register && i.op1_kind() != OpKind::Memory => {
                let t = match m { M::Psraw | M::Psrlw | M::Psllw => I16X8, M::Psrlq | M::Psllq => I64X2, _ => I32X4 }; let bits = t.lane_bits() as i64; let k = i.immediate(1) as i64; let v = self.xr(d); let v = self.cast(t, v);
                let r = if matches!(m, M::Psraw | M::Psrad) { self.b.ins().sshr_imm_s(v, k.min(bits - 1)) } else if k >= bits { let z = self.c(I8, 0); let z = self.b.ins().splat(I8X16, z); self.cast(t, z) } else if matches!(m, M::Pslld | M::Psllw | M::Psllq) { self.b.ins().ishl_imm_s(v, k) } else { self.b.ins().ushr_imm_s(v, k) }; self.xw(d, r) }
            M::Psrad | M::Pslld | M::Psrld | M::Psraw | M::Psllw | M::Psrlw => { let t = if matches!(m, M::Psraw | M::Psllw | M::Psrlw) { I16X8 } else { I32X4 }; let bits = t.lane_bits() as i64;
                let n = self.xs(i, 1, I64X2); let n = self.b.ins().extractlane(n, 0); let big = self.b.ins().icmp_imm_s(IntCC::UnsignedGreaterThanOrEqual, n, bits); let n = self.b.ins().ireduce(I32, n); let v = self.xr(d); let v = self.cast(t, v);
                let r = if matches!(m, M::Psrad | M::Psraw) { let top = self.c32(bits as u32 - 1); let n = self.b.ins().select(big, top, n); self.b.ins().sshr(v, n) }
                    else { let r = if matches!(m, M::Pslld | M::Psllw) { self.b.ins().ishl(v, n) } else { self.b.ins().ushr(v, n) }; let z = self.c(I8, 0); let z = self.b.ins().splat(I8X16, z); let z = self.cast(t, z); self.b.ins().select(big, z, r) }; self.xw(d, r) }
            M::Pmovsxwd | M::Pmovzxwd if i.op1_kind() == OpKind::Register => { let v = self.xs(i, 1, I16X8); let r = if m == M::Pmovsxwd { self.b.ins().swiden_low(v) } else { self.b.ins().uwiden_low(v) }; self.xw(d, r) }
            M::Packuswb | M::Packsswb => { let a = self.xr(d); let a = self.cast(I16X8, a); let b = self.xs(i, 1, I16X8); let r = if m == M::Packuswb { self.b.ins().unarrow(a, b) } else { self.b.ins().snarrow(a, b) }; self.xw(d, r) }
            M::Pabsd => { let v = self.xs(i, 1, I32X4); let r = self.b.ins().iabs(v); self.xw(d, r) }
            M::Pshufb => { let a = self.xr(d); let a = self.cast(I8X16, a); let b = self.xs(i, 1, I8X16); let k = self.c(I8, 0x8f); let k = self.b.ins().splat(I8X16, k); let b = self.b.ins().band(b, k); let r = self.b.ins().swizzle(a, b); self.xw(d, r) }
            M::Palignr if i.immediate(2) <= 16 => { let k = i.immediate(2) as u8; let a = self.xr(d); let a = self.cast(I8X16, a); let b = self.xs(i, 1, I8X16); let mask: Vec<u8> = (0..16).map(|n| n + k).collect(); let r = self.shuf(b, a, &mask); self.xw(d, r) }
            M::Pmaddubsw => { let a = self.xr(d); let a = self.cast(I8X16, a); let b = self.xs(i, 1, I8X16); let mut p = [a, a];
                for h in 0..2 { let (x, y) = if h == 0 { (self.b.ins().uwiden_low(a), self.b.ins().swiden_low(b)) } else { (self.b.ins().uwiden_high(a), self.b.ins().swiden_high(b)) }; let q = self.b.ins().imul(x, y); p[h] = self.cast(I8X16, q); }
                let ev: Vec<u8> = (0..8u8).flat_map(|n| [4 * n, 4 * n + 1]).collect(); let od: Vec<u8> = (0..8u8).flat_map(|n| [4 * n + 2, 4 * n + 3]).collect(); let (e, o) = (self.shuf(p[0], p[1], &ev), self.shuf(p[0], p[1], &od)); let (e, o) = (self.cast(I16X8, e), self.cast(I16X8, o)); let r = self.b.ins().sadd_sat(e, o); self.xw(d, r) }
            M::Pmulhuw | M::Pmulhw => { let a = self.xr(d); let a = self.cast(I16X8, a); let b = self.xs(i, 1, I16X8); let mut p = [a, a]; let n = m == M::Pmulhuw;
                for h in 0..2 { let q = |s: &mut Self, v| match (n, h) { (true, 0) => s.b.ins().uwiden_low(v), (true, _) => s.b.ins().uwiden_high(v), (_, 0) => s.b.ins().swiden_low(v), _ => s.b.ins().swiden_high(v) }; let (x, y) = (q(self, a), q(self, b)); let q = self.b.ins().imul(x, y); p[h] = self.cast(I8X16, q); }
                let od: Vec<u8> = (0..8u8).flat_map(|n| [4 * n + 2, 4 * n + 3]).collect(); let r = self.shuf(p[0], p[1], &od); self.xw(d, r) }
            M::Comiss | M::Ucomiss | M::Comisd | M::Ucomisd => { let t = if matches!(m, M::Comiss | M::Ucomiss) { F32 } else { F64 }; let (a, b) = (self.lane(d, t), self.fs(i, 1, t));
                let u = self.b.ins().fcmp(FloatCC::Unordered, a, b); let z = self.b.ins().fcmp(FloatCC::UnorderedOrEqual, a, b); let c = self.b.ins().fcmp(FloatCC::UnorderedOrLessThan, a, b); let o = self.c(I8, 0);
                self.b.def_var(self.pf, u); self.b.def_var(self.zf, z); self.b.def_var(self.cf, c); self.b.def_var(self.of, o); self.b.def_var(self.sf, o); self.b.def_var(self.af, o); self.lazy = Lazy::F(a, b) }
            M::Cvttss2si | M::Cvttsd2si => { let v = self.fs(i, 1, if m == M::Cvttss2si { F32 } else { F64 }); let r = self.f2i(v, I32); self.wr(d, r) }
            M::Cvtss2si | M::Cvtsd2si => { let v = self.fs(i, 1, if m == M::Cvtss2si { F32 } else { F64 }); let v = self.b.ins().nearest(v); let r = self.f2i(v, I32); self.wr(d, r) }
            M::Cvtsi2ss | M::Cvtsi2sd => { let v = self.src(i, 1)?; let r = self.b.ins().fcvt_from_sint(if m == M::Cvtsi2ss { F32 } else { F64 }, v); self.set_lane(d, r) }
            M::Cvtss2sd => { let v = self.fs(i, 1, F32); let r = self.b.ins().fpromote(F64, v); self.set_lane(d, r) }
            M::Cvtsd2ss => { let v = self.fs(i, 1, F64); let r = self.b.ins().fdemote(F32, v); self.set_lane(d, r) }
            M::Cvtdq2ps => { let v = self.xs(i, 1, I32X4); let r = self.b.ins().fcvt_from_sint(F32X4, v); self.xw(d, r) }
            M::Cvtps2pd => { let v = if i.op1_kind() == OpKind::Register { self.xr(i.op1_register()) } else { let a = self.ea(i); let v = self.load(F64, a); let v = self.zero_x(v); self.cast(I32X4, v) }; let v = self.cast(F32X4, v); let r = self.b.ins().fvpromote_low(v); self.xw(d, r) }
            M::Cvtpd2ps => { let v = self.xs(i, 1, F64X2); let r = self.b.ins().fvdemote(v); self.xw(d, r) }
            M::Cvtdq2pd => { let v = if i.op1_kind() == OpKind::Register { self.xr(i.op1_register()) } else { let a = self.ea(i); let v = self.load(I64, a); let v = self.zero_x(v); self.cast(I32X4, v) }; let w = self.b.ins().swiden_low(v); let r = self.b.ins().fcvt_from_sint(F64X2, w); self.xw(d, r) }
            _ => return self.x87(i, m),
        }
        Ok(())
    }
    fn shuf(&mut self, a: Value, b: Value, mask: &[u8]) -> Value { let m = self.b.func.dfg.immediates.push(cranelift_codegen::ir::ConstantData::from(mask)); self.b.ins().shuffle(a, b, m) }
    fn farith(&mut self, m: M, a: Value, b: Value) -> Value {
        match m {
            M::Addss | M::Addsd | M::Addps | M::Addpd => self.b.ins().fadd(a, b), M::Subss | M::Subsd | M::Subps | M::Subpd => self.b.ins().fsub(a, b),
            M::Mulss | M::Mulsd | M::Mulps | M::Mulpd => self.b.ins().fmul(a, b), M::Divss | M::Divsd | M::Divps | M::Divpd => self.b.ins().fdiv(a, b),
            _ => { // min and max give the second one when they cannot tell
                let t = self.b.func.dfg.value_type(a); let c = self.b.ins().fcmp(if matches!(m, M::Minss | M::Minsd | M::Minps) { FloatCC::LessThan } else { FloatCC::GreaterThan }, a, b);
                if t.is_vector() { let (x, y) = (self.cast(I32X4, a), self.cast(I32X4, b)); let r = self.b.ins().bitselect(c, x, y); self.cast(t, r) } else { self.b.ins().select(c, a, b) } }
        }
    }
    fn x87(&mut self, i: &Instruction, m: M) -> E {
        let sti = |r: R| r as u32 - R::ST0 as u32;
        let mem = i.op0_kind() == OpKind::Memory;
        let rm = |s: &mut Self| { let a = s.ea(i); if i.memory_size().size() == 4 { let v = s.load(F32, a); s.b.ins().fpromote(F64, v) } else { s.load(F64, a) } };
        if mem && !matches!(i.memory_size().size(), 4 | 8) && !matches!(m, M::Fnstcw | M::Fldcw | M::Fisttp) { return Err(format!("{m:?} tamaño")); }
        match m {
            M::Fld => { let v = if mem { rm(self) } else { self.fget(sti(i.op0_register())) }; self.fpush(v) }
            M::Fld1 => { let v = self.b.ins().f64const(1.0); self.fpush(v) } M::Fldz => { let v = self.b.ins().f64const(0.0); self.fpush(v) }
            M::Fild => { let a = self.ea(i); let v = self.load(ity(i.memory_size().size() as u32), a); let v = self.b.ins().fcvt_from_sint(F64, v); self.fpush(v) }
            M::Fst | M::Fstp => { let v = self.fget(0); if mem { let a = self.ea(i); if i.memory_size().size() == 4 { let v = self.b.ins().fdemote(F32, v); self.store(v, a) } else { self.store(v, a) } } else { self.fset(sti(i.op0_register()), v) } if m == M::Fstp { self.fpop() } }
            M::Fisttp => { let v = self.fget(0); let a = self.ea(i); let n = i.memory_size().size() as u32; let r = if n == 8 { self.f2i(v, I64) } else { let w = self.f2i(v, I32); if n == 2 { self.b.ins().ireduce(I16, w) } else { w } }; self.store(r, a); self.fpop() }
            M::Fxch => { let k = sti(i.op1_register()).max(sti(i.op0_register())); let (a, b) = (self.fget(0), self.fget(k)); self.fset(0, b); self.fset(k, a) }
            M::Fchs => { let v = self.fget(0); let v = self.b.ins().fneg(v); self.fset(0, v) } M::Fabs => { let v = self.fget(0); let v = self.b.ins().fabs(v); self.fset(0, v) }
            M::Fadd | M::Fsub | M::Fmul | M::Fdiv | M::Fsubr | M::Fdivr | M::Faddp | M::Fsubp | M::Fmulp | M::Fdivp | M::Fsubrp | M::Fdivrp => {
                let (k, s) = if mem { (0, rm(self)) } else { let (a, b) = (sti(i.op0_register()), sti(i.op1_register())); let v = self.fget(b); (a, v) }; let a = self.fget(k);
                let r = match m { M::Fadd | M::Faddp => self.b.ins().fadd(a, s), M::Fsub | M::Fsubp => self.b.ins().fsub(a, s), M::Fmul | M::Fmulp => self.b.ins().fmul(a, s), M::Fdiv | M::Fdivp => self.b.ins().fdiv(a, s), M::Fsubr | M::Fsubrp => self.b.ins().fsub(s, a), _ => self.b.ins().fdiv(s, a) };
                self.fset(k, r); if matches!(m, M::Faddp | M::Fsubp | M::Fmulp | M::Fdivp | M::Fsubrp | M::Fdivrp) { self.fpop() } }
            M::Frndint => { let v = self.fget(0); let r = self.b.ins().nearest(v); self.fset(0, r) }
            M::Fnstcw => { let v = self.b.ins().load(I16, stf(), self.st, FCW); let a = self.ea(i); self.store(v, a) }
            M::Fldcw => { let a = self.ea(i); let v = self.load(I16, a); self.b.ins().store(stf(), v, self.st, FCW); }
            M::Fnstsw if !mem => { let v = self.b.ins().load(I16, stf(), self.st, FSW); self.wr(R::AX, v) }
            _ => return Err(format!("{m:?}")),
        }
        Ok(())
    }
}
pub struct Code { pub bytes: Vec<u8>, pub relocs: Vec<(u32, u8)>, pub insns: usize, pub traps: Vec<String> }

/// Translates the function at `entry` (or the rest of one, from the middle). A jump to the start of another is a tail call;
/// `lo..hi`: how far the function may reach.
pub fn translate(img: &Image, isa: &dyn TargetIsa, entry: u32, lo: u32, hi: u32, h: &dyn Host) -> Result<Code, String> {
    /* 1. the instructions and where the blocks start */
    let mut code: BTreeMap<u32, Instruction> = BTreeMap::new();
    let mut leaders: BTreeSet<u32> = BTreeSet::from([entry]);
    let mut tables: HashMap<u32, Vec<u32>> = HashMap::new();
    let mut todo = vec![entry]; let mut hooks: HashMap<u32, u32> = HashMap::new();
    let inside = |t: u32| t >= lo && t < hi && (t == entry || !h.is_start(t));
    while let Some(start) = todo.pop() {
        let mut ip = start;
        loop {
            if code.contains_key(&ip) { break; }
            if code.len() > 60000 { return Err("demasiado larga".into()); }
            let b = img.bytes(ip, 16);
            if b.is_empty() { if ip == entry { return Err(format!("sin bytes en {ip:08x}")); } break; }
            let i = Decoder::with_ip(32, b, ip as u64, DecoderOptions::NONE).decode();
            if i.is_invalid() { if ip == entry { return Err(format!("instruccion invalida en {ip:08x}")); } break; }        // data after a call that does not return
            let next = i.next_ip32();
            code.insert(ip, i);
            if let Some(o) = h.hook(ip) { hooks.insert(ip, o); if o != 0 && leaders.insert(o) { todo.push(o); } }
            match i.flow_control() {
                FlowControl::ConditionalBranch => { let t = i.near_branch32(); for t in [t, next] { if inside(t) && leaders.insert(t) || inside(t) && !code.contains_key(&t) { todo.push(t); } } break; }
                FlowControl::UnconditionalBranch => { let t = i.near_branch32(); if inside(t) { leaders.insert(t); todo.push(t); } break; }
                FlowControl::IndirectBranch => {
                    if i.op0_kind() == OpKind::Memory && i.memory_base() == R::None && i.memory_index_scale() == 4 && i.memory_index() != R::None {
                        let mut v = vec![];
                        for k in 0..2048u32 { match img.u32(i.memory_displacement32() + 4 * k) { Some(t) if inside(t) => v.push(t), Some(t) if t >= lo && t < hi => {} _ => break } }
                        for &t in &v { leaders.insert(t); todo.push(t); }
                        tables.insert(ip, v);
                    }
                    break;
                }
                FlowControl::Return | FlowControl::Interrupt | FlowControl::Exception => break,
                _ => ip = next,                                  // also when the lists have a start there: it goes on
            }
        }
    }
    /* 2. the registers it touches */
    let mut u = Used { g: 1 << 4, gw: 1 << 4, ..Default::default() };
    if !hooks.is_empty() { u.g = 255; u.gw = 255; }
    let mut fac = iced_x86::InstructionInfoFactory::new();
    for i in code.values() {
        for r in fac.info(i).used_registers() {
            let w = !matches!(r.access(), iced_x86::OpAccess::Read | iced_x86::OpAccess::CondRead | iced_x86::OpAccess::NoMemAccess);
            let r = r.register();
            if r.is_gpr() { let k = 1 << gpr(r).0; u.g |= k; if w { u.gw |= k; } } else if r.is_xmm() { let n = r as usize - R::XMM0 as usize; if n > 7 { return Err("xmm8+".into()); } u.x |= 1 << n; if w { u.xw |= 1 << n; } }
        }
    }
    /* 3. the code */
    let mut ctx = Context::new(); let mut traps = vec![];
    let ptr = AbiParam::new(I64);
    let mut sig = Signature::new(CallConv::SystemV); sig.params.push(ptr);
    ctx.func = cranelift_codegen::ir::Function::with_name_signature(UserFuncName::user(0, entry), sig);
    let mut fc = FunctionBuilderContext::new();
    {
        let mut b = FunctionBuilder::new(&mut ctx.func, &mut fc);
        let mut s2 = Signature::new(CallConv::SystemV); s2.params.push(ptr); s2.params.push(AbiParam::new(I32));
        let sig2 = b.import_signature(s2);
        let e = b.create_block(); b.append_block_params_for_function_params(e); b.switch_to_block(e);
        let st = b.block_params(e)[0];
        let mut s3 = Signature::new(CallConv::SystemV); s3.params.push(ptr); s3.params.push(AbiParam::new(I32)); s3.returns.push(AbiParam::new(I32));
        let sig_hook = b.import_signature(s3);
        let sym = std::array::from_fn(|i| { let n = b.func.declare_imported_user_function(cranelift_codegen::ir::UserExternalName { namespace: 0, index: i as u32 });
            b.create_global_value(cranelift_codegen::ir::GlobalValueData::Symbol { name: cranelift_codegen::ir::ExternalName::user(n), offset: 0i64.into(), colocated: false, tls: false }) });
        let base = b.ins().symbol_value(I64, sym[Sym::Base as usize]);
        let slots = b.declare_var(I64); let sl = b.ins().symbol_value(I64, sym[Sym::Slots as usize]); b.def_var(slots, sl);
        let g = std::array::from_fn(|_| b.declare_var(I32)); let x = std::array::from_fn(|_| b.declare_var(I32X4));
        let fl: [Variable; 6] = std::array::from_fn(|_| b.declare_var(I8));
        let z = b.ins().iconst(I8, 0); for f in fl { b.def_var(f, z); }
        let blocks: HashMap<u32, Block> = leaders.iter().map(|&l| (l, b.create_block())).collect();
        let mut t = Tr { b: &mut b, h, sig2, sig_hook, sym, slots, st, base, g, x, used: u, cf: fl[0], pf: fl[1], af: fl[2], zf: fl[3], sf: fl[4], of: fl[5], lazy: Lazy::None, blocks };
        t.reload();
        let first = t.blocks[&entry]; t.b.ins().jump(first, &[]);
        for &l in &leaders {
            let bl = t.blocks[&l]; t.b.switch_to_block(bl); t.lazy = Lazy::None;
            let mut ip = l;
            loop {
                let Some(i) = code.get(&ip).copied() else { if t.blocks.contains_key(&ip) && ip != l { t.go(ip); } else { t.trap(ip); t.b.ins().return_(&[]); } break };
                let next = i.next_ip32();
                if let Some(&o) = hooks.get(&ip) {
                    t.spill(); let p = t.b.ins().symbol_value(I64, t.sym[Sym::Hook as usize]); let a = t.c32(ip);
                    let c = t.b.ins().call_indirect(t.sig_hook, p, &[st, a]); let r = t.b.inst_results(c)[0]; t.reload();
                    let (y, n) = (t.b.create_block(), t.b.create_block()); t.b.ins().brif(r, y, &[], n, &[]);
                    t.b.switch_to_block(y); if o == 0 { t.b.ins().return_(&[]); } else { t.go(o); }
                    t.b.switch_to_block(n);
                }
                match i.flow_control() {
                    FlowControl::Next => { if let Err(e) = t.one(&i) { traps.push(format!("{e} {i} @{ip:08x}")); t.trap(ip); } }
                    FlowControl::ConditionalBranch => {
                        let c = match i.mnemonic() {
                            M::Jecxz => { let v = t.get(1); t.b.ins().icmp_imm_s(IntCC::Equal, v, 0) }
                            M::Loop | M::Loope | M::Loopne => { let v = t.get(1); let v = t.b.ins().iadd_imm_s(v, -1); t.set(1, v); let c = t.b.ins().icmp_imm_s(IntCC::NotEqual, v, 0);
                                if i.mnemonic() == M::Loop { c } else { let z = t.b.use_var(t.zf); let z = if i.mnemonic() == M::Loope { z } else { t.b.ins().bxor_imm_s(z, 1) }; t.b.ins().band(c, z) } }
                            M::Jcxz => return Err("jcxz".into()),
                            _ => t.cond(i.condition_code()),
                        };
                        let far = |t: &mut Tr, va: u32| t.blocks.get(&va).copied().ok_or(va);
                        let (y, n) = (far(&mut t, i.near_branch32()), far(&mut t, next));
                        let mk = |t: &mut Tr, r: Result<Block, u32>| match r { Ok(b) => (b, None), Err(va) => (t.b.create_block(), Some(va)) };
                        let ((yb, yv), (nb, nv)) = (mk(&mut t, y), mk(&mut t, n));
                        t.b.ins().brif(c, yb, &[], nb, &[]);
                        for (b, v) in [(yb, yv), (nb, nv)] { if let Some(va) = v { t.b.switch_to_block(b); t.go(va); } }
                        break;
                    }
                    FlowControl::UnconditionalBranch => { t.go(i.near_branch32()); break; }
                    FlowControl::IndirectBranch => {
                        let v = t.src(&i, 0)?;
                        let other = t.b.create_block();
                        let mut sw = Switch::new();
                        if let Some(tb) = tables.get(&ip) { for x in tb.iter().collect::<BTreeSet<_>>() { sw.set_entry(*x as u128, t.blocks[x]); } }
                        sw.emit(t.b, v, other);
                        t.b.switch_to_block(other); t.leave(Sym::Jump, v); t.b.ins().return_(&[]);
                        break;
                    }
                    FlowControl::Call | FlowControl::IndirectCall => {
                        let to = if i.flow_control() == FlowControl::Call { None } else { Some(t.src(&i, 0)?) };
                        let ra = t.c32(next); t.push(ra);
                        match to { Some(v) => t.leave(Sym::Call, v), None => t.leave_to(Sym::Call, i.near_branch32()) }
                        t.reload();
                    }
                    FlowControl::Return => {
                        let v = t.pop(); if i.op_count() == 1 { let sp = t.get(4); let sp = t.b.ins().iadd_imm_s(sp, i.immediate(0) as i64); t.set(4, sp); }
                        t.spill(); t.b.ins().store(stf(), v, st, EIP); t.b.ins().return_(&[]); break;
                    }
                    _ => { t.trap(ip); t.b.ins().return_(&[]); break; }       // int3 after a call that does not return
                }
                ip = next;
                if t.blocks.contains_key(&ip) { t.go(ip); break; }
            }
        }
        t.b.seal_all_blocks();
        b.finalize(isa.frontend_config());
    }
    let n = code.len();
    let c = ctx.compile(isa, &mut Default::default()).map_err(|e| format!("{:?}", e.inner))?;
    let mut relocs = vec![];
    for r in c.buffer.relocs() {
        use cranelift_codegen::{binemit::Reloc, ir::ExternalName, RelocTarget as T};
        match (&r.target, r.kind) { (T::ExternalName(ExternalName::User(u)), Reloc::Abs8) if r.addend == 0 => relocs.push((r.offset, u.as_u32() as u8)), _ => return Err(format!("reubicacion {:?}", r.kind)) }
    }
    Ok(Code { bytes: c.code_buffer().to_vec(), relocs, insns: n, traps })
}
impl<'a, 'b> Tr<'a, 'b> { fn one(&mut self, i: &Instruction) -> E { self.ins(i) } }
