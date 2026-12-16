use super::*;

// SAFETY: offset lies within the block base was allocated as
pub(super) unsafe fn store<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    // SAFETY: caller upholds dispatch invariants (see handlers/mod.rs)
    unsafe {
        let (src, base, offset) = op.rru16();
        (r!(regs, base).as_ptr::<u8>().add(offset as usize) as *mut Value).write(*r!(regs, src));
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}

// SAFETY: offset lies within the block base was allocated as
pub(super) unsafe fn load<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    // SAFETY: caller upholds dispatch invariants (see handlers/mod.rs)
    unsafe {
        let (dst, base, offset) = op.rru16();
        r_mut!(regs, dst) = *(r!(regs, base).as_ptr::<u8>().add(offset as usize) as *const Value);
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}

// SAFETY: offset lies within the block base was allocated as
pub(super) unsafe fn addr_of<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    // SAFETY: caller upholds dispatch invariants (see handlers/mod.rs)
    unsafe {
        let (dst, base, offset) = op.rru16();
        let ptr = r!(regs, base).as_ptr::<u8>();
        r_mut!(regs, dst) = Value::from_ptr(ptr.add(offset as usize));
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}
