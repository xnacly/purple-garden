use super::*;

pub(super) unsafe fn jmp_s_eq<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    unsafe {
        let (lhs, rhs, target) = op.rrt16();
        if r!(regs, lhs).str_eq(r!(regs, rhs)) {
            next!(vm, regs, code, target as usize);
        }
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}

pub(super) unsafe fn jmp_s_ne<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    unsafe {
        let (lhs, rhs, target) = op.rrt16();
        if !r!(regs, lhs).str_eq(r!(regs, rhs)) {
            next!(vm, regs, code, target as usize);
        }
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}

pub(super) unsafe fn jmp_i_lt<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    unsafe {
        let (lhs, rhs, target) = op.rrt16();
        if r!(regs, lhs).as_int() < r!(regs, rhs).as_int() {
            next!(vm, regs, code, target as usize);
        }
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}

pub(super) unsafe fn jmp_i_ge<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    unsafe {
        let (lhs, rhs, target) = op.rrt16();
        if r!(regs, lhs).as_int() >= r!(regs, rhs).as_int() {
            next!(vm, regs, code, target as usize);
        }
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}

pub(super) unsafe fn jmp_d_nlt<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    unsafe {
        let (lhs, rhs, target) = op.rrt16();
        if !(r!(regs, lhs).as_f64() < r!(regs, rhs).as_f64()) {
            next!(vm, regs, code, target as usize);
        }
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}

pub(super) unsafe fn jmp_d_nle<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    unsafe {
        let (lhs, rhs, target) = op.rrt16();
        if !(r!(regs, lhs).as_f64() <= r!(regs, rhs).as_f64()) {
            next!(vm, regs, code, target as usize);
        }
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}
