use super::*;

pub(super) unsafe fn jmp_ne_i<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    // SAFETY: caller upholds dispatch invariants (see handlers/mod.rs)
    unsafe {
        let (lhs, imm, target) = op.ri5t16();
        if r!(regs, lhs).as_int() != imm as i64 {
            next!(vm, regs, code, target as usize);
        }
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}

// SAFETY: offset lies within the block base was allocated as
pub(super) unsafe fn store_i<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    // SAFETY: caller upholds dispatch invariants (see handlers/mod.rs)
    unsafe {
        let (base, imm, offset) = op.ri5t16();
        (r!(regs, base).as_ptr::<u8>().add(offset as usize) as *mut Value)
            .write(Value::from(imm as i64));
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}
