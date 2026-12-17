// Diagnostics are returned by value throughout lowering to preserve its
// allocation-free error path; boxing them would make the internal API noisier.
#![allow(clippy::result_large_err)]

use std::{
    alloc::{Allocator, Global, Layout},
    collections::HashMap,
    num,
};

type Map<K, V, S> = HashMap<K, V, FxBuildHasher, S>;

use crate::typemap::TypeMap;
use crate::{
    ast::{Ast, Node, NodeId, TypeExpr},
    diagnostic::Diagnostic,
    lex::{self, Token, Type},
};
use purple_garden_ir::{
    BinOp, Block, Check, Const, EMPTY_PARAMS, Func, Id, Instr, ParamsId, Terminator, TypeId, UnOp,
    ptype::{self, WORD_ALIGN, WORD_SIZE},
};
use purple_garden_runtime::Pkg;
use purple_garden_shared::hash::FxBuildHasher;
use purple_garden_std as pstd;

fn align_up(value: usize, align: usize) -> usize {
    debug_assert!(align.is_power_of_two());
    (value + align - 1) & !(align - 1)
}

struct LowerCtx<'lower, S: Allocator, I: Allocator> {
    /// current function
    func: Func<'lower, I>,
    /// current block
    block: Id,
    /// (name, value id) of the function's locals in scope, innermost last. A match arm's locals
    /// are dropped after it, those of enclosing arms stay: their values are still needed after
    /// the arm, so blocks receive them as params too, see [`Lower::bound_values`].
    locals: Vec<(&'lower str, usize), S>,
    /// Where the locals of the innermost arm start
    arm_base: usize,
}

impl<'lower, S: Allocator + Clone, I: Allocator + Clone> LowerCtx<'lower, S, I> {
    fn new_in(scratch: S, func: Func<'lower, I>) -> Self {
        Self {
            func,
            block: Id::default(),
            locals: Vec::new_in(scratch),
            arm_base: 0,
        }
    }
}

type Overloads<'lower, S> = Map<&'lower str, Vec<&'lower pstd::Fn<'static>, S>, S>;

/// Builds the IR, its working state lives in the scratch allocator `S`.
pub struct Lower<
    'lower,
    A: Allocator = Global,
    S: Allocator + Clone = Global,
    I: Allocator + Clone = Global,
> {
    scratch: S,
    /// allocator every function and block of the IR is allocated in
    ir: I,
    ctx: LowerCtx<'lower, S, I>,
    /// The ssa value of each local, indexed by its value id, see [`Node::Ident::binding`]
    values: Vec<Id, S>,
    /// AST nodes of the root being lowered. The parser numbers nodes in
    /// post-order, so a root's subtree is the id range since the previous root
    root_nodes: usize,
    functions: Vec<Func<'lower, I>, I>,
    func_name_to_id: Map<&'lower str, (Id, Option<ptype::Type<'lower>>), S>,
    types: TypeMap<'lower, A>,
    packages: Map<&'lower str, (&'lower Pkg, Overloads<'lower, S>), S>,
    pkg_cache: Map<&'lower str, Option<&'lower Pkg>, S>,
    libs: Vec<&'lower Pkg>,
    stdlib: &'lower [purple_garden_runtime::Pkg],
}

impl Default for Lower<'_> {
    fn default() -> Self {
        Self::new_in(Global)
    }
}

impl Lower<'_> {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

impl<S: Allocator + Clone> Lower<'_, Global, S> {
    #[must_use]
    pub fn new_in(scratch: S) -> Self {
        Self {
            ctx: LowerCtx::new_in(scratch.clone(), Func::new_in("", Id(0), [], None, Global)),
            values: Vec::new_in(scratch.clone()),
            functions: Vec::new(),
            root_nodes: 0,
            ir: Global,
            func_name_to_id: Map::with_hasher_in(FxBuildHasher::default(), scratch.clone()),
            types: TypeMap::default(),
            packages: Map::with_hasher_in(FxBuildHasher::default(), scratch.clone()),
            pkg_cache: Map::with_hasher_in(FxBuildHasher::default(), scratch.clone()),
            libs: Vec::new(),
            stdlib: pstd::STD,
            scratch,
        }
    }
}

impl<'lower, A: Allocator, S: Allocator + Clone, I: Allocator + Clone> Lower<'lower, A, S, I> {
    #[must_use]
    pub fn with_libs(mut self, libs: Vec<&'lower Pkg>) -> Self {
        self.libs = libs;
        self
    }

    #[must_use]
    pub fn with_stdlib_enabled(mut self, stdlib: bool) -> Self {
        self.stdlib = if stdlib { pstd::STD } else { &[] };
        self
    }

    #[must_use]
    pub fn with_stdlib(mut self, stdlib: &'lower [Pkg]) -> Self {
        self.stdlib = stdlib;
        self
    }

    fn resolve_pkg(&mut self, query: &'lower str) -> Option<&'lower Pkg> {
        if let Some(pkg) = self.pkg_cache.get(query).copied() {
            return pkg;
        }

        let pkg = self
            .libs
            .iter()
            .copied()
            .find(|pkg| pkg.name == query)
            .or_else(|| pstd::resolve_pkg_in(self.stdlib, query));

        self.pkg_cache.insert(query, pkg);
        pkg
    }

    fn emit(&mut self, i: Instr<'lower>) {
        self.ctx.func.blocks[self.ctx.block.0 as usize]
            .instructions
            .push(i);
    }

    /// Emits `make(dst)` for a fresh value of type `ty`, returning its id.
    fn value(
        &mut self,
        ty: ptype::Type<'lower>,
        make: impl FnOnce(TypeId<'lower>) -> Instr<'lower>,
    ) -> Id {
        let id = self.ctx.func.new_id();
        self.emit(make(TypeId { id, ty }));
        id
    }

    /// The field of type `ty` at `base + offset`.
    fn field(&mut self, ty: ptype::Type<'lower>, base: Id, offset: u32, span: u32) -> Id {
        // The offset is relative to the target record, but the access
        // mode depends on the field's type: inline nested records are
        // represented by an interior pointer, while scalar fields are
        // loaded as VM values.
        if matches!(ty, ptype::Type::Record(_)) {
            self.value(ty, |dst| Instr::AddrOf {
                dst,
                base,
                offset,
                span,
            })
        } else {
            self.value(ty, |dst| Instr::Load {
                dst,
                base,
                offset,
                span,
            })
        }
    }

    fn new_block(&mut self) -> Id {
        self.new_block_with(2)
    }

    fn new_block_with(&mut self, instructions: usize) -> Id {
        let id = Id(self.ctx.func.blocks.len() as u32);
        self.ctx.func.blocks.push(Block {
            id,
            tombstone: false,
            instructions: Vec::with_capacity_in(instructions, self.ir.clone()),
            params: EMPTY_PARAMS,
            term: None,
        });
        id
    }

    fn block_mut(&mut self, id: Id) -> &mut Block<'lower, I> {
        &mut self.ctx.func.blocks[id.0 as usize]
    }

    fn switch_to_block(&mut self, id: Id) {
        self.ctx.block = id;
    }

    /// The value of every local in scope, sorted and deduplicated. A block only uses its own
    /// params, so these are what an edge into a block of a match passes on.
    fn bound_values(&self) -> Vec<Id, S> {
        let mut values = Vec::with_capacity_in(self.ctx.locals.len(), self.scratch.clone());
        values.extend(self.ctx.locals.iter().map(|&(_, local)| self.values[local]));
        values.sort_unstable();
        values.dedup();
        values
    }

    /// Bind the local `name` with value id `local` to `value`. Shadowing a local of the same arm
    /// replaces it, its value isn't needed anymore.
    fn bind(&mut self, name: &'lower str, local: usize, value: Id) {
        self.values[local] = value;
        let arm = &mut self.ctx.locals[self.ctx.arm_base..];
        if let Some(shadowed) = arm.iter_mut().find(|(other, _)| *other == name) {
            shadowed.1 = local;
        } else {
            self.ctx.locals.push((name, local));
        }
    }

    /// Bind the `i`-th arg of the fn with value id `fn_id`
    fn bind_param(&mut self, name: &'lower str, fn_id: usize, i: usize, value: Id) {
        self.bind(name, Node::arg_id(fn_id, i), value);
    }

    /// Bind the value of the let with value id `let_id`
    fn bind_local(&mut self, name: &'lower str, let_id: usize, value: Id) {
        self.bind(name, Node::bound_id(let_id), value);
    }

    /// The values of the locals in scope, for [`Lower::restore`]
    fn save(&self) -> Vec<Id, S> {
        let mut saved = Vec::with_capacity_in(self.ctx.locals.len(), self.scratch.clone());
        saved.extend(self.ctx.locals.iter().map(|&(_, local)| self.values[local]));
        saved
    }

    fn restore(&mut self, saved: &[Id]) {
        for (&(_, local), &value) in self.ctx.locals.iter().zip(saved) {
            self.values[local] = value;
        }
    }

    /// Keeps the operand `value` alive while its later siblings are lowered: held like a local, it
    /// is passed through every edge a branch among them creates (match, try, `&`, `|`)
    fn hold(&mut self, value: Id) -> usize {
        let slot = self.values.len();
        self.values.push(value);
        self.ctx.locals.push(("", slot));
        slot
    }

    /// The current id of the value held in `slot`, a block param once a sibling branched
    fn held(&self, slot: usize) -> Id {
        self.values[slot]
    }

    /// Drops the hold of `slot` and every hold after it
    fn release(&mut self, slot: usize) {
        self.values.truncate(slot);
        self.ctx.locals.retain(|&(_, local)| local < slot);
    }

    /// `dst = ` the payload of the Result `from`, traps with [`Check::IsOk`] on an Err. A Void
    /// `dst` has no payload to load, the assert defines it.
    fn unwrap(&mut self, from: Id, dst: TypeId<'lower>, span: u32) {
        let tag = self.ctx.func.new_id();
        self.emit(Instr::Load {
            dst: TypeId {
                id: tag,
                ty: ptype::Type::Bool,
            },
            base: from,
            offset: 0,
            span,
        });
        let void = matches!(dst.ty, ptype::Type::Void);
        let checked = if void { dst.id } else { self.ctx.func.new_id() };
        self.emit(Instr::Un {
            op: UnOp::Assert(Check::IsOk),
            dst: TypeId {
                id: checked,
                ty: ptype::Type::Void,
            },
            src: tag,
            span,
        });
        if !void {
            self.emit(Instr::Load {
                dst,
                base: from,
                offset: WORD_SIZE as u32,
                span,
            });
        }
    }

    /// Switches to `block`, giving it `result` (if any) and a fresh param for each of the sorted
    /// `values`, then rebinds every binding of a value to its param. Fresh ids ascend, so the
    /// params stay in the order of `values`.
    fn enter_block(&mut self, block: Id, values: &[Id], result: Option<Id>) -> ParamsId {
        let mut params = Vec::with_capacity_in(values.len(), self.scratch.clone());
        params.extend(values.iter().map(|_| self.ctx.func.new_id()));

        for &(_, local) in &self.ctx.locals {
            let id = &mut self.values[local];
            if let Ok(i) = values.binary_search(id) {
                *id = params[i];
            }
        }

        let params = self
            .ctx
            .func
            .intern_params(result.into_iter().chain(params.iter().copied()));
        self.block_mut(block).params = params;
        self.switch_to_block(block);
        params
    }

    /// Lowers a match arm as its own scope: `let` bindings inside it (including ones that shadow
    /// a param) must not leak into sibling arms, the default arm, or code after the match.
    fn lower_arm(
        &mut self,
        ast: &'lower Ast<'lower, 'lower>,
        body: &[NodeId],
    ) -> Result<Id, Diagnostic> {
        let outer = std::mem::replace(&mut self.ctx.arm_base, self.ctx.locals.len());
        let mut last = None;
        for &node in body {
            last = self.lower_node(ast, node)?;
        }
        self.ctx.locals.truncate(self.ctx.arm_base);
        self.ctx.arm_base = outer;
        Ok(last.expect("match arm must produce value"))
    }

    /// `a & b` and `a | b`, which only evaluate b if a doesn't decide the result: a branches into
    /// a block lowering b or one loading the decided result, both join like the arms of a match.
    fn lower_short_circuit(
        &mut self,
        ast: &'lower Ast<'lower, 'lower>,
        op: &lex::Token<'lower>,
        lhs: NodeId,
        rhs: NodeId,
    ) -> Result<Option<Id>, Diagnostic> {
        let span = op.start;
        let and = op.t == Type::Ampersand;
        let Some(lhs) = self.lower_node(ast, lhs)? else {
            unreachable!()
        };

        let eval_rhs = self.new_block();
        let decided = self.new_block();
        let join = self.new_block();
        let values = self.bound_values();
        let args = self.ctx.func.intern_params(values.iter().copied());
        let (yes, no) = if and {
            (eval_rhs, decided)
        } else {
            (decided, eval_rhs)
        };
        self.block_mut(self.ctx.block).term = Some(Terminator::Branch {
            cond: lhs,
            yes: (yes, args),
            no: (no, args),
            span,
        });
        let saved = self.save();

        self.enter_block(eval_rhs, &values, None);
        let Some(rhs) = self.lower_node(ast, rhs)? else {
            unreachable!()
        };
        let args = self.join_args(rhs);
        self.block_mut(self.ctx.block).term = Some(Terminator::Jump {
            id: join,
            params: args,
            span,
        });
        self.restore(&saved);

        self.enter_block(decided, &values, None);
        let result = self.ctx.func.new_id();
        self.emit(Instr::LoadConst {
            dst: TypeId {
                id: result,
                ty: ptype::Type::Bool,
            },
            value: if and { Const::False } else { Const::True },
            span,
        });
        let args = self.join_args(result);
        self.block_mut(self.ctx.block).term = Some(Terminator::Jump {
            id: join,
            params: args,
            span,
        });

        let result = self.ctx.func.new_id();
        let values = self.bound_values();
        self.enter_block(join, &values, Some(result));
        Ok(Some(result))
    }

    /// The args of an arm's jump into the join: its result, then every bound value.
    fn join_args(&mut self, result: Id) -> ParamsId {
        let values = self.bound_values();
        self.ctx
            .func
            .intern_params(std::iter::once(result).chain(values.iter().copied()))
    }

    /// Lower `node_id` into memory at `base + offset`, `base` is the slot of a held pointer, see
    /// [`Lower::hold`]
    fn lower_node_into(
        &mut self,
        ast: &'lower Ast<'lower, 'lower>,
        node_id: NodeId,
        ty: &ptype::Type<'lower>,
        base: usize,
        offset: u32,
        span: u32,
    ) -> Result<(), Diagnostic> {
        if let Node::Record { fields, .. } = ast.node(node_id) {
            let ptype::Type::Record(_) = ty else {
                unreachable!("record literal was typechecked as non-record")
            };

            for (tok, value) in *fields {
                let lex::Type::Ident = tok.t else {
                    unreachable!();
                };
                let name = tok.text(ast.src);
                let field_offset =
                    offset + ty.field_offset(name).expect("record field was typechecked") as u32;
                let field_ty = self.types.get(ast.value_id(*value)).cloned().unwrap();
                self.lower_node_into(ast, *value, &field_ty, base, field_offset, tok.start)?;
            }

            return Ok(());
        }

        let Some(src) = self.lower_node(ast, node_id)? else {
            unreachable!("node lowered into memory must produce a value");
        };

        self.store_into(ty, src, self.held(base), offset, span);

        Ok(())
    }

    /// Store `src` at `base + offset`. A record is inline in memory, so its fields are read through
    /// `src` and copied word by word.
    fn store_into(&mut self, ty: &ptype::Type<'lower>, src: Id, base: Id, offset: u32, span: u32) {
        let ptype::Type::Record(fields) = ty else {
            debug_assert!(
                !matches!(ty, ptype::Type::Record(_) | ptype::Type::Ptr(_)),
                "something is inline in memory but was atempted to be stored to"
            );
            self.emit(Instr::Store {
                src,
                base,
                offset,
                span,
            });
            return;
        };
        for field in *fields {
            let at = ty
                .field_offset(field.name)
                .expect("field of its own record") as u32;
            let value = self.field(field.ty, src, at, span);
            self.store_into(&field.ty, value, base, offset + at, span);
        }
    }

    fn lower_node(
        &mut self,
        ast: &'lower Ast<'lower, 'lower>,
        node_id: NodeId,
    ) -> Result<Option<Id>, Diagnostic> {
        let node = ast.node(node_id);
        Ok(match node {
            Node::Atom { raw, .. } => {
                let value =
                    match raw.t {
                        Type::S => Const::from(raw.text(ast.src)),
                        Type::D => Const::Double(
                            raw.text(ast.src)
                                .parse::<f64>()
                                .map_err(|e: num::ParseFloatError| {
                                    Diagnostic::at_token(e.to_string(), raw)
                                })?
                                .to_bits(),
                        ),
                        Type::I => Const::Int(raw.text(ast.src).parse().map_err(
                            |e: num::ParseIntError| Diagnostic::at_token(e.to_string(), raw),
                        )?),
                        Type::True => Const::True,
                        Type::False => Const::False,
                        _ => unreachable!(),
                    };

                let id = self.ctx.func.new_id();
                self.emit(Instr::LoadConst {
                    dst: TypeId {
                        id,
                        ty: value.clone().into(),
                    },
                    value,
                    span: raw.start,
                });

                Some(id)
            }
            Node::Ident { name, binding, .. } => {
                let Type::Ident = name.t else { unreachable!() };
                if let Some(local) = binding {
                    Some(self.values[*local])
                } else {
                    return Err(Diagnostic::at_token(
                        format!("Undefined variable `{}`", name.text(ast.src)),
                        name,
                    ));
                }
            }
            Node::Field { id, target, name } => {
                let base = self.lower_node(ast, *target)?.unwrap();
                let target_value_id = ast.value_id(*target);
                let target_type = self.types.get(target_value_id).cloned().unwrap();
                let ty = self.types.get(*id).cloned().unwrap();

                let ptype::Type::Record(_) = target_type else {
                    unreachable!();
                };

                let lex::Type::Ident = name.t else {
                    unreachable!();
                };
                let field_name = name.text(ast.src);
                let offset = target_type
                    .field_offset(field_name)
                    .expect("record field was typechecked") as u32;

                Some(self.field(ty, base, offset, name.start))
            }
            Node::Index {
                src, target, index, ..
            } => {
                let span = src.start;
                let ptype::Type::Array(element) =
                    self.types.get(ast.value_id(*target)).cloned().unwrap()
                else {
                    unreachable!("the typechecker only lets arrays be indexed");
                };
                let base = self.lower_node(ast, *target)?.unwrap();
                let slot = self.hold(base);
                let idx = self.lower_node(ast, *index)?.unwrap();
                let base = self.held(slot);
                self.release(slot);
                // the element is read through its address, like a record field
                let ptr = self.value(ptype::Type::Ptr(element), |dst| Instr::Index {
                    dst,
                    base,
                    idx,
                    span,
                });
                Some(self.field(*element, ptr, 0, span))
            }
            Node::Bin { op, lhs, rhs, id } => {
                use BinOp::{
                    BEq, DAdd, DDiv, DGe, DGt, DLe, DLt, DMul, DSub, IAdd, IDiv, IEq, IGe, IGt,
                    ILe, ILt, IMod, IMul, ISub, SEq,
                };
                if matches!(op.t, Type::Ampersand | Type::Pipe) {
                    return self.lower_short_circuit(ast, op, *lhs, *rhs);
                }
                let src_type = self.types.get(ast.value_id(*lhs)).cloned().unwrap();
                let span = op.start;

                let Some(lhs) = self.lower_node(ast, *lhs)? else {
                    unreachable!()
                };
                let slot = self.hold(lhs);
                let Some(rhs) = self.lower_node(ast, *rhs)? else {
                    unreachable!()
                };
                let lhs = self.held(slot);
                self.release(slot);

                let dst_id = self.ctx.func.new_id();
                let dst = TypeId {
                    id: dst_id,
                    ty: self.types.get(*id).cloned().unwrap(),
                };

                // `a != b` is `(a == b) == false`, its == is lowered as for `a == b`
                let negate = op.t == Type::NotEqual;
                let op = match src_type {
                    ptype::Type::Bool => match op.t {
                        Type::DoubleEqual | Type::NotEqual => BEq,
                        _ => unreachable!(),
                    },
                    ptype::Type::Str => match op.t {
                        Type::DoubleEqual | Type::NotEqual => SEq,
                        _ => unreachable!(),
                    },
                    ptype::Type::Int => match op.t {
                        Type::Plus => IAdd,
                        Type::Minus => ISub,
                        Type::Asteriks => IMul,
                        Type::Slash => IDiv,
                        Type::Percent => IMod,
                        Type::DoubleEqual | Type::NotEqual => IEq,
                        Type::LessThan => ILt,
                        Type::LessEqual => ILe,
                        Type::GreaterThan => IGt,
                        Type::GreaterEqual => IGe,
                        _ => unreachable!(),
                    },
                    ptype::Type::Double => match op.t {
                        Type::Plus => DAdd,
                        Type::Minus => DSub,
                        Type::Asteriks => DMul,
                        Type::Slash => DDiv,
                        Type::LessThan => DLt,
                        Type::LessEqual => DLe,
                        Type::GreaterThan => DGt,
                        Type::GreaterEqual => DGe,
                        _ => unreachable!(),
                    },
                    _ => todo!("{:#?}", src_type),
                };

                if !negate {
                    self.emit(Instr::Bin {
                        op,
                        dst,
                        lhs,
                        rhs,
                        span,
                    });
                    return Ok(Some(dst_id));
                }
                let eq = TypeId {
                    id: self.ctx.func.new_id(),
                    ty: ptype::Type::Bool,
                };
                let no = TypeId {
                    id: self.ctx.func.new_id(),
                    ty: ptype::Type::Bool,
                };
                let (eq_id, no_id) = (eq.id, no.id);
                self.emit(Instr::Bin {
                    op,
                    dst: eq,
                    lhs,
                    rhs,
                    span,
                });
                self.emit(Instr::LoadConst {
                    dst: no,
                    value: Const::False,
                    span,
                });
                self.emit(Instr::Bin {
                    op: BEq,
                    dst,
                    lhs: eq_id,
                    rhs: no_id,
                    span,
                });

                Some(dst_id)
            }
            Node::Unary { op, rhs, .. } => {
                let inner_ty = self.types.get(ast.value_id(*rhs)).cloned().unwrap();
                let span = op.start;
                let Some(rhs_id) = self.lower_node(ast, *rhs)? else {
                    unreachable!()
                };

                match op.t {
                    Type::Plus => Some(rhs_id),
                    Type::Minus => {
                        let (zero_const, bin_op) = match inner_ty {
                            ptype::Type::Int => (Const::Int(0), BinOp::ISub),
                            ptype::Type::Double => (Const::Double(0u64), BinOp::DSub),
                            _ => unreachable!(),
                        };
                        let zero_id = self.ctx.func.new_id();
                        self.emit(Instr::LoadConst {
                            dst: TypeId {
                                id: zero_id,
                                ty: inner_ty,
                            },
                            value: zero_const,
                            span,
                        });

                        let dst_id = self.ctx.func.new_id();
                        self.emit(Instr::Bin {
                            op: bin_op,
                            dst: TypeId {
                                id: dst_id,
                                ty: inner_ty,
                            },
                            lhs: zero_id,
                            rhs: rhs_id,
                            span,
                        });
                        Some(dst_id)
                    }
                    _ => unreachable!(),
                }
            }
            Node::Let { name, rhs, .. } if name.t == Type::Underscore => {
                self.lower_node(ast, *rhs)?;
                None
            }
            Node::Let { id, name, rhs, .. } => {
                let Type::Ident = name.t else { unreachable!() };
                if let Some(value) = self.lower_node(ast, *rhs)? {
                    self.bind_local(name.text(ast.src), *id, value);
                } else {
                    return Err(Diagnostic::at_token(
                        "RHS of let has to return a value, but it didnt",
                        name,
                    ));
                }
                None
            }
            Node::Fn {
                name,
                args,
                return_type,
                body,
                ..
            } => {
                let id = Id(self.functions.len() as u32 + 1);
                let Type::Ident = name.t else { unreachable!() };
                let ident_name = name.text(ast.src);

                let ret = if let TypeExpr::Atom(Token { t: Type::Void, .. }) = ast.ty(*return_type)
                {
                    None
                } else if let TypeExpr::Atom(Token { t, .. }) = ast.ty(*return_type) {
                    Some(crate::type_from_lex_type(*t))
                } else {
                    self.types.get(ast.value_id(node_id)).copied()
                };

                self.func_name_to_id.insert(ident_name, (id, ret));
                let func =
                    Func::new_in(ident_name, id, [], ret, self.ir.clone()).with_span(name.start);
                let old_ctx =
                    std::mem::replace(&mut self.ctx, LowerCtx::new_in(self.scratch.clone(), func));

                let fn_value_id = ast.value_id(node_id);
                self.ctx.func.params.reserve(args.len());
                for (i, (token, _)) in args.iter().enumerate() {
                    let id = self.ctx.func.new_id();
                    let Type::Ident = token.t else {
                        unreachable!();
                    };
                    self.bind_param(token.text(ast.src), fn_value_id, i, id);
                    let ty = self
                        .types
                        .get(Node::arg_id(fn_value_id, i))
                        .cloned()
                        .unwrap();
                    self.ctx.func.params.push(TypeId { id, ty });
                }
                // At most one block per two nodes. Small functions have one or two blocks, the
                // estimate would only overshoot for them.
                if self.root_nodes > 16 {
                    self.ctx.func.blocks.reserve(self.root_nodes / 2 + 1);
                }

                // At most three instructions per four nodes, the arms of matches
                // and branches take theirs into blocks of their own.
                let entry = self.new_block_with((self.root_nodes * 3 / 4).max(2));

                // we dont need to care about setting params up here, since they come from the
                // function def, which we treat as the IR root container:
                //
                // Fn(Blocks{params,term,[instr]})
                let entry_params = self.ctx.func.intern_own_params();
                self.block_mut(entry).params = entry_params;

                let mut last = None;
                for &node in *body {
                    last = self.lower_node(ast, node)?;
                }

                let ret_span = name.start;
                if self.ctx.func.ret.is_some() {
                    self.block_mut(self.ctx.block).term = Some(Terminator::Return {
                        value: last,
                        span: ret_span,
                    });
                } else {
                    self.block_mut(self.ctx.block).term = Some(Terminator::Return {
                        value: None,
                        span: ret_span,
                    });
                }

                let ctx = std::mem::replace(&mut self.ctx, old_ctx);
                self.functions.push(ctx.func);
                None
            }
            Node::Call {
                target, args, id, ..
            } => {
                let first = self.values.len();
                for &arg in *args {
                    let Some(id) = self.lower_node(ast, arg)? else {
                        unreachable!();
                    };
                    self.hold(id);
                }
                let mut a = Vec::new_in(self.scratch.clone());
                a.extend_from_slice(&self.values[first..]);
                self.release(first);

                let dst_id = self.ctx.func.new_id();
                let mut dst = TypeId {
                    // this is a placeholder
                    ty: ptype::Type::Void,
                    id: dst_id,
                };

                match ast.node(*target) {
                    // 'syscall' / stdlib call
                    Node::Field { target, name, .. } => {
                        let Node::Ident {
                            name:
                                pkg_tok @ lex::Token {
                                    t: lex::Type::Ident,
                                    ..
                                },
                            ..
                        } = ast.node(*target)
                        else {
                            unreachable!();
                        };
                        let pkg_name = pkg_tok.text(ast.src);

                        let lex::Token {
                            t: lex::Type::Ident,
                            ..
                        } = name
                        else {
                            unreachable!();
                        };
                        let inner_name = name.text(ast.src);

                        // both unwrappable because the typechecker makes sure everything is fine
                        let candidates = &self.packages.get(pkg_name).unwrap().1[inner_name];
                        // Single candidate: no specialisation.
                        let fun = if candidates.len() == 1 {
                            candidates[0]
                        } else {
                            // specialisation group: pick the impl matching the arg types with the
                            // same predicate the typechecker used.

                            // arg types stream by reference from the type map; the
                            // typechecker already proved exactly one variant matches.
                            let provided = || {
                                args.iter()
                                    .map(|&n| self.types.get(ast.value_id(n)).unwrap())
                            };
                            *candidates
                                .iter()
                                .find(|f| crate::overload_matches(f.args.iter(), provided()))
                                .unwrap()
                        };

                        // the declared ret may contain generic slots, the typechecker resolved
                        // them per call site
                        dst.ty = self
                            .types
                            .get(*id)
                            .cloned()
                            .expect("typechecker should have typed the call");
                        let span = name.start;
                        match fun.intrinsic {
                            Some(purple_garden_ir::Intrinsic::Bin(op)) => {
                                self.emit(Instr::Bin {
                                    op,
                                    dst,
                                    lhs: a[0],
                                    rhs: a[1],
                                    span,
                                });
                            }
                            Some(purple_garden_ir::Intrinsic::Un(op)) => {
                                self.emit(Instr::Un {
                                    op,
                                    dst,
                                    src: a[0],
                                    span,
                                });
                            }
                            Some(purple_garden_ir::Intrinsic::Unwrap) => {
                                self.unwrap(a[0], dst, span)
                            }
                            None => {
                                let args = self.ctx.func.intern_params(a);
                                self.emit(Instr::Sys {
                                    dst,
                                    path: pkg_name,
                                    fun,
                                    args,
                                    span,
                                });
                            }
                        }
                    }
                    // user defined function
                    Node::Ident { name, .. } => {
                        let crate::lex::Token {
                            t: crate::lex::Type::Ident,
                            ..
                        } = name
                        else {
                            unreachable!();
                        };
                        let inner_name = name.text(ast.src);

                        let Some((target_id, ret)) = self.func_name_to_id.get(inner_name).cloned()
                        else {
                            return Err(Diagnostic::at_token(
                                format!("Undefined function `{inner_name}`"),
                                name,
                            ));
                        };

                        dst.ty = ret.unwrap_or(ptype::Type::Void);
                        let args = self.ctx.func.intern_params(a);
                        self.emit(Instr::Call {
                            dst,
                            func: target_id,
                            args,
                            span: name.start,
                        });
                    }
                    _ => unreachable!(),
                }

                Some(dst_id)
            }
            Node::Import { pkgs, .. } => {
                for pkg_tok in *pkgs {
                    let Token { t: Type::S, .. } = pkg_tok else {
                        unreachable!();
                    };
                    let as_str = pkg_tok.text(ast.src);

                    let Some(pkg) = self.resolve_pkg(as_str) else {
                        return Err(Diagnostic::at_token(
                            format!(
                                "Package `{as_str}` was declared by extern signatures but has no runtime implementation"
                            ),
                            pkg_tok,
                        ));
                    };

                    // group specialisations under their group name, mirroring
                    // the typechecker's registration.
                    let mut fns: Overloads<'lower, S> =
                        Map::with_hasher_in(FxBuildHasher::default(), self.scratch.clone());
                    for f in pkg.fns {
                        fns.entry(f.group_name())
                            .or_insert_with(|| Vec::new_in(self.scratch.clone()))
                            .push(f);
                    }
                    self.packages.insert(pkg.name, (pkg, fns));
                }
                None
            }
            Node::Extern { .. } => None,
            Node::Ok { id, src, value, .. } | Node::Err { id, src, value, .. } => {
                let Some(ty) = self.types.get(*id).cloned() else {
                    unreachable!();
                };

                let Ok(layout) = Layout::from_size_align(2 * WORD_SIZE, WORD_ALIGN) else {
                    unreachable!();
                };
                let id = self.ctx.func.new_id();
                self.emit(Instr::Alloc {
                    dst: TypeId { id, ty },
                    layout,
                    span: src.start,
                });

                self.emit(Instr::StoreImm {
                    // tag: 1 is Ok, 0 is Err, see ptype::Type::Result type layout
                    imm: matches!(node, Node::Ok { .. }) as i32,
                    base: id,
                    offset: 0,
                    span: src.start,
                });

                // the payload is the value's word, records are kept as a pointer
                let slot = self.hold(id);
                if let Some(value) = value {
                    let payload = self.lower_node(ast, *value)?;
                    let is_void = matches!(
                        self.types.get(ast.value_id(*value)),
                        Some(ptype::Type::Void)
                    );

                    // a Void payload is never read, its word stays unwritten
                    if !is_void {
                        let Some(payload) = payload else {
                            unreachable!("a non Void Ok payload must produce a value");
                        };
                        self.emit(Instr::Store {
                            src: payload,
                            base: self.held(slot),
                            offset: WORD_SIZE as u32,
                            span: src.start,
                        });
                    }
                }
                let id = self.held(slot);
                self.release(slot);
                Some(id)
            }
            Node::Try { id, src, rhs } => {
                let Some(from) = self.lower_node(ast, *rhs)? else {
                    unreachable!();
                };

                // PERF: Result<T E>, where sizeof(Result<T>) is allocated even though maybe, only
                // the error is bubbled up, for which we could reuse the original result allocation,
                // for instance:
                //
                // ```garden
                // # allocates first Result<() Str>
                // let e = Err("ello mate")
                // # allocates second Result<() Str>, even though first result is bubbled up
                // # and second not used
                // Ok(try e)
                // ```

                // there is no caller to hand the Err to at the top level
                if self.ctx.func.id == Id(0) {
                    let Some(ty) = self.types.get(*id).cloned() else {
                        unreachable!();
                    };
                    let dst = self.ctx.func.new_id();
                    let void = matches!(ty, ptype::Type::Void);
                    self.unwrap(from, TypeId { id: dst, ty }, src.start);
                    return Ok((!void).then_some(dst));
                }

                let tag = self.ctx.func.new_id();
                // fetch tag
                self.emit(Instr::Load {
                    dst: TypeId {
                        id: tag,
                        ty: ptype::Type::Bool,
                    },
                    base: from,
                    offset: 0,
                    span: src.start,
                });

                let ok = self.new_block();
                let err = self.new_block();
                let values = self.bound_values();
                let ok_args = self
                    .ctx
                    .func
                    .intern_params(std::iter::once(from).chain(values.iter().copied()));
                let err_args = self.ctx.func.intern_params([from]);

                // check if tag is Ok, jmp to ok if so, to err, if not
                self.block_mut(self.ctx.block).term = Some(Terminator::Branch {
                    cond: tag,
                    yes: (ok, ok_args),
                    no: (err, err_args),
                    span: src.start,
                });

                // Err returned as it was, payload is fine that way
                let err_box = self.ctx.func.new_id();
                self.enter_block(err, &[], Some(err_box));
                self.block_mut(err).term = Some(Terminator::Return {
                    value: Some(err_box),
                    span: src.start,
                });

                let ok_box = self.ctx.func.new_id();
                self.enter_block(ok, &values, Some(ok_box));
                let Some(ty) = self.types.get(*id).cloned() else {
                    unreachable!();
                };
                // we have nothing fetch and hand back, its Result<Void,E> :O
                if matches!(ty, ptype::Type::Void) {
                    return Ok(None);
                }
                let payload = self.ctx.func.new_id();
                self.emit(Instr::Load {
                    dst: TypeId { id: payload, ty },
                    base: ok_box,
                    // Result.0 = tag
                    // Result.1 = payload:
                    offset: WORD_SIZE as u32,
                    span: src.start,
                });
                Some(payload)
            }
            Node::Cast { id, lhs, src, .. } => {
                let src_ty = self
                    .types
                    .get(ast.value_id(*lhs))
                    .cloned()
                    .expect("typechecker should have typed the cast's lhs");

                let Some(from_id) = self.lower_node(ast, *lhs)? else {
                    unreachable!()
                };

                let dst = self.ctx.func.new_id();
                let value = TypeId {
                    id: dst,
                    ty: self
                        .types
                        .get(*id)
                        .copied()
                        .expect("typechecker should have typed the cast"),
                };

                self.emit(Instr::Cast {
                    dst: value,
                    from: TypeId {
                        id: from_id,
                        ty: src_ty,
                    },
                    span: src.start,
                });
                Some(dst)
            }
            Node::Match { cases, default, .. } => {
                let mut check_blocks = Vec::with_capacity_in(cases.len(), self.scratch.clone());
                let mut body_blocks = Vec::with_capacity_in(cases.len(), self.scratch.clone());

                // The first check is lowered into the current block, so the
                // match needs no jump into it.
                let entry = self.ctx.block;
                for i in 0..cases.len() {
                    check_blocks.push(if i == 0 { entry } else { self.new_block() });
                    body_blocks.push(self.new_block());
                }
                let default_block = self.new_block();
                // the single join block, merging all value results into a single branch
                let join = self.new_block();

                // A block only uses its own params, so every check, body and default block
                // receives each bound value as a fresh param. A check passes the values bound
                // after its condition on both edges and is restored before lowering the next
                // check, so every block of the match takes the same number of params in the same
                // order.
                let mut check_values = self.bound_values();
                let check_args = self.ctx.func.intern_params(check_values.iter().copied());
                let mut check_saved = self.save();
                if cases.is_empty() {
                    self.block_mut(entry).term = Some(Terminator::Jump {
                        id: default_block,
                        params: check_args,
                        span: default.0.start,
                    });
                }

                for (i, ((case_tok, condition), body)) in cases.iter().enumerate() {
                    let case_span = case_tok.start;
                    if i != 0 {
                        let args = self.enter_block(check_blocks[i], &check_values, None);
                        check_values.clear();
                        check_values.extend_from_slice(self.ctx.func.params(args));
                        check_saved = self.save();
                    }
                    let Some(cond) = self.lower_node(ast, *condition)? else {
                        unreachable!(
                            "Compiler bug, match cases MUST have a condition returning a value"
                        );
                    };

                    let no_target = if i + 1 < cases.len() {
                        check_blocks[i + 1]
                    } else {
                        default_block
                    };

                    // Lowering an arm may end in a different block than it
                    // started in (a nested match ends in its join block), so
                    // terminators go on the current block, never the entry.
                    // A condition does too (`|`, `&`, a match), the bound
                    // values are then that join's params, not the check's.
                    let cond_values = self.bound_values();
                    let cond_args = self.ctx.func.intern_params(cond_values.iter().copied());
                    self.block_mut(self.ctx.block).term = Some(Terminator::Branch {
                        cond,
                        yes: (body_blocks[i], cond_args),
                        no: (no_target, cond_args),
                        span: case_span,
                    });

                    self.enter_block(body_blocks[i], &cond_values, None);
                    let value = self.lower_arm(ast, body)?;
                    let args = self.join_args(value);
                    self.block_mut(self.ctx.block).term = Some(Terminator::Jump {
                        id: join,
                        params: args,
                        span: case_span,
                    });

                    self.restore(&check_saved);
                }

                // the typechecker checked we have a default case, so this is safe
                let (default_tok, body) = default;
                let default_span = default_tok.start;
                self.enter_block(default_block, &check_values, None);
                let last = self.lower_arm(ast, body)?;
                let args = self.join_args(last);
                self.block_mut(self.ctx.block).term = Some(Terminator::Jump {
                    id: join,
                    params: args,
                    span: default_span,
                });

                // Every arm passes its result and then its bound values in the order of the
                // default's, so the join's params line up with every arm's args.
                let result = self.ctx.func.new_id();
                let values = self.bound_values();
                self.enter_block(join, &values, Some(result));
                Some(result)
            }
            Node::Array {
                id, src, members, ..
            } => {
                let Some(ty) = self.types.get(*id).cloned() else {
                    unreachable!();
                };

                // we need the inner type T of Array<T> to compute its size and its alignment and
                // multiply it up with the size of the array, since all arrays in pg are immutable
                let ptype::Type::Array(inner) = ty else {
                    unreachable!();
                };

                let inner = *inner;
                let word_size = std::mem::size_of::<purple_garden_runtime::Value>();
                let header_size = align_up(word_size, inner.align());
                let member_size = align_up(inner.size(), inner.align());
                let layout_size = header_size + member_size * members.len();
                let layout_align = word_size.max(inner.align());
                let layout = Layout::from_size_align(layout_size, layout_align)
                    .expect("array allocation layout");

                let array_id = self.ctx.func.new_id();
                self.emit(Instr::Alloc {
                    dst: TypeId { id: array_id, ty },
                    layout,
                    span: src.start,
                });

                self.emit(Instr::StoreImm {
                    imm: i32::try_from(members.len()).expect("Too large of an array, sorry mate"),
                    base: array_id,
                    offset: 0,
                    span: src.start,
                });

                let base = self.hold(array_id);
                for (i, member) in members.iter().enumerate() {
                    let offset = header_size + member_size * i;
                    self.lower_node_into(ast, *member, &inner, base, offset as u32, src.start)?;
                }
                let array_id = self.held(base);
                self.release(base);

                Some(array_id)
            }
            Node::Record {
                id, src, fields, ..
            } => {
                let Some(record_ty) = self.types.get(*id).cloned() else {
                    unreachable!();
                };
                let layout = record_ty.layout();
                let id = self.ctx.func.new_id();
                self.emit(Instr::Alloc {
                    dst: TypeId { id, ty: record_ty },
                    layout,
                    span: src.start,
                });

                let base = self.hold(id);
                for (tok, value) in *fields {
                    let lex::Type::Ident = tok.t else {
                        unreachable!();
                    };
                    let name = tok.text(ast.src);
                    let offset = record_ty
                        .field_offset(name)
                        .expect("record field was typechecked")
                        as u32;
                    let field_ty = self.types.get(ast.value_id(*value)).cloned().unwrap();
                    self.lower_node_into(ast, *value, &field_ty, base, offset, tok.start)?;
                }
                let id = self.held(base);
                self.release(base);

                Some(id)
            }
        })
    }

    /// Lower [ast] using a type map produced by the typechecker.
    ///
    /// The entry point is always `entry`.
    /// The IR is allocated in `ir`.
    pub fn ir_from_types<B: Allocator, J: Allocator + Clone>(
        self,
        ast: &'lower Ast<'lower, 'lower>,
        types: TypeMap<'lower, B>,
        ir: J,
    ) -> Result<Vec<Func<'lower, J>, J>, Diagnostic> {
        Lower {
            ctx: LowerCtx::new_in(
                self.scratch.clone(),
                Func::new_in("", Id(0), [], None, ir.clone()),
            ),
            values: self.values,
            functions: Vec::new_in(ir.clone()),
            root_nodes: 0,
            ir,
            scratch: self.scratch,
            func_name_to_id: self.func_name_to_id,
            types,
            packages: self.packages,
            pkg_cache: self.pkg_cache,
            libs: self.libs,
            stdlib: self.stdlib,
        }
        .lower(ast)
    }

    fn lower(
        mut self,
        ast: &'lower Ast<'lower, 'lower>,
    ) -> Result<Vec<Func<'lower, I>, I>, Diagnostic> {
        // Most roots are declarations or expressions becoming functions later;
        // thus reserving this avoids repeated growth
        self.functions.reserve(ast.roots.len() + 1);
        self.func_name_to_id.reserve(ast.roots.len() + 1);
        // the parser resolves every use to a local bound before it, so no unset entry is read
        self.values.resize(ast.values, Id(u32::MAX));

        self.ctx.func = Func::new_in("entry", Id(0), [], None, self.ir.clone())
            .with_span(ast.entry_span().unwrap_or(0));
        let entry = self.new_block();
        self.switch_to_block(entry);

        let mut last = None;
        let last_span = ast.entry_span().unwrap_or(0);
        let mut prev = None;
        for &node in ast.roots {
            self.root_nodes = prev.map_or(node.0 + 1, |prev: NodeId| node.0 - prev.0);
            prev = Some(node);
            last = self.lower_node(ast, node)?;
        }

        if last.is_some() {
            let void = prev.is_some_and(|n| {
                matches!(self.types.get(ast.value_id(n)), Some(ptype::Type::Void))
            });
            self.block_mut(self.ctx.block).term = Some(Terminator::Return {
                value: last.filter(|_| !void),
                span: last_span,
            });
        }

        self.functions.push(self.ctx.func);

        Ok(self.functions)
    }
}
