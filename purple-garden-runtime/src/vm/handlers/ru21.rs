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
        let slots = (*code.add(func as usize - 1)).u8();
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
