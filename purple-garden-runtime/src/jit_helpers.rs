use std::{alloc::Layout, ffi::c_void};

use crate::{
    Anomaly, Check, Vm,
    gc::{AllocType, Metadata},
};

/// Raise a divide-by-zero trap from JIT code and leave native code through
/// [`jit_abort`](crate::jit_abort).
///
/// The JIT cannot write [`Anomaly`] directly because Rust enum layout is not a
/// stable ABI. Callers pass the erased [`Vm`] pointer they received at entry.
/// The VM's `pc` must already point at the trapping bytecode instruction so the
/// diagnostic can be mapped back to source.
///
/// # Safety
///
/// `vm` must be a valid, uniquely borrowed pointer to a [`Vm`], called from native code
/// entered through [`enter_native`](crate::enter_native).
pub unsafe extern "C" fn jit_trap_div_zero(vm: *mut c_void) -> ! {
    // SAFETY: caller upholds # Safety
    let vm_ref = unsafe { &mut *vm.cast::<Vm>() };
    vm_ref.trap(Anomaly::DivisionByZero { pc: vm_ref.pc });
    // SAFETY: caller upholds # Safety
    unsafe { abort(vm) }
}

/// Raise the anomaly of a failed [`Check`] from JIT code and leave like [`jit_trap_div_zero`].
///
/// # Safety
///
/// `vm` must be a valid, uniquely borrowed pointer to a [`Vm`], called from native code
/// entered through [`enter_native`](crate::enter_native).
pub unsafe extern "C" fn jit_trap_assert(vm: *mut c_void, check: u64) -> ! {
    // SAFETY: caller upholds # Safety
    let vm_ref = unsafe { &mut *vm.cast::<Vm>() };
    vm_ref.trap(Anomaly::failed(Check::from_u32(check as u32), vm_ref.pc));
    // SAFETY: caller upholds # Safety
    unsafe { abort(vm) }
}

/// Raise a stack overflow from JIT code that reached
/// [`Vm::native_stack_limit`] and leave like [`jit_trap_div_zero`].
///
/// # Safety
///
/// `vm` must be a valid, uniquely borrowed pointer to a [`Vm`], called from native code
/// entered through [`enter_native`](crate::enter_native).
pub unsafe extern "C" fn jit_trap_stack_overflow(vm: *mut c_void) -> ! {
    // SAFETY: caller upholds # Safety
    let vm_ref = unsafe { &mut *vm.cast::<Vm>() };
    vm_ref.trap(Anomaly::StackOverflow { pc: vm_ref.pc });
    // SAFETY: caller upholds # Safety
    unsafe { abort(vm) }
}

/// Allocate GC-managed memory from JIT code through [`Vm::try_alloc`].
///
/// `alloc_type` is an [`AllocType`] discriminant, and `size`/`align` are passed
/// to [`Layout::from_size_align`]. Returns the payload pointer. Invalid
/// allocation kinds, invalid layouts, oversized and failed allocations trap and
/// leave native code through [`jit_abort`](crate::jit_abort). Valid requests use the same
/// collect/no-collect policy as interpreter allocations.
///
/// # Safety
///
/// `vm` must be a valid, uniquely borrowed pointer to a [`Vm`], called from native code
/// entered through [`enter_native`](crate::enter_native).
pub unsafe extern "C" fn jit_alloc(
    vm: *mut c_void,
    alloc_type: u8,
    size: usize,
    align: usize,
) -> *mut u8 {
    // SAFETY: caller upholds # Safety
    let vm_ref = unsafe { &mut *vm.cast::<Vm>() };
    let ptr = AllocType::from_u8(alloc_type)
        .zip(Layout::from_size_align(size, align).ok())
        .filter(|(_, layout)| layout.size() <= Metadata::MAX_ALLOC_SIZE)
        .and_then(|(alloc_type, layout)| vm_ref.try_alloc(alloc_type, layout));
    match ptr {
        Some(ptr) => ptr.as_ptr(),
        None => {
            vm_ref.trap(Anomaly::AllocationFailed { pc: vm_ref.pc });
            // SAFETY: caller upholds # Safety
            unsafe { abort(vm) }
        }
    }
}

/// Leaves native code with the trap `vm` holds, see [`jit_abort`](crate::jit_abort).
///
/// # Safety
///
/// Same as [`jit_abort`](crate::jit_abort).
unsafe fn abort(vm: *mut c_void) -> ! {
    #[cfg(target_arch = "x86_64")]
    // SAFETY: caller upholds # Safety
    unsafe {
        crate::jit_abort(vm)
    }
    #[cfg(not(target_arch = "x86_64"))]
    unreachable!("native code only exists on x86_64, {vm:?} can't be in it")
}
