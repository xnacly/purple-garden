use std::collections::HashMap;

use lsp_types::CompletionItemKind;
use purple_garden_allocators::bump::BumpAlloc;
use purple_garden_frontend::{
    ast::{Ast, Node, NodeId},
    diagnostic::Span,
    lex,
};
use purple_garden_ir::ptype::Type;
use purple_garden_typecheck::TypecheckOutput;

use super::{
    analysis::{DocumentAnalysis, ImportEntry, PackageDoc, PackageFunctionCompletion},
    completion,
    definition::DefinitionCollector,
    hover::{
        AnalysisHover, add_decl_hover, call_hover, declaration_hover, doc_hover, fn_detail,
        garden_block, ident_hover, import_hover, package_target_hover, type_for_node,
    },
    source::{node_span, token_span, type_expr_span},
};

pub(super) fn collect_frontend_analysis(
    frontend: crate::frontend::FrontendAnalysis<'_, '_>,
    analysis: &mut DocumentAnalysis,
) {
    if let Some(ast) = frontend.ast {
        collect_imports(ast, analysis);
    }
    if let (Some(ast), Some(typecheck)) = (frontend.ast, frontend.typecheck) {
        collect_package_docs(ast, analysis);
        for &root in ast.roots {
            collect_node(ast, typecheck, root, analysis);
        }
        analysis.definitions = DefinitionCollector::collect(ast);
        analysis.add_reference_doc_hovers();
    }
    analysis.diagnostics = frontend.diagnostics.to_vec();
}

fn collect_imports(ast: &Ast<'_, '_>, analysis: &mut DocumentAnalysis) {
    for &root in ast.roots {
        let Node::Import { src, pkgs, .. } = ast.node(root) else {
            continue;
        };
        let start = src.start as usize;
        let keyword_end = start + src.len as usize;
        let mut end = pkgs
            .last()
            .map_or(keyword_end, |pkg| pkg.start as usize + pkg.len as usize);
        // grouped imports end at their closing paren, single imports at their only package
        if ast.src[keyword_end..]
            .iter()
            .find(|b| !b.is_ascii_whitespace())
            == Some(&b'(')
            && let Some(idx) = ast.src[end..].iter().position(|&b| b == b')')
        {
            end += idx + 1;
        }
        analysis.imports.push(ImportEntry {
            span: Span::new(start, end - start),
            pkgs: pkgs
                .iter()
                .map(|pkg| pkg.text(ast.src).to_owned())
                .collect(),
        });
    }
}

fn collect_package_docs(ast: &Ast<'_, '_>, analysis: &mut DocumentAnalysis) {
    for &root in ast.roots {
        let Node::Extern {
            docs, name, fns, ..
        } = ast.node(root)
        else {
            continue;
        };
        let pkg_name = name.text(ast.src);
        let detail = format!("extern {}", name.text(ast.src));
        let hover = if docs.is_empty() {
            garden_block(detail)
        } else {
            doc_hover(ast, &detail, docs)
        };

        let mut functions = HashMap::new();
        let mut completions = HashMap::new();
        for fun in *fns {
            let detail = fn_detail(ast, &fun.name, fun.args, fun.return_type);
            let query = format!("{}.{}", pkg_name, fun.name.text(ast.src));
            functions.insert(
                fun.name.text(ast.src).to_owned(),
                declaration_hover(ast, &detail, fun.docs, &query),
            );
            let documentation = Some(if fun.docs.is_empty() {
                completion::garden_block(&detail)
            } else {
                doc_hover(ast, &detail, fun.docs)
            });
            completions.insert(
                fun.name.text(ast.src).to_owned(),
                PackageFunctionCompletion {
                    detail,
                    documentation,
                },
            );
        }

        analysis.package_docs.insert(
            pkg_name.to_owned(),
            PackageDoc {
                hover,
                functions,
                completions,
            },
        );
    }
}

fn collect_node(
    ast: &Ast<'_, '_>,
    typecheck: &TypecheckOutput<'_, &BumpAlloc>,
    node_id: NodeId,
    analysis: &mut DocumentAnalysis,
) {
    let node = ast.node(node_id);
    // declarations are typed for the checker's own bookkeeping, hovering them shows their
    // signature instead
    if !matches!(
        node,
        Node::Fn { .. } | Node::Import { .. } | Node::Extern { .. } | Node::Let { .. }
    ) && let (Some(span), Some(ty)) = (
        node_span(ast, node_id),
        type_for_node(ast, typecheck, node_id),
    ) {
        analysis.add_garden_hover(span, ty);
    }

    match node {
        Node::Fn {
            docs,
            name,
            args,
            return_type,
            body,
            ..
        } => {
            let detail = fn_detail(ast, name, args, *return_type);
            add_decl_hover(ast, analysis, token_span(name), detail.clone(), docs);
            analysis.add_completion(
                name.text(ast.src),
                CompletionItemKind::FUNCTION,
                Some(detail),
            );
            let types = BumpAlloc::new();
            for (name, ty) in *args {
                let ty = purple_garden_frontend::type_from_type_expr(ast, *ty, &types);
                let detail = format!("{}: {}", name.text(ast.src), ty);
                analysis.add_garden_hover(token_span(name), detail.clone());
                analysis.add_completion(
                    name.text(ast.src),
                    CompletionItemKind::VARIABLE,
                    Some(detail),
                );
                analysis.add_record_completion(name.text(ast.src), &ty);
            }
            collect_nodes(ast, typecheck, body, analysis);
        }
        Node::Let { name, rhs, .. } if name.t == lex::Type::Underscore => {
            collect_node(ast, typecheck, *rhs, analysis);
        }
        Node::Let {
            docs, name, rhs, ..
        } => {
            let ty = type_for_node(ast, typecheck, *rhs).unwrap_or_else(|| "unknown".to_owned());
            let detail = format!("{}: {}", name.text(ast.src), ty);
            add_decl_hover(ast, analysis, token_span(name), detail.clone(), docs);
            analysis.add_completion(
                name.text(ast.src),
                CompletionItemKind::VARIABLE,
                Some(detail),
            );
            if let Some(ty) = ty_for_node(ast, typecheck, *rhs) {
                analysis.add_record_completion(name.text(ast.src), ty);
            }
            collect_node(ast, typecheck, *rhs, analysis);
        }
        Node::Field { target, name, .. } => {
            if let Some((span, detail)) = package_target_hover(ast, *target, analysis) {
                analysis.add_resolved_markdown_hover(span, detail);
            }
            if let Some(ty) = type_for_node(ast, typecheck, node_id) {
                analysis
                    .add_garden_hover(token_span(name), format!(".{}: {}", name.text(ast.src), ty));
            }
            collect_node(ast, typecheck, *target, analysis);
        }
        Node::Index { target, index, .. } => {
            collect_node(ast, typecheck, *target, analysis);
            collect_node(ast, typecheck, *index, analysis);
        }
        Node::Cast { lhs, rhs, .. } => {
            collect_node(ast, typecheck, *lhs, analysis);
            analysis.add_garden_hover(
                type_expr_span(ast, *rhs),
                ast.type_display(*rhs).to_string(),
            );
        }
        Node::Bin { lhs, rhs, .. } => collect_nodes(ast, typecheck, &[*lhs, *rhs], analysis),
        Node::Unary { rhs, .. } | Node::Try { rhs, .. } => {
            collect_node(ast, typecheck, *rhs, analysis);
        }
        Node::Ok { value, .. } | Node::Err { value, .. } => {
            if let Some(value) = value {
                collect_node(ast, typecheck, *value, analysis);
            }
        }
        Node::Array { members, .. } => collect_nodes(ast, typecheck, members, analysis),
        Node::Record { fields, .. } => {
            for (field, value) in *fields {
                if let Some(ty) = type_for_node(ast, typecheck, *value) {
                    analysis.add_garden_hover(
                        token_span(field),
                        format!("{}: {}", field.text(ast.src), ty),
                    );
                }
                collect_node(ast, typecheck, *value, analysis);
            }
        }
        Node::Match { cases, default, .. } => {
            for &((_, condition), body) in *cases {
                collect_node(ast, typecheck, condition, analysis);
                collect_nodes(ast, typecheck, body, analysis);
            }
            collect_nodes(ast, typecheck, default.1, analysis);
        }
        Node::Call { target, args, .. } => {
            if let Some(hover) = call_hover(ast, *target, analysis) {
                analysis.add_hover(hover);
            }
            collect_node(ast, typecheck, *target, analysis);
            collect_nodes(ast, typecheck, args, analysis);
        }
        Node::Import { pkgs, .. } => {
            for pkg in *pkgs {
                analysis.add_imported_package(pkg.text(ast.src));
                if let Some(detail) = import_hover(ast, pkg, analysis) {
                    analysis.add_resolved_markdown_hover(token_span(pkg), detail);
                }
            }
        }
        Node::Extern {
            docs, name, fns, ..
        } => {
            let detail = format!("extern {}", name.text(ast.src));
            add_decl_hover(ast, analysis, token_span(name), detail, docs);
            for fun in *fns {
                let detail = fn_detail(ast, &fun.name, fun.args, fun.return_type);
                add_decl_hover(
                    ast,
                    analysis,
                    token_span(&fun.name),
                    detail.clone(),
                    fun.docs,
                );
                analysis.add_completion(
                    fun.name.text(ast.src),
                    CompletionItemKind::FUNCTION,
                    Some(detail),
                );
                for (arg, ty) in fun.args {
                    analysis.add_garden_hover(
                        token_span(arg),
                        format!("{}: {}", arg.text(ast.src), ast.type_display(*ty)),
                    );
                }
            }
        }
        Node::Ident { name, .. } => {
            if let Some(hover) = ident_hover(ast, typecheck, node_id, name) {
                analysis.add_hover(AnalysisHover {
                    span: token_span(name),
                    markup: hover,
                });
            }
        }
        Node::Atom { .. } => {}
    }
}

fn ty_for_node<'a>(
    ast: &Ast<'a, '_>,
    typecheck: &'a TypecheckOutput<'a, &'a BumpAlloc>,
    node_id: NodeId,
) -> Option<&'a Type<'a>> {
    typecheck.types.get(ast.value_id(node_id))
}

fn collect_nodes(
    ast: &Ast<'_, '_>,
    typecheck: &TypecheckOutput<'_, &BumpAlloc>,
    nodes: &[NodeId],
    analysis: &mut DocumentAnalysis,
) {
    for &node in nodes {
        collect_node(ast, typecheck, node, analysis);
    }
}
