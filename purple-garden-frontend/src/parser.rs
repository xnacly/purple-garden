// Diagnostics are returned by value throughout parsing to preserve its
// allocation-free error path; boxing them would make the internal API noisier.
#![allow(clippy::result_large_err)]

use std::alloc::Allocator;

use purple_garden_allocators::bump::Arena;

use crate::{
    ast::{Ast, ExternFn, Node, NodeId, TypeExpr, TypeExprId},
    diagnostic::Diagnostic,
    lex::{Lexer, Token, Type},
};

/// Parsing the token stream one token at a time into the abstract syntax tree, see
/// [ast.rs](./ast.rs) for documentation regarding each node and the way those should be parsed.
///
/// The [`Ast`] ends up in `arena`, everything built along the way lives in
/// `scratch`. Lists under construction nest like calls, a nested list is
/// moved into the arena and dropped before its parent grows again, so the
/// list being built is always the top of `scratch` and grows in place there.
pub struct Parser<'src, 'ast, 's, A: Arena, S: Allocator> {
    lex: Lexer<'src>,
    arena: &'ast A,
    scratch: &'s S,
    id: usize,
    cur: Token<'src>,
    roots: Vec<NodeId, &'s S>,
    /// Built in place in the arena, so [`Parser::finish`] hands it over without a copy.
    nodes: Vec<Node<'src, 'ast>, &'ast A>,
    types: Vec<TypeExpr<'src, 'ast>, &'s S>,
    diagnostics: Vec<Diagnostic>,
    pending_docs: Vec<Token<'src>, &'s S>,
    /// Locals bound so far, (name, value id), innermost last. Not in `scratch`, it grows
    /// while lists are built there.
    locals: Vec<(&'src str, usize)>,
    /// Where the current function's locals start, a function sees none of the outer ones
    fn_base: usize,
}

#[derive(Debug)]
pub struct ParseOutput<'src, 'ast> {
    pub ast: Option<Ast<'src, 'ast>>,
    pub diagnostics: Vec<Diagnostic>,
}

impl<'src, 'ast, 's, A: Arena, S: Allocator> Parser<'src, 'ast, 's, A, S> {
    #[must_use]
    pub fn new(mut lex: Lexer<'src>, arena: &'ast A, scratch: &'s S) -> Self {
        let cur = lex.one();
        let diagnostics = std::mem::take(&mut lex.diagnostics);
        // The examples have at most one node per 4 source bytes. Reserving more only costs
        // address space, an arena chunk this large is mapped on its own and pages nobody writes
        // never become resident.
        let nodes = Vec::with_capacity_in(lex.input.len() / 4, arena);
        Self {
            cur,
            lex,
            arena,
            scratch,
            id: 0,
            roots: Vec::new_in(scratch),
            nodes,
            types: Vec::new_in(scratch),
            diagnostics,
            pending_docs: Vec::new_in(scratch),
            locals: Vec::new(),
            fn_base: 0,
        }
    }

    fn bind(&mut self, name: &Token<'src>, id: usize) {
        self.locals.push((name.text(self.lex.input), id));
    }

    fn resolve(&self, name: &Token<'src>) -> Option<usize> {
        let name = name.text(self.lex.input);
        self.locals[self.fn_base..]
            .iter()
            .rev()
            .find(|&&(local, _)| local == name)
            .map(|&(_, id)| id)
    }

    fn list<T>(&self) -> Vec<T, &'s S> {
        Vec::new_in(self.scratch)
    }

    fn next_id(&mut self) -> usize {
        let id = self.id;
        self.id += 1;
        id
    }

    fn cur(&self) -> &Token<'src> {
        &self.cur
    }

    fn at_end(&self) -> bool {
        self.cur.t == Type::Eof
    }

    fn expect(&mut self, ty: Type) -> Result<(), Diagnostic> {
        if self.cur.t == ty {
            self.advance()?;
        } else {
            return Err(Diagnostic::at_token(
                format!(
                    "Expected `{:?}`, got {}({})",
                    ty,
                    self.cur.as_str(self.lex.input),
                    self.cur.debug(self.lex.input)
                ),
                &self.cur,
            ));
        }

        Ok(())
    }

    fn expect_ident(&mut self) -> Result<Token<'src>, Diagnostic> {
        if let Type::Ident = self.cur.t {
            let matched = self.cur;
            self.advance()?;
            Ok(matched)
        } else {
            Err(Diagnostic::at_token(
                format!(
                    "Expected an identifier, got {}",
                    self.cur.debug(self.lex.input)
                ),
                &self.cur,
            ))
        }
    }

    fn advance(&mut self) -> Result<(), Diagnostic> {
        self.cur = self.lex.one();
        if !self.lex.diagnostics.is_empty() {
            self.diagnostics.append(&mut self.lex.diagnostics);
        }
        Ok(())
    }

    fn push_node(&mut self, node: Node<'src, 'ast>) -> NodeId {
        let id = NodeId(self.nodes.len());
        self.nodes.push(node);
        id
    }

    fn push_type(&mut self, ty: TypeExpr<'src, 'ast>) -> TypeExprId {
        let id = TypeExprId(self.types.len());
        self.types.push(ty);
        id
    }

    fn finish(self) -> Ast<'src, 'ast> {
        Ast {
            roots: self.arena.alloc_slice(self.roots),
            nodes: self.nodes.leak(),
            types: self.arena.alloc_slice(self.types),
            values: self.id,
            src: self.lex.input,
        }
    }

    /// program = prefix*
    pub fn parse(mut self) -> Result<Ast<'src, 'ast>, Diagnostic> {
        self.parse_roots()?;
        if !self.diagnostics.is_empty() {
            return Err(self.diagnostics.swap_remove(0));
        }
        Ok(self.finish())
    }

    fn parse_roots(&mut self) -> Result<(), Diagnostic> {
        while !self.at_end() {
            let node = self.parse_prefix()?;
            self.roots.push(node);
        }
        Ok(())
    }

    fn parse_roots_collect(&mut self) {
        while !self.at_end() {
            let locals = self.locals.len();
            match self.parse_prefix() {
                Ok(node) => self.roots.push(node),
                Err(diagnostic) => {
                    // the root may have failed inside a function or arm
                    self.locals.truncate(locals);
                    self.fn_base = 0;
                    self.diagnostics.push(diagnostic);
                    self.synchronize_root();
                }
            }
        }
    }

    fn is_root_boundary(ty: Type) -> bool {
        matches!(
            ty,
            Type::Let
                | Type::Fn
                | Type::Import
                | Type::Extern
                | Type::Match
                | Type::CurlyRight
                | Type::Eof
        )
    }

    fn synchronize_root(&mut self) {
        self.pending_docs.clear();
        while !Self::is_root_boundary(self.cur.t) {
            self.advance().expect("lexing is infallible");
        }
        if self.cur.t == Type::CurlyRight {
            self.advance().expect("lexing is infallible");
        }
    }

    /// Parse while collecting diagnostics. Recovery is intentionally shallow
    /// for now: a malformed root is dropped, then parsing resumes at the next
    /// obvious root boundary.
    pub fn parse_collect(mut self) -> ParseOutput<'src, 'ast> {
        self.parse_roots_collect();
        let mut diagnostics = std::mem::take(&mut self.diagnostics);
        diagnostics.append(&mut self.lex.diagnostics);
        ParseOutput {
            ast: Some(self.finish()),
            diagnostics,
        }
    }

    /// prefix = import | let | fn | match | expr
    fn parse_prefix(&mut self) -> Result<NodeId, Diagnostic> {
        while matches!(self.cur().t, Type::Doc) {
            self.pending_docs.push(*self.cur());
            self.advance()?;
        }

        match self.cur().t {
            Type::Import => self.parse_import(),
            Type::Let => self.parse_let(),
            Type::Fn => self.parse_fn(),
            Type::Extern => self.parse_extern(),
            Type::Eof if !self.pending_docs.is_empty() => Err(Diagnostic::at_token(
                "documentation is not attached to anything",
                self.pending_docs.last().expect("pending docs not empty"),
            )),
            _ if !self.pending_docs.is_empty() => Err(Diagnostic::at_token(
                "documentation can only be attached to `let`, `fn` or `extern`",
                self.pending_docs.first().expect("pending docs not empty"),
            )),
            Type::Match => self.parse_match(),
            _ => self.parse_expr(0),
        }
    }

    fn take_docs(&mut self) -> &'ast [Token<'src>] {
        self.arena.alloc_slice(self.pending_docs.drain(..))
    }

    /// body = "{" prefix* "}"
    fn parse_body(&mut self) -> Result<&'ast [NodeId], Diagnostic> {
        let mut body = self.list();
        let locals = self.locals.len();
        self.expect(Type::CurlyLeft)?;
        while !self.at_end() && self.cur().t != Type::CurlyRight {
            body.push(self.parse_prefix()?);
        }
        self.expect(Type::CurlyRight)?;
        self.locals.truncate(locals);
        Ok(self.arena.alloc_slice(body))
    }

    /// import = "import" string | "import" "(" string* ")"
    fn parse_import(&mut self) -> Result<NodeId, Diagnostic> {
        let src = self.cur;
        // skip Type::Import
        self.advance()?;

        // single package import:
        // import "io"
        if let Type::S = self.cur().t {
            let pkgs = self.arena.alloc_slice([*self.cur()]);
            // skip pkg name
            self.advance()?;

            let id = self.next_id();
            return Ok(self.push_node(Node::Import { src, id, pkgs }));
        }

        // multiple package import:
        // import ("io" "runtime")

        self.expect(Type::BraceLeft)?;

        let mut pkgs = self.list();

        while !self.at_end() && self.cur().t != Type::BraceRight {
            let &Token { t: Type::S, .. } = self.cur() else {
                return Err(Diagnostic::at_token(
                    "Only strings are allowed as import paths",
                    &self.cur,
                ));
            };
            pkgs.push(*self.cur());
            self.advance()?;
        }

        self.expect(Type::BraceRight)?;
        let pkgs = self.arena.alloc_slice(pkgs);
        let id = self.next_id();
        Ok(self.push_node(Node::Import { src, id, pkgs }))
    }

    /// let = "let" (ident | "_") "=" prefix
    fn parse_let(&mut self) -> Result<NodeId, Diagnostic> {
        let docs = self.take_docs();
        self.expect(Type::Let)?;
        let name = if self.cur().t == Type::Underscore {
            let name = *self.cur();
            self.advance()?;
            name
        } else {
            self.expect_ident()?
        };
        self.expect(Type::Equal)?;
        let rhs = self.parse_prefix()?;
        let id = self.next_id();
        self.next_id();
        if name.t == Type::Ident {
            self.bind(&name, Node::bound_id(id));
        }

        Ok(self.push_node(Node::Let {
            id,
            docs,
            name,
            rhs,
        }))
    }

    /// fn = "fn" ident "(" (ident ":" type)* ")" type? "{" prefix* "}"
    fn parse_fn(&mut self) -> Result<NodeId, Diagnostic> {
        let docs = self.take_docs();
        self.advance()?;
        let name = self.expect_ident()?;

        let args = self.parse_args()?;

        // taken before the body, so it can refer to the args
        let id = self.next_id();
        let outer_base = std::mem::replace(&mut self.fn_base, self.locals.len());
        for (i, (arg, _)) in args.iter().enumerate() {
            self.next_id();
            self.bind(arg, Node::arg_id(id, i));
        }

        let return_type = if self.cur().t == Type::CurlyLeft {
            self.push_type(TypeExpr::Atom(Token::new(self.cur().start, 0, Type::Void)))
        } else {
            self.parse_type()?
        };

        let body = self.parse_body()?;
        self.locals.truncate(self.fn_base);
        self.fn_base = outer_base;

        Ok(self.push_node(Node::Fn {
            id,
            docs,
            name,
            args,
            return_type,
            body,
        }))
    }

    fn parse_args(&mut self) -> Result<&'ast [(Token<'src>, TypeExprId)], Diagnostic> {
        self.expect(Type::BraceLeft)?;
        let mut args = self.list();
        while !self.at_end() && self.cur().t != Type::BraceRight {
            let arg_name = self.expect_ident()?;
            self.expect(Type::Colon)?;
            let arg_type = self.parse_type()?;
            args.push((arg_name, arg_type));
        }
        self.expect(Type::BraceRight)?;
        Ok(self.arena.alloc_slice(args))
    }

    /// extern = "extern" string "{" (doc* "fn" ident args type?)* "}"
    fn parse_extern(&mut self) -> Result<NodeId, Diagnostic> {
        let docs = self.take_docs();
        let src = self.cur;
        self.expect(Type::Extern)?;

        let name = if matches!(self.cur().t, Type::S) {
            let name = *self.cur();
            self.advance()?;
            name
        } else {
            return Err(Diagnostic::at_token(
                "Expected a string package name after `extern`",
                self.cur(),
            ));
        };

        self.expect(Type::CurlyLeft)?;
        let mut fns = self.list();
        while !self.at_end() && self.cur().t != Type::CurlyRight {
            while matches!(self.cur().t, Type::Doc) {
                self.pending_docs.push(*self.cur());
                self.advance()?;
            }

            if self.cur().t == Type::Extern {
                return Err(Diagnostic::at_token(
                    "nested extern declarations are not supported",
                    self.cur(),
                ));
            }

            let fun_docs = self.take_docs();
            self.expect(Type::Fn)?;
            let fun_name = self.expect_ident()?;
            let args = self.parse_args()?;
            let return_type = if self.cur().t == Type::CurlyRight || self.cur().t == Type::Fn {
                self.push_type(TypeExpr::Atom(Token::new(self.cur().start, 0, Type::Void)))
            } else {
                self.parse_type()?
            };
            fns.push(ExternFn {
                docs: fun_docs,
                name: fun_name,
                args,
                return_type,
            });
        }
        self.expect(Type::CurlyRight)?;
        let fns = self.arena.alloc_slice(fns);

        let id = self.next_id();
        Ok(self.push_node(Node::Extern {
            id,
            src,
            docs,
            name,
            fns,
        }))
    }

    /// match = "match" "{" (expr "{" prefix* "}")* "_" "{" prefix* "}" "}"
    fn parse_match(&mut self) -> Result<NodeId, Diagnostic> {
        let start = self.cur().start;
        self.advance()?;
        let mut cases = self.list();
        let mut default = None;
        let tok = *self.cur();

        self.expect(Type::CurlyLeft)?;
        while !self.at_end() && self.cur().t != Type::CurlyRight {
            if self.cur().t == Type::CurlyLeft {
                self.diagnostics.push(Diagnostic::at_token(
                    "The default branch of a match is written `_ { ... }`",
                    self.cur(),
                ));
                default = Some((*self.cur(), self.parse_body()?));
            } else if self.cur().t == Type::Underscore {
                let default_token = *self.cur();
                self.advance()?;
                default = Some((default_token, self.parse_body()?));
            } else {
                let condition_token = *self.cur();
                let condition = self.parse_expr(0)?;
                let body = self.parse_body()?;
                cases.push(((condition_token, condition), body));
            }
        }
        let close = self.cur().start;
        self.expect(Type::CurlyRight)?;
        let cases = self.arena.alloc_slice(cases);

        let Some(default) = default else {
            return Err(Diagnostic::at_token(
                "A match statement requires a default branch",
                &tok,
            ));
        };

        let id = self.next_id();
        Ok(self.push_node(Node::Match {
            id,
            start,
            cases,
            default,
            close,
        }))
    }

    /// expr =
    ///     atom |
    ///     ident |
    ///     "(" expr ")" |
    ///     ("Ok" | "Err") "(" prefix? ")" |
    ///     "try" expr |
    ///     prefix-op expr |
    ///     expr postfix-op |
    ///     expr infix-op expr |
    ///     { ident ":" expr } |
    ///     "[" expr "]"
    fn parse_expr(&mut self, min_bp: u8) -> Result<NodeId, Diagnostic> {
        let mut lhs = match self.cur().t {
            Type::CurlyLeft => {
                let src = self.cur;
                // skip Type::CurlyLeft
                self.advance()?;

                let mut fields = self.list();

                // <key>: <value>
                while !self.at_end() && self.cur().t != Type::CurlyRight {
                    let key = self.expect_ident()?;
                    self.expect(Type::Colon)?;
                    let value = self.parse_expr(0)?;
                    fields.push((key, value))
                }

                let close = self.cur().start;
                self.expect(Type::CurlyRight)?;
                let fields = self.arena.alloc_slice(fields);
                let id = self.next_id();
                self.push_node(Node::Record {
                    src,
                    id,
                    fields,
                    close,
                })
            }
            Type::BraketLeft => {
                let src = self.cur;
                // skip Type::BraketLeft
                self.advance()?;

                let mut members = self.list();
                while !self.at_end() && self.cur().t != Type::BraketRight {
                    let member = self.parse_expr(0)?;
                    members.push(member);
                }

                let close = self.cur().start;
                self.expect(Type::BraketRight)?;
                let members = self.arena.alloc_slice(members);

                let id = self.next_id();
                self.push_node(Node::Array {
                    id,
                    src,
                    members,
                    close,
                })
            }
            Type::S | Type::I | Type::D | Type::True | Type::False => {
                let raw = self.cur;
                self.advance()?;
                let id = self.next_id();
                self.push_node(Node::Atom { raw, id })
            }
            Type::Ident => {
                let first = self.cur;
                self.advance()?;

                let id = self.next_id();
                let binding = self.resolve(&first);
                self.push_node(Node::Ident {
                    name: first,
                    id,
                    binding,
                })
            }
            Type::BraceLeft => {
                self.advance()?;
                let e = self.parse_expr(0)?;
                self.expect(Type::BraceRight)?;
                e
            }
            Type::Plus | Type::Minus => {
                let op = *self.cur();
                let rbp = Self::prefix_binding_power(&self.cur().t);
                self.advance()?;
                let rhs = self.parse_expr(rbp)?;
                let id = self.next_id();
                self.push_node(Node::Unary { id, op, rhs })
            }
            Type::Ok | Type::Err => {
                let src = *self.cur();
                self.advance()?;
                self.expect(Type::BraceLeft)?;
                let value = if self.cur().t == Type::BraceRight {
                    None
                } else {
                    Some(self.parse_prefix()?)
                };
                let close = self.cur().start;
                self.expect(Type::BraceRight)?;
                let id = self.next_id();
                if src.t == Type::Ok {
                    self.push_node(Node::Ok {
                        id,
                        src,
                        value,
                        close,
                    })
                } else {
                    self.push_node(Node::Err {
                        id,
                        src,
                        value,
                        close,
                    })
                }
            }
            Type::Try => {
                let src = *self.cur();
                let rbp = Self::prefix_binding_power(&self.cur().t);
                self.advance()?;
                let rhs = self.parse_expr(rbp)?;
                let id = self.next_id();
                self.push_node(Node::Try { id, src, rhs })
            }
            _ => {
                return Err(Diagnostic::at_token(
                    format!(
                        "Expected expression, got {}",
                        self.cur().debug(self.lex.input)
                    ),
                    self.cur(),
                ));
            }
        };

        // postfix parsing loop
        loop {
            match self.cur().t {
                Type::Dot => {
                    self.advance()?;
                    if self.cur().t == Type::BraketLeft {
                        let src = *self.cur();
                        self.advance()?;
                        let index = self.parse_expr(0)?;
                        let close = self.cur().start;
                        self.expect(Type::BraketRight)?;
                        let id = self.next_id();
                        lhs = self.push_node(Node::Index {
                            id,
                            src,
                            target: lhs,
                            index,
                            close,
                        });
                        continue;
                    }
                    let field = self.expect_ident()?;

                    let id = self.next_id();
                    lhs = self.push_node(Node::Field {
                        id,
                        target: lhs,
                        name: field,
                    });
                }

                Type::BraceLeft => {
                    if !Self::is_callable_target(&self.nodes[lhs.0]) {
                        break;
                    }

                    self.advance()?;
                    let mut args = self.list();

                    while !self.at_end() && self.cur().t != Type::BraceRight {
                        args.push(self.parse_prefix()?);
                    }

                    let close = self.cur().start;
                    self.expect(Type::BraceRight)?;
                    let args = self.arena.alloc_slice(args);
                    let id = self.next_id();
                    lhs = self.push_node(Node::Call {
                        id,
                        target: lhs,
                        args,
                        close,
                    })
                }
                _ => break,
            }
        }

        // infix parsing loop
        while let Type::Plus
        | Type::Minus
        | Type::Asteriks
        | Type::Slash
        | Type::Percent
        | Type::DoubleEqual
        | Type::NotEqual
        | Type::As
        | Type::LessThan
        | Type::LessEqual
        | Type::GreaterThan
        | Type::GreaterEqual
        | Type::Ampersand
        | Type::Pipe = self.cur().t
        {
            let op = *self.cur();

            if matches!(op.t, Type::Plus | Type::Minus) && self.lex.is_prefix_sign(op.start) {
                break;
            }

            if let Token { t: Type::As, .. } = op {
                self.advance()?;
                let ty = self.parse_type()?;
                let id = self.next_id();
                lhs = self.push_node(Node::Cast {
                    src: op,
                    id,
                    lhs,
                    rhs: ty,
                });
                continue;
            }

            if let Some((lbp, rbp)) = Self::infix_binding_power(&op.t) {
                if lbp < min_bp {
                    break;
                }

                self.advance()?;

                let rhs = self.parse_expr(rbp)?;
                let id = self.next_id();
                lhs = self.push_node(Node::Bin { id, op, lhs, rhs });
            }
        }

        Ok(lhs)
    }

    fn is_callable_target(node: &Node<'src, 'ast>) -> bool {
        matches!(node, Node::Ident { .. } | Node::Field { .. })
    }

    fn prefix_binding_power(op: &Type) -> u8 {
        // TODO: add !<expr>
        match op {
            Type::Plus | Type::Minus | Type::Try => 11,
            _ => unreachable!(),
        }
    }

    fn infix_binding_power(op: &Type) -> Option<(u8, u8)> {
        Some(match op {
            // looser than comparisons, so `a < b & c < d` joins both results
            Type::Pipe => (0, 1),
            Type::Ampersand => (2, 3),
            Type::DoubleEqual
            | Type::NotEqual
            | Type::GreaterThan
            | Type::GreaterEqual
            | Type::LessThan
            | Type::LessEqual => (4, 5),
            Type::Plus | Type::Minus => (6, 7),
            Type::Asteriks | Type::Slash | Type::Percent => (8, 9),
            _ => return None,
        })
    }

    /// type = atom-type | "Foreign" "<" ident ">" | "Result" "<" type type? ">" |
    /// "Array" "<" type ">" | "Record" "<" (ident ":" type)* ">"
    fn parse_type(&mut self) -> Result<TypeExprId, Diagnostic> {
        let Token { t, .. } = self.cur();
        Ok(match t {
            Type::Str | Type::Int | Type::Bool | Type::Void | Type::Double => {
                let tt = self.push_type(TypeExpr::Atom(*self.cur()));
                self.advance()?;
                tt
            }
            Type::Foreign => {
                self.advance()?;
                self.expect(Type::LessThan)?;
                if self.cur().t == Type::GreaterThan {
                    return Err(Diagnostic::at_token(
                        "Expected a foreign type name after `Foreign<`",
                        &self.cur,
                    ));
                }
                let inner = self.expect_ident()?;
                self.expect(Type::GreaterThan)?;
                self.push_type(TypeExpr::Foreign(inner))
            }
            // Result<ok> or Result<ok err>
            Type::Result => {
                self.advance()?;
                self.expect(Type::LessThan)?;
                if self.cur().t == Type::GreaterThan {
                    return Err(Diagnostic::at_token(
                        "Expected a type after `Result<`",
                        &self.cur,
                    ));
                }
                let ok = self.parse_type()?;
                let err = if self.cur().t == Type::GreaterThan {
                    None
                } else {
                    Some(self.parse_type()?)
                };
                self.expect(Type::GreaterThan)?;
                self.push_type(TypeExpr::Result { ok, err })
            }
            Type::Array => {
                self.advance()?;
                self.expect(Type::LessThan)?;
                if self.cur().t == Type::GreaterThan {
                    return Err(Diagnostic::at_token(
                        "Expected a type after `Array<`",
                        &self.cur,
                    ));
                }
                let inner = self.parse_type()?;
                self.expect(Type::GreaterThan)?;
                self.push_type(TypeExpr::Array(inner))
            }
            Type::Record => {
                let src = *self.cur();
                self.advance()?;
                self.expect(Type::LessThan)?;
                let mut fields = self.list();
                while !self.at_end() && self.cur().t != Type::GreaterThan {
                    let field_name = self.expect_ident()?;
                    self.expect(Type::Colon)?;
                    let field_type = self.parse_type()?;
                    fields.push((field_name, field_type));
                }
                self.expect(Type::GreaterThan)?;
                let fields = self.arena.alloc_slice(fields);
                self.push_type(TypeExpr::Record { src, fields })
            }
            _ => {
                return Err(Diagnostic::at_token(
                    "Bad type, expected one of: Str, Int, Double, Bool, Void, Foreign<name>, Result<type>, Result<type type>, Array<type> or Record<field: type>",
                    self.cur(),
                ));
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::{ast::Node, lex::Lexer, parser::Parser};
    use purple_garden_allocators::bump::BumpAlloc;
    use std::alloc::Global;

    macro_rules! table_parse_types {
        ($group:ident,$(($name:ident,$input:literal,$expected:literal))*) => {
            mod $group {
                use super::*;

                $(
                    #[test]
                    fn $name() {
                        let arena = BumpAlloc::new();
                        let l = Lexer::new($input.as_bytes());
                        let mut p = Parser::new(l, &arena, &Global);
                        let tt = p.parse_type().unwrap();
                        assert_eq!(p.finish().type_display(tt).to_string(), $expected);
                    }
                )*
            }
        };
    }

    table_parse_types! {
        parse_types_atom,
        (int,"Int","Int")
        (double,"Double", "Double")
        (str,"Str", "Str")
        (bool,"Bool", "Bool")
        (void,"Void", "Void")
    }

    table_parse_types! {
        parse_types_result,
        (int,"Result<Int>", "Result<Int>")
        (double,"Result<Double>", "Result<Double>")
        (str,"Result<Str>", "Result<Str>")
        (bool,"Result<Bool>", "Result<Bool>")
        (void,"Result<Void>", "Result<Void>")
        (double_wrapped,"Result<Result<Void>>", "Result<Result<Void>>")
        (with_err,"Result<Int Str>", "Result<Int Str>")
        (explicit_void_err,"Result<Int Void>", "Result<Int Void>")
        (nested_with_errs,"Result<Result<Int Str> Array<Str>>", "Result<Result<Int Str> Array<Str>>")
    }

    table_parse_types! {
        parse_types_array,
        (int,"Array<Int>", "Array<Int>")
        (double,"Array<Double>", "Array<Double>")
        (str,"Array<Str>", "Array<Str>")
        (bool,"Array<Bool>", "Array<Bool>")
        (void,"Array<Void>", "Array<Void>")
        (double_wrapped,"Array<Array<Void>>", "Array<Array<Void>>")
    }

    table_parse_types! {
        parse_types_foreign,
        (counter, "Foreign<Counter>", "Foreign<Counter>")
    }

    table_parse_types! {
        parse_types_record,
        (empty, "Record<>", "Record<>")
        (fields, "Record<name: Str age: Int>", "Record<name: Str age: Int>")
        (nested, "Record<name: Str job: Record<title: Str since: Int>>", "Record<name: Str job: Record<title: Str since: Int>>")
        (generic_fields, "Record<names: Array<Str> maybe_age: Result<Int>>", "Record<names: Array<Str> maybe_age: Result<Int>>")
    }

    #[test]
    fn empty_foreign_has_specific_error() {
        let arena = BumpAlloc::new();
        let l = Lexer::new(b"Foreign<>");
        let mut p = Parser::new(l, &arena, &Global);
        let err = p.parse_type().unwrap_err();
        assert_eq!(err.message, "Expected a foreign type name after `Foreign<`");
    }

    #[test]
    fn empty_result_has_specific_error() {
        let arena = BumpAlloc::new();
        let l = Lexer::new(b"Result<>");
        let mut p = Parser::new(l, &arena, &Global);
        let err = p.parse_type().unwrap_err();
        assert_eq!(err.message, "Expected a type after `Result<`");
    }

    #[test]
    fn result_takes_at_most_two_types() {
        let arena = BumpAlloc::new();
        let l = Lexer::new(b"Result<Int Str Bool>");
        let mut p = Parser::new(l, &arena, &Global);
        let err = p.parse_type().unwrap_err();
        assert_eq!(err.message, "Expected `GreaterThan`, got Bool(Bool)");
    }

    #[test]
    fn empty_array_has_specific_error() {
        let arena = BumpAlloc::new();
        let l = Lexer::new(b"Array<>");
        let mut p = Parser::new(l, &arena, &Global);
        let err = p.parse_type().unwrap_err();
        assert_eq!(err.message, "Expected a type after `Array<`");
    }

    macro_rules! table_roots {
        ($group:ident,$(($name:ident,$input:literal,$root_count:literal))*) => {
            mod $group {
                use super::*;

                $(
                    #[test]
                    fn $name() {
                        let arena = BumpAlloc::new();
                        let l = Lexer::new($input.as_bytes());
                        let p = Parser::new(l, &arena, &Global);
                        let ast = p.parse().unwrap();
                        assert_eq!(ast.roots.len(), $root_count);
                        assert!(!ast.nodes.is_empty());
                    }
                )*
            }
        };
    }

    table_roots! {
        happy_path,
        (binding, "let variable_name = 5", 1)
        (function_with_explicit_void, "fn zero_args() {}", 1)
        (function, "fn implicit_void() {}", 1)
        (foreign_function, "fn new(value: Foreign<Counter>) Foreign<Counter> {}", 1)
        (record_function, "fn new_user(name: Str age: Int) Record<name: Str age: Int> { { name: name age: age } }", 1)
        (expression, "3+0.1415*5/27", 1)
    }

    #[test]
    fn parses_empty_record_literal() {
        let arena = BumpAlloc::new();
        let l = Lexer::new(b"{}");
        let p = Parser::new(l, &arena, &Global);
        let ast = p.parse().unwrap();

        assert_eq!(ast.roots.len(), 1);
        let Node::Record { fields, .. } = ast.node(ast.roots[0]) else {
            panic!("expected record root, got {:?}", ast.node(ast.roots[0]));
        };
        assert!(fields.is_empty());
    }

    #[test]
    fn parses_record_literal_fields() {
        let arena = BumpAlloc::new();
        let l = Lexer::new(br#"{ name: "teo" age: 23 }"#);
        let p = Parser::new(l, &arena, &Global);
        let ast = p.parse().unwrap();

        assert_eq!(ast.roots.len(), 1);
        let Node::Record { fields, .. } = ast.node(ast.roots[0]) else {
            panic!("expected record root, got {:?}", ast.node(ast.roots[0]));
        };

        assert_eq!(fields.len(), 2);
        assert_eq!(
            (fields[0].0.t, fields[0].0.text(ast.src)),
            (crate::lex::Type::Ident, "name")
        );
        assert!(matches!(ast.node(fields[0].1), Node::Atom { .. }));
        assert_eq!(
            (fields[1].0.t, fields[1].0.text(ast.src)),
            (crate::lex::Type::Ident, "age")
        );
        assert!(matches!(ast.node(fields[1].1), Node::Atom { .. }));
    }

    #[test]
    fn parses_nested_record_literal() {
        let arena = BumpAlloc::new();
        let l = Lexer::new(br#"{ name: "teo" job: { title: "dev" since: 2024 } }"#);
        let p = Parser::new(l, &arena, &Global);
        let ast = p.parse().unwrap();

        let Node::Record { fields, .. } = ast.node(ast.roots[0]) else {
            panic!("expected record root, got {:?}", ast.node(ast.roots[0]));
        };
        assert_eq!(fields.len(), 2);
        assert_eq!(
            (fields[1].0.t, fields[1].0.text(ast.src)),
            (crate::lex::Type::Ident, "job")
        );

        let Node::Record {
            fields: nested_fields,
            ..
        } = ast.node(fields[1].1)
        else {
            panic!("expected nested record, got {:?}", ast.node(fields[1].1));
        };
        assert_eq!(nested_fields.len(), 2);
        assert_eq!(
            (nested_fields[0].0.t, nested_fields[0].0.text(ast.src)),
            (crate::lex::Type::Ident, "title")
        );
        assert_eq!(
            (nested_fields[1].0.t, nested_fields[1].0.text(ast.src)),
            (crate::lex::Type::Ident, "since")
        );
    }

    #[test]
    fn parses_empty_array_literal() {
        let arena = BumpAlloc::new();
        let l = Lexer::new(b"[]");
        let p = Parser::new(l, &arena, &Global);
        let ast = p.parse().unwrap();

        assert_eq!(ast.roots.len(), 1);
        let Node::Array { src, members, .. } = ast.node(ast.roots[0]) else {
            panic!("expected array root, got {:?}", ast.node(ast.roots[0]));
        };
        assert_eq!(src.t, crate::lex::Type::BraketLeft);
        assert!(members.is_empty());
    }

    #[test]
    fn parses_array_literal_members() {
        let arena = BumpAlloc::new();
        let l = Lexer::new(br#"[1 "two" true]"#);
        let p = Parser::new(l, &arena, &Global);
        let ast = p.parse().unwrap();

        assert_eq!(ast.roots.len(), 1);
        let Node::Array { members, .. } = ast.node(ast.roots[0]) else {
            panic!("expected array root, got {:?}", ast.node(ast.roots[0]));
        };

        assert_eq!(members.len(), 3);
        assert!(matches!(ast.node(members[0]), Node::Atom { .. }));
        assert!(matches!(ast.node(members[1]), Node::Atom { .. }));
        assert!(matches!(ast.node(members[2]), Node::Atom { .. }));
    }

    #[test]
    fn parses_nested_array_literal() {
        let arena = BumpAlloc::new();
        let l = Lexer::new(b"[1 [2 3] 4]");
        let p = Parser::new(l, &arena, &Global);
        let ast = p.parse().unwrap();

        let Node::Array { members, .. } = ast.node(ast.roots[0]) else {
            panic!("expected array root, got {:?}", ast.node(ast.roots[0]));
        };
        assert_eq!(members.len(), 3);

        let Node::Array {
            members: nested_members,
            ..
        } = ast.node(members[1])
        else {
            panic!("expected nested array, got {:?}", ast.node(members[1]));
        };
        assert_eq!(nested_members.len(), 2);
        assert!(matches!(ast.node(nested_members[0]), Node::Atom { .. }));
        assert!(matches!(ast.node(nested_members[1]), Node::Atom { .. }));
    }

    #[test]
    fn parses_record_field_access() {
        let arena = BumpAlloc::new();
        let l = Lexer::new(br#"{ name: "teo" age: 23 }.name"#);
        let p = Parser::new(l, &arena, &Global);
        let ast = p.parse().unwrap();

        let Node::Field { target, name, .. } = ast.node(ast.roots[0]) else {
            panic!(
                "expected field access root, got {:?}",
                ast.node(ast.roots[0])
            );
        };
        assert_eq!(
            (name.t, name.text(ast.src)),
            (crate::lex::Type::Ident, "name")
        );
        assert!(matches!(ast.node(*target), Node::Record { .. }));
    }

    #[test]
    fn adjacent_parenthesized_arg_after_atom_is_not_postfix_call() {
        let arena = BumpAlloc::new();
        let l = Lexer::new(b"f(0.0 (1.0 + 2.0))");
        let p = Parser::new(l, &arena, &Global);
        let ast = p.parse().unwrap();
        let root = ast.roots[0];

        let Node::Call { target, args, .. } = ast.node(root) else {
            panic!("expected call root, got {:?}", ast.node(root));
        };
        assert_eq!(args.len(), 2);
        assert!(matches!(ast.node(*target), Node::Ident { .. }));
        assert!(matches!(ast.node(args[0]), Node::Atom { .. }));
        assert!(matches!(ast.node(args[1]), Node::Bin { .. }));
    }

    #[test]
    fn equal_in_expression_terminates() {
        let arena = BumpAlloc::new();
        let l = Lexer::new(b"(5 = 6)");
        let p = Parser::new(l, &arena, &Global);
        let result = p.parse();
        assert!(result.is_err(), "expected parse error, got: {result:?}");
    }

    #[test]
    fn parse_collect_keeps_valid_roots_after_lexer_error() {
        let arena = BumpAlloc::new();
        let l = Lexer::new(b"import 1.2.3\nlet b = 1");
        let out = Parser::new(l, &arena, &Global).parse_collect();
        let ast = out.ast.expect("parse_collect should keep recovered ast");

        assert_eq!(out.diagnostics.len(), 2);
        assert_eq!(out.diagnostics[0].message, "Invalid numeric literal");
        assert_eq!(
            out.diagnostics[1].message,
            "Expected `BraceLeft`, got let(Let)"
        );
        assert_eq!(ast.roots.len(), 1);
        let Node::Let { name, .. } = ast.node(ast.roots[0]) else {
            panic!("expected recovered let root");
        };
        assert_eq!((name.t, name.text(ast.src)), (crate::lex::Type::Ident, "b"));
    }

    #[test]
    fn parse_collect_keeps_valid_roots_after_parser_error() {
        let arena = BumpAlloc::new();
        let l = Lexer::new(b"let a = 1 +\nlet b = 2");
        let out = Parser::new(l, &arena, &Global).parse_collect();
        let ast = out.ast.expect("parse_collect should keep recovered ast");

        assert_eq!(out.diagnostics.len(), 1);
        assert_eq!(out.diagnostics[0].message, "Expected expression, got Let");
        assert_eq!(ast.roots.len(), 1);
        let Node::Let { name, .. } = ast.node(ast.roots[0]) else {
            panic!("expected recovered let root");
        };
        assert_eq!((name.t, name.text(ast.src)), (crate::lex::Type::Ident, "b"));
    }

    fn roots(source: &[u8]) -> crate::ast::Ast<'_, '_> {
        let arena = Box::leak(Box::new(BumpAlloc::new()));
        Parser::new(Lexer::new(source), arena, &Global)
            .parse()
            .unwrap()
    }

    #[test]
    fn detached_sign_starts_a_new_expression() {
        let ast = roots(b"-1\n-1.5");
        assert_eq!(ast.roots.len(), 2);
        assert!(
            ast.roots
                .iter()
                .all(|&r| matches!(ast.node(r), Node::Unary { .. }))
        );

        let ast = roots(b"[1 -1 +2]");
        let Node::Array { members, .. } = ast.node(ast.roots[0]) else {
            panic!("expected array");
        };
        assert_eq!(members.len(), 3);

        let ast = roots(b"f(1 -1)");
        let Node::Call { args, .. } = ast.node(ast.roots[0]) else {
            panic!("expected call");
        };
        assert_eq!(args.len(), 2);
    }

    #[test]
    fn spaced_or_glued_sign_stays_infix() {
        for source in [&b"1 - 1"[..], b"1-1", b"1 -\n1", b"a - -1"] {
            let ast = roots(source);
            assert_eq!(ast.roots.len(), 1, "{}", String::from_utf8_lossy(source));
            assert!(
                matches!(ast.node(ast.roots[0]), Node::Bin { .. }),
                "{}",
                String::from_utf8_lossy(source)
            );
        }
    }

    #[test]
    fn number_followed_by_field_access() {
        let ast = roots(b"1.x");
        let Node::Field { target, .. } = ast.node(ast.roots[0]) else {
            panic!("expected field access");
        };
        assert!(matches!(ast.node(*target), Node::Atom { .. }));
    }

    #[test]
    fn ok_and_err_wrap_an_optional_value() {
        let ast = roots(b"Ok(1)\nErr()\nErr(\"s\" )\nOk(match { _ { 1 } })");
        assert_eq!(
            ast.to_string(),
            "(Ok\n  1\n)\n(Err)\n(Err\n  \"s\"\n)\n(Ok\n  (match\n    (default\n      1\n    )\n  )\n)\n"
        );
    }

    fn parse_err(source: &[u8]) -> String {
        let arena = Box::leak(Box::new(BumpAlloc::new()));
        Parser::new(Lexer::new(source), arena, &Global)
            .parse()
            .unwrap_err()
            .message
    }

    #[test]
    fn delimited_spans_cover_their_closing_delimiter() {
        for src in [
            "f(\"1\")",
            "Ok(\"a\")",
            "Err()",
            "[1 2]",
            "{a: \"b\"}",
            "xs.[0]",
            "match { true { 1 } _ { 2 } }",
            "\"s\"",
        ] {
            let ast = roots(src.as_bytes());
            let span = ast.span(ast.roots[0]).expect("expression has a span");
            assert_eq!(&src[span.start..span.start + span.len], src);
        }
    }

    #[test]
    fn underscore_is_the_default_branch() {
        let ast = roots(b"match { true { 1 } _ { 2 } }");
        let Node::Match { cases, default, .. } = ast.node(ast.roots[0]) else {
            panic!("expected a match");
        };
        assert_eq!(cases.len(), 1);
        assert_eq!(default.0.t, crate::lex::Type::Underscore);
    }

    #[test]
    fn bare_default_branch_reports_error() {
        assert_eq!(
            parse_err(b"match { true { 1 } { 2 } }"),
            "The default branch of a match is written `_ { ... }`"
        );
    }

    #[test]
    fn underscore_binds_nothing() {
        let ast = roots(b"let _ = 1");
        assert!(matches!(
            ast.node(ast.roots[0]),
            Node::Let { name, .. } if name.t == crate::lex::Type::Underscore
        ));
        assert!(parse_err(b"let _ = 1\n_").starts_with("Expected expression"));
    }

    #[test]
    fn try_binds_like_a_prefix_operator() {
        let ast = roots(b"try a.b(1) + 2");
        let Node::Bin { lhs, .. } = ast.node(ast.roots[0]) else {
            panic!("expected try to bind tighter than +");
        };
        let Node::Try { rhs, .. } = ast.node(*lhs) else {
            panic!("expected try");
        };
        assert!(matches!(ast.node(*rhs), Node::Call { .. }));
    }

    #[test]
    fn ok_requires_parens() {
        let arena = BumpAlloc::new();
        let err = Parser::new(Lexer::new(b"Ok 1"), &arena, &Global)
            .parse()
            .unwrap_err();
        assert_eq!(err.message, "Expected `BraceLeft`, got 1(I(\"1\"))");
    }
}
