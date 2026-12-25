use crate::DEFAULT_STACK_SIZE;

#[derive(Clone, Copy, Debug)]
pub struct VmConfig {
    pub backtrace: bool,
    /// MiB of register windows, call frames and slots [`Vm::run`](super::Vm::run) runs on,
    /// exceeding it raises a stack overflow.
    pub stack_size: usize,
}

impl Default for VmConfig {
    fn default() -> Self {
        Self {
            backtrace: false,
            stack_size: DEFAULT_STACK_SIZE,
        }
    }
}
