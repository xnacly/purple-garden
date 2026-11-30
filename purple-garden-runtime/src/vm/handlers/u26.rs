use super::*;

pub(super) unsafe fn tail<const B: bool>(
    vm: V,
    code: *const Packed,
    _pc: usize,
    op: Packed,
) -> usize {
    unsafe {
        let vm = &mut *vm;
        let func = op.u26();
        if B {
            vm.backtrace.push(func as usize);
        }
        next!(vm, code, func as usize)
    }
}
