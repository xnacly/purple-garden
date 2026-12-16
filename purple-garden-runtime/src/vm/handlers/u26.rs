use super::*;

pub(super) unsafe fn tail<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    // SAFETY: caller upholds dispatch invariants (see handlers/mod.rs)
    unsafe {
        let vm = &mut *vm;
        let func = op.u26();
        if B {
            vm.backtrace.push(func as usize);
        }

        // The callee reuses the frame, its slots replace ours. Slots it doesn't need may stay
        // reserved, Op::Ret drops them.
        let (slots, _) = (*code.add(func as usize - 1)).u8u5();
        if slots != 0 {
            let floor = vm.frame.cast::<Value>().wrapping_sub(usize::from(slots));
            trap_if!(
                vm,
                regs.wrapping_add(REGISTER_COUNT) > floor,
                Anomaly::StackOverflow { pc }
            );
            vm.floor = floor;
        }
        next!(vm, regs, code, func as usize)
    }
}
