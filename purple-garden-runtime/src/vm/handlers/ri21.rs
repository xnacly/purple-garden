use super::*;

pub(super) unsafe fn load_i<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    // SAFETY: caller upholds dispatch invariants (see handlers/mod.rs)
    unsafe {
        let (dst, value) = op.ri21();
        r_mut!(regs, dst) = Value::from(value as i64);
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}
