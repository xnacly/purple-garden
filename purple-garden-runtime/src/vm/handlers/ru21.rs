use super::*;

// SAFETY: bc only emits in-bounds registers and globals
pub(super) unsafe fn load_g<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    // SAFETY: caller upholds dispatch invariants (see handlers/mod.rs)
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
    // SAFETY: caller upholds dispatch invariants (see handlers/mod.rs)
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
    // SAFETY: caller upholds dispatch invariants (see handlers/mod.rs)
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
    // SAFETY: caller upholds dispatch invariants (see handlers/mod.rs)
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
    // SAFETY: caller upholds dispatch invariants (see handlers/mod.rs)
    unsafe {
        let vm = &mut *vm;
        let (base, func) = op.ru21();
        if B {
            vm.backtrace.push(func as usize);
        }

        let (slots, _) = (*code.add(func as usize - 1)).u8u5();
        let frame = vm.floor.cast::<CallFrame>().wrapping_sub(1);
        let floor = frame.cast::<Value>().wrapping_sub(usize::from(slots));
        let regs = regs.add(base as usize);
        trap_if!(
            vm,
            regs.wrapping_add(REGISTER_COUNT) > floor,
            Anomaly::StackOverflow { pc }
        );

        frame.write(CallFrame {
            return_to: pc,
            prev: vm.frame,
            base: u32::from(base),
        });
        vm.frame = frame;
        vm.floor = floor;
        next!(vm, regs, code, func as usize)
    }
}

pub(super) unsafe fn tail_win<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    // SAFETY: caller upholds dispatch invariants (see handlers/mod.rs)
    unsafe {
        let vm = &mut *vm;
        let (base, func) = op.ru21();
        if B {
            vm.backtrace.push(func as usize);
        }

        let (slots, argc) = (*code.add(func as usize - 1)).u8u5();
        // straight line, as a loop LLVM vectorizes it and every TailWin pays for that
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
        // The callee reuses the frame, its slots replace ours. Slots it doesn't need may stay
        // reserved, Op::Ret drops them.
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
