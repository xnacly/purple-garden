use super::*;

pub(super) unsafe fn i_add<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    unsafe {
        let (dst, lhs, rhs) = op.rrr();
        let l = r!(regs, lhs).as_int();
        let r = r!(regs, rhs).as_int();
        r_mut!(regs, dst) = Value::from(l + r);
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}

pub(super) unsafe fn i_sub<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    unsafe {
        let (dst, lhs, rhs) = op.rrr();
        let l = r!(regs, lhs).as_int();
        let r = r!(regs, rhs).as_int();
        r_mut!(regs, dst) = Value::from(l - r);
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}

pub(super) unsafe fn i_mul<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    unsafe {
        let (dst, lhs, rhs) = op.rrr();
        let l = r!(regs, lhs).as_int();
        let r = r!(regs, rhs).as_int();
        r_mut!(regs, dst) = Value::from(l * r);
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}

pub(super) unsafe fn i_div<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    unsafe {
        let (dst, lhs, rhs) = op.rrr();
        let l = r!(regs, lhs).as_int();
        let r = r!(regs, rhs).as_int();
        trap_if!(vm, r == 0, Anomaly::DivisionByZero { pc });
        r_mut!(regs, dst) = Value::from(l / r);
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}

pub(super) unsafe fn i_mod<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    unsafe {
        let (dst, lhs, rhs) = op.rrr();
        let l = r!(regs, lhs).as_int();
        let r = r!(regs, rhs).as_int();
        trap_if!(vm, r == 0, Anomaly::DivisionByZero { pc });
        r_mut!(regs, dst) = Value::from(l % r);
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}

pub(super) unsafe fn i_and<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    unsafe {
        let (dst, lhs, rhs) = op.rrr();
        let l = r!(regs, lhs).as_int();
        let r = r!(regs, rhs).as_int();
        r_mut!(regs, dst) = Value::from(l & r);
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}

pub(super) unsafe fn i_eq<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    unsafe {
        let (dst, lhs, rhs) = op.rrr();
        let l = r!(regs, lhs).as_int();
        let r = r!(regs, rhs).as_int();
        r_mut!(regs, dst) = Value::from(l == r);
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}

pub(super) unsafe fn i_gt<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    unsafe {
        let (dst, lhs, rhs) = op.rrr();
        let l = r!(regs, lhs).as_int();
        let r = r!(regs, rhs).as_int();
        r_mut!(regs, dst) = Value::from(l > r);
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}

pub(super) unsafe fn i_lt<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    unsafe {
        let (dst, lhs, rhs) = op.rrr();
        let l = r!(regs, lhs).as_int();
        let r = r!(regs, rhs).as_int();
        r_mut!(regs, dst) = Value::from(l < r);
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}

pub(super) unsafe fn d_add<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    unsafe {
        let (dst, lhs, rhs) = op.rrr();
        let l = r!(regs, lhs).as_f64();
        let r = r!(regs, rhs).as_f64();
        r_mut!(regs, dst) = Value::from(l + r);
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}

pub(super) unsafe fn d_sub<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    unsafe {
        let (dst, lhs, rhs) = op.rrr();
        let l = r!(regs, lhs).as_f64();
        let r = r!(regs, rhs).as_f64();
        r_mut!(regs, dst) = Value::from(l - r);
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}

pub(super) unsafe fn d_mul<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    unsafe {
        let (dst, lhs, rhs) = op.rrr();
        let l = r!(regs, lhs).as_f64();
        let r = r!(regs, rhs).as_f64();
        r_mut!(regs, dst) = Value::from(l * r);
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}

pub(super) unsafe fn d_div<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    unsafe {
        let (dst, lhs, rhs) = op.rrr();
        let l = r!(regs, lhs).as_f64();
        let r = r!(regs, rhs).as_f64();
        r_mut!(regs, dst) = Value::from(l / r);
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}

pub(super) unsafe fn d_gt<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    unsafe {
        let (dst, lhs, rhs) = op.rrr();
        let l = r!(regs, lhs).as_f64();
        let r = r!(regs, rhs).as_f64();
        r_mut!(regs, dst) = Value::from(l > r);
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}

pub(super) unsafe fn d_lt<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    unsafe {
        let (dst, lhs, rhs) = op.rrr();
        let l = r!(regs, lhs).as_f64();
        let r = r!(regs, rhs).as_f64();
        r_mut!(regs, dst) = Value::from(l < r);
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}

pub(super) unsafe fn d_le<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    unsafe {
        let (dst, lhs, rhs) = op.rrr();
        let l = r!(regs, lhs).as_f64();
        let r = r!(regs, rhs).as_f64();
        r_mut!(regs, dst) = Value::from(l <= r);
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}

pub(super) unsafe fn d_ge<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    unsafe {
        let (dst, lhs, rhs) = op.rrr();
        let l = r!(regs, lhs).as_f64();
        let r = r!(regs, rhs).as_f64();
        r_mut!(regs, dst) = Value::from(l >= r);
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}

pub(super) unsafe fn s_eq<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    unsafe {
        let (dst, lhs, rhs) = op.rrr();
        r_mut!(regs, dst) = Value::from(r!(regs, lhs).str_eq(r!(regs, rhs)));
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}
