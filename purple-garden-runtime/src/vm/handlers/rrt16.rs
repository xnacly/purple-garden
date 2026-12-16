use super::*;

pub(super) unsafe fn jmp_s_ne<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    // SAFETY: caller upholds dispatch invariants (see handlers/mod.rs)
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
    // SAFETY: caller upholds dispatch invariants (see handlers/mod.rs)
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
    // SAFETY: caller upholds dispatch invariants (see handlers/mod.rs)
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
    // SAFETY: caller upholds dispatch invariants (see handlers/mod.rs)
    unsafe {
        let (lhs, rhs, target) = op.rrt16();
        if r!(regs, lhs).as_f64().partial_cmp(&r!(regs, rhs).as_f64())
            != Some(std::cmp::Ordering::Less)
        {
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
    // SAFETY: caller upholds dispatch invariants (see handlers/mod.rs)
    unsafe {
        let (lhs, rhs, target) = op.rrt16();
        if matches!(
            r!(regs, lhs).as_f64().partial_cmp(&r!(regs, rhs).as_f64()),
            None | Some(std::cmp::Ordering::Greater)
        ) {
            next!(vm, regs, code, target as usize);
        }
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}
