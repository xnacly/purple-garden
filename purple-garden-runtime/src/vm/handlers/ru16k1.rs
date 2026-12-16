use super::*;
use std::ffi::c_void;

// SAFETY: idx present in syscalls, vm not otherwise borrowed
pub(super) unsafe fn native<const B: bool>(
    vm: V,
    code: *const Packed,
    pc: usize,
    op: Packed,
    regs: R,
) -> usize {
    // SAFETY: caller upholds dispatch invariants (see handlers/mod.rs)
    unsafe {
        let vm = &mut *vm;
        let (base, idx, returns_double) = op.ru16k1();
        vm.pc = pc;
        vm.set_window(regs.add(base as usize));
        let enter = if returns_double {
            enter_native_double
        } else {
            enter_native
        };
        enter((vm as V).cast(), *vm.syscalls.add(idx as usize));
        if std::hint::unlikely(vm.pending_trap.is_some()) {
            return 0;
        }
        next!(vm, regs, code, pc.wrapping_add(1))
    }
}

/// Generates an [`enter_native`]-style entry storing the result with `$store`.
macro_rules! enter_native {
    ($(#[$doc:meta])* $name:ident, $store:literal) => {
        $(#[$doc])*
        ///
        /// # Safety
        ///
        /// `vm` must be a valid, uniquely borrowed pointer to a [`Vm`] and `target` native code
        /// taking its arguments by position, see [`enter_native`].
        #[cfg(target_arch = "x86_64")]
        #[unsafe(naked)]
        pub unsafe extern "C" fn $name(vm: *mut c_void, target: BuiltinFn) {
            std::arch::naked_asm!(
                "push rbx",
                "push rbp",
                "push r12",
                "push r13",
                "push r14",
                "push r15",
                // the return address and six pushes leave rsp 8 off the 16 byte alignment
                // call wants
                "sub rsp, 8",
                "lea rax, [rsp - 8]",
                "mov [rdi + {entry_rsp}], rax",
                // native code keeps the vm in rbx, rdi is free for it
                "mov rbx, rdi",
                "mov r11, rsi",
                // argument i arrives in the i-th gpr and the i-th xmm register, the callee uses
                // the one its type needs
                "mov rax, [rdi + {window}]",
                "add rax, rdi",
                "mov rsi, [rax]",
                "mov rdx, [rax + 8]",
                "mov rcx, [rax + 16]",
                "mov r8, [rax + 24]",
                "mov r9, [rax + 32]",
                "mov r10, [rax + 40]",
                "movq xmm0, [rax]",
                "movq xmm1, [rax + 8]",
                "movq xmm2, [rax + 16]",
                "movq xmm3, [rax + 24]",
                "movq xmm4, [rax + 32]",
                "movq xmm5, [rax + 40]",
                "call r11",
                // returning and jit_abort both land here
                "mov rcx, [rbx + {window}]",
                "add rcx, rbx",
                $store,
                "add rsp, 8",
                "pop r15",
                "pop r14",
                "pop r13",
                "pop r12",
                "pop rbp",
                "pop rbx",
                "ret",
                entry_rsp = const crate::NATIVE_ENTRY_RSP_OFFSET,
                window = const crate::WINDOW_OFFSET,
            )
        }

        /// Native code only exists on x86_64, elsewhere there is nothing to enter.
        ///
        /// # Safety
        ///
        /// `vm` must be a valid, uniquely borrowed pointer to a [`Vm`].
        #[cfg(not(target_arch = "x86_64"))]
        pub unsafe extern "C" fn $name(vm: *mut c_void, target: BuiltinFn) {
            // SAFETY: caller upholds # Safety
            unsafe { target(vm) }
        }
    };
}

enter_native! {
    /// Calls the native function `target` from the interpreter. Native functions take argument i
    /// in `[rsi, rdx, rcx, r8, r9, r10][i]` or `xmm0..xmm5[i]` by type and return in `rax`, this
    /// loads `r0..r5` of the current register window into both and stores `rax` into `r0`, see [`enter_native_double`]
    /// for Double results.
    ///
    /// Saves every callee saved register and records the slot of the call's return address in
    /// [`Vm::native_entry_rsp`], so [`jit_abort`] can leave native code from any depth and both
    /// paths restore the registers.
    enter_native, "mov [rcx], rax"
}

enter_native! {
    /// [`enter_native`] for a native function returning a Double in `xmm0`.
    enter_native_double, "movq [rcx], xmm0"
}

/// Leaves native code from any depth, as if the outermost native function entered through
/// [`enter_native`] returned. Any pending trap stays in [`Vm::pending_trap`].
///
/// # Safety
///
/// `vm` must be the [`Vm`] native code was entered with through [`enter_native`], and every
/// frame left behind must hold nothing that needs dropping.
#[cfg(target_arch = "x86_64")]
#[unsafe(naked)]
pub unsafe extern "C" fn jit_abort(vm: *mut c_void) -> ! {
    std::arch::naked_asm!(
        // a Rust helper calling this may have rbx in use, enter_native stores through it
        "mov rbx, rdi",
        "mov rsp, [rdi + {entry_rsp}]",
        "ret",
        entry_rsp = const crate::NATIVE_ENTRY_RSP_OFFSET,
    )
}

#[cfg(all(test, target_arch = "x86_64"))]
mod tests {
    use super::{enter_native, jit_abort};
    use crate::{BuiltinFn, Vm, VmConfig};
    use std::ffi::c_void;

    /// Fills every callee saved register with a marker, enters `target` through
    /// [`enter_native`] and returns 1 if all markers survived.
    #[unsafe(naked)]
    unsafe extern "C" fn keeps_callee_saved(vm: *mut c_void, target: BuiltinFn) -> u64 {
        std::arch::naked_asm!(
            "push rbx",
            "push rbp",
            "push r12",
            "push r13",
            "push r14",
            "push r15",
            "sub rsp, 8",
            "mov rbx, 1",
            "mov rbp, 2",
            "mov r12, 3",
            "mov r13, 4",
            "mov r14, 5",
            "mov r15, 6",
            "call {enter}",
            "xor eax, eax",
            "cmp rbx, 1",
            "jne 2f",
            "cmp rbp, 2",
            "jne 2f",
            "cmp r12, 3",
            "jne 2f",
            "cmp r13, 4",
            "jne 2f",
            "cmp r14, 5",
            "jne 2f",
            "cmp r15, 6",
            "jne 2f",
            "mov eax, 1",
            "2:",
            "add rsp, 8",
            "pop r15",
            "pop r14",
            "pop r13",
            "pop r12",
            "pop rbp",
            "pop rbx",
            "ret",
            enter = sym enter_native,
        )
    }

    /// Native code that clobbers every callee saved register but rbx, which holds the vm, and
    /// returns normally.
    #[unsafe(naked)]
    unsafe extern "C" fn clobbers_and_returns(_vm: *mut c_void) {
        std::arch::naked_asm!(
            "mov rbp, -1",
            "mov r12, -1",
            "mov r13, -1",
            "mov r14, -1",
            "mov r15, -1",
            "ret",
        )
    }

    /// Native code that clobbers every callee saved register, the vm in rbx too as a Rust helper
    /// might, and aborts two calls deep, with stack in between.
    #[unsafe(naked)]
    unsafe extern "C" fn clobbers_and_aborts(_vm: *mut c_void) {
        std::arch::naked_asm!(
            "mov rbx, -1",
            "mov rbp, -1",
            "mov r12, -1",
            "mov r13, -1",
            "mov r14, -1",
            "mov r15, -1",
            "sub rsp, 40",
            "call 3f",
            "ud2",
            "3:",
            "push rax",
            "call {abort}",
            "ud2",
            abort = sym jit_abort,
        )
    }

    #[test]
    fn enter_native_restores_callee_saved_on_return() {
        let mut vm = Vm::new(VmConfig::default());
        let vm = (&mut vm as *mut Vm).cast();
        // SAFETY: vm outlives the call, targets keep rbx or abort
        assert_eq!(unsafe { keeps_callee_saved(vm, clobbers_and_returns) }, 1);
    }

    #[test]
    fn jit_abort_returns_to_enter_native_with_callee_saved_intact() {
        let mut vm = Vm::new(VmConfig::default());
        let vm = (&mut vm as *mut Vm).cast();
        // SAFETY: vm outlives the call, targets keep rbx or abort
        assert_eq!(unsafe { keeps_callee_saved(vm, clobbers_and_aborts) }, 1);
        // SAFETY: native code can be entered again after an abort; vm outlives the call
        let ret = unsafe { keeps_callee_saved(vm, clobbers_and_returns) };
        assert_eq!(ret, 1);
    }
}
