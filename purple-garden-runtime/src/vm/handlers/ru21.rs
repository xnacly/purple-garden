use super::*;

// SAFETY: bc only emits in-bounds registers and globals
pub(super) unsafe fn load_g<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    unsafe {
        let (dst, idx) = op.ru21();
        r_mut!(regs, dst) = *(*vm).globals.as_ptr().add(idx as usize);
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}

// SAFETY: bc only emits registers below REGISTER_COUNT, and slots below its Op::Meta's count
pub(super) unsafe fn store_slot<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    unsafe {
        let (src, slot) = op.ru21();
        *(*vm).floor.add(slot as usize) = *r!(regs, src);
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}

// SAFETY: see StoreSlot
pub(super) unsafe fn load_slot<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    unsafe {
        let (dst, slot) = op.ru21();
        r_mut!(regs, dst) = *(*vm).floor.add(slot as usize);
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}

pub(super) unsafe fn assert<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    unsafe {
        let (cond, check) = op.ru21();
        trap_if!(
            vm,
            !r!(regs, cond).as_bool(),
            Anomaly::failed(crate::Check::from_u32(check), pc)
        );
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}

pub(super) unsafe fn call<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    unsafe {
        let vm = &mut *vm;
        let (base, func) = op.ru21();
        if B {
            vm.backtrace.push(func as usize);
        }

        let depth = vm.frame_depth;
        if std::hint::unlikely(depth == vm.frames.len()) {
            trap!(vm, Anomaly::StackOverflow { pc });
        }

        // The callee's window must end below its slots
        let (slots, _) = (*code.add(func as usize - 1)).u8u5();
        let floor = vm.floor.wrapping_sub(usize::from(slots));
        let regs = regs.add(base as usize);
        trap_if!(
            vm,
            regs.wrapping_add(REGISTER_COUNT) > floor,
            Anomaly::StackOverflow { pc }
        );

        // SAFETY: depth < frames.len() checked above
        *vm.frames.get_unchecked_mut(depth) = CallFrame {
            return_to: pc,
            floor: vm.floor,
            base: u32::from(base),
        };
        vm.floor = floor;
        vm.frame_depth = depth + 1;
        next!(vm, regs, code, func as usize)
    }
}

pub(super) unsafe fn tail<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    unsafe {
        let vm = &mut *vm;
        let func = op.ru21().1;
        if B {
            vm.backtrace.push(func as usize);
        }

        let (slots, argc) = (*code.add(func as usize - 1)).u8u5();
        let base = op.r();
        // bc only gives a tail call a window for up to op::TAIL_WINDOW_ARGS args. The window is above
        // r0, so copying forwards is fine with them overlapping. Straight line on purpose: as a
        // loop LLVM vectorizes or unrolls it and every Tail pays for the registers that takes.
        if base != 0 {
            let src = regs.add(base as usize);
            *regs = *src;
            if argc > 1 {
                *regs.add(1) = *src.add(1);
            }
            if argc > 2 {
                *regs.add(2) = *src.add(2);
            }
            if argc > 3 {
                *regs.add(3) = *src.add(3);
            }
        }
        // The callee reuses the frame, its slots replace ours. Slots it doesn't need may stay
        // reserved, Op::Ret drops them. The root frame from Vm::new keeps frame_depth above 0.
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
