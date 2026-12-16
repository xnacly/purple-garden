use super::*;

pub(super) unsafe fn jmp<const B: bool>(
    vm: V,
    code: *const Packed,
    _pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    // SAFETY: caller upholds dispatch invariants (see handlers/mod.rs)
    unsafe {
        let target = op.t16();
        next!(vm, regs, code, target as usize)
    }
}
