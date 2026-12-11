use std::alloc::Allocator;

use crate::ir::Scratch;
use purple_garden_ir::{self as ir};

pub fn cse<F: Allocator, S: Allocator>(fun: &mut ir::Func<'_, F>, scratch: &mut Scratch<'_, S>) {
    // TODO: support block local (bl)cse
    // TODO: support block overarching (bo)cse, which needs preprocessing to canonicalise all values
    // indirected through block params
}
