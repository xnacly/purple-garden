//! see https://support.arm.com/documentation/ddi0487/mc/-Part-C-The-AArch64-Instruction-Set?lang=en

use purple_garden_ir as ir;

#[derive(Debug, Clone)]
pub struct Scratch<S>(std::marker::PhantomData<S>);

impl<S> Scratch<S> {
    pub fn new_in(_: S) -> Self {
        Self(std::marker::PhantomData)
    }

    pub fn tables(&self) -> &[std::ops::Range<usize>] {
        &[]
    }
}

pub fn compile_func<F: Allocator, S: std::alloc::Allocator, N: std::alloc::Allocator>(
    _func: &ir::Func<'_, F>,
    _: &mut Vec<u8, S>,
    _: &[(u32, u32)],
    _: &std::collections::HashMap<ir::Const<'_>, u32, purple_garden_shared::hash::FxBuildHasher>,
    _: &[purple_garden_runtime::Value],
    _: &crate::Natives<N>,
    _: usize,
    _: &mut crate::xralloc2::Xralloc2<S>,
    _: &mut Scratch<S>,
) -> Option<()> {
    purple_garden_shared::trace!("[jit::aarch64] skipped: backend scaffold only");
    None
}
