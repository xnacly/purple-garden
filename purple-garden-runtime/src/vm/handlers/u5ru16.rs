use super::*;

// SAFETY: bc only emits Sys indices present in syscalls
pub(super) unsafe fn sys<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    // SAFETY: caller upholds dispatch invariants (see handlers/mod.rs)
    unsafe {
        let vm = &mut *vm;
        let (argc, base, idx) = op.u5ru16();
        let win = regs.add(base as usize);
        #[cfg(not(debug_assertions))]
        let _ = argc;
        #[cfg(debug_assertions)]
        let pre_sys: [Value; REGISTER_COUNT] = *regs.cast::<[Value; REGISTER_COUNT]>();

        // Publish the current pc before the call: a syscall that
        // traps reads vm.pc to locate itself, but the loop only
        // writes vm.pc on exit, so without this the trap would
        // carry a stale pc and render at the wrong source span.
        vm.pc = pc;
        vm.set_window(win);
        (*vm.syscalls.add(idx as usize))((vm as V).cast());

        #[cfg(debug_assertions)]
        for (i, pre) in pre_sys
            .iter()
            .enumerate()
            .skip(usize::from(base + argc.max(1)))
        {
            debug_assert_eq!(
                pre.0,
                r!(regs, i).0,
                "syscall idx={idx} wrote r{}; convention only permits writes to r0..r{}",
                i - usize::from(base),
                argc.max(1) - 1
            );
        }
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}
