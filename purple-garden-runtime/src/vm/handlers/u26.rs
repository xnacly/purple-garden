use super::*;

pub(super) unsafe fn tail<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    unsafe {
        let vm = &mut *vm;
        let func = op.u26();
        if B {
            vm.backtrace.push(func as usize);
        }

        // The callee reuses the frame, its slots replace ours. Slots it doesn't need may stay
        // reserved, Op::Ret drops them. The root frame from Vm::new keeps frame_depth above 0.
        let slots = (*code.add(func as usize - 1)).u8();
        if slots != 0 {
            let floor = vm
                .frames
                .get_unchecked(vm.frame_depth - 1)
                .floor
                .wrapping_sub(usize::from(slots));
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
