//! The purple garden immediate representation, it aims to have/be:
//!
//! - Explicit data flow
//! - No hidden control flow
//! - No implicit state mutation (its pure)
//! - Stable semantics under rewriting
//! - Cheap to analyze
//!
//! The immediate representation sits between the AST the parser produces and the virtual machine
//! specific bytecode / machine code produced by the JIT, either x86-64 or aarch64. It allows for
//! optimisations, like:
//!
//! - constant folding/propagation
//! - common subexpression elimination
//! - copy propagations
//! - dead code elimination
//! - algebraic simplification
//! - inlining
//! - tail call optimisation
//! - jump threading
#![feature(allocator_ext)]

pub mod constant;
mod display;
mod facts;
mod live;
pub mod ptype;

use std::alloc::{Allocator, Global, Layout};

pub use crate::constant::Const;
pub use crate::facts::Facts;
use crate::ptype::Type;
use purple_garden_shared::BuiltinFn;

/// Folds a pure builtin over constant args, a string it produces is placed with the passed
/// allocator, so it lives as long as the IR
pub type ConstEvalFn = for<'args, 'a, 'c> fn(
    &'args [Const<'c>],
    &'a dyn std::ops::Fn(&str) -> &'c str,
) -> Option<Const<'c>>;

/// A builtin's entry for native code, erased: SysV `extern "C"` taking the vm first, Double
/// arguments and result as `f64` and everything else as one `Value` word
pub type NativeFn = unsafe extern "C" fn();

#[derive(Debug, Clone)]
pub struct Fn<'f> {
    pub name: &'f str,
    pub doc: &'f str,
    pub ptr: BuiltinFn,
    pub pure: bool,
    pub eval: Option<ConstEvalFn>,
    pub arg_names: &'f [&'f str],
    pub args: &'f [Type<'f>],
    pub ret: Type<'f>,
    /// Overload group this fn specialises, e.g. `println_int` specialises
    /// `println`. `Some` => callable only via the group name
    pub specialises: Option<&'f str>,
    pub with_slots: bool,
    /// Lowered instead of being called, see [`Intrinsic`]
    pub intrinsic: Option<Intrinsic>,
    /// Called by native code without going through `vm.r`, `None` for intrinsics
    pub native: Option<NativeFn>,
}

/// Builtins the frontend lowers to IR instead of a call
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Intrinsic {
    /// [`Instr::Bin`] on the two arguments, lowered by the frontend
    Bin(BinOp),
    /// [`Instr::Un`] on the argument, lowered by the frontend
    Un(UnOp),
    /// Payload of the Result argument, traps with [`Check::IsOk`] on an Err, lowered by the
    /// frontend
    Unwrap,
}

impl<'f> Fn<'f> {
    /// Script-facing name: the overload group when this fn `specialises` one,
    /// otherwise its own name. The single rule for grouping specialisations,
    /// shared by typecheck, lowering, and doc rendering.
    #[must_use]
    pub fn group_name(&self) -> &'f str {
        self.specialises.unwrap_or(self.name)
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Id(pub u32);

impl From<Id> for usize {
    fn from(id: Id) -> Self {
        id.0 as usize
    }
}

/// Index into [`Func::params_pool`]. Stands in wherever a block-param
/// list used to live by value (`Vec<Id>`): in `Block.params` and in
/// every `Terminator` arm that carries successor params.
///
/// `Copy + 4 bytes`, so sharing a list across many sites (e.g. the four
/// sinks per match case in `Lower::lower_node`'s `Node::Match` arm) is
/// a `u32` copy. The actual `[Id]` data lives once in the function-level
/// pool; see [`Func::params_pool`] for the full discipline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ParamsId(pub u32);

/// Sentinel for "this block has no params yet". Always slot 0 of every
/// function's pool, seeded by [`Func::new`]. Lets `Lower::new_block`
/// hand out a valid id at construction time before real params are known.
pub const EMPTY_PARAMS: ParamsId = ParamsId(0);

/// Handle to a [`Terminator::Switch`]'s cases in [`Func::cases_pool`], same
/// discipline as [`ParamsId`]. Keeps the keys' lifetime out of `Terminator`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CasesId(pub u32);

/// Handle to an [`Instr::Lookup`]'s entries in [`Func::entries_pool`], same
/// discipline as [`ParamsId`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct EntriesId(pub u32);

#[derive(Debug, Clone)]
pub struct Case<'c> {
    pub key: Const<'c>,
    pub target: (Id, ParamsId),
}

#[derive(Debug, Clone)]
pub struct TypeId<'t> {
    pub id: Id,
    pub ty: Type<'t>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    IAdd,
    ISub,
    IMul,
    IDiv,
    IMod,
    IAnd,
    IOr,
    IXor,
    /// Shifts take the count mod 64
    IShl,
    /// Arithmetic, see [`BinOp::IShl`]
    IShr,
    /// Logical, see [`BinOp::IShl`]
    IUShr,
    ILt,
    ILe,
    IGt,
    IGe,
    IEq,
    DAdd,
    DSub,
    DMul,
    DDiv,
    DLt,
    DLe,
    DGt,
    DGe,
    BEq,
    SEq,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnOp {
    /// Traps with the anomaly of its [`Check`] if the Bool operand is false, its Void value is
    /// never read
    Assert(Check),
    INot,
    IPopcnt,
    /// 64 for 0
    ICtz,
    /// 64 for 0
    IClz,
    DSqrt,
}

/// What a failing [`UnOp::Assert`] checked, which anomaly it raises.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Check {
    Assertion,
    InBounds,
    /// The Bool is the tag of a Result
    IsOk,
}

impl Check {
    #[must_use]
    pub fn from_u32(check: u32) -> Self {
        match check {
            0 => Check::Assertion,
            1 => Check::InBounds,
            _ => Check::IsOk,
        }
    }
}

#[derive(Debug, Clone)]
pub enum Instr<'i> {
    Bin {
        op: BinOp,
        dst: TypeId<'i>,
        lhs: Id,
        rhs: Id,
        /// Byte offset into the source of the originating AST node. Threaded
        /// through to `bc::Cc::pc_to_span` so runtime traps render with the
        /// right `file:line:col`. See `Vm::pc_to_span`.
        span: u32,
    },
    BinImm {
        op: BinOp,
        dst: TypeId<'i>,
        lhs: Id,
        imm: i32,
        span: u32,
    },
    Un {
        op: UnOp,
        dst: TypeId<'i>,
        src: Id,
        span: u32,
    },
    LoadConst {
        dst: TypeId<'i>,
        value: Const<'i>,
        span: u32,
    },
    Call {
        dst: TypeId<'i>,
        func: Id,
        args: ParamsId,
        span: u32,
    },
    Sys {
        dst: TypeId<'i>,
        path: &'i str,
        fun: &'i Fn<'i>,
        args: ParamsId,
        span: u32,
    },
    Cast {
        dst: TypeId<'i>,
        from: TypeId<'i>,
        span: u32,
    },
    Alloc {
        dst: TypeId<'i>,
        layout: Layout,
        span: u32,
    },
    Store {
        src: Id,
        base: Id,
        offset: u32,
        span: u32,
    },
    /// `Store` of the constant word `imm`, sign extended to 64 bit: needs no value holding it,
    /// for tags, lengths and other constants of an initialisation
    StoreImm {
        imm: i32,
        base: Id,
        offset: u32,
        span: u32,
    },
    Load {
        dst: TypeId<'i>,
        base: Id,
        offset: u32,
        span: u32,
    },
    AddrOf {
        dst: TypeId<'i>,
        base: Id,
        offset: u32,
        span: u32,
    },
    /// `dst = &base.[idx]`, traps with [`Check::InBounds`] unless `0 <= idx < len`, len being the
    /// array's first word. `dst` is a `Ptr<T>` to `base + 8 + idx * stride`, the stride is the
    /// padded size of T. Reading the element is a [`Instr::Load`] or [`Instr::AddrOf`] on `dst`.
    Index {
        dst: TypeId<'i>,
        base: Id,
        idx: Id,
        span: u32,
    },
    /// `dst` is the value of the entry whose key equals `subject`, else
    /// `default`: a switch whose arms only return constants.
    Lookup {
        dst: TypeId<'i>,
        subject: Id,
        entries: EntriesId,
        default: Const<'i>,
        span: u32,
    },
    Noop,
}

impl Instr<'_> {
    /// Calls `f` with the defined id and every operand id of `self`, for renaming. The args of
    /// `Call` and `Sys` are a [`ParamsId`] into their function's pool and aren't visited, renaming
    /// them means interning the renamed ids into the target function's pool.
    pub fn for_each_id_mut(&mut self, mut f: impl FnMut(&mut Id)) {
        match self {
            Instr::Bin { dst, lhs, rhs, .. } => {
                f(&mut dst.id);
                f(lhs);
                f(rhs);
            }
            Instr::BinImm { dst, lhs, .. } => {
                f(&mut dst.id);
                f(lhs);
            }
            Instr::Un { dst, src, .. } => {
                f(&mut dst.id);
                f(src);
            }
            Instr::Cast { dst, from, .. } => {
                f(&mut dst.id);
                f(&mut from.id);
            }
            Instr::Lookup { dst, subject, .. } => {
                f(&mut dst.id);
                f(subject);
            }
            Instr::Load { dst, base, .. } | Instr::AddrOf { dst, base, .. } => {
                f(&mut dst.id);
                f(base);
            }
            Instr::Index { dst, base, idx, .. } => {
                f(&mut dst.id);
                f(base);
                f(idx);
            }
            Instr::Store { src, base, .. } => {
                f(src);
                f(base);
            }
            Instr::StoreImm { base, .. } => f(base),
            Instr::LoadConst { dst, .. }
            | Instr::Alloc { dst, .. }
            | Instr::Call { dst, .. }
            | Instr::Sys { dst, .. } => f(&mut dst.id),
            Instr::Noop => {}
        }
    }

    /// Source byte offset for this instruction, or 0 for synthetic Noops
    /// (which never trap, so the missing span doesn't matter).
    #[must_use]
    pub fn span(&self) -> u32 {
        match self {
            Instr::Store { span, .. }
            | Instr::StoreImm { span, .. }
            | Instr::Load { span, .. }
            | Instr::AddrOf { span, .. }
            | Instr::Index { span, .. }
            | Instr::Bin { span, .. }
            | Instr::Alloc { span, .. }
            | Instr::BinImm { span, .. }
            | Instr::Un { span, .. }
            | Instr::LoadConst { span, .. }
            | Instr::Call { span, .. }
            | Instr::Sys { span, .. }
            | Instr::Cast { span, .. }
            | Instr::Lookup { span, .. } => *span,
            Instr::Noop => 0,
        }
    }
}

#[derive(Debug, Clone)]
pub enum Terminator {
    Return {
        value: Option<Id>,
        span: u32,
    },
    Jump {
        id: Id,
        /// Index into the enclosing [`Func::params_pool`] holding the
        /// successor-block param values passed by this jump. `Copy`, so
        /// the match lowering can hand the same `ParamsId` to every
        /// case's Branch + body Block without cloning the underlying
        /// `[Id]`. Dereference with `func.params(self.params)`.
        params: ParamsId,
        span: u32,
    },
    Branch {
        cond: Id,
        yes: (Id, ParamsId),
        no: (Id, ParamsId),
        span: u32,
    },
    BranchCmpImm {
        op: BinOp,
        lhs: Id,
        imm: i32,
        yes: (Id, ParamsId),
        no: (Id, ParamsId),
        span: u32,
    },
    BranchCmp {
        op: BinOp,
        lhs: Id,
        rhs: Id,
        yes: (Id, ParamsId),
        no: (Id, ParamsId),
        span: u32,
    },
    Tail {
        func: Id,
        args: ParamsId,
        span: u32,
    },
    /// Jump to the first case whose key equals `subject`, `default` if none
    /// does. Produced by `opt::ir::switch_fold` from a chain of equality
    /// branches; keys are Int or Str constants.
    Switch {
        subject: Id,
        cases: CasesId,
        default: (Id, ParamsId),
        span: u32,
    },
}

impl Terminator {
    #[must_use]
    pub fn span(&self) -> u32 {
        match self {
            Terminator::Return { span, .. }
            | Terminator::Jump { span, .. }
            | Terminator::Branch { span, .. }
            | Terminator::BranchCmpImm { span, .. }
            | Terminator::BranchCmp { span, .. }
            | Terminator::Tail { span, .. }
            | Terminator::Switch { span, .. } => *span,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Block<'b, A: Allocator = Global> {
    /// block is dead as a result of optimisation passes
    ///
    /// ```text
    ///        ,-=-.       ______     _
    ///       /  +  \     />----->  _|1|_
    ///       | ~~~ |    // -/- /  |_ H _|
    ///       |R.I.P|   //  /  /     |S|
    ///  \vV,,|_____|V,//_____/VvV,v,|_|/,,vhjwv/,
    /// ```
    ///
    /// It will not be revived :)
    pub tombstone: bool,
    pub id: Id,
    pub instructions: Vec<Instr<'b>, A>,
    /// Index into the enclosing [`Func::params_pool`] holding this
    /// block's SSA params (the values defined on entry, used as
    /// phi-equivalents). 4-byte `Copy`. Dereference with
    /// `func.params(block.params)`.
    pub params: ParamsId,
    /// each block has a term, but a block starts without one in the lowering process, thus this
    /// field has to be optional
    pub term: Option<Terminator>,
}

/// Every container of a function lives in `A`.
#[derive(Debug, Clone)]
pub struct Func<'f, A: Allocator = Global> {
    pub name: &'f str,
    pub id: Id,
    pub span: u32,
    pub params: Vec<TypeId<'f>, A>,
    pub ret: Option<Type<'f>>,
    /// Never called from the entry, so the backends don't lower it. Set by `opt::dce_functions`
    /// for programs that only run from their entry.
    pub unused: bool,
    pub blocks: Vec<Block<'f, A>, A>,
    /// Owning storage for every block-param / Branch-arg / Jump-arg
    /// `[Id]` list this function references. Together with [`ParamsId`]
    /// this is the static (no-Rc, no-Arc) equivalent of shared-by-handle
    /// param lists:
    ///
    /// - `Block.params: ParamsId` and the `params` / `yes.1` / `no.1`
    ///   fields of [`Terminator`] are all 4-byte indices into this Vec.
    /// - Multiple sites can hold the same `ParamsId`; they all read the
    ///   same `[Id]` via `func.params(id)`. No deduplication; two
    ///   `intern_params` calls with the same `Vec<Id>` get two slots.
    ///   Sharing happens only because the same `ParamsId` is handed to
    ///   multiple sinks at the intern site.
    /// - Slot 0 is always the empty slice (seeded by [`Func::new`]),
    ///   referenced by [`EMPTY_PARAMS`]. New blocks start with that and
    ///   get rewritten when their actual params are known.
    ///
    /// This is the same discipline as `bc::Cc::block_map` and
    /// `Ralloc.map`: data hangs off a long-lived owner, handles are
    /// `Copy` `u32`
    pub params_pool: Pool<Id, A>,
    /// Owning storage for [`Terminator::Switch`] cases, see [`CasesId`].
    pub cases_pool: Pool<Case<'f>, A>,
    /// Owning storage for [`Instr::Lookup`] entries, see [`EntriesId`].
    pub entries_pool: Pool<(Const<'f>, Const<'f>), A>,
    /// Set by `opt::facts`, the last pass.
    pub facts: Facts<A>,
    next_id: u32,
}

/// The lists of one kind of a function, back to back in one allocation and
/// addressed by the index [`Pool::intern`] returns. Interned lists only change
/// in place through [`Func::replace_uses`], any other rewrite interns a new one
/// and the old stays until the function is dropped.
#[derive(Debug, Clone)]
pub struct Pool<T, A: Allocator = Global> {
    items: Vec<T, A>,
    /// `(start, len)` into `items` per interned list.
    spans: Vec<(u32, u32), A>,
}

impl<T> Default for Pool<T> {
    fn default() -> Self {
        Self::new_in(Global)
    }
}

impl<T, A: Allocator + Clone> Pool<T, A> {
    pub fn new_in(alloc: A) -> Self {
        Self {
            items: Vec::new_in(alloc.clone()),
            spans: Vec::new_in(alloc),
        }
    }
}

impl<T, A: Allocator> Pool<T, A> {
    pub fn intern(&mut self, list: impl IntoIterator<Item = T>) -> u32 {
        let start = self.items.len();
        self.items.extend(list);
        self.spans
            .push((start as u32, (self.items.len() - start) as u32));
        self.spans.len() as u32 - 1
    }

    #[must_use]
    pub fn get(&self, id: u32) -> &[T] {
        let (start, len) = self.spans[id as usize];
        &self.items[start as usize..][..len as usize]
    }
}

impl<'f> Func<'f> {
    #[must_use]
    pub fn new(name: &'f str, id: Id, params: Vec<TypeId<'f>>, ret: Option<Type<'f>>) -> Self {
        Self::new_in(name, id, params, ret, Global)
    }
}

impl<'f, A: Allocator + Clone> Func<'f, A> {
    /// Build a new `Func` with `params_pool[0]` already seeded with the
    /// empty slice (the [`EMPTY_PARAMS`] sentinel). Always go through
    /// this; a `Func` whose pool is empty would make `EMPTY_PARAMS` an
    /// out-of-bounds lookup.
    #[must_use]
    pub fn new_in(
        name: &'f str,
        id: Id,
        params: impl IntoIterator<Item = TypeId<'f>>,
        ret: Option<Type<'f>>,
        alloc: A,
    ) -> Self {
        let mut func_params = Vec::new_in(alloc.clone());
        func_params.extend(params);
        let next_id = func_params
            .iter()
            .map(|p: &TypeId| p.id.0 + 1)
            .max()
            .unwrap_or(0);
        let mut params_pool = Pool::new_in(alloc.clone());
        params_pool.intern([]);
        Self {
            name,
            id,
            span: 0,
            params: func_params,
            ret,
            unused: false,
            blocks: Vec::new_in(alloc.clone()),
            params_pool,
            cases_pool: Pool::new_in(alloc.clone()),
            facts: Facts::new_in(alloc.clone()),
            entries_pool: Pool::new_in(alloc),
            next_id,
        }
    }
}

impl<'f, A: Allocator> Func<'f, A> {
    #[must_use]
    pub fn with_span(mut self, span: u32) -> Self {
        self.span = span;
        self
    }

    pub fn intern_params(&mut self, params: impl IntoIterator<Item = Id>) -> ParamsId {
        ParamsId(self.params_pool.intern(params))
    }

    /// Interns the function's own parameters, e.g. as its entry block's params.
    pub fn intern_own_params(&mut self) -> ParamsId {
        ParamsId(self.params_pool.intern(self.params.iter().map(|p| p.id)))
    }

    #[must_use]
    pub fn params(&self, id: ParamsId) -> &[Id] {
        self.params_pool.get(id.0)
    }

    /// Whether `value` is non-zero inside `block`, as one of its params, see [`Facts`].
    #[must_use]
    pub fn nonzero(&self, block: Id, value: Id) -> bool {
        self.params(self.blocks[block.0 as usize].params)
            .iter()
            .position(|&p| p == value)
            .is_some_and(|i| self.facts.nonzero(block, i))
    }

    pub fn intern_cases(&mut self, cases: impl IntoIterator<Item = Case<'f>>) -> CasesId {
        CasesId(self.cases_pool.intern(cases))
    }

    #[must_use]
    pub fn cases(&self, id: CasesId) -> &[Case<'f>] {
        self.cases_pool.get(id.0)
    }

    pub fn intern_entries(
        &mut self,
        entries: impl IntoIterator<Item = (Const<'f>, Const<'f>)>,
    ) -> EntriesId {
        EntriesId(self.entries_pool.intern(entries))
    }

    #[must_use]
    pub fn entries(&self, id: EntriesId) -> &[(Const<'f>, Const<'f>)] {
        self.entries_pool.get(id.0)
    }
}

impl Func<'_> {
    #[must_use]
    pub fn def_of(instr: &Instr<'_>) -> Option<Id> {
        Self::typed_def_of(instr).map(|dst| dst.id)
    }

    /// [`Func::def_of`] with the type of the value.
    #[must_use]
    pub fn typed_def_of<'i, 'f>(instr: &'i Instr<'f>) -> Option<&'i TypeId<'f>> {
        match instr {
            Instr::Alloc { dst, .. }
            | Instr::Load { dst, .. }
            | Instr::AddrOf { dst, .. }
            | Instr::Index { dst, .. }
            | Instr::Bin { dst, .. }
            | Instr::BinImm { dst, .. }
            | Instr::Un { dst, .. }
            | Instr::LoadConst { dst, .. }
            | Instr::Call { dst, .. }
            | Instr::Sys { dst, .. }
            | Instr::Cast { dst, .. }
            | Instr::Lookup { dst, .. } => Some(dst),
            Instr::Store { .. } | Instr::StoreImm { .. } | Instr::Noop => None,
        }
    }
}

impl<A: Allocator> Func<'_, A> {
    /// One past the highest id defined in self
    #[must_use]
    pub fn next_id(&self) -> u32 {
        self.next_id
    }

    pub fn new_id(&mut self) -> Id {
        Id(self.reserve_ids(1))
    }

    /// Hand out `n` ids at once, returns the first
    pub fn reserve_ids(&mut self, n: u32) -> u32 {
        let first = self.next_id;
        self.next_id += n;
        first
    }

    /// Call f(id) with each value defined in an instr
    pub fn for_each_use_of_instr(&self, instr: &Instr<'_>, mut f: impl FnMut(Id)) {
        match instr {
            Instr::Bin { lhs, rhs, .. } => {
                f(*lhs);
                f(*rhs);
            }
            Instr::BinImm { lhs, .. } => f(*lhs),
            Instr::Un { src, .. } => f(*src),
            Instr::Call { args, .. } | Instr::Sys { args, .. } => {
                for &a in self.params(*args) {
                    f(a);
                }
            }
            Instr::Cast { from, .. } => f(from.id),
            Instr::Lookup { subject, .. } => f(*subject),
            Instr::Store { src, base, .. } => {
                f(*src);
                f(*base);
            }
            Instr::StoreImm { base, .. }
            | Instr::Load { base, .. }
            | Instr::AddrOf { base, .. } => {
                f(*base);
            }
            Instr::Index { base, idx, .. } => {
                f(*base);
                f(*idx);
            }
            Instr::LoadConst { .. } | Instr::Noop | Instr::Alloc { .. } => {}
        }
    }

    pub fn for_each_use_of_term(&self, term: &Terminator, mut f: impl FnMut(Id)) {
        match term {
            Terminator::Return {
                value: Some(id), ..
            } => f(*id),
            Terminator::Return { value: None, .. } => {}
            Terminator::Jump { params, .. } => {
                for &p in self.params(*params) {
                    f(p);
                }
            }
            Terminator::Tail { args, .. } => {
                for &a in self.params(*args) {
                    f(a);
                }
            }
            Terminator::Switch {
                subject,
                cases,
                default: (_, default_params),
                ..
            } => {
                f(*subject);
                for case in self.cases(*cases) {
                    for &p in self.params(case.target.1) {
                        f(p);
                    }
                }
                for &p in self.params(*default_params) {
                    f(p);
                }
            }
            Terminator::Branch {
                cond,
                yes: (_, yes_params),
                no: (_, no_params),
                ..
            } => {
                f(*cond);
                for &p in self.params(*yes_params) {
                    f(p);
                }
                for &p in self.params(*no_params) {
                    f(p);
                }
            }
            Terminator::BranchCmpImm {
                lhs,
                yes: (_, yes_params),
                no: (_, no_params),
                ..
            }
            | Terminator::BranchCmp {
                lhs,
                yes: (_, yes_params),
                no: (_, no_params),
                ..
            } => {
                f(*lhs);
                if let Terminator::BranchCmp { rhs, .. } = term {
                    f(*rhs);
                }
                for &p in self.params(*yes_params) {
                    f(p);
                }
                for &p in self.params(*no_params) {
                    f(p);
                }
            }
        }
    }

    /// Rewrites every use of a value to the one `remap` maps it to, following chains, in one sweep;
    /// the `_mut` counterpart of [`Func::for_each_use_of_instr`] and [`Func::for_each_use_of_term`].
    ///
    /// Interned params are rewritten in place, every list at once: a remapped value is defined by
    /// an instruction, never by a block param, so each of its pool entries is a use.
    pub fn replace_uses(&mut self, remap: &[Option<Id>]) {
        let replace = |id: &mut Id| {
            while let Some(&Some(to)) = remap.get(id.0 as usize) {
                *id = to;
            }
        };

        self.params_pool.items.iter_mut().for_each(replace);

        for block in self.blocks.iter_mut().filter(|b| !b.tombstone) {
            for instr in &mut block.instructions {
                match instr {
                    Instr::Bin { lhs, rhs, .. } => {
                        replace(lhs);
                        replace(rhs);
                    }
                    Instr::BinImm { lhs, .. } => replace(lhs),
                    Instr::Un { src, .. } => replace(src),
                    Instr::Cast { from, .. } => replace(&mut from.id),
                    Instr::Lookup { subject, .. } => replace(subject),
                    Instr::Store { src, base, .. } => {
                        replace(src);
                        replace(base);
                    }
                    Instr::StoreImm { base, .. }
                    | Instr::Load { base, .. }
                    | Instr::AddrOf { base, .. } => replace(base),
                    Instr::Index { base, idx, .. } => {
                        replace(base);
                        replace(idx);
                    }
                    Instr::Call { .. }
                    | Instr::Sys { .. }
                    | Instr::LoadConst { .. }
                    | Instr::Noop
                    | Instr::Alloc { .. } => {}
                }
            }

            let Some(term) = &mut block.term else {
                continue;
            };
            match term {
                Terminator::Return {
                    value: Some(id), ..
                } => replace(id),
                Terminator::Branch { cond, .. } => replace(cond),
                Terminator::BranchCmpImm { lhs, .. } => replace(lhs),
                Terminator::BranchCmp { lhs, rhs, .. } => {
                    replace(lhs);
                    replace(rhs);
                }
                Terminator::Switch { subject, .. } => replace(subject),
                Terminator::Return { value: None, .. }
                | Terminator::Jump { .. }
                | Terminator::Tail { .. } => {}
            }
        }
    }

    /// Per-SSA register hints for `Ralloc`. Walks every call-shaped
    /// instruction/terminator in this function and records that:
    /// - `args[i]` would prefer `r_i` (the arg-passing register)
    /// - the result of a `Call`/`Sys` would prefer `r0` (the return
    ///   register, so the post-call `Mov dst, r0` becomes a self-mov that
    ///   peephole + `compact_nops` will erase).
    ///
    /// Soft: the allocator honors the hint only if the preferred register
    /// is free when this interval is allocated. If multiple call sites
    /// hint the same SSA id to different registers, first hint wins.
    pub fn arg_hints_into<V: Allocator>(&self, hints: &mut Vec<Option<u8>, V>) {
        fn ensure<V: Allocator>(v: &mut Vec<Option<u8>, V>, id: u32) {
            let idx = id as usize;
            if idx >= v.len() {
                v.resize(idx + 1, None);
            }
        }

        // First-hint-wins: skip if already set.
        fn put<V: Allocator>(v: &mut Vec<Option<u8>, V>, id: Id, reg: u8) {
            ensure(v, id.0);
            let e = &mut v[id.0 as usize];
            if e.is_none() {
                *e = Some(reg);
            }
        }

        // Overwrite unconditionally; used for entry-block params so they
        // beat any subsequent inner-call hint and stay pinned to the
        // calling convention's r0..r{N-1}.
        fn put_force<V: Allocator>(v: &mut Vec<Option<u8>, V>, id: Id, reg: u8) {
            ensure(v, id.0);
            v[id.0 as usize] = Some(reg);
        }

        hints.clear();

        // Entry block params arrive in r0..r{N-1} per the calling convention
        // (ARM-like: r0 is both the first arg and the return-value slot).
        // Pin them first so they take priority over inner-call hints; otherwise
        // an inner call that uses the function's first param as its arg-2 would
        // hint it to r1, the regalloc would place it in r1, and the caller still
        // writes the arg to r0 → the function reads garbage.
        if let Some(entry) = self.blocks.first()
            && !entry.tombstone
        {
            for (i, param) in self.params(entry.params).iter().enumerate() {
                put_force(hints, *param, i as u8);
            }
        }

        for block in &self.blocks {
            if block.tombstone {
                continue;
            }
            for instr in &block.instructions {
                match instr {
                    Instr::Call { dst, args, .. } | Instr::Sys { dst, args, .. } => {
                        for (i, arg) in self.params(*args).iter().enumerate() {
                            put(hints, *arg, i as u8);
                        }
                        put(hints, dst.id, 0u8);
                    }
                    _ => {}
                }
            }
            if let Some(Terminator::Tail { args, .. }) = &block.term {
                for (i, arg) in self.params(*args).iter().enumerate() {
                    put(hints, *arg, i as u8);
                }
            }
        }

        // Back-propagate r0 from Return through Jump/Branch params, in
        // reverse so each pass picks up the prior block's hint. Lands the
        // return value directly in r0 when regalloc can honor it.
        for block in self.blocks.iter().rev() {
            if block.tombstone {
                continue;
            }
            match &block.term {
                Some(Terminator::Return {
                    value: Some(id), ..
                }) => {
                    put(hints, *id, 0u8);
                }
                Some(Terminator::Jump {
                    id: target_id,
                    params,
                    ..
                }) => {
                    let target = &self.blocks[target_id.0 as usize];
                    if target.tombstone {
                        continue;
                    }
                    let src_params = self.params(*params);
                    let dst_params = self.params(target.params);
                    for (i, &src) in src_params.iter().enumerate() {
                        if let Some(&dst) = dst_params.get(i)
                            && let Some(Some(reg)) = hints.get(dst.0 as usize).copied()
                        {
                            put(hints, src, reg);
                        }
                    }
                }
                Some(Terminator::Branch { yes, no, .. })
                | Some(Terminator::BranchCmpImm { yes, no, .. })
                | Some(Terminator::BranchCmp { yes, no, .. }) => {
                    for (target_id, params) in [yes, no] {
                        let target = &self.blocks[target_id.0 as usize];
                        if target.tombstone {
                            continue;
                        }
                        let src_params = self.params(*params);
                        let dst_params = self.params(target.params);
                        for (i, &src) in src_params.iter().enumerate() {
                            if let Some(&dst) = dst_params.get(i)
                                && let Some(Some(reg)) = hints.get(dst.0 as usize).copied()
                            {
                                put(hints, src, reg);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ptype::Type, *};

    fn type_id(id: u32) -> TypeId<'static> {
        TypeId {
            id: Id(id),
            ty: Type::Int,
        }
    }

    /// [`Instr::for_each_id_mut`] visits exactly what [`Func::def_of`] and
    /// [`Func::for_each_use_of_instr`] report, minus the pooled args of calls, so an operand added
    /// to one but not the other fails here.
    #[test]
    fn for_each_id_mut_visits_the_definition_and_every_use() {
        let mut fun = Func::new("f", Id(0), vec![], None);
        let id = |id| TypeId {
            id: Id(id),
            ty: Type::Int,
        };
        let instructions = [
            Instr::Bin {
                op: BinOp::IAdd,
                dst: id(1),
                lhs: Id(2),
                rhs: Id(3),
                span: 0,
            },
            Instr::BinImm {
                op: BinOp::IAdd,
                dst: id(4),
                lhs: Id(5),
                imm: 1,
                span: 0,
            },
            Instr::LoadConst {
                dst: id(6),
                value: Const::Int(0),
                span: 0,
            },
            Instr::Call {
                dst: id(7),
                func: Id(0),
                args: fun.intern_params([Id(8)]),
                span: 0,
            },
            Instr::Cast {
                dst: id(9),
                from: id(10),
                span: 0,
            },
            Instr::Alloc {
                dst: id(11),
                layout: Layout::new::<u64>(),
                span: 0,
            },
            Instr::Store {
                src: Id(12),
                base: Id(13),
                offset: 0,
                span: 0,
            },
            Instr::StoreImm {
                imm: 1,
                base: Id(25),
                offset: 0,
                span: 0,
            },
            Instr::Un {
                op: UnOp::Assert(Check::Assertion),
                dst: id(14),
                src: Id(15),
                span: 0,
            },
            Instr::Load {
                dst: id(16),
                base: Id(17),
                offset: 0,
                span: 0,
            },
            Instr::AddrOf {
                dst: id(18),
                base: Id(19),
                offset: 0,
                span: 0,
            },
            Instr::Index {
                dst: id(22),
                base: Id(23),
                idx: Id(24),
                span: 0,
            },
            Instr::Lookup {
                dst: id(20),
                subject: Id(21),
                entries: fun.intern_entries([]),
                default: Const::Int(0),
                span: 0,
            },
            Instr::Noop,
        ];
        for instr in instructions {
            let mut expected: Vec<u32> = Func::<Global>::def_of(&instr)
                .map(|d| d.0)
                .into_iter()
                .collect();
            if !matches!(instr, Instr::Call { .. } | Instr::Sys { .. }) {
                fun.for_each_use_of_instr(&instr, |id| expected.push(id.0));
            }
            let mut visited = vec![];
            instr.clone().for_each_id_mut(|id| visited.push(id.0));
            expected.sort_unstable();
            visited.sort_unstable();
            assert_eq!(visited, expected, "{instr:?}");
        }
    }

    /// Every use the visitors report is rewritten by [`Func::replace_uses`], so an operand added
    /// to one but not the other fails here.
    #[test]
    fn replace_uses_rewrites_every_visited_use() {
        let mut fun = Func::new("f", Id(0), vec![], None);
        let mut next = 0;
        let mut v = || {
            next += 1;
            Id(next)
        };
        let target = |fun: &mut Func, id| (Id(0), fun.intern_params([id]));

        let instructions = vec![
            Instr::Bin {
                op: BinOp::IAdd,
                dst: type_id(200),
                lhs: v(),
                rhs: v(),
                span: 0,
            },
            Instr::BinImm {
                op: BinOp::IAdd,
                dst: type_id(201),
                lhs: v(),
                imm: 1,
                span: 0,
            },
            Instr::Call {
                dst: type_id(202),
                func: Id(0),
                args: fun.intern_params([v(), v()]),
                span: 0,
            },
            Instr::Cast {
                dst: type_id(203),
                from: type_id(v().0),
                span: 0,
            },
            Instr::Lookup {
                dst: type_id(204),
                subject: v(),
                entries: fun.intern_entries([]),
                default: Const::Int(0),
                span: 0,
            },
            Instr::Store {
                src: v(),
                base: v(),
                offset: 0,
                span: 0,
            },
            Instr::StoreImm {
                imm: 1,
                base: v(),
                offset: 0,
                span: 0,
            },
            Instr::Un {
                op: UnOp::Assert(Check::Assertion),
                dst: type_id(206),
                src: v(),
                span: 0,
            },
            Instr::Load {
                dst: type_id(205),
                base: v(),
                offset: 0,
                span: 0,
            },
            Instr::AddrOf {
                dst: type_id(206),
                base: v(),
                offset: 0,
                span: 0,
            },
            Instr::Index {
                dst: type_id(207),
                base: v(),
                idx: v(),
                span: 0,
            },
        ];
        let terms = vec![
            Terminator::Return {
                value: Some(v()),
                span: 0,
            },
            Terminator::Jump {
                id: Id(0),
                params: fun.intern_params([v()]),
                span: 0,
            },
            Terminator::Branch {
                cond: v(),
                yes: target(&mut fun, v()),
                no: target(&mut fun, v()),
                span: 0,
            },
            Terminator::BranchCmpImm {
                op: BinOp::ILt,
                lhs: v(),
                imm: 0,
                yes: target(&mut fun, v()),
                no: target(&mut fun, v()),
                span: 0,
            },
            Terminator::BranchCmp {
                op: BinOp::ILt,
                lhs: v(),
                rhs: v(),
                yes: target(&mut fun, v()),
                no: target(&mut fun, v()),
                span: 0,
            },
            Terminator::Tail {
                func: Id(0),
                args: fun.intern_params([v()]),
                span: 0,
            },
            Terminator::Switch {
                subject: v(),
                cases: {
                    let target = target(&mut fun, v());
                    fun.intern_cases([Case {
                        key: Const::Int(0),
                        target,
                    }])
                },
                default: target(&mut fun, v()),
                span: 0,
            },
        ];
        let mut instructions = Some(instructions);
        fun.blocks = terms
            .into_iter()
            .enumerate()
            .map(|(i, term)| Block {
                tombstone: false,
                id: Id(i as u32),
                instructions: instructions.take().unwrap_or_default(),
                params: EMPTY_PARAMS,
                term: Some(term),
            })
            .collect();

        let uses = |fun: &Func| {
            let mut uses = vec![];
            for block in &fun.blocks {
                for instr in &block.instructions {
                    fun.for_each_use_of_instr(instr, |id| uses.push(id.0));
                }
                fun.for_each_use_of_term(block.term.as_ref().unwrap(), |id| uses.push(id.0));
            }
            uses
        };
        let before = uses(&fun);
        let mut sorted = before.clone();
        sorted.sort();
        assert_eq!(sorted, (1..=next).collect::<Vec<_>>());

        let remap: Vec<_> = (0..=next)
            .map(|id| (id != 0).then_some(Id(id + 100)))
            .collect();
        fun.replace_uses(&remap);

        let after = uses(&fun);
        assert_eq!(after, before.iter().map(|id| id + 100).collect::<Vec<_>>());
    }
}
