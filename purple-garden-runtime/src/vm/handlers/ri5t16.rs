use super::*;

pub(super) unsafe fn jmp_eq_i<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    unsafe {
        let (lhs, imm, target) = op.ri5t16();
        if r!(regs, lhs).as_int() == imm as i64 {
            next!(vm, regs, code, target as usize);
        }
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}

pub(super) unsafe fn jmp_ne_i<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    unsafe {
        let (lhs, imm, target) = op.ri5t16();
        if r!(regs, lhs).as_int() != imm as i64 {
            next!(vm, regs, code, target as usize);
        }
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}
