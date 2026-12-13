use std::collections::HashMap;

use lsp_types::{
    CodeAction, CodeActionKind, CodeActionOrCommand, CodeActionResponse, Range, TextEdit, Uri,
    WorkspaceEdit,
};
use purple_garden_frontend::diagnostic::{Diagnostic as FrontendDiagnostic, Span};

use super::{
    analysis::{DocumentAnalysis, ImportEntry},
    diagnostic::diagnostic_for_lsp,
    source::{range_for_edit, range_for_span},
};

pub(super) fn actions_for(
    uri: Uri,
    source: &str,
    analysis: &DocumentAnalysis,
    request_range: Range,
) -> CodeActionResponse {
    let mut actions: CodeActionResponse = analysis
        .diagnostics
        .iter()
        .filter(|diagnostic| {
            intersects(
                range_for_span(source, diagnostic.primary.span),
                request_range,
            )
        })
        .flat_map(|diagnostic| actions_for_diagnostic(uri.clone(), source, diagnostic))
        .collect();
    actions.extend(merge_imports(uri, source, &analysis.imports, request_range));
    actions
}

/// Merges all top level imports into a single grouped import at the position of the first one
fn merge_imports(
    uri: Uri,
    source: &str,
    imports: &[ImportEntry],
    request_range: Range,
) -> Option<CodeActionOrCommand> {
    // imports from an appended extern.garden lie past the end of the document
    let imports = imports
        .iter()
        .filter(|import| import.span.start + import.span.len <= source.len())
        .collect::<Vec<_>>();
    if imports.len() < 2
        || !imports
            .iter()
            .any(|import| intersects(range_for_edit(source, import.span), request_range))
    {
        return None;
    }

    let mut pkgs: Vec<&str> = Vec::new();
    for pkg in imports.iter().flat_map(|import| &import.pkgs) {
        if !pkgs.contains(&pkg.as_str()) {
            pkgs.push(pkg);
        }
    }
    let pkgs = pkgs
        .iter()
        .map(|pkg| format!("\"{pkg}\""))
        .collect::<Vec<_>>()
        .join(" ");
    let merged = format!("import ({pkgs})");

    let mut edits = vec![TextEdit::new(
        range_for_edit(source, imports[0].span),
        merged,
    )];
    edits.extend(imports[1..].iter().map(|import| {
        TextEdit::new(
            range_for_edit(source, line_span(source, import.span)),
            String::new(),
        )
    }));

    Some(CodeActionOrCommand::CodeAction(CodeAction {
        title: format!("Merge imports {pkgs}"),
        kind: Some(CodeActionKind::REFACTOR_REWRITE),
        diagnostics: None,
        edit: Some(workspace_edit(uri, edits)),
        command: None,
        is_preferred: None,
        disabled: None,
        data: None,
    }))
}

/// Widens span to its whole line (including the newline) if nothing else is on it
fn line_span(source: &str, span: Span) -> Span {
    let bytes = source.as_bytes();
    let end = span.start + span.len;
    let line_start = bytes[..span.start]
        .iter()
        .rposition(|&b| b == b'\n')
        .map_or(0, |idx| idx + 1);
    let line_end = bytes[end..]
        .iter()
        .position(|&b| b == b'\n')
        .map_or(bytes.len(), |idx| end + idx + 1);
    let blank = |b: &[u8]| {
        b.iter()
            .all(|&b| b == b' ' || b == b'\t' || b == b'\r' || b == b'\n')
    };
    if blank(&bytes[line_start..span.start]) && blank(&bytes[end..line_end]) {
        Span::new(line_start, line_end - line_start)
    } else {
        span
    }
}

fn actions_for_diagnostic(
    uri: Uri,
    source: &str,
    diagnostic: &FrontendDiagnostic,
) -> Vec<CodeActionOrCommand> {
    diagnostic
        .helps
        .iter()
        .filter_map(|help| {
            let replacement = help.replacement.as_ref()?;
            Some(CodeActionOrCommand::CodeAction(CodeAction {
                title: help.message.clone(),
                kind: Some(CodeActionKind::QUICKFIX),
                diagnostics: Some(vec![diagnostic_for_lsp(diagnostic, source)]),
                edit: Some(workspace_edit(
                    uri.clone(),
                    vec![TextEdit::new(
                        range_for_edit(source, replacement.span),
                        replacement.text.clone(),
                    )],
                )),
                command: None,
                is_preferred: Some(true),
                disabled: None,
                data: None,
            }))
        })
        .collect()
}

fn workspace_edit(uri: Uri, edits: Vec<TextEdit>) -> WorkspaceEdit {
    WorkspaceEdit {
        changes: Some(HashMap::from([(uri, edits)])),
        document_changes: None,
        change_annotations: None,
    }
}

fn intersects(lhs: Range, rhs: Range) -> bool {
    position_le(lhs.start, rhs.end) && position_le(rhs.start, lhs.end)
}

fn position_le(lhs: lsp_types::Position, rhs: lsp_types::Position) -> bool {
    lhs.line < rhs.line || (lhs.line == rhs.line && lhs.character <= rhs.character)
}

#[cfg(test)]
mod tests {
    use lsp_types::{CodeActionOrCommand, Position, Range, Uri};

    use crate::lsp::{analysis::DocumentState, source::apply_content_changes};

    fn merged(text: &str, line: u32) -> Option<(String, String)> {
        let uri: Uri = "file:///test.garden".parse().unwrap();
        let state = DocumentState::analyze(None, text.to_owned());
        let pos = Position { line, character: 0 };
        let actions = state.code_actions(uri.clone(), Range::new(pos, pos));
        let action = actions.into_iter().find_map(|action| match action {
            CodeActionOrCommand::CodeAction(action)
                if action.title.starts_with("Merge imports") =>
            {
                Some(action)
            }
            _ => None,
        })?;
        let title = action.title;
        let mut edits = action.edit?.changes?.remove(&uri)?;
        edits.sort_by_key(|edit| {
            std::cmp::Reverse((edit.range.start.line, edit.range.start.character))
        });
        let mut out = text.to_owned();
        apply_content_changes(
            &mut out,
            edits
                .into_iter()
                .map(|edit| lsp_types::TextDocumentContentChangeEvent {
                    range: Some(edit.range),
                    range_length: None,
                    text: edit.new_text,
                })
                .collect(),
        );
        Some((title, out))
    }

    #[test]
    fn merges_single_imports() {
        assert_eq!(
            merged(
                "import \"io\"\nimport \"str\"\nimport \"result\"\n\nio.println(1)\n",
                1
            ),
            Some((
                "Merge imports \"io\" \"str\" \"result\"".to_owned(),
                "import (\"io\" \"str\" \"result\")\n\nio.println(1)\n".to_owned()
            ))
        );
    }

    #[test]
    fn merges_grouped_imports_and_dedups() {
        assert_eq!(
            merged(
                "import (\"io\" \"str\")\nimport \"io\"\nimport (\"result\")\n",
                0
            ),
            Some((
                "Merge imports \"io\" \"str\" \"result\"".to_owned(),
                "import (\"io\" \"str\" \"result\")\n".to_owned()
            ))
        );
    }

    #[test]
    fn no_merge_for_single_import_or_outside_imports() {
        assert_eq!(merged("import (\"io\" \"str\")\nio.println(1)\n", 0), None);
        assert_eq!(
            merged("import \"io\"\nimport \"str\"\nio.println(1)\n", 2),
            None
        );
    }
}
