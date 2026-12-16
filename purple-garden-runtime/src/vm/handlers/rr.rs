use super::*;

pub(super) unsafe fn mov<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    // SAFETY: caller upholds dispatch invariants (see handlers/mod.rs)
    unsafe {
        let (dst, src) = op.rr();
        r_mut!(regs, dst) = *r!(regs, src);
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}

pub(super) unsafe fn cast_to_double<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    // SAFETY: caller upholds dispatch invariants (see handlers/mod.rs)
    unsafe {
        let (dst, src) = op.rr();
        r_mut!(regs, dst) = r!(regs, src).int_to_f64();
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}

pub(super) unsafe fn cast_to_int<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    // SAFETY: caller upholds dispatch invariants (see handlers/mod.rs)
    unsafe {
        let (dst, src) = op.rr();
        r_mut!(regs, dst) = r!(regs, src).f64_to_int();
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}

pub(super) unsafe fn cast_to_bool<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    // SAFETY: caller upholds dispatch invariants (see handlers/mod.rs)
    unsafe {
        let (dst, src) = op.rr();
        r_mut!(regs, dst) = r!(regs, src).int_to_bool();
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}
