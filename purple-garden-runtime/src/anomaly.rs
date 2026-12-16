/// Anomaly is a user error bubbling up in the virtual machine.
///
/// Variants carry the trap `pc` only. Source-location resolution
/// happens at error-rendering time via `Program::debug`.
#[derive(Debug)]
pub enum Anomaly {
    DivisionByZero { pc: usize },
    AllocationFailed { pc: usize },
    StackOverflow { pc: usize },
    AssertionFailed { pc: usize },
    IndexOutOfBounds { pc: usize },
    Terminated { pc: usize, reason: Termination },
}

/// Why the program [`Anomaly::Terminated`]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Termination {
    /// `result.unwrap` or a top-level `try` on an Err
    Err,
}

impl std::fmt::Display for Anomaly {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::error::Error for Anomaly {}

impl Anomaly {
    /// The anomaly a failing assert with `check` raises at `pc`.
    #[must_use]
    pub fn failed(check: purple_garden_ir::Check, pc: usize) -> Self {
        match check {
            purple_garden_ir::Check::Assertion => Anomaly::AssertionFailed { pc },
            purple_garden_ir::Check::InBounds => Anomaly::IndexOutOfBounds { pc },
            purple_garden_ir::Check::IsOk => Anomaly::Terminated {
                pc,
                reason: Termination::Err,
            },
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Anomaly::DivisionByZero { .. } => "Division by zero",
            Anomaly::AllocationFailed { .. } => "Allocation failed",
            Anomaly::StackOverflow { .. } => "Stack space exhausted",
            Anomaly::AssertionFailed { .. } => "Assertion failed",
            Anomaly::IndexOutOfBounds { .. } => "Index out of bounds",
            Anomaly::Terminated {
                reason: Termination::Err,
                ..
            } => "Terminated by an Err",
        }
    }

    /// PC at which the trap fired. Pair with `Program::debug.span_at`
    /// to recover the source byte offset.
    #[must_use]
    pub fn pc(&self) -> usize {
        match self {
            Anomaly::DivisionByZero { pc }
            | Anomaly::StackOverflow { pc }
            | Anomaly::AllocationFailed { pc }
            | Anomaly::AssertionFailed { pc }
            | Anomaly::IndexOutOfBounds { pc }
            | Anomaly::Terminated { pc, .. } => *pc,
        }
    }
}
