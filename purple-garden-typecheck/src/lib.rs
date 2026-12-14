#![allow(clippy::result_large_err)]
#![feature(allocator_ext)]

mod display;
mod err;
mod typedefs;

use std::alloc::Allocator;

use purple_garden_allocators::bump::Arena;
use purple_garden_frontend::typemap::TypeMap;
use purple_garden_frontend::{
    ast::{Ast, Node, NodeId},
    diagnostic::{Diagnostic, Span},
    lex::{self, Token},
};
use purple_garden_ir::ptype::{Field, Type};
use purple_garden_runtime::Pkg;
use purple_garden_shared::hash::FxBuildHasher;
use purple_garden_std as pstd;

pub use typedefs::FunctionType;
pub use typedefs::TypecheckOutput;
use typedefs::{CallName, CallSink, Map, TcType};

/// Its output and every type it builds live in `arena`, everything only needed while checking in
/// `scratch`.
#[derive(Debug)]
pub struct Typechecker<'a, 't, B: Arena, S: Allocator> {
    ast: &'a Ast<'t, 'a>,
    arena: &'t B,
    scratch: &'a S,
    /// Node id -> Type. Indexed by id; Node ids are dense from the parser, the slot past the last
    /// id holds `Void` for results without a node of their own, see [`Self::void`]
    map: TypeMap<'t, &'t B>,
    void: usize,
    /// map a function name to its type(s)
    functions: Map<&'t str, FunctionType<'t>, &'t B>,
    /// map a pkg name to a map of its public method names to overload groups
    /// (one entry per specialisation; >1 means a `specialises` group)
    packages: Map<&'t str, Overloads<'a, 't, S>, &'a S>,
    pkg_cache: Map<&'t str, Option<&'t Pkg>, &'a S>,
    libs: Vec<&'t Pkg>,
    stdlib: &'t [Pkg],
    diagnostics: Vec<Diagnostic>,
    /// Declared return type of the function being checked, `None` outside of one. `try` returns
    /// its Err through it.
    ret: Option<Type<'t>>,
}

type Overloads<'a, 't, S> = Map<&'t str, Vec<FunctionType<'t>, &'a S>, &'a S>;

impl<'a, 't, B: Arena, S: Allocator> Typechecker<'a, 't, B, S> {
    #[must_use]
    pub fn new(ast: &'a Ast<'t, 'a>, arena: &'t B, scratch: &'a S) -> Self {
        let mut s = Self {
            ast,
            map: TypeMap::with_slots_in(ast.values + 1, arena),
            void: ast.values,
            functions: Map::with_hasher_in(FxBuildHasher::default(), arena),
            packages: Map::with_hasher_in(FxBuildHasher::default(), scratch),
            pkg_cache: Map::with_hasher_in(FxBuildHasher::default(), scratch),
            libs: Vec::new(),
            stdlib: pstd::STD,
            diagnostics: Vec::new(),
            ret: None,
            arena,
            scratch,
        };
        s.map.insert(s.void, Type::Void);
        s
    }

    #[must_use]
    pub fn with_libs(mut self, libs: Vec<&'t Pkg>) -> Self {
        self.libs = libs;
        self
    }

    #[must_use]
    pub fn with_stdlib_enabled(mut self, stdlib: bool) -> Self {
        self.stdlib = if stdlib { pstd::STD } else { &[] };
        self
    }

    #[must_use]
    pub fn with_stdlib(mut self, stdlib: &'t [Pkg]) -> Self {
        self.stdlib = stdlib;
        self
    }

    fn resolve_pkg(&mut self, query: &'t str) -> Option<&'t Pkg> {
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

    fn register_pkg(&mut self, pkg: &'t Pkg) {
        let scratch = self.scratch;
        let mut registered: Overloads<'a, 't, S> =
            Map::with_hasher_in(FxBuildHasher::default(), scratch);
        for f in pkg.fns {
            debug_assert!(
                !(f.with_slots && f.specialises.is_some()),
                "{}.{} is generic and specialises `{}`, overload selection can not match slots",
                pkg.name,
                f.name,
                f.specialises.unwrap_or_default()
            );
            let args = self
                .arena
                .alloc_slice(f.arg_names.iter().copied().zip(f.args.iter().copied()));
            let f_type = FunctionType {
                args,
                ret: f.ret,
                with_slots: f.with_slots,
            };
            registered
                .entry(f.group_name())
                .or_insert_with(|| Vec::new_in(scratch))
                .push(f_type);
        }

        self.packages.insert(pkg.name, registered);
    }

    fn register_extern(&mut self, node: NodeId) {
        let Node::Extern { name, fns, .. } = self.ast.node(node) else {
            return;
        };
        let lex::Type::S = name.t else {
            unreachable!();
        };
        let pkg_name = name.text(self.ast.src);

        let scratch = self.scratch;
        let mut registered: Overloads<'a, 't, S> =
            Map::with_hasher_in(FxBuildHasher::default(), scratch);
        for fun in *fns {
            let lex::Type::Ident = fun.name.t else {
                unreachable!();
            };
            let fun_name = fun.name.text(self.ast.src);
            let args = self
                .arena
                .alloc_slice(fun.args.iter().map(|(arg_name, arg_type)| {
                    let lex::Type::Ident = arg_name.t else {
                        unreachable!();
                    };
                    let arg_name = arg_name.text(self.ast.src);
                    (
                        arg_name,
                        purple_garden_frontend::type_from_type_expr(
                            self.ast, *arg_type, self.arena,
                        ),
                    )
                }));
            let f_type = FunctionType {
                args,
                ret: purple_garden_frontend::type_from_type_expr(
                    self.ast,
                    fun.return_type,
                    self.arena,
                ),
                with_slots: false,
            };
            purple_garden_shared::trace!(
                "[ir::typecheck::Typechecker::extern][{}.{}]: {}",
                pkg_name,
                fun_name,
                f_type
            );
            registered
                .entry(fun_name)
                .or_insert_with(|| Vec::new_in(scratch))
                .push(f_type);
        }

        self.packages.insert(pkg_name, registered);
    }

    #[must_use]
    pub fn check(mut self) -> TypecheckOutput<'t, &'t B> {
        // the last root is the program's result
        if let Some((&last, init)) = self.ast.roots.split_last() {
            for &node in init {
                let ty = self.node(node);
                self.must_use(node, ty);
            }
            self.node(last);
        }

        TypecheckOutput {
            types: self.map,
            functions: self.functions,
            diagnostics: self.diagnostics,
        }
    }

    fn set_known(&mut self, id: usize, t: Type<'t>) -> TcType {
        Self::store_known(&mut self.map, id, t)
    }

    #[inline]
    fn store_known(map: &mut TypeMap<'t, &'t B>, id: usize, t: Type<'t>) -> TcType {
        map.insert(id, t);
        TcType::Known(id)
    }

    /// `id` shares the type already stored for `of`
    fn alias(&mut self, id: usize, of: usize) -> TcType {
        let r = self.map.ref_of(of).expect("known ids always have a type");
        self.map.bind(id, r);
        TcType::Known(id)
    }

    /// Type behind a [`TcType::Known`] id
    fn ty(&self, id: usize) -> &Type<'t> {
        self.map.get(id).expect("known ids always have a type")
    }

    fn already_checked(&self, node: NodeId) -> Option<TcType> {
        let id = self.ast.value_id(node);
        match self.map.get(id)? {
            Type::Unknown => Some(TcType::Poison),
            _ => Some(TcType::Known(id)),
        }
    }

    /// Type already assigned to `node`, by reference. Callers must have typed
    /// `node` first (via [`Self::node`]); used to read arg types for overload
    /// selection without cloning them out of the map.
    fn resolved_arg_ty(&self, node: NodeId) -> &Type<'t> {
        self.map
            .get(self.ast.value_id(node))
            .expect("arg typed before overload selection")
    }

    fn node_label(&self, node: NodeId) -> Option<&'t str> {
        match self.ast.node(node) {
            Node::Ident {
                name:
                    name @ lex::Token {
                        t: lex::Type::Ident,
                        ..
                    },
                ..
            } => Some(name.text(self.ast.src)),
            _ => None,
        }
    }

    fn fuse(op: &lex::Token, lhs: &Type<'t>, rhs: &Type<'t>) -> Result<Type<'t>, Diagnostic> {
        let ty = match op.t {
            // arithmetics
            lex::Type::Plus | lex::Type::Minus | lex::Type::Asteriks | lex::Type::Slash => {
                match (lhs, rhs) {
                    (Type::Int, Type::Int) => Type::Int,
                    (Type::Double, Type::Double) => Type::Double,
                    (_, _) if lhs == rhs => {
                        return Err(Diagnostic::at_token(
                            format!(
                                "Unsupported type {} for {:?}, want Int or Double",
                                lhs,
                                op.t.as_str()
                            ),
                            op,
                        ));
                    }
                    (_, _) => {
                        return Err(Diagnostic::at_token(
                            format!(
                                "Incompatible types {} and {} for {:?}",
                                lhs,
                                rhs,
                                op.t.as_str()
                            ),
                            op,
                        ));
                    }
                }
            }
            lex::Type::Percent => match (lhs, rhs) {
                (Type::Int, Type::Int) => Type::Int,
                (_, _) if lhs == rhs => {
                    return Err(Diagnostic::at_token(
                        format!("Unsupported type {} for {:?}, want Int", lhs, op.t.as_str()),
                        op,
                    ));
                }
                (_, _) => {
                    return Err(Diagnostic::at_token(
                        format!(
                            "Incompatible types {} and {} for {:?}, want both sides Int",
                            lhs,
                            rhs,
                            op.t.as_str()
                        ),
                        op,
                    ));
                }
            },
            lex::Type::DoubleEqual | lex::Type::NotEqual => {
                match (lhs, rhs) {
                    (Type::Int, Type::Int) | (Type::Bool, Type::Bool) | (Type::Str, Type::Str) => {}
                    (_, _) if lhs == rhs => {
                        return Err(Diagnostic::at_token(
                            format!(
                                "Unsupported type {} for {:?}, want Int, Bool or Str",
                                lhs,
                                op.t.as_str()
                            ),
                            op,
                        ));
                    }
                    (_, _) => {
                        return Err(Diagnostic::at_token(
                            format!(
                                "Incompatible types {} and {} for {:?}, want both sides Int, Bool or Str",
                                lhs,
                                rhs,
                                op.t.as_str()
                            ),
                            op,
                        ));
                    }
                }
                Type::Bool
            }
            lex::Type::Ampersand | lex::Type::Pipe => match (lhs, rhs) {
                (Type::Bool, Type::Bool) => Type::Bool,
                (_, _) if lhs == rhs => {
                    return Err(Diagnostic::at_token(
                        format!(
                            "Unsupported type {} for {:?}, want Bool",
                            lhs,
                            op.t.as_str()
                        ),
                        op,
                    ));
                }
                (_, _) => {
                    return Err(Diagnostic::at_token(
                        format!(
                            "Incompatible types {} and {} for {:?}, want both sides Bool",
                            lhs,
                            rhs,
                            op.t.as_str()
                        ),
                        op,
                    ));
                }
            },
            lex::Type::LessThan
            | lex::Type::LessEqual
            | lex::Type::GreaterThan
            | lex::Type::GreaterEqual => {
                match (lhs, rhs) {
                    (Type::Double, Type::Double) | (Type::Int, Type::Int) => {}
                    (_, _) if lhs == rhs => {
                        return Err(Diagnostic::at_token(
                            format!(
                                "Unsupported type {} for {:?}, want Int or Double for both sides",
                                lhs,
                                op.t.as_str()
                            ),
                            op,
                        ));
                    }
                    (_, _) => {
                        return Err(Diagnostic::at_token(
                            format!(
                                "Incompatible types {} and {} for {:?}",
                                lhs,
                                rhs,
                                op.t.as_str()
                            ),
                            op,
                        ));
                    }
                }
                Type::Bool
            }

            // lex::Type::Exclaim => todo!(),
            // lex::Type::Question => todo!(),
            _ => unreachable!(),
        };
        Ok(ty)
    }

    fn cast(&mut self, at: &lex::Token, lhs: usize, o: Type<'t>) -> Option<Type<'t>> {
        let i = self.ty(lhs);
        match (i, &o) {
            (Type::Int, Type::Double) => Some(Type::Double),
            (Type::Double | Type::Bool, Type::Int) => Some(Type::Int),
            (Type::Int, Type::Bool) => Some(Type::Bool),
            (_, _) if i == &o => {
                // This is still an error in PG, but the expression's type is
                // unambiguous. Keeping it known prevents downstream false
                // positives and makes `--types` more useful.
                let err = Self::redundant_cast_error(at, i);
                self.report(err);
                Some(o)
            }
            (_, _) => {
                let err = Diagnostic::at_token(format!("Can not cast {i} to {o}"), at);
                self.report(err);
                None
            }
        }
    }

    /// The last node of `nodes` is the block's value, so only it is checked against `expected`
    fn block_type(&mut self, nodes: &[NodeId], expected: Option<Type<'t>>) -> TcType {
        let Some((&last, init)) = nodes.split_last() else {
            return TcType::Known(self.void);
        };
        for &node in init {
            let ty = self.node(node);
            self.must_use(node, ty);
        }
        self.node_expecting(last, expected)
    }

    /// A Result whose value is dropped is an error, `let _ = ` drops it on purpose
    fn must_use(&mut self, node: NodeId, ty: TcType) {
        if matches!(self.ast.node(node), Node::Fn { .. } | Node::Extern { .. }) {
            return;
        }
        let Some(ty) = ty.known() else { return };
        let ty = *self.ty(ty);
        if !matches!(ty, Type::Result(..)) {
            return;
        }
        let span = self
            .ast
            .span(node)
            .expect("a node typed as a Result has a span");
        self.report(Self::unused_result(&ty, span));
    }

    /// Types `args` against the parameter types of a call target that has exactly one signature
    /// without slots, so `Ok` and `Err` arguments take the other side of their Result from it
    fn call_args(&mut self, args: &[NodeId], params: Option<&'t [(&'t str, Type<'t>)]>) -> bool {
        let mut poisoned = false;
        for (i, &arg) in args.iter().enumerate() {
            let expected = params.and_then(|params| params.get(i)).map(|&(_, ty)| ty);
            if self.node_expecting(arg, expected).known().is_none() {
                poisoned = true;
            }
        }
        poisoned
    }

    fn resolve_pkg_call(
        &mut self,
        call_id: usize,
        field_target: NodeId,
        name: &lex::Token,
        args: &[NodeId],
    ) -> TcType {
        let Node::Ident { name: pkg_tok, .. } = self.ast.node(field_target) else {
            self.report(Diagnostic::at_token(
                "only package functions can be called through field syntax",
                name,
            ));
            return TcType::Poison;
        };
        let lex::Token {
            t: lex::Type::Ident,
            ..
        } = pkg_tok
        else {
            unreachable!();
        };
        let pkg_name = pkg_tok.text(self.ast.src);
        let lex::Token {
            t: lex::Type::Ident,
            ..
        } = name
        else {
            unreachable!();
        };
        let inner_name = name.text(self.ast.src);

        let params = self
            .packages
            .get(pkg_name)
            .and_then(|pkg| pkg.get(inner_name))
            .and_then(|candidates| match candidates.as_slice() {
                [fun] if !fun.with_slots => Some(fun.args),
                _ => None,
            });
        let args_poisoned = self.call_args(args, params);

        let Some(pkg) = self.packages.get(pkg_name) else {
            let err = self.missing_package_error(pkg_name, pkg_tok);
            self.report(err);
            return TcType::Poison;
        };

        let Some(candidates) = pkg.get(inner_name) else {
            self.report(Diagnostic::at_token(
                format!("Call to undefined function `{pkg_name}.{inner_name}`"),
                name,
            ));
            return TcType::Poison;
        };

        // function call specialisation via monomorphic dispatch
        if candidates.len() > 1 {
            // If argument expressions were poisoned, exact overload
            // selection is impossible. A shared return type is still
            // useful enough to recover with.
            if args_poisoned {
                if let Some(ret) = Self::common_return(candidates) {
                    return Self::store_known(&mut self.map, call_id, ret);
                }
                return TcType::Poison;
            }

            let provided = || args.iter().map(|&a| self.resolved_arg_ty(a));

            let Some(idx) = candidates.iter().position(|c| {
                purple_garden_frontend::overload_matches(c.args.iter().map(|(_, t)| t), provided())
            }) else {
                let err =
                    self.specialisation_miss_error(pkg_name, inner_name, name, args, candidates);
                self.diagnostics.push(err);
                // `str.from(Str)` is invalid, but every variant returns
                // `Str`, so callers can still typecheck against that
                // result.
                if let Some(ret) = Self::common_return(candidates) {
                    return Self::store_known(&mut self.map, call_id, ret);
                }
                return TcType::Poison;
            };

            let ret = candidates[idx].ret;
            purple_garden_shared::trace!(
                "[ir::typecheck::Typechecker::node] resolved `{}.{}` to specialisation {}/{} ({}) -> {}",
                pkg_name,
                inner_name,
                idx + 1,
                candidates.len(),
                provided()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", "),
                ret
            );
            return Self::store_known(&mut self.map, call_id, ret);
        }

        Self::check_call_args(
            CallSink {
                ast: self.ast,
                map: &mut self.map,
                diagnostics: &mut self.diagnostics,
                arena: self.arena,
                scratch: self.scratch,
            },
            call_id,
            name,
            &CallName {
                pkg: Some(pkg_name),
                name: inner_name,
            },
            &candidates[0],
            args,
        )
    }

    fn resolve_call(&mut self, call_id: usize, name: &lex::Token, args: &[NodeId]) -> TcType {
        let lex::Token {
            t: lex::Type::Ident,
            ..
        } = name
        else {
            unreachable!();
        };
        let inner_name = name.text(self.ast.src);

        let params = self.functions.get(inner_name).map(|fun| fun.args);
        self.call_args(args, params);

        let Some(fun) = self.functions.get(inner_name) else {
            self.report(Diagnostic::at_token(
                format!("Call to undefined function `{inner_name}`"),
                name,
            ));
            return TcType::Poison;
        };

        Self::check_call_args(
            CallSink {
                ast: self.ast,
                map: &mut self.map,
                diagnostics: &mut self.diagnostics,
                arena: self.arena,
                scratch: self.scratch,
            },
            call_id,
            name,
            &CallName {
                pkg: None,
                name: inner_name,
            },
            fun,
            args,
        )
    }

    /// Arguments must already be typed, see [`CallSink`] for why `fun` is borrowed
    fn check_call_args(
        sink: CallSink<'_, 'a, 't, B, S>,
        call_id: usize,
        tok: &lex::Token,
        display_name: &CallName<'_>,
        fun: &FunctionType<'t>,
        args: &[NodeId],
    ) -> TcType {
        let CallSink {
            ast,
            map,
            diagnostics,
            arena,
            scratch,
        } = sink;

        if args.len() != fun.args.len() {
            diagnostics.push(Diagnostic::at_token(
                format!(
                    "`{}` requires {} arguments, got {}",
                    display_name,
                    fun.args.len(),
                    args.len()
                ),
                tok,
            ));

            return if fun.with_slots {
                TcType::Poison
            } else {
                Self::store_known(map, call_id, fun.ret)
            };
        }

        let mut slot_to_type_bindings = Map::with_hasher_in(FxBuildHasher::default(), scratch);

        for (i, &provided_node) in args.iter().enumerate() {
            let Some(provided_type) = map
                .get(ast.value_id(provided_node))
                .filter(|ty| !ty.contains_unknown())
            else {
                continue;
            };

            let (expected_arg_name, expected_arg_type) = &fun.args[i];

            let span = ast
                .span(provided_node)
                .unwrap_or_else(|| Span::from_token(tok));

            if !fun.with_slots {
                if expected_arg_type != provided_type {
                    diagnostics.push(Self::arg_mismatch(
                        display_name,
                        expected_arg_name,
                        expected_arg_type,
                        provided_type,
                        span,
                    ));
                }
                continue;
            }

            if let Err(err) =
                expected_arg_type.bind_slots(provided_type, &mut slot_to_type_bindings)
            {
                diagnostics.push(Self::slot_bind_error(display_name, err, span));
                continue;
            }

            let expected_arg_type =
                expected_arg_type.apply_slot_binding(&slot_to_type_bindings, arena);
            if expected_arg_type != *provided_type {
                diagnostics.push(Self::arg_mismatch(
                    display_name,
                    expected_arg_name,
                    &expected_arg_type,
                    provided_type,
                    span,
                ));
            }
        }

        let ret = if fun.with_slots {
            fun.ret.apply_slot_binding(&slot_to_type_bindings, arena)
        } else {
            fun.ret
        };

        Self::store_known(map, call_id, ret)
    }

    fn node(&mut self, node_id: NodeId) -> TcType {
        self.node_expecting(node_id, None)
    }

    /// `expected` is the type the consumer of `node_id` wants, only `Ok`, `Err` and the branches
    /// of a `match` use it, every other node is typed bottom up and checked by its consumer.
    fn node_expecting(&mut self, node_id: NodeId, expected: Option<Type<'t>>) -> TcType {
        let node = self.ast.node(node_id);
        if let Some(known) = self.already_checked(node_id) {
            return known;
        }

        match node {
            Node::Array {
                id, members, src, ..
            } => {
                let Some(first_member) = members.first() else {
                    self.report(
                        Diagnostic::at_token(
                            "Can not infer the element type of an empty array",
                            src,
                        )
                        .with_primary_message("empty array"),
                    );
                    return TcType::Poison;
                };

                let Some(first) = self.node(*first_member).known() else {
                    for member in members.iter().skip(1) {
                        self.node(*member);
                    }
                    return TcType::Poison;
                };

                let mut poisoned = false;
                for member in members.iter().skip(1) {
                    let Some(ty) = self.node(*member).known() else {
                        poisoned = true;
                        continue;
                    };
                    if self.ty(ty).contains_unknown() || self.ty(first).contains_unknown() {
                        poisoned = true;
                        continue;
                    }
                    if self.ty(ty) != self.ty(first) {
                        let span = self
                            .ast
                            .span(*member)
                            .unwrap_or_else(|| Span::from_token(src));
                        let (first_type, ty) = (self.ty(first), self.ty(ty));
                        let err = Diagnostic::new(
                            format!(
                                "Array members must all have the same type, expected {first_type} but got {ty}"
                            ),
                            span,
                        )
                        .with_primary_message(format!("this member is of type {ty}"))
                        .with_note(format!(
                            "the array element type was inferred as {first_type} from the first member"
                        ));
                        self.report(err);
                        return TcType::Poison;
                    }
                }

                if poisoned {
                    return TcType::Poison;
                }

                let elem = *self.ty(first);
                self.set_known(*id, Type::Array(self.arena.alloc(elem)))
            }
            Node::Record { id, fields, .. } => {
                let mut typed_fields = Vec::with_capacity_in(fields.len(), self.scratch);

                for (key, value) in *fields {
                    let lex::Type::Ident = key.t else {
                        unreachable!()
                    };
                    let inner_name = key.text(self.ast.src);

                    let ty = match self.node(*value).known() {
                        Some(ty) => *self.ty(ty),
                        None => Type::Unknown,
                    };
                    typed_fields.push(Field {
                        name: inner_name,
                        ty,
                    });
                }

                self.set_known(*id, Type::Record(self.arena.alloc_slice(typed_fields)))
            }
            Node::Atom { id, raw } => {
                let t = purple_garden_frontend::type_from_atom_token_type(&raw.t);
                self.set_known(*id, t)
            }
            Node::Ident { id, name, binding } => {
                let lex::Token {
                    t: lex::Type::Ident,
                    ..
                } = name
                else {
                    unreachable!()
                };

                let Some(binding) = binding else {
                    let inner_name = name.text(self.ast.src);
                    self.report(Diagnostic::at_token(
                        format!("binding `{inner_name}` not found"),
                        name,
                    ));
                    return TcType::Poison;
                };
                // unset for a poisoned binding, its uses stay silent
                let Some(binding) = self.map.ref_of(*binding) else {
                    return TcType::Poison;
                };

                self.map.bind(*id, binding);
                TcType::Known(*id)
            }
            Node::Bin { id, op, lhs, rhs } => {
                let lhs = self.node(*lhs);
                let rhs = self.node(*rhs);
                let (Some(lhs), Some(rhs)) = (lhs.known(), rhs.known()) else {
                    return TcType::Poison;
                };
                match Self::fuse(op, self.ty(lhs), self.ty(rhs)) {
                    Ok(t) => self.set_known(*id, t),
                    Err(err) => {
                        self.report(err);
                        TcType::Poison
                    }
                }
            }
            Node::Unary { id, op, rhs } => {
                let Some(inner) = self.node(*rhs).known() else {
                    return TcType::Poison;
                };
                let t = match (&op.t, self.ty(inner)) {
                    (lex::Type::Plus | lex::Type::Minus, Type::Int) => Type::Int,
                    (lex::Type::Plus | lex::Type::Minus, Type::Double) => Type::Double,
                    (_, inner) => {
                        let err = Diagnostic::at_token(
                            format!(
                                "Unary {:?} requires Int or Double, got {}",
                                op.t.as_str(),
                                inner
                            ),
                            op,
                        );
                        self.report(err);
                        return TcType::Poison;
                    }
                };
                self.set_known(*id, t)
            }
            Node::Let { id, name, rhs, .. } => {
                if name.t == lex::Type::Underscore {
                    self.node(*rhs);
                    return self.alias(*id, self.void);
                }
                let lex::Token {
                    t: lex::Type::Ident,
                    ..
                } = name
                else {
                    unreachable!()
                };

                let binding = 'rhs: {
                    let Some(inner) = self.node(*rhs).known() else {
                        break 'rhs None;
                    };

                    if matches!(self.ty(inner), Type::Void) {
                        self.report(Diagnostic::at_token(
                            "RHS of let has to return a value, but it didnt",
                            name,
                        ));
                        break 'rhs None;
                    };

                    Some(
                        self.map
                            .ref_of(inner)
                            .expect("known ids always have a type"),
                    )
                };

                if let Some(binding) = binding {
                    self.map.bind(Node::bound_id(*id), binding);
                }
                // This was previously binding let to have the type of its rhs; thus enabling things
                // like f(let x = 3.1415) to be valid in the typechecker, even though lowering would
                // protest and not produce anything
                self.alias(*id, self.void)
            }
            Node::Fn {
                id,
                name,
                args,
                return_type,
                body,
                ..
            } => {
                let lex::Token {
                    t: lex::Type::Ident,
                    ..
                } = name
                else {
                    unreachable!()
                };
                let inner_name = name.text(self.ast.src);

                if self.functions.contains_key(inner_name) {
                    self.report(Diagnostic::at_token(
                        format!("`{inner_name}` is already defined"),
                        name,
                    ));
                    return TcType::Poison;
                }

                let mut typed_arguments = Vec::with_capacity_in(args.len(), self.scratch);
                for (i, (arg_name, arg_type)) in args.iter().enumerate() {
                    let lex::Token {
                        t: lex::Type::Ident,
                        ..
                    } = arg_name
                    else {
                        unreachable!()
                    };
                    let inner_name = arg_name.text(self.ast.src);

                    let t = purple_garden_frontend::type_from_type_expr(
                        self.ast, *arg_type, self.arena,
                    );
                    let binding = self.map.alloc(t);
                    self.map.bind(Node::arg_id(*id, i), binding);
                    typed_arguments.push((inner_name, t));
                }

                let ret: Type<'t> =
                    purple_garden_frontend::type_from_type_expr(self.ast, *return_type, self.arena);
                let f_type = FunctionType {
                    args: self.arena.alloc_slice(typed_arguments),
                    ret,
                    with_slots: false,
                };
                purple_garden_shared::trace!(
                    "[ir::typecheck::Typechecker::node][{}]: {}",
                    inner_name,
                    f_type
                );
                self.functions.insert(inner_name, f_type);

                let outer_ret = self.ret.replace(ret);
                let computed_ret = self.block_type(body, Some(ret)).known();
                self.ret = outer_ret;
                if let Some(computed_ret) = computed_ret
                    && self.ty(computed_ret) != &ret
                {
                    let err = Diagnostic::at_token(
                        format!(
                            "`{inner_name}` should return {ret}, but returns {}",
                            self.ty(computed_ret)
                        ),
                        self.ast.type_token(*return_type),
                    );
                    self.report(err);
                }

                self.set_known(*id, ret)
            }
            Node::Cast { id, lhs, rhs, src } => {
                let rhs = purple_garden_frontend::type_from_type_expr(self.ast, *rhs, self.arena);
                let Some(lhs) = self.node(*lhs).known() else {
                    return TcType::Poison;
                };
                match self.cast(src, lhs, rhs) {
                    Some(t) => self.set_known(*id, t),
                    None => TcType::Poison,
                }
            }
            Node::Field { id, target, name } => {
                let Some(target) = self.node(*target).known() else {
                    return TcType::Poison;
                };
                let lex::Type::Ident = name.t else {
                    unreachable!();
                };
                let idx_path_end = name.text(self.ast.src);

                let Type::Record(fields) = self.ty(target) else {
                    let err = Diagnostic::at_token(
                        format!("{} can not be indexed in this way", self.ty(target)),
                        name,
                    );
                    self.report(err);
                    return TcType::Poison;
                };

                // PERF: this record path lookup should mabye be a map
                let Some(field) = fields.iter().find(|field| field.name == idx_path_end) else {
                    let err = Diagnostic::at_token(
                        format!(
                            "{} does not have a field called {idx_path_end}",
                            self.ty(target)
                        ),
                        name,
                    );
                    self.report(err);
                    return TcType::Poison;
                };

                if field.ty == Type::Unknown {
                    self.set_known(*id, Type::Unknown);
                    return TcType::Poison;
                }

                let t = field.ty;
                self.set_known(*id, t)
            }
            Node::Index {
                id,
                src,
                target,
                index,
                ..
            } => {
                let target = self.node(*target).known();
                let index = self.node(*index).known();
                let (Some(target), Some(index)) = (target, index) else {
                    return TcType::Poison;
                };
                let &Type::Array(element) = self.ty(target) else {
                    let err = Diagnostic::at_token(
                        format!("{} can not be indexed, want an Array", self.ty(target)),
                        src,
                    );
                    self.report(err);
                    return TcType::Poison;
                };
                if *self.ty(index) != Type::Int {
                    let err = Diagnostic::at_token(
                        format!("An index must be Int, got {}", self.ty(index)),
                        src,
                    );
                    self.report(err);
                    return TcType::Poison;
                }
                self.set_known(*id, *element)
            }
            Node::Call {
                id, target, args, ..
            } => match self.ast.node(*target) {
                Node::Field { target, name, .. } => self.resolve_pkg_call(*id, *target, name, args),
                Node::Ident { name, .. } => self.resolve_call(*id, name, args),
                _ => unreachable!(),
            },
            Node::Match {
                id, cases, default, ..
            } => {
                // all branches MUST resolve to the same type :)
                let mut branch_types = Vec::with_capacity_in(cases.len(), self.scratch);
                branch_types.resize(cases.len(), None::<(&Token, usize)>);

                for (i, ((condition_token, condition), body)) in cases.iter().enumerate() {
                    if let Some(condition_type) = self.node(*condition).known()
                        && self.ty(condition_type) != &Type::Bool
                    {
                        let err = Diagnostic::at_token(
                            format!(
                                "Match conditions must be Bool, got {} instead",
                                self.ty(condition_type)
                            ),
                            condition_token,
                        );
                        self.report(err);
                    }

                    if let Some(branch_return_type) = self.block_type(body, expected).known() {
                        branch_types[i] = Some((condition_token, branch_return_type));
                    }
                }

                // we simply use the default branches type as the canonical type of the match, its
                // the easiest way to deal with this
                let Some(first_type) = self.block_type(default.1, expected).known() else {
                    return TcType::Poison;
                };

                for cur in &branch_types {
                    let Some((tok, ty)) = cur else { continue };

                    if self.ty(*ty) != self.ty(first_type) {
                        let err = Diagnostic::at_token(
                            format!(
                                "Match cases must resolve to the same type, but got {} and {}",
                                self.ty(first_type),
                                self.ty(*ty)
                            ),
                            tok,
                        );
                        self.report(err);
                    }
                }

                self.alias(*id, first_type)
            }
            Node::Import { id, pkgs, src } => {
                if pkgs.is_empty() {
                    self.report(Diagnostic::at_token(
                        "Import without any paths to import is considered invalid",
                        src,
                    ));
                    return self.alias(*id, self.void);
                }

                for pkg_tok in *pkgs {
                    let lex::Type::S = pkg_tok.t else {
                        unreachable!();
                    };
                    let pkg_name = pkg_tok.text(self.ast.src);

                    if self.packages.contains_key(pkg_name) {
                        continue;
                    }

                    let Some(pkg) = self.resolve_pkg(pkg_name) else {
                        self.report(Diagnostic::at_token(
                            format!("Wasnt able to find a package named `{pkg_name}`"),
                            pkg_tok,
                        ));
                        continue;
                    };

                    purple_garden_shared::trace!(
                        "[ir::typecheck::Typechecker::node] resolved pkg `{}`",
                        pkg.name
                    );

                    self.register_pkg(pkg);
                }

                self.alias(*id, self.void)
            }
            Node::Extern { id, .. } => {
                self.register_extern(node_id);
                self.alias(*id, self.void)
            }
            Node::Ok { id, src, value, .. } | Node::Err { id, src, value, .. } => {
                self.variant(*id, src, *value, expected)
            }
            Node::Try { id, src, rhs } => {
                let Some(rhs) = self.node(*rhs).known() else {
                    return TcType::Poison;
                };
                let &Type::Result(ok, err) = self.ty(rhs) else {
                    let err = Diagnostic::at_token(
                        format!("`try` requires a Result, got {}", self.ty(rhs)),
                        src,
                    );
                    self.report(err);
                    return TcType::Poison;
                };
                match self.ret {
                    // the Err box keeps its payload, a Void error never reads it
                    Some(Type::Result(_, ret_err)) if ret_err == err || *ret_err == Type::Void => {}
                    Some(ret @ Type::Result(..)) => {
                        self.report(Self::try_err_mismatch(src, err, &ret))
                    }
                    Some(ret) => self.report(Diagnostic::at_token(
                        format!(
                            "`try` can only return from a function returning a Result, not {ret}"
                        ),
                        src,
                    )),
                    None => self.report(Diagnostic::at_token(
                        "`try` can only be used inside a function",
                        src,
                    )),
                }
                self.set_known(*id, *ok)
            }
        }
    }

    /// `Ok(value)` or `Err(value)`, the other side of the Result comes from `expected`, without an
    /// expected Result it is Void
    fn variant(
        &mut self,
        id: usize,
        src: &lex::Token,
        value: Option<NodeId>,
        expected: Option<Type<'t>>,
    ) -> TcType {
        let is_ok = src.t == lex::Type::Ok;
        let expected = match expected {
            Some(Type::Result(ok, err)) => Some((ok, err)),
            _ => None,
        };
        let want = expected.map(|(ok, err)| if is_ok { *ok } else { *err });

        let payload = match value {
            Some(value) => match self.node_expecting(value, want).known() {
                Some(ty) => *self.ty(ty),
                None => return TcType::Poison,
            },
            None => Type::Void,
        };

        let Some((ok, err)) = expected else {
            let payload = self.arena.alloc(payload);
            let other = self.arena.alloc(Type::Void);
            let ty = if is_ok {
                Type::Result(payload, other)
            } else {
                Type::Result(other, payload)
            };
            return self.set_known(id, ty);
        };

        let want = if is_ok { ok } else { err };
        if *want != payload && !payload.contains_unknown() {
            let at = value
                .and_then(|value| self.ast.span(value))
                .unwrap_or_else(|| Span::from_token(src));
            let err = Self::variant_mismatch(src, &Type::Result(ok, err), want, &payload, at);
            self.report(err);
        }
        self.set_known(id, Type::Result(ok, err))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use purple_garden_allocators::bump::BumpAlloc;
    use purple_garden_frontend::{lex::Lexer, parser::Parser};

    type Output<'t> = TypecheckOutput<'t, &'t BumpAlloc>;

    fn checker<'a, 't>(ast: &'a Ast<'t, 'a>) -> Typechecker<'a, 't, BumpAlloc, BumpAlloc> {
        let arena = Box::leak(Box::new(BumpAlloc::new()));
        Typechecker::new(ast, arena, Box::leak(Box::new(BumpAlloc::new())))
    }

    fn leak(ty: Type<'static>) -> &'static Type<'static> {
        Box::leak(Box::new(ty))
    }

    fn record(fields: Vec<(&'static str, Type<'static>)>) -> Type<'static> {
        Type::Record(
            fields
                .into_iter()
                .map(|(name, ty)| Field { name, ty })
                .collect::<Vec<_>>()
                .leak(),
        )
    }

    fn parse(source: &[u8]) -> Ast<'_, '_> {
        let arena = Box::leak(Box::new(BumpAlloc::new()));
        Parser::new(Lexer::new(source), arena, &BumpAlloc::new())
            .parse()
            .unwrap()
    }

    fn type_of<'t>(ast: &Ast<'t, '_>, out: &Output<'t>, node: NodeId) -> Option<Type<'t>> {
        out.types.get(ast.value_id(node)).cloned()
    }

    #[test]
    fn output_outlives_the_ast_it_was_checked_against() {
        fn check(source: &[u8]) -> Output<'_> {
            let ast = parse(source);
            checker(&ast).check()
        }

        let out = check(br#"fn wrap(value:Int) Record<value: Int> { { value: value } }"#);
        let wrap = out.functions.get("wrap").expect("fn is registered");

        assert_eq!(wrap.args, [("value", Type::Int)]);
        assert_eq!(wrap.ret, record(vec![("value", Type::Int)]));
    }

    #[test]
    fn record_field_access_resolves_field_type() {
        let ast = parse(br#"{ name: "teo" age: 23 }.name"#);
        let out = checker(&ast).check();

        assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
        assert_eq!(type_of(&ast, &out, ast.roots[0]), Some(Type::Str));
    }

    #[test]
    fn nested_record_field_access_resolves_inner_field_type() {
        let ast = parse(br#"{ name: "teo" job: { title: "dev" since: 2024 } }.job.since"#);
        let out = checker(&ast).check();

        assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
        assert_eq!(type_of(&ast, &out, ast.roots[0]), Some(Type::Int));
    }

    #[test]
    fn unknown_record_field_reports_error() {
        let ast = parse(br#"{ name: "teo" age: 23 }.missing"#);
        let out = checker(&ast).check();

        assert_eq!(out.diagnostics.len(), 1);
        assert_eq!(
            out.diagnostics[0].message,
            "Record<name: Str age: Int> does not have a field called missing"
        );
    }

    #[test]
    fn field_call_with_non_package_target_reports_error() {
        let ast = parse(br#"{ job: { run: "nope" } }.job.run()"#);
        let out = checker(&ast).check();

        assert_eq!(out.diagnostics.len(), 1);
        assert_eq!(
            out.diagnostics[0].message,
            "only package functions can be called through field syntax"
        );
    }

    #[test]
    fn homogeneous_array_resolves_element_type() {
        let ast = parse(b"[1 2 3]");
        let out = checker(&ast).check();

        assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
        assert_eq!(
            type_of(&ast, &out, ast.roots[0]),
            Some(Type::Array(leak(Type::Int)))
        );
    }

    #[test]
    fn mixed_array_members_report_error_at_offending_member() {
        let ast = parse(br#"[1 "two" 3]"#);
        let out = checker(&ast).check();

        assert_eq!(out.diagnostics.len(), 1);
        assert_eq!(
            out.diagnostics[0].message,
            "Array members must all have the same type, expected Int but got Str"
        );
        assert_eq!(out.diagnostics[0].primary.span, Span::new(3, 5));
        assert_eq!(
            out.diagnostics[0].primary.message.as_deref(),
            Some("this member is of type Str")
        );
        assert_eq!(
            out.diagnostics[0].notes,
            ["the array element type was inferred as Int from the first member"]
        );
    }

    #[test]
    fn empty_array_reports_inference_error() {
        let ast = parse(b"[]");
        let out = checker(&ast).check();

        assert_eq!(out.diagnostics.len(), 1);
        assert_eq!(
            out.diagnostics[0].message,
            "Can not infer the element type of an empty array"
        );
        assert_eq!(out.diagnostics[0].primary.span, Span::new(0, 1));
        assert_eq!(
            out.diagnostics[0].primary.message.as_deref(),
            Some("empty array")
        );
        assert_eq!(type_of(&ast, &out, ast.roots[0]), None);
    }

    #[test]
    fn array_typecheck_does_not_report_first_member_errors_twice() {
        let ast = parse(br#"[{ jobs: ["opfer"] } { jobs: [opfer] }]"#);
        let out = checker(&ast).check();

        assert_eq!(out.diagnostics.len(), 1);
        assert_eq!(out.diagnostics[0].message, "binding `opfer` not found");
    }

    #[test]
    fn binary_int_arithmetic_produces_int() {
        let ast = parse(b"1 + 2");
        let out = checker(&ast).check();
        assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
        assert_eq!(type_of(&ast, &out, ast.roots[0]), Some(Type::Int));
    }

    #[test]
    fn binary_comparison_produces_bool() {
        let ast = parse(b"1 < 2");
        let out = checker(&ast).check();
        assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
        assert_eq!(type_of(&ast, &out, ast.roots[0]), Some(Type::Bool));
    }

    #[test]
    fn binary_mismatched_operands_report_error() {
        let ast = parse(br#"1 + "s""#);
        let out = checker(&ast).check();
        assert_eq!(out.diagnostics.len(), 1);
        assert_eq!(
            out.diagnostics[0].message,
            "Incompatible types Int and Str for \"+\""
        );
    }

    #[test]
    fn fn_return_type_mismatch_reports_error() {
        let ast = parse(b"fn one() Str { 1 }");
        let out = checker(&ast).check();
        assert_eq!(out.diagnostics.len(), 1);
        assert_eq!(
            out.diagnostics[0].message,
            "`one` should return Str, but returns Int"
        );
    }

    #[test]
    fn fn_redeclaration_reports_error() {
        let ast = parse(b"fn dup() Int { 1 } fn dup() Int { 2 }");
        let out = checker(&ast).check();
        assert_eq!(out.diagnostics.len(), 1);
        assert_eq!(out.diagnostics[0].message, "`dup` is already defined");
    }

    #[test]
    fn match_non_bool_condition_reports_error() {
        let ast = parse(b"match { 1 { 2 } _ { 3 } }");
        let out = checker(&ast).check();
        assert_eq!(out.diagnostics.len(), 1);
        assert_eq!(
            out.diagnostics[0].message,
            "Match conditions must be Bool, got Int instead"
        );
    }

    #[test]
    fn match_branches_type_mismatch_reports_error() {
        let ast = parse(br#"match { 1 == 1 { "yes" } _ { 0 } }"#);
        let out = checker(&ast).check();
        assert_eq!(out.diagnostics.len(), 1);
        assert_eq!(
            out.diagnostics[0].message,
            "Match cases must resolve to the same type, but got Int and Str"
        );
    }

    #[test]
    fn cast_illegal_reports_error() {
        let ast = parse(br#""foo" as Int"#);
        let out = checker(&ast).check();
        assert_eq!(out.diagnostics.len(), 1);
        assert_eq!(out.diagnostics[0].message, "Can not cast Str to Int");
    }

    #[test]
    fn call_wrong_arity_reports_error() {
        let ast = parse(b"fn add(a:Int b:Int) Int { a + b } add(1)");
        let out = checker(&ast).check();
        assert_eq!(out.diagnostics.len(), 1);
        assert_eq!(
            out.diagnostics[0].message,
            "`add` requires 2 arguments, got 1"
        );
    }

    #[test]
    fn call_wrong_arg_type_reports_error() {
        let ast = parse(br#"fn add(a:Int b:Int) Int { a + b } add(1 "s")"#);
        let out = checker(&ast).check();
        assert_eq!(out.diagnostics.len(), 1);
        assert_eq!(
            out.diagnostics[0].message,
            "`add` expected b:Int, got b:Str instead"
        );
    }

    unsafe extern "C" fn never_called(_: *mut std::ffi::c_void) {
        unreachable!("only typechecked")
    }

    /// Test-only generic package from NRFC/generics.md: `t.id(x: T) T`.
    static T: Pkg = Pkg {
        name: "t",
        doc: "t",
        pkgs: &[],
        fns: &[purple_garden_runtime::embed::Fn {
            name: "id",
            doc: "lx.x",
            ptr: never_called,
            pure: false,
            eval: None,
            with_slots: true,
            intrinsic: None,
            native: None,
            arg_names: &["x"],
            args: &[Type::Slot("T")],
            ret: Type::Slot("T"),
            specialises: None,
        }],
    };

    fn check<'s>(source: &'s [u8]) -> (Ast<'s, 's>, Output<'s>) {
        let ast = parse(source);
        let out = checker(&ast).with_libs(vec![&T]).check();
        (ast, out)
    }

    fn root_type<'t>(ast: &Ast<'t, '_>, out: &Output<'t>, root: usize) -> Option<Type<'t>> {
        type_of(ast, out, ast.roots[root])
    }

    fn messages<'o>(out: &'o Output<'_>) -> Vec<&'o str> {
        out.diagnostics.iter().map(|d| d.message.as_str()).collect()
    }

    #[test]
    fn declarations_are_typed_void_or_their_return_type() {
        let (ast, out) =
            check(b"import \"math\"\nfn f(a:Int) Int { a }\nextern \"ffi\" { fn g(a:Int) Bool }");
        assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
        assert_eq!(root_type(&ast, &out, 0), Some(Type::Void));
        assert_eq!(root_type(&ast, &out, 1), Some(Type::Int));
        assert_eq!(root_type(&ast, &out, 2), Some(Type::Void));
    }

    #[test]
    fn type_map_covers_every_value_id_and_ends_with_the_void_slot() {
        let (ast, out) = check(b"let x = { a: [1 2] b: -1 }\nx.a\nfn f() Int { 1 }\nf()");
        assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
        assert_eq!(out.types.slots(), ast.values + 1);
        assert_eq!(out.types.get(ast.values), Some(&Type::Void));
        for root in 0..ast.roots.len() {
            assert!(
                root_type(&ast, &out, root).is_some(),
                "root {root} is typed"
            );
        }
    }

    #[test]
    fn let_types_the_binding_and_later_reads() {
        let (ast, out) = check(b"let x = 1.5\nx");
        assert!(out.diagnostics.is_empty());
        assert_eq!(root_type(&ast, &out, 0), Some(Type::Void));
        assert_eq!(root_type(&ast, &out, 1), Some(Type::Double));
    }

    #[test]
    fn unknown_binding_reports_error_and_poisons() {
        let (ast, out) = check(b"y");
        assert_eq!(messages(&out), vec!["binding `y` not found"]);
        assert_eq!(root_type(&ast, &out, 0), None);
    }

    #[test]
    fn unary_minus_types_int_and_double() {
        let (ast, out) = check(b"-1\n-1.5");
        assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
        assert_eq!(root_type(&ast, &out, 0), Some(Type::Int));
        assert_eq!(root_type(&ast, &out, 1), Some(Type::Double));
    }

    #[test]
    fn unary_on_str_reports_error() {
        let (ast, out) = check(br#"-"s""#);
        assert_eq!(
            messages(&out),
            vec![r#"Unary "-" requires Int or Double, got Str"#]
        );
        assert_eq!(root_type(&ast, &out, 0), None);
    }

    #[test]
    fn cast_int_to_double_types_double() {
        let (ast, out) = check(b"1 as Double");
        assert!(out.diagnostics.is_empty());
        assert_eq!(root_type(&ast, &out, 0), Some(Type::Double));
    }

    #[test]
    fn redundant_cast_reports_but_keeps_the_type() {
        let (ast, out) = check(b"1 as Int");
        assert_eq!(out.diagnostics.len(), 1);
        assert_eq!(root_type(&ast, &out, 0), Some(Type::Int));
    }

    #[test]
    fn match_takes_the_default_branch_type() {
        let (ast, out) = check(b"match { 1 == 1 { 2 } _ { 3 } }");
        assert!(out.diagnostics.is_empty());
        assert_eq!(root_type(&ast, &out, 0), Some(Type::Int));
    }

    #[test]
    fn default_only_match_takes_the_default_branch_type() {
        let (ast, out) = check(b"let x = match { _ { 3 } }\nx + 1");
        assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
        assert_eq!(root_type(&ast, &out, 0), Some(Type::Void));
        assert_eq!(root_type(&ast, &out, 1), Some(Type::Int));
    }

    #[test]
    fn fn_parameters_are_scoped_to_the_body() {
        let (ast, out) = check(b"fn f(a:Int) Int { a }\na");
        assert_eq!(messages(&out), vec!["binding `a` not found"]);
        assert_eq!(root_type(&ast, &out, 0), Some(Type::Int));
    }

    #[test]
    fn fn_body_let_chain_typechecks_against_declared_return() {
        let (ast, out) = check(b"fn f(n:Int) Int { let a = n + 1\nlet b = a * 2\nb }\nf(1)");
        assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
        assert_eq!(root_type(&ast, &out, 1), Some(Type::Int));
    }

    #[test]
    fn fn_body_returning_void_reports_mismatch() {
        let (_, out) = check(b"fn f() Int { }");
        assert_eq!(
            messages(&out),
            vec!["`f` should return Int, but returns Void"]
        );
    }

    #[test]
    fn let_is_void_while_its_binding_keeps_the_rhs_type() {
        let (ast, out) = check(b"let x = 5\nx");
        assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
        assert_eq!(root_type(&ast, &out, 0), Some(Type::Void));
        assert_eq!(root_type(&ast, &out, 1), Some(Type::Int));
    }

    #[test]
    fn fn_body_ending_in_let_returns_void() {
        let (_, out) = check(b"fn f() Int { let x = 5 }");
        assert_eq!(
            messages(&out),
            vec!["`f` should return Int, but returns Void"]
        );
    }

    #[test]
    fn let_as_call_argument_is_void() {
        let (_, out) = check(b"fn g(x:Int) Int { x }\ng(let c = 2)");
        assert_eq!(
            messages(&out),
            vec!["`g` expected x:Int, got x:Void instead"]
        );
    }

    #[test]
    fn let_as_match_case_body_is_void() {
        let (_, out) = check(b"match { true { let w = 1 } _ { 2 } }");
        assert_eq!(
            messages(&out),
            vec!["Match cases must resolve to the same type, but got Int and Void"]
        );
    }

    #[test]
    fn let_rhs_must_be_a_value() {
        let (_, out) = check(b"let a = let b = 4");
        assert_eq!(
            messages(&out),
            vec!["RHS of let has to return a value, but it didnt"]
        );
    }

    #[test]
    fn summary_shows_let_bindings_with_their_rhs_type() {
        let (ast, out) = check(b"let x = 5");
        assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
        assert_eq!(out.render_summary(&ast), "x: Int\n");
    }

    #[test]
    fn array_with_poisoned_first_member_reports_once() {
        let (ast, out) = check(b"[nope 1]");
        assert_eq!(messages(&out), vec!["binding `nope` not found"]);
        assert_eq!(root_type(&ast, &out, 0), None);
    }

    #[test]
    fn array_with_poisoned_later_member_reports_once() {
        let (ast, out) = check(b"[1 nope]");
        assert_eq!(messages(&out), vec!["binding `nope` not found"]);
        assert_eq!(root_type(&ast, &out, 0), None);
    }

    #[test]
    fn record_with_poisoned_field_reports_once() {
        let (ast, out) = check(b"{ a: nope b: 1 }");
        assert_eq!(messages(&out), vec!["binding `nope` not found"]);
        assert_eq!(
            root_type(&ast, &out, 0).map(|ty| ty.to_string()).as_deref(),
            Some("Record<a: unknown b: Int>")
        );
    }

    #[test]
    fn field_access_on_non_record_reports_error() {
        let (ast, out) = check(b"1.x");
        assert_eq!(messages(&out), vec!["Int can not be indexed in this way"]);
        assert_eq!(root_type(&ast, &out, 0), None);
    }

    #[test]
    fn package_call_resolves_overload_return_type() {
        let (ast, out) = check(b"import \"math\"\nmath.abs(1)\nmath.abs(1.5)");
        assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
        assert_eq!(root_type(&ast, &out, 1), Some(Type::Int));
        assert_eq!(root_type(&ast, &out, 2), Some(Type::Double));
    }

    #[test]
    fn package_call_overload_miss_reports_error() {
        let (ast, out) = check(b"import \"math\"\nmath.abs(\"s\")");
        assert_eq!(out.diagnostics.len(), 1);
        assert!(
            out.diagnostics[0]
                .message
                .starts_with("no specialisation of `math.abs` accepts (Str)"),
            "{}",
            out.diagnostics[0].message
        );
        assert_eq!(root_type(&ast, &out, 1), None);
    }

    #[test]
    fn undefined_package_function_reports_error() {
        let (_, out) = check(b"import \"math\"\nmath.nope(1)");
        assert_eq!(
            messages(&out),
            vec!["Call to undefined function `math.nope`"]
        );
    }

    #[test]
    fn calling_an_unimported_package_reports_error() {
        let (_, out) = check(b"math.abs(1)");
        assert_eq!(messages(&out), vec!["Can't find package `math`"]);
    }

    #[test]
    fn import_of_unknown_package_reports_error() {
        let (_, out) = check(b"import \"nope\"");
        assert_eq!(
            messages(&out),
            vec!["Wasnt able to find a package named `nope`"]
        );
    }

    #[test]
    fn undefined_function_still_types_its_arguments() {
        let (_, out) = check(b"nope(x)");
        assert_eq!(
            messages(&out),
            vec!["binding `x` not found", "Call to undefined function `nope`"]
        );
    }

    #[test]
    fn poisoned_call_argument_is_not_diagnosed_twice() {
        let (_, out) = check(b"import \"math\"\nmath.abs(x)");
        assert_eq!(messages(&out), vec!["binding `x` not found"]);

        let (_, out) = check(b"fn f(a:Int) Int { a }\nf(x)");
        assert_eq!(messages(&out), vec!["binding `x` not found"]);
    }

    #[test]
    fn call_arg_mismatch_points_at_the_argument() {
        let (_, out) = check(b"fn f(a:Int) Int { a }\nf(\"s\")");
        assert_eq!(
            messages(&out),
            vec!["`f` expected a:Int, got a:Str instead"]
        );
        assert_eq!(out.diagnostics[0].primary.span, Span::new(24, 3));
        assert_eq!(
            out.diagnostics[0].primary.message.as_deref(),
            Some("this argument is of type Str")
        );
    }

    #[test]
    fn generic_call_substitutes_the_return_type() {
        let (ast, out) = check(
            b"import \"t\"\nt.id(1)\nt.id(t.id(\"s\"))\nt.id([1 2])\nt.id({ n: 9 m: \"s\" })",
        );
        assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
        assert_eq!(root_type(&ast, &out, 1), Some(Type::Int));
        assert_eq!(root_type(&ast, &out, 2), Some(Type::Str));
        assert_eq!(root_type(&ast, &out, 3), Some(Type::Array(leak(Type::Int))));
        assert_eq!(
            root_type(&ast, &out, 4).map(|t| t.to_string()),
            Some("Record<n: Int m: Str>".to_string())
        );
    }

    #[test]
    fn generic_result_flows_into_concrete_parameters() {
        let (_, out) =
            check(b"import \"t\"\nfn f(a: Array<Int>) Int { 1 }\nf(t.id([1 2]))\nf(t.id([\"s\"]))");
        assert_eq!(
            messages(&out),
            vec!["`f` expected a:Array<Int>, got a:Array<Str> instead"]
        );
    }

    #[test]
    fn record_arguments_compare_structurally() {
        let (ast, out) = check(b"fn first(r: Record<a: Int b: Str>) Int { r.a }\nfirst({ a: 1 b: \"s\" })\nfirst({ a: 1 b: 2 })");
        assert_eq!(
            messages(&out),
            vec!["`first` expected r:Record<a: Int b: Str>, got r:Record<a: Int b: Int> instead"]
        );
        assert_eq!(root_type(&ast, &out, 1), Some(Type::Int));
    }

    fn result(ok: Type<'static>, err: Type<'static>) -> Type<'static> {
        Type::Result(leak(ok), leak(err))
    }

    #[test]
    fn ok_and_err_without_an_expected_result_default_the_other_side_to_void() {
        for (src, want) in [
            (&b"Ok(10)"[..], result(Type::Int, Type::Void)),
            (b"Err(10)", result(Type::Void, Type::Int)),
            (b"Ok()", result(Type::Void, Type::Void)),
            (b"Err()", result(Type::Void, Type::Void)),
        ] {
            let (ast, out) = check(src);
            assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
            assert_eq!(root_type(&ast, &out, 0), Some(want));
        }
    }

    #[test]
    fn ok_and_err_take_the_other_side_from_the_return_type() {
        let (_, out) = check(
            b"fn f(x: Str) Result<Str Str> { match { x == \"\" { Err(\"empty\") } _ { Ok(x) } } }\nfn g() Result<Int> { Err() }",
        );
        assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
    }

    #[test]
    fn err_payload_must_match_a_void_error() {
        let (_, out) = check(
            b"fn f(x: Str) Result<Str> { match { x == \"\" { Err(\"empty\") } _ { Ok(x) } } }",
        );
        assert_eq!(
            messages(&out),
            vec!["`Err` of Result<Str> expected Void, got Str instead"]
        );
        assert_eq!(
            out.diagnostics[0].notes,
            ["Result<Str> is Result<Str Void>"]
        );
    }

    #[test]
    fn ok_payload_must_match_the_expected_result() {
        let (_, out) = check(b"fn f() Result<Int Str> { Ok(\"s\") }");
        assert_eq!(
            messages(&out),
            vec!["`Ok` of Result<Int Str> expected Int, got Str instead"]
        );
    }

    #[test]
    fn nested_variants_take_the_inner_expected_result() {
        let (_, out) = check(b"fn f() Result<Result<Int> Str> { Ok(Err()) }");
        assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
    }

    #[test]
    fn call_arguments_pass_their_parameter_type_to_variants() {
        let (_, out) =
            check(b"fn f(r: Result<Int Str>) Int { 1 }\nf(Err(\"x\"))\nf(Ok(1))\nf(Ok(\"s\"))");
        assert_eq!(
            messages(&out),
            vec!["`Ok` of Result<Int Str> expected Int, got Str instead"]
        );
    }

    #[test]
    fn generic_result_parameters_bind_a_void_error() {
        let (ast, out) = check(b"import \"result\"\nresult.unwrap_or(Ok(1) 0)");
        assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
        assert_eq!(root_type(&ast, &out, 1), Some(Type::Int));
    }

    #[test]
    fn try_unwraps_the_ok_type() {
        let (_, out) = check(
            b"import \"str\"\nfn f(s: Str) Result<Int> { let b = try str.get(s 0)\nOk(b + 1) }",
        );
        assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
    }

    #[test]
    fn try_requires_the_same_error_type() {
        let (_, out) =
            check(b"import \"str\"\nfn f(s: Str) Result<Int Str> { Ok(try str.get(s 0)) }");
        assert_eq!(
            messages(&out),
            vec!["`try` returns an error of type Void, but the function returns Result<Int Str>"]
        );
    }

    #[test]
    fn try_drops_the_error_for_a_void_error_function() {
        let (_, out) =
            check(b"fn g() Result<Int Str> { Err(\"no\") }\nfn f() Result<Int> { Ok(try g()) }");
        assert!(messages(&out).is_empty(), "{:?}", messages(&out));
    }

    #[test]
    fn unused_results_report_error() {
        let (_, out) = check(
            b"import \"str\"\nfn f() Int { str.get(\"s\" 0)\n1 }\nOk(1)\nmatch { true { Ok(1) } _ { Ok(2) } }\n2",
        );
        assert_eq!(
            messages(&out),
            vec![
                "Unused Result<Int>",
                "Unused Result<Int>",
                "Unused Result<Int>"
            ]
        );
    }

    #[test]
    fn results_used_as_values_or_dropped_with_underscore_are_fine() {
        let (_, out) = check(
            b"import \"str\"\nfn f(s:Str) Result<Int> { let _ = str.get(s 0)\nlet _ = try str.get(s 1)\nstr.get(s 2) }\nf(\"s\")",
        );
        assert!(messages(&out).is_empty(), "{:?}", messages(&out));
    }

    #[test]
    fn underscore_drops_void() {
        let (_, out) = check(b"fn f() {}\nlet _ = f()\n1");
        assert!(messages(&out).is_empty(), "{:?}", messages(&out));
    }

    #[test]
    fn try_outside_a_result_function_reports_error() {
        let (_, out) = check(
            b"import \"str\"\ntry str.get(\"s\" 0)\nfn f() Int { try str.get(\"s\" 0) }\nfn g() Result<Int> { try 1 }",
        );
        assert_eq!(
            messages(&out),
            vec![
                "`try` can only be used inside a function",
                "`try` can only return from a function returning a Result, not Int",
                "`try` requires a Result, got Int",
            ]
        );
    }
}
