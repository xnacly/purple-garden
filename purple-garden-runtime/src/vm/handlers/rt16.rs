use super::*;

pub(super) unsafe fn jmp_t<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    unsafe {
        let (cond, target) = op.rt16();
        if r!(regs, cond).as_bool() {
            next!(vm, regs, code, target as usize);
        }
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}

pub(super) unsafe fn jmp_f<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    unsafe {
        let (cond, target) = op.rt16();
        if !r!(regs, cond).as_bool() {
            next!(vm, regs, code, target as usize);
        }
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}
