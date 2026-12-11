#![feature(portable_simd, allocator_ext)]

pub mod ast;
pub mod diagnostic;
pub mod lex;
pub mod lower;
pub mod parser;
pub mod typemap;

use ast::{Ast, TypeExpr, TypeExprId};
use purple_garden_allocators::bump::Arena;
use purple_garden_ir::ptype;

/// Exact arg-type match used to pick one specialisation from an overload group.
/// Shared by the typechecker and lowering so their variant choices can't drift.
/// Both sides are iterators so neither caller has to collect the arg types.
#[must_use]
pub fn overload_matches<'a, 'b>(
    candidate: impl ExactSizeIterator<Item = &'a ptype::Type<'a>>,
    provided: impl ExactSizeIterator<Item = &'b ptype::Type<'b>>,
) -> bool {
    candidate.len() == provided.len() && candidate.zip(provided).all(|(c, p)| c == p)
}

#[must_use]
pub fn type_from_atom_token_type<'a>(t: &lex::Type) -> ptype::Type<'a> {
    match t {
        lex::Type::S => ptype::Type::Str,
        lex::Type::D => ptype::Type::Double,
        lex::Type::I => ptype::Type::Int,
        lex::Type::True | lex::Type::False => ptype::Type::Bool,
        _ => unreachable!("{:?}", t),
    }
}

#[must_use]
pub fn type_from_lex_type<'a>(t: lex::Type) -> ptype::Type<'a> {
    match t {
        lex::Type::Int => ptype::Type::Int,
        lex::Type::Double => ptype::Type::Double,
        lex::Type::Str => ptype::Type::Str,
        lex::Type::Bool => ptype::Type::Bool,
        lex::Type::Void => ptype::Type::Void,
        _ => unreachable!(),
    }
}

#[must_use]
pub fn type_from_type_expr<'a>(
    ast: &Ast<'a, '_>,
    id: TypeExprId,
    arena: &'a impl Arena,
) -> ptype::Type<'a> {
    match ast.ty(id) {
        TypeExpr::Atom(token) => type_from_lex_type(token.t),
        TypeExpr::Foreign(token) => ptype::Type::Foreign(token.text(ast.src)),
        TypeExpr::Result { ok, err } => ptype::Type::Result(
            arena.alloc(type_from_type_expr(ast, *ok, arena)),
            arena.alloc(err.map_or(ptype::Type::Void, |err| {
                type_from_type_expr(ast, err, arena)
            })),
        ),
        TypeExpr::Array(type_expr) => {
            ptype::Type::Array(arena.alloc(type_from_type_expr(ast, *type_expr, arena)))
        }
        TypeExpr::Record { fields, .. } => ptype::Type::Record(arena.alloc_slice(
            fields.iter().map(|(key, value)| ptype::Field {
                name: key.text(ast.src),
                ty: type_from_type_expr(ast, *value, arena),
            }),
        )),
    }
}
