use std::fmt::Display;

use crate::{
    diagnostic::Span,
    lex::{Token, Type},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NodeId(pub usize);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TypeExprId(pub usize);

/// Lives in the arena the parser was given, see
/// [`Arena`](purple_garden_allocators::bump::Arena).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Ast<'src, 'ast> {
    pub roots: &'ast [NodeId],
    pub nodes: &'ast [Node<'src, 'ast>],
    pub types: &'ast [TypeExpr<'src, 'ast>],
    /// Number of value ids the parser handed out, every `Node` id is below it
    pub values: usize,
    pub src: &'src [u8],
}

impl<'src, 'ast> Ast<'src, 'ast> {
    #[must_use]
    pub fn node(&self, id: NodeId) -> &Node<'src, 'ast> {
        &self.nodes[id.0]
    }

    #[must_use]
    pub fn ty(&self, id: TypeExprId) -> &TypeExpr<'src, 'ast> {
        &self.types[id.0]
    }

    #[must_use]
    pub fn value_id(&self, id: NodeId) -> usize {
        self.node(id).value_id()
    }

    #[must_use]
    pub fn span(&self, id: NodeId) -> Option<Span> {
        match self.node(id) {
            // a string's span includes its quotes, unlike its token's
            Node::Atom { raw, .. } => Some(Span::new(raw.start as usize, raw.len as usize)),
            Node::Ident { name: raw, .. } => Some(Span::from_token(raw)),
            Node::Bin { op, lhs, rhs, .. } => Some(Self::cover_spans(&[
                self.span(*lhs)?,
                Span::from_token(op),
                self.span(*rhs)?,
            ])),
            Node::Unary { op, rhs, .. } | Node::Try { src: op, rhs, .. } => {
                Some(Self::cover_spans(&[Span::from_token(op), self.span(*rhs)?]))
            }
            Node::Ok { src, close, .. } | Node::Err { src, close, .. } => {
                Some(Self::cover_spans(&[
                    Span::from_token(src),
                    Self::close_span(*close),
                ]))
            }
            Node::Let { name, rhs, .. } => Some(Self::cover_spans(&[
                Span::from_token(name),
                self.span(*rhs)?,
            ])),
            Node::Fn { name, body, .. } => Some(if let Some(body_span) = self.span_nodes(body) {
                Self::cover_spans(&[Span::from_token(name), body_span])
            } else {
                Span::from_token(name)
            }),
            Node::Match {
                start,
                cases,
                default,
                close,
                ..
            } => {
                let mut spans = vec![Span::new(*start as usize, 1), Self::close_span(*close)];
                for ((token, condition), body) in *cases {
                    spans.push(Span::from_token(token));
                    spans.push(self.span(*condition)?);
                    if let Some(body_span) = self.span_nodes(body) {
                        spans.push(body_span);
                    }
                }
                spans.push(Span::from_token(&default.0));
                if let Some(default_span) = self.span_nodes(default.1) {
                    spans.push(default_span);
                }
                Some(Self::cover_spans(&spans))
            }
            Node::Call { target, close, .. } => Some(Self::cover_spans(&[
                self.span(*target)?,
                Self::close_span(*close),
            ])),
            Node::Field { target, name, .. } => Some(Self::cover_spans(&[
                self.span(*target)?,
                Span::from_token(name),
            ])),
            Node::Index { target, close, .. } => Some(Self::cover_spans(&[
                self.span(*target)?,
                Self::close_span(*close),
            ])),
            Node::Cast { src, lhs, rhs, .. } => Some(Self::cover_spans(&[
                self.span(*lhs)?,
                Span::from_token(src),
                self.type_span(*rhs),
            ])),
            Node::Import { src, pkgs, .. } => {
                let mut spans = vec![Span::from_token(src)];
                spans.extend(pkgs.iter().map(Span::from_token));
                Some(Self::cover_spans(&spans))
            }
            Node::Extern { src, name, fns, .. } => {
                let mut spans = vec![Span::from_token(src), Span::from_token(name)];
                for fun in *fns {
                    spans.push(Span::from_token(&fun.name));
                    for (arg, ty) in fun.args {
                        spans.push(Span::from_token(arg));
                        spans.push(self.type_span(*ty));
                    }
                    spans.push(self.type_span(fun.return_type));
                }
                Some(Self::cover_spans(&spans))
            }
            Node::Record { src, close, .. } | Node::Array { src, close, .. } => {
                Some(Self::cover_spans(&[
                    Span::from_token(src),
                    Self::close_span(*close),
                ]))
            }
        }
    }

    #[must_use]
    pub fn entry_span(&self) -> Option<u32> {
        self.roots
            .iter()
            .copied()
            .find(|&node| {
                !matches!(
                    self.node(node),
                    Node::Fn { .. } | Node::Import { .. } | Node::Extern { .. }
                )
            })
            .and_then(|node| self.node_start(node))
    }

    #[must_use]
    fn node_start(&self, id: NodeId) -> Option<u32> {
        Some(match self.node(id) {
            Node::Atom { raw, .. } | Node::Ident { name: raw, .. } => raw.start,
            Node::Bin { lhs, op, .. } => self.node_start(*lhs).unwrap_or(op.start),
            Node::Unary { op: src, .. }
            | Node::Ok { src, .. }
            | Node::Err { src, .. }
            | Node::Try { src, .. } => src.start,
            Node::Array { members, .. } => {
                members.first().and_then(|&node| self.node_start(node))?
            }
            Node::Let { name, .. } | Node::Fn { name, .. } => name.start,
            Node::Match { cases, default, .. } => cases
                .first()
                .map(|((token, _), _)| token.start)
                .unwrap_or(default.0.start),
            Node::Call { target, .. } | Node::Field { target, .. } | Node::Index { target, .. } => {
                self.node_start(*target)?
            }
            Node::Cast { src, .. }
            | Node::Import { src, .. }
            | Node::Extern { src, .. }
            | Node::Record { src, .. } => src.start,
        })
    }

    #[must_use]
    pub fn type_display(&self, id: TypeExprId) -> TypeDisplay<'_, 'src> {
        TypeDisplay { ast: self, id }
    }

    #[must_use]
    pub fn type_token(&self, id: TypeExprId) -> &Token<'src> {
        match self.ty(id) {
            TypeExpr::Atom(token) | TypeExpr::Foreign(token) => token,
            TypeExpr::Result { ok: inner, .. } | TypeExpr::Array(inner) => self.type_token(*inner),
            TypeExpr::Record { src, .. } => src,
        }
    }

    #[must_use]
    pub fn type_span(&self, id: TypeExprId) -> Span {
        Span::from_token(self.type_token(id))
    }

    fn span_nodes(&self, nodes: &[NodeId]) -> Option<Span> {
        let spans = nodes
            .iter()
            .copied()
            .map(|node| self.span(node))
            .collect::<Option<Vec<_>>>()?;
        (!spans.is_empty()).then(|| Self::cover_spans(&spans))
    }

    fn close_span(close: u32) -> Span {
        Span::new(close as usize, 1)
    }

    fn cover_spans(spans: &[Span]) -> Span {
        let start = spans
            .iter()
            .map(|span| span.start)
            .min()
            .unwrap_or_default();
        let end = spans
            .iter()
            .map(|span| span.start.saturating_add(span.len))
            .max()
            .unwrap_or(start);
        Span::new(start, end.saturating_sub(start))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node<'src, 'ast> {
    /// String|Double|Integer|True|False
    Atom { id: usize, raw: Token<'src> },

    /// `<identifier>`
    Ident {
        id: usize,
        name: Token<'src>,
        /// Value id of the local `name` refers to, `None` if no local of the function is named
        /// so (a function, a package or an unbound name)
        binding: Option<usize>,
    },

    /// `<lhs> <op> <rhs>`
    Bin {
        id: usize,
        op: Token<'src>,
        lhs: NodeId,
        rhs: NodeId,
    },

    /// `<op> <rhs>`
    Unary {
        id: usize,
        op: Token<'src>,
        rhs: NodeId,
    },

    /// `let <name> = <rhs>`, the bound value's id is [`Node::bound_id`]
    Let {
        id: usize,
        docs: &'ast [Token<'src>],
        name: Token<'src>,
        rhs: NodeId,
    },

    /// ```text
    /// fn <name>(<arg0:type0> <arg1:type1>) <return_type> {
    ///     <body>
    /// }
    /// ```
    Fn {
        id: usize,
        docs: &'ast [Token<'src>],
        name: Token<'src>,
        /// `(<identifier>, <type>)`, the i-th arg's value id is `id + 1 + i`
        args: &'ast [(Token<'src>, TypeExprId)],
        return_type: TypeExprId,
        body: &'ast [NodeId],
    },

    /// ```text
    /// match {
    ///    <condition> <body>
    ///    <condition> <body>
    ///    _ <body>
    /// }
    /// ```
    Match {
        id: usize,
        /// byte offset of the `match` keyword
        start: u32,
        /// [((`condition_token`, condition), body)]
        cases: &'ast [((Token<'src>, NodeId), &'ast [NodeId])],
        default: (Token<'src>, &'ast [NodeId]),
        /// byte offset of the closing delimiter
        close: u32,
    },

    /// `<target>(<args>)`
    Call {
        id: usize,
        target: NodeId,
        args: &'ast [NodeId],
        /// byte offset of the closing delimiter
        close: u32,
    },

    /// `<target>.<name>`
    Field {
        id: usize,
        target: NodeId,
        name: Token<'src>,
    },

    /// `<target>.[<index>]`, `src` is the `[`
    Index {
        id: usize,
        src: Token<'src>,
        target: NodeId,
        index: NodeId,
        /// byte offset of the closing delimiter
        close: u32,
    },

    /// `Ok(<value>)`, `value` is `None` for `Ok()`
    Ok {
        id: usize,
        src: Token<'src>,
        value: Option<NodeId>,
        /// byte offset of the closing delimiter
        close: u32,
    },

    /// `Err(<value>)`, `value` is `None` for `Err()`
    Err {
        id: usize,
        src: Token<'src>,
        value: Option<NodeId>,
        /// byte offset of the closing delimiter
        close: u32,
    },

    /// `try <rhs>`
    Try {
        id: usize,
        src: Token<'src>,
        rhs: NodeId,
    },

    /// `<lhs> as <rhs>`
    Cast {
        id: usize,
        src: Token<'src>,
        lhs: NodeId,
        rhs: TypeExprId,
    },

    /// `import ("<pkg name>" "<pkg name>")`
    Import {
        id: usize,
        src: Token<'src>,
        /// list of packages to import as strings
        pkgs: &'ast [Token<'src>],
    },

    /// `extern "<pkg name>" { fn <name>(<arg0:type0>) <return_type> }`
    Extern {
        id: usize,
        src: Token<'src>,
        docs: &'ast [Token<'src>],
        name: Token<'src>,
        fns: &'ast [ExternFn<'src, 'ast>],
    },

    /// `{ <field> <value> }`
    Record {
        id: usize,
        src: Token<'src>,
        fields: &'ast [(Token<'src>, NodeId)],
        /// byte offset of the closing delimiter
        close: u32,
    },

    /// `[<member>]`
    Array {
        id: usize,
        src: Token<'src>,
        members: &'ast [NodeId],
        /// byte offset of the closing delimiter
        close: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternFn<'src, 'ast> {
    pub docs: &'ast [Token<'src>],
    pub name: Token<'src>,
    pub args: &'ast [(Token<'src>, TypeExprId)],
    pub return_type: TypeExprId,
}

impl Node<'_, '_> {
    /// Value id of the `i`-th arg of the fn with value id `fn_id`
    #[must_use]
    pub fn arg_id(fn_id: usize, i: usize) -> usize {
        fn_id + 1 + i
    }

    /// Value id of the value bound by the let with value id `let_id`
    #[must_use]
    pub fn bound_id(let_id: usize) -> usize {
        let_id + 1
    }

    #[must_use]
    fn value_id(&self) -> usize {
        match self {
            Node::Atom { id, .. }
            | Node::Ident { id, .. }
            | Node::Bin { id, .. }
            | Node::Unary { id, .. }
            | Node::Array { id, .. }
            | Node::Let { id, .. }
            | Node::Fn { id, .. }
            | Node::Match { id, .. }
            | Node::Call { id, .. }
            | Node::Cast { id, .. }
            | Node::Import { id, .. }
            | Node::Extern { id, .. }
            | Node::Record { id, .. }
            | Node::Field { id, .. }
            | Node::Index { id, .. }
            | Node::Ok { id, .. }
            | Node::Err { id, .. }
            | Node::Try { id, .. } => *id,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeExpr<'src, 'ast> {
    Atom(Token<'src>),
    Foreign(Token<'src>),
    /// `Result<ok>` or `Result<ok err>`, `err` is `None` for the former, which means `Void`
    Result {
        ok: TypeExprId,
        err: Option<TypeExprId>,
    },
    Array(TypeExprId),
    Record {
        src: Token<'src>,
        fields: &'ast [(Token<'src>, TypeExprId)],
    },
}

pub struct TypeDisplay<'ast, 'src> {
    ast: &'ast Ast<'src, 'ast>,
    id: TypeExprId,
}

impl Display for TypeDisplay<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.ast.ty(self.id) {
            TypeExpr::Atom(token) => write!(f, "{}", token.text(self.ast.src)),
            TypeExpr::Foreign(token) => write!(f, "Foreign<{}>", token.text(self.ast.src)),
            TypeExpr::Result { ok, err: None } => {
                write!(f, "Result<{}>", self.ast.type_display(*ok))
            }
            TypeExpr::Result { ok, err: Some(err) } => write!(
                f,
                "Result<{} {}>",
                self.ast.type_display(*ok),
                self.ast.type_display(*err)
            ),
            TypeExpr::Array(type_expr) => write!(f, "Array<{}>", self.ast.type_display(*type_expr)),
            TypeExpr::Record { fields, .. } => {
                if fields.is_empty() {
                    write!(f, "Record<>")
                } else {
                    write!(f, "Record<")?;
                    for (i, (key, value)) in fields.iter().enumerate() {
                        if i > 0 {
                            write!(f, " ")?;
                        }
                        write!(
                            f,
                            "{}: {}",
                            key.text(self.ast.src),
                            self.ast.type_display(*value)
                        )?;
                    }
                    write!(f, ">")
                }
            }
        }
    }
}

impl<'src> Ast<'src, '_> {
    fn fmt_ident_token(&self, token: &Token<'src>) -> &'src str {
        let Type::Ident = token.t else {
            unreachable!();
        };
        token.text(self.src)
    }

    fn fmt_arg_list(
        &self,
        f: &mut std::fmt::Formatter<'_>,
        args: &[(Token<'_>, TypeExprId)],
    ) -> std::fmt::Result {
        write!(f, "(")?;
        for (i, (name, ty)) in args.iter().enumerate() {
            if i > 0 {
                write!(f, " ")?;
            }
            write!(
                f,
                "{}: {}",
                self.fmt_ident_token(name),
                self.type_display(*ty)
            )?;
        }
        write!(f, ")")
    }

    fn fmt_node_inline(&self, id: NodeId, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.node(id) {
            Node::Record { fields, .. } => {
                write!(f, "(record")?;
                for (name, value) in *fields {
                    write!(f, " {}: ", self.fmt_ident_token(name))?;
                    self.fmt_node_inline(*value, f)?;
                }
                write!(f, ")")
            }
            Node::Atom { raw, .. } => match raw.t {
                Type::S => write!(f, "\"{}\"", raw.text(self.src)),
                _ => write!(f, "{}", raw.text(self.src)),
            },
            Node::Ident { name, .. } => write!(f, "{}", self.fmt_ident_token(name)),
            Node::Bin { op, lhs, rhs, .. } => {
                write!(f, "({} ", op.t.as_str())?;
                self.fmt_node_inline(*lhs, f)?;
                write!(f, " ")?;
                self.fmt_node_inline(*rhs, f)?;
                write!(f, ")")
            }
            Node::Unary { op, rhs, .. } => {
                write!(f, "({} ", op.t.as_str())?;
                self.fmt_node_inline(*rhs, f)?;
                write!(f, ")")
            }
            Node::Array { members, .. } => {
                write!(f, "(array")?;
                for member in *members {
                    write!(f, " ")?;
                    self.fmt_node_inline(*member, f)?;
                }
                write!(f, ")")
            }
            Node::Call { target, args, .. } => {
                write!(f, "(call target: ")?;
                self.fmt_node_inline(*target, f)?;
                for arg in *args {
                    write!(f, " arg: ")?;
                    self.fmt_node_inline(*arg, f)?;
                }
                write!(f, ")")
            }
            Node::Cast { lhs, rhs, .. } => {
                write!(f, "(cast {} ", self.type_display(*rhs))?;
                self.fmt_node_inline(*lhs, f)?;
                write!(f, ")")
            }
            Node::Field { target, name, .. } => {
                write!(f, "(field target: ")?;
                self.fmt_node_inline(*target, f)?;
                write!(f, " name: {})", self.fmt_ident_token(name))
            }
            Node::Index { target, index, .. } => {
                write!(f, "(index target: ")?;
                self.fmt_node_inline(*target, f)?;
                write!(f, " index: ")?;
                self.fmt_node_inline(*index, f)?;
                write!(f, ")")
            }
            Node::Let { name, rhs, .. } => {
                write!(f, "(let {} ", self.fmt_ident_token(name))?;
                self.fmt_node_inline(*rhs, f)?;
                write!(f, ")")
            }
            Node::Ok { src, value, .. } | Node::Err { src, value, .. } => {
                write!(f, "({}", src.t.as_str())?;
                if let Some(value) = value {
                    write!(f, " ")?;
                    self.fmt_node_inline(*value, f)?;
                }
                write!(f, ")")
            }
            Node::Try { rhs, .. } => {
                write!(f, "(try ")?;
                self.fmt_node_inline(*rhs, f)?;
                write!(f, ")")
            }
            Node::Match { .. } | Node::Fn { .. } | Node::Import { .. } | Node::Extern { .. } => {
                unreachable!("record values are expressions")
            }
        }
    }

    fn fmt_record_fields(
        &self,
        fields: &[(Token<'_>, NodeId)],
        f: &mut std::fmt::Formatter<'_>,
        indent: usize,
    ) -> std::fmt::Result {
        let pad = "  ".repeat(indent);

        for (name, value) in fields {
            write!(f, "{}{}: ", pad, self.fmt_ident_token(name))?;
            if let Node::Record { fields, .. } = self.node(*value) {
                if fields.is_empty() {
                    writeln!(f, "(record)")?;
                } else {
                    writeln!(f, "(record")?;
                    self.fmt_record_fields(fields, f, indent + 1)?;
                    writeln!(f, "{pad})")?;
                }
            } else {
                self.fmt_node_inline(*value, f)?;
                writeln!(f)?;
            }
        }

        Ok(())
    }

    fn fmt_node_sexpr(
        &self,
        id: NodeId,
        f: &mut std::fmt::Formatter<'_>,
        indent: usize,
    ) -> std::fmt::Result {
        let pad = "  ".repeat(indent);

        match self.node(id) {
            Node::Record { .. } => {
                let Node::Record { fields, .. } = self.node(id) else {
                    unreachable!();
                };

                if fields.is_empty() {
                    return writeln!(f, "{pad}(record)");
                }

                writeln!(f, "{pad}(record")?;
                self.fmt_record_fields(fields, f, indent + 1)?;
                writeln!(f, "{pad})")
            }
            Node::Atom { raw, .. } => match raw.t {
                Type::S => writeln!(f, "{pad}\"{}\"", raw.text(self.src)),
                _ => writeln!(f, "{}{}", pad, raw.text(self.src)),
            },
            Node::Ident { name, .. } => writeln!(f, "{}{}", pad, self.fmt_ident_token(name)),
            Node::Bin { op, lhs, rhs, .. } => {
                writeln!(f, "{}({}", pad, op.t.as_str())?;
                self.fmt_node_sexpr(*lhs, f, indent + 1)?;
                self.fmt_node_sexpr(*rhs, f, indent + 1)?;
                writeln!(f, "{pad})")
            }
            Node::Unary { op: src, rhs, .. } | Node::Try { src, rhs, .. } => {
                writeln!(f, "{}({}", pad, src.t.as_str())?;
                self.fmt_node_sexpr(*rhs, f, indent + 1)?;
                writeln!(f, "{pad})")
            }
            Node::Ok { src, value, .. } | Node::Err { src, value, .. } => match value {
                Some(value) => {
                    writeln!(f, "{}({}", pad, src.t.as_str())?;
                    self.fmt_node_sexpr(*value, f, indent + 1)?;
                    writeln!(f, "{pad})")
                }
                None => writeln!(f, "{}({})", pad, src.t.as_str()),
            },
            Node::Array { members, .. } => {
                writeln!(f, "{pad}(array")?;
                for member in *members {
                    self.fmt_node_sexpr(*member, f, indent + 1)?;
                }
                writeln!(f, "{pad})")
            }
            Node::Let { name, rhs, .. } => {
                writeln!(f, "{}(let {}", pad, self.fmt_ident_token(name))?;
                self.fmt_node_sexpr(*rhs, f, indent + 1)?;
                writeln!(f, "{pad})")
            }
            Node::Fn {
                name,
                args,
                body,
                return_type,
                ..
            } => {
                write!(f, "{}(fn {} ", pad, self.fmt_ident_token(name))?;
                self.fmt_arg_list(f, args)?;
                writeln!(f, " -> {}", self.type_display(*return_type))?;
                for node in *body {
                    self.fmt_node_sexpr(*node, f, indent + 1)?;
                }
                writeln!(f, "{pad})")
            }
            Node::Call { target, args, .. } => {
                let child_pad = "  ".repeat(indent + 1);

                writeln!(f, "{pad}(call")?;
                writeln!(f, "{child_pad}target:")?;
                self.fmt_node_sexpr(*target, f, indent + 2)?;
                for arg in *args {
                    writeln!(f, "{child_pad}arg:")?;
                    self.fmt_node_sexpr(*arg, f, indent + 2)?;
                }
                writeln!(f, "{pad})")
            }
            Node::Cast { lhs, rhs, .. } => {
                writeln!(f, "{}(cast {}", pad, self.type_display(*rhs))?;
                self.fmt_node_sexpr(*lhs, f, indent + 1)?;
                writeln!(f, "{pad})")
            }
            Node::Match { cases, default, .. } => {
                let case_pad = "  ".repeat(indent + 1);
                let label_pad = "  ".repeat(indent + 2);

                writeln!(f, "{pad}(match")?;
                for ((_, condition), body) in *cases {
                    writeln!(f, "{case_pad}(case")?;
                    writeln!(f, "{label_pad}when:")?;
                    self.fmt_node_sexpr(*condition, f, indent + 3)?;
                    writeln!(f, "{label_pad}then:")?;
                    for body_member in *body {
                        self.fmt_node_sexpr(*body_member, f, indent + 3)?;
                    }
                    writeln!(f, "{case_pad})")?;
                }
                let (_, default) = default;
                writeln!(f, "{case_pad}(default")?;
                for default_member in *default {
                    self.fmt_node_sexpr(*default_member, f, indent + 2)?;
                }
                writeln!(f, "{case_pad})")?;
                writeln!(f, "{pad})")
            }
            Node::Import { pkgs, .. } => {
                write!(f, "{pad}(import")?;
                for pkg in *pkgs {
                    let Token { t: Type::S, .. } = pkg else {
                        unreachable!();
                    };
                    write!(f, " \"{}\"", pkg.text(self.src))?;
                }
                writeln!(f, ")")
            }
            Node::Extern { name, fns, .. } => {
                let child_pad = "  ".repeat(indent + 1);

                writeln!(f, "{}(extern \"{}\"", pad, name.text(self.src))?;
                for fun in *fns {
                    write!(f, "{}(fn {} ", child_pad, self.fmt_ident_token(&fun.name))?;
                    self.fmt_arg_list(f, fun.args)?;
                    writeln!(f, " -> {})", self.type_display(fun.return_type))?;
                }
                writeln!(f, "{pad})")
            }
            Node::Field { target, name, .. } => {
                let child_pad = "  ".repeat(indent + 1);

                writeln!(f, "{pad}(field")?;
                writeln!(f, "{child_pad}target:")?;
                self.fmt_node_sexpr(*target, f, indent + 2)?;
                writeln!(f, "{}name: {}", child_pad, self.fmt_ident_token(name))?;
                writeln!(f, "{pad})")
            }
            Node::Index { target, index, .. } => {
                let child_pad = "  ".repeat(indent + 1);

                writeln!(f, "{pad}(index")?;
                writeln!(f, "{child_pad}target:")?;
                self.fmt_node_sexpr(*target, f, indent + 2)?;
                writeln!(f, "{child_pad}index:")?;
                self.fmt_node_sexpr(*index, f, indent + 2)?;
                writeln!(f, "{pad})")
            }
        }
    }
}

impl std::fmt::Display for Ast<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for root in self.roots {
            self.fmt_node_sexpr(*root, f, 0)?;
        }
        Ok(())
    }
}
