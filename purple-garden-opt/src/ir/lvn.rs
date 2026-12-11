use std::alloc::Allocator;

use crate::ir::Scratch;
use purple_garden_ir::{self as ir};

pub fn lvn<F: Allocator, S: Allocator>(fun: &mut ir::Func<'_, F>, scratch: &mut Scratch<'_, S>) {
    // TODO: support local value numbering (lvn), cse inside a block
    // TODO: support dominator based value numbering (gvn), cse across blocks, which needs
    // preprocessing to canonicalise all values indirected through block params
}
