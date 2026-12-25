//! Threaded dispatch: each handler ends by tail calling the next op's handler, so every handler
//! owns its indirect jump. Handlers live in the module named after the [`Packed`] class they
//! decode.
//!
//! # Dispatch Invariants
//!
//! Every handler is only entered from [`enter`] (or tail-called by another handler) with:
//! - `vm` pointing to a uniquely borrowed, live [`Vm`] whose `frame`/`floor`/stacks are valid,
//! - `regs` pointing to `r0` of the current register window with room for all encoded register
//!   indices in the validated bytecode,
//! - `code` pointing to a valid bytecode buffer terminated by a halting/returning op and `pc`
//!   in bounds of `code`.

use super::*;

type V = *mut Vm<'static>;
/// `r0` of the current register window.
type R = *mut Value;

type Handler = unsafe fn(V, *const Packed, usize, Packed, R) -> usize;

struct Handlers<const B: bool>;

impl<const B: bool> Handlers<B> {
    const TABLE: [Handler; 64] = {
        let mut table: [Handler; 64] = [halt::<B>; 64];
        let mut i = 0;
        while i < Tag::COUNT {
            // SAFETY: Tag is repr(u8) with discriminants 0..COUNT
            table[i] = Self::handler(unsafe { std::mem::transmute::<u8, Tag>(i as u8) });
            i += 1;
        }
        table
    };

    const fn handler(tag: Tag) -> Handler {
        match tag {
            Tag::IAdd => rrr::i_add::<B>,
            Tag::IAddI => rri16::i_add_i::<B>,
            Tag::ISub => rrr::i_sub::<B>,
            Tag::IMul => rrr::i_mul::<B>,
            Tag::IMulI => rri16::i_mul_i::<B>,
            Tag::IDiv => rrr::i_div::<B>,
            Tag::IDivI => rri16::i_div_i::<B>,
            Tag::IMod => rrr::i_mod::<B>,
            Tag::IModI => rri16::i_mod_i::<B>,
            Tag::IAnd => rrr::i_and::<B>,
            Tag::IAndI => rri16::i_and_i::<B>,
            Tag::ILt => rrr::i_lt::<B>,
            Tag::IEq => rrr::i_eq::<B>,
            Tag::IEqI => rri16::i_eq_i::<B>,
            Tag::IGtI => rri16::i_gt_i::<B>,
            Tag::ILtI => rri16::i_lt_i::<B>,
            Tag::DAdd => rrr::d_add::<B>,
            Tag::DSub => rrr::d_sub::<B>,
            Tag::DMul => rrr::d_mul::<B>,
            Tag::DDiv => rrr::d_div::<B>,
            Tag::DLt => rrr::d_lt::<B>,
            Tag::DLe => rrr::d_le::<B>,
            Tag::SEq => rrr::s_eq::<B>,
            Tag::Mov => rr::mov::<B>,
            Tag::LoadI => ri21::load_i::<B>,
            Tag::LoadG => ru21::load_g::<B>,
            Tag::Jmp => t16::jmp::<B>,
            Tag::JmpF => rt16::jmp_f::<B>,
            Tag::JmpNeI => ri5t16::jmp_ne_i::<B>,
            Tag::JmpSNe => rrt16::jmp_s_ne::<B>,
            Tag::JmpILt => rrt16::jmp_i_lt::<B>,
            Tag::JmpIGe => rrt16::jmp_i_ge::<B>,
            Tag::JmpDNLt => rrt16::jmp_d_nlt::<B>,
            Tag::JmpDNLe => rrt16::jmp_d_nle::<B>,
            Tag::Switch => rk1u20::switch::<B>,
            Tag::Lookup => rrk1u15::lookup::<B>,
            Tag::Tail => u26::tail::<B>,
            Tag::TailWin => ru21::tail_win::<B>,
            Tag::Call => ru21::call::<B>,
            Tag::Sys => u5ru16::sys::<B>,
            Tag::Native => ru16k1::native::<B>,
            Tag::StoreSlot => ru21::store_slot::<B>,
            Tag::LoadSlot => ru21::load_slot::<B>,
            Tag::CastToInt => rr::cast_to_int::<B>,
            Tag::CastToDouble => rr::cast_to_double::<B>,
            Tag::CastToBool => rr::cast_to_bool::<B>,
            Tag::Alloc => rk2u3u16::alloc::<B>,
            Tag::Store => rru16::store::<B>,
            Tag::StoreI => ri5t16::store_i::<B>,
            Tag::Load => rru16::load::<B>,
            Tag::AddrOf => rru16::addr_of::<B>,
            Tag::Idx => rrri11::idx::<B>,
            Tag::Ret => ret::<B>,
            Tag::Assert => ru21::assert::<B>,
            Tag::Halt => halt::<B>,
            Tag::Nop => nop::<B>,
            Tag::Meta => halt::<B>,
            Tag::Probe => probe::<B>,
        }
    }
}

macro_rules! r {
    ($regs:ident, $n:tt) => {
        (&*$regs.add($n as usize))
    };
}

macro_rules! r_mut {
    ($regs:ident, $n:tt) => {
        *$regs.add($n as usize)
    };
}

macro_rules! next {
    ($vm:ident, $regs:ident, $code:ident, $pc:expr) => {{
        let pc = $pc;
        let op = *$code.add(pc);
        become (Handlers::<B>::TABLE[op.tag() as usize])($vm as V, $code, pc, op, $regs)
    }};
}

/// Parks the anomaly in [`Vm::pending_trap`] for [`enter`] to return, so handlers return a
/// register sized pc instead of a `Result` through memory.
macro_rules! trap {
    ($vm:ident, $anomaly:expr) => {{
        (*($vm as V)).pending_trap = Some($anomaly);
        return 0;
    }};
}

macro_rules! trap_if {
    ($vm:ident, $condition:expr, $anomaly:expr) => {
        if std::hint::unlikely($condition) {
            trap!($vm, $anomaly);
        }
    };
}

mod ri21;
mod ri5t16;
mod rk1u20;
mod rk2u3u16;
mod rr;
mod rri16;
mod rrk1u15;
mod rrr;
mod rrri11;
mod rrt16;
mod rru16;
mod rt16;
pub(crate) mod ru16k1;
mod ru21;
mod t16;
mod u26;
mod u5ru16;

pub(super) unsafe fn enter<const B: bool>(
    vm: V,
    regs: R,
    code: *const Packed,
    pc: usize,
) -> Result<usize, Anomaly> {
    // SAFETY: caller upholds dispatch invariants (see module docs)
    unsafe {
        let op = *code.add(pc);
        let pc = (Handlers::<B>::TABLE[op.tag() as usize])(vm, code, pc, op, regs);
        (*vm).pending_trap.take().map_or(Ok(pc), Err)
    }
}

unsafe fn probe<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    _op: Packed,
    regs: R,
) -> usize {
    unsafe {
        // TODO: replace collect with try_collect using some garbage collection specifc heuristic,
        // specifically (x as impl Gc).{should_collect, try_collect}()
        (*vm).gc.collect();
    }

    unsafe { next!(vm, regs, code, pc.wrapping_add(1)) }
}

unsafe fn ret<const B: bool>(vm: V, code: *const Packed, _pc: usize, op: Packed, regs: R) -> usize {
    // SAFETY: caller upholds dispatch invariants (see module docs)
    unsafe {
        let src = op.r();
        if src != 0 {
            r_mut!(regs, 0) = *r!(regs, src);
        }
        let vm = &mut *vm;
        if B {
            vm.backtrace.pop();
        }

        let frame = vm.frame;
        let CallFrame {
            return_to,
            prev,
            base,
        } = *frame;
        vm.floor = frame.add(1).cast();
        vm.frame = prev;
        let regs = regs.sub(base as usize);
        next!(vm, regs, code, return_to.wrapping_add(1))
    }
}

unsafe fn halt<const B: bool>(
    _vm: V,
    _code: *const Packed,
    pc: usize,
    _op: Packed,
    _regs: R,
) -> usize {
    pc
}

unsafe fn nop<const B: bool>(vm: V, code: *const Packed, pc: usize, _op: Packed, regs: R) -> usize {
    // SAFETY: caller upholds dispatch invariants (see module docs)
    unsafe { next!(vm, regs, code, pc.wrapping_add(1)) }
}
