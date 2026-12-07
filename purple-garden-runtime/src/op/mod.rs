// codegen for both packed and base op codes
macro_rules! ops {
    (
        // match a single definition
        $(
            // meta tags like doc comments, which are just #[doc]
            $(#[$meta:meta])*

            // definition and tag name
            $name:ident

            // body delimited with {}, matches field containers, is optional via ? to support Halt
            // and Nop (bodyless variants)
            $({ $($body:tt)* })?
        ),*
        $(,)?
    ) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Op {
             $( $(#[$meta])* $name $({ $($body)* })? ),*
        }

        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        #[repr(u8)]
        pub enum Tag {
            $($name),*
        }

        impl Tag {
            pub const COUNT: usize = [$(Tag::$name),*].len();
        }

        /// static assertion since tag is 6 bits, meaning 2^6=64 op codes can be represented
        const _: () = assert!(Tag::COUNT <= 64);

        impl Op {
            pub const fn tag(&self) -> Tag {
                match self {
                    $(Self::$name {..} => Tag::$name),*
                }
            }
        }
    }
}

use crate::AllocType;

pub mod packed;

ops! {
    IAdd {
        dst: u8,
        lhs: u8,
        rhs: u8,
    },
    /// `r[dst] = r[lhs] + imm`. Lowered from IR `BinImm`
    /// (commutative; either side of the original `IAdd` can be the constant).
    IAddI {
        dst: u8,
        lhs: u8,
        imm: i16,
    },
    ISub {
        dst: u8,
        lhs: u8,
        rhs: u8,
    },
    /// `r[dst] = r[lhs] - imm`. Lowered from IR `BinImm`, but only when
    /// the constant sat on the `ISub`'s rhs side
    /// (subtraction isn't commutative and we don't currently emit an
    /// `imm - r[x]` form).
    ISubI {
        dst: u8,
        lhs: u8,
        imm: i16,
    },
    IMul {
        dst: u8,
        lhs: u8,
        rhs: u8,
    },
    /// `r[dst] = r[lhs] * imm`. Lowered from IR `BinImm`
    /// (commutative).
    IMulI {
        dst: u8,
        lhs: u8,
        imm: i16,
    },
    IDiv {
        dst: u8,
        lhs: u8,
        rhs: u8,
    },
    /// `r[dst] = r[lhs] / imm`. Lowered from IR `BinImm` when the
    /// constant was the divisor (rhs). Still traps on
    /// `imm == 0` to preserve `IDiv` semantics for code that statically
    /// divides by zero.
    IDivI {
        dst: u8,
        lhs: u8,
        imm: i16,
    },
    IMod {
        dst: u8,
        lhs: u8,
        rhs: u8,
    },
    /// `r[dst] = r[lhs] % imm`. Lowered from IR `BinImm` when the
    /// constant was the divisor (rhs). Traps on `imm == 0`, like `IDivI`.
    IModI {
        dst: u8,
        lhs: u8,
        imm: i16,
    },
    IAnd {
        dst: u8,
        lhs: u8,
        rhs: u8,
    },
    /// `r[dst] = r[lhs] & imm`. Lowered from IR `BinImm` (commutative).
    IAndI {
        dst: u8,
        lhs: u8,
        imm: i16,
    },
    ILt {
        dst: u8,
        lhs: u8,
        rhs: u8,
    },
    IGt {
        dst: u8,
        lhs: u8,
        rhs: u8,
    },
    IEq {
        dst: u8,
        lhs: u8,
        rhs: u8,
    },
    IEqI {
        dst: u8,
        lhs: u8,
        imm: i16,
    },
    /// `r[dst] = r[lhs] > imm`. Lowered from IR `BinImm`, including
    /// swapped constant-lhs comparisons.
    IGtI {
        dst: u8,
        lhs: u8,
        imm: i16,
    },
    /// `r[dst] = r[lhs] < imm`. Lowered from IR `BinImm`, including
    /// swapped constant-lhs comparisons.
    ILtI {
        dst: u8,
        lhs: u8,
        imm: i16,
    },
    DAdd {
        dst: u8,
        lhs: u8,
        rhs: u8,
    },
    DSub {
        dst: u8,
        lhs: u8,
        rhs: u8,
    },
    DMul {
        dst: u8,
        lhs: u8,
        rhs: u8,
    },
    DDiv {
        dst: u8,
        lhs: u8,
        rhs: u8,
    },
    DLt {
        dst: u8,
        lhs: u8,
        rhs: u8,
    },
    DGt {
        dst: u8,
        lhs: u8,
        rhs: u8,
    },
    /// Int `<=` is `!(>)`, a NaN makes that wrong for doubles.
    DLe {
        dst: u8,
        lhs: u8,
        rhs: u8,
    },
    DGe {
        dst: u8,
        lhs: u8,
        rhs: u8,
    },
    /// `r[dst] = r[lhs] == r[rhs]` by string content, see [`Value::str_eq`](crate::Value::str_eq).
    SEq {
        dst: u8,
        lhs: u8,
        rhs: u8,
    },

    Mov {
        dst: u8,
        src: u8,
    },

    LoadI {
        dst: u8,
        value: i32,
    },
    LoadG {
        dst: u8,
        idx: u32,
    },

    Jmp {
        target: u16,
    },
    /// Conditional jump: branch to `target` when `cond` is *truthy*.
    /// Falls through when `cond` is zero.
    JmpT {
        cond: u8,
        target: u16,
    },
    /// Conditional jump: branch to `target` when `cond` is *falsy*.
    /// Falls through when `cond` is truthy. Lets a two-armed branch
    /// fuse its `JmpT yes; Jmp no` pair into a single op when `yes` is
    /// the fall-through block.
    JmpF {
        cond: u8,
        target: u16,
    },
    /// Conditional jump: branch when `r[lhs] == imm`.
    JmpEqI {
        lhs: u8,
        imm: i8,
        target: u16,
    },
    /// Conditional jump: branch when `r[lhs] != imm`.
    JmpNeI {
        lhs: u8,
        imm: i8,
        target: u16,
    },
    /// Conditional jump: branch when `r[lhs] == r[rhs]` by string content.
    JmpSEq {
        lhs: u8,
        rhs: u8,
        target: u16,
    },
    /// Conditional jump: branch when `r[lhs] != r[rhs]` by string content. Strings are
    /// interned, so that is comparing the words, which makes it the Int and Bool `!=` too.
    JmpSNe {
        lhs: u8,
        rhs: u8,
        target: u16,
    },
    /// Conditional jump: branch when `r[lhs] < r[rhs]` as Ints.
    JmpILt {
        lhs: u8,
        rhs: u8,
        target: u16,
    },
    /// Conditional jump: branch when `r[lhs] >= r[rhs]` as Ints.
    JmpIGe {
        lhs: u8,
        rhs: u8,
        target: u16,
    },
    /// Conditional jump: branch when `!(r[lhs] < r[rhs])` as Doubles, also when either is NaN.
    JmpDNLt {
        lhs: u8,
        rhs: u8,
        target: u16,
    },
    /// Conditional jump: branch when `!(r[lhs] <= r[rhs])` as Doubles, also when either is NaN.
    JmpDNLe {
        lhs: u8,
        rhs: u8,
        target: u16,
    },
    /// Jump table on `r[subject]`: jump to `table.targets[slot]` for
    /// `slot = r[subject] - table.first`, scaled per [`SwitchKind`]. Falls
    /// through to the next op when `slot` is out of range.
    Switch {
        kind: SwitchKind,
        subject: u8,
        /// Index into [`crate::vm::Vm::switch_tables`].
        table: u16,
    },
    /// `r[dst] = table.values[slot]`, slot as for [`Op::Switch`];
    /// `table.default` when `slot` is out of range.
    Lookup {
        kind: SwitchKind,
        dst: u8,
        subject: u8,
        /// Index into [`crate::vm::Vm::lookup_tables`].
        table: u16,
    },
    /// Tail call: jump to `func` (an absolute pc) without growing the
    /// callstack. Same calling convention as [`Op::Call`].
    Tail {
        func: u32,
    },
    /// [`Op::Tail`] with its args already next to each other at `r{base}`: the callee's
    /// [`Op::Meta`] `argc` registers from there, 1 to [`TAIL_WINDOW_ARGS`], are copied down to
    /// `r0` first.
    TailWin {
        func: u32,
        base: u8,
    },

    /// Call the function whose bytecode starts at pc `func`.
    ///
    /// Calling convention (codegen relies on this):
    /// - The callee's register window starts at the caller's `r{base}`, above every value the
    ///   caller still needs: the callee may write anything from there up.
    /// - Args are passed in `r{base}..r{base + argcount}`, set up by the parallel-move resolver
    ///   in `bc::Cc::emit_arg_shuffle` before the [`Op::Call`] op.
    /// - The result is returned in the callee's `r0`, the caller's `r{base}`.
    /// - The dispatcher pushes a [`CallFrame`](crate::vm::CallFrame) holding the return pc,
    ///   `base` and the caller's frame, then reserves the callee's slots from its [`Op::Meta`]
    ///   below it. The matching [`Op::Ret`] drops them and resumes.
    Call {
        func: u32,
        /// The callee's `r0` is the caller's `r{base}`.
        base: u8,
    },
    /// Invoke syscall. `idx` is the index into [`Vm::syscalls`](crate::vm::Vm::syscalls). See
    /// [`crate::BuiltinFn`] for the syscall calling convention. It matches
    /// [`Op::Call`]: args in `r{base}..r{base + argc}`, result written to `r{base}`; it may
    /// write `r{base}..r{base + max(argc, 1)}`.
    Sys {
        idx: u16,
        argc: u8,
        /// The builtin's `r0` is `r{base}`.
        base: u8,
    },
    /// Enter the native function at [`Vm::syscalls`](crate::vm::Vm::syscalls) index `idx` through
    /// [`crate::enter_native`], or [`crate::enter_native_double`] if it returns a Double. A trap
    /// inside it leaves through [`crate::jit_abort`] back to here.
    Native {
        idx: u16,
        returns_double: bool,
        /// The native function's `r0` is `r{base}`.
        base: u8,
    },
    /// Overwrite slot `slot` of the current function with `src`, the value `slot` above
    /// [`Vm::floor`](crate::vm::Vm::floor). Its slots are reserved from its [`Op::Meta`].
    StoreSlot {
        slot: u16,
        src: u8,
    },
    /// Read slot `slot` of the current function into `dst`, see [`Op::StoreSlot`].
    LoadSlot {
        dst: u8,
        slot: u16,
    },

    CastToInt {
        dst: u8,
        src: u8,
    },
    CastToDouble {
        dst: u8,
        src: u8,
    },
    CastToBool {
        dst: u8,
        src: u8,
    },
    Alloc {
        dst: u8,
        kind: AllocType,
        size: u16,
        align: u8,
    },
    Store {
        base: u8,
        offset: u16,
        src: u8,
    },
    Load {
        dst: u8,
        base: u8,
        offset: u16,
    },
    AddrOf {
        dst: u8,
        base: u8,
        offset: u16,
    },
    /// `r[dst] = r[target] + 8 + r[idx] * stride`, the address of element idx. Traps with
    /// [`crate::Anomaly::IndexOutOfBounds`] unless `0 <= r[idx] < len`, len being the array's first
    /// word.
    Idx {
        dst: u8,
        target: u8,
        idx: u8,
        /// distance between elements of array, so addr = arr + 8 + idx * stride
        stride: u16,
    },
    /// Return `src` to the caller in `r0`.
    Ret {
        src: u8,
    },
    /// Trap with [`crate::Anomaly::AssertionFailed`] when `cond` is false.
    Assert {
        cond: u8,
        check: crate::Check,
    },
    /// Stop the dispatch loop
    Halt,
    Nop,
    /// Never executed: the word in front of every bytecode function. [`Op::Call`],
    /// [`Op::Tail`], [`Op::TailWin`] and [`Vm::run_in`](crate::vm::Vm::run_in) read it at
    /// `func - 1` to reserve the function's `slots`, [`Op::TailWin`] also for how many args,
    /// `argc`, to copy. The bits past `argc` are reserved.
    Meta {
        slots: u8,
        argc: u8,
    },
}

/// Args an [`Op::TailWin`] copies at most.
pub const TAIL_WINDOW_ARGS: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum SwitchKind {
    /// Interned string keys in the string pool, `first` is the lowest key's
    /// address and a slot spans [`crate::string::ALIGN`] bytes.
    Str = 0,
    /// Integer keys, `first` is the smallest.
    Int = 1,
}

/// The value table of an [`Op::Lookup`], owned by [`crate::vm::Vm::lookup_tables`].
#[derive(Debug, Clone)]
pub struct LookupTable {
    pub first: u64,
    /// A value per slot, slots without a key hold `default`.
    pub values: Box<[crate::Value]>,
    pub default: crate::Value,
}

/// The jump table of an [`Op::Switch`], owned by [`crate::vm::Vm::switch_tables`]
/// so the op can stay `Copy`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitchTable {
    pub first: u64,
    /// A pc per slot, slots without a key hold the default's pc.
    pub targets: Box<[u16]>,
}

#[cfg(test)]
mod op_test {
    #[test]
    fn op_size_8_byte() {
        assert_eq!(std::mem::size_of::<crate::op::Op>(), 8);
    }
}
