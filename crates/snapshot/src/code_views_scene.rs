//! The `code-views` scene: the composed IDE frame with the Structure tool
//! window on the left and the Problems tool window at the bottom, over the
//! editor sample. A fake language service supplies the symbols rust-analyzer
//! would report; the editor carries an error and a warning.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use code_views::{PROBLEMS_TOOL_WINDOW, STRUCTURE_TOOL_WINDOW};
use editor::FileEditorEvent;
use gpui_kit::base::input::{Diagnostic, DiagnosticSeverity, Position};
use gpui_kit::{AnyView, App, Focusable as _, SharedString, Window};
use intelicraft::{AppOptions, Intelicraft};
use lang_api::{
    Capability, DocumentChange, DocumentId, DocumentSnapshot, LangFuture, LanguageService,
    ServicePriority, ServiceRegistry,
};
use lsp_types::{DocumentSymbol, DocumentSymbolResponse, SymbolKind};

/// The file in the editor.
const STORE_RS: &str = include_str!("../fixtures/editor_sample.rs.txt");

const FILES: &[(&str, &str)] = &[
    (
        "Cargo.toml",
        "[package]\nname = \"inventory\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    ),
    ("src/main.rs", "mod store;\n\nfn main() {}\n"),
    ("src/store.rs", STORE_RS),
];

fn write_fixture() -> std::io::Result<PathBuf> {
    let root = std::env::temp_dir()
        .join("intelicraft-snapshot-code-views")
        .join("inventory");
    if root.exists() {
        fs::remove_dir_all(&root)?;
    }
    for (path, text) in FILES {
        let file = root.join(path);
        if let Some(dir) = file.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(file, text)?;
    }
    root.canonicalize()
}

/// The zero-based line and column of `needle` on the first line holding
/// it.
fn locate(needle: &str) -> (u32, u32) {
    STORE_RS
        .lines()
        .enumerate()
        .find_map(|(row, line)| line.find(needle).map(|col| (row as u32, col as u32)))
        .unwrap_or_else(|| panic!("{needle:?} is not in the sample"))
}

/// A symbol named `name` whose declaration starts on the line of `start`,
/// ends on the next line holding `end` (or equal to it, for a closing
/// brace), and whose name is at `name_at`.
#[allow(deprecated)]
fn symbol(
    name: &str,
    kind: SymbolKind,
    detail: Option<&str>,
    start: &str,
    end: &str,
    name_at: &str,
    children: Vec<DocumentSymbol>,
) -> DocumentSymbol {
    let (start_line, _) = locate(start);
    let end_line = STORE_RS
        .lines()
        .enumerate()
        .skip(start_line as usize)
        .find_map(|(row, line)| {
            // A closing brace ends the block at its own indent.
            let found = if end.trim() == "}" {
                line == end
            } else {
                line.contains(end)
            };
            found.then_some(row as u32)
        })
        .expect("the end of the symbol");
    let (name_line, name_col) = locate(name_at);
    let name_col = name_col
        + name_at
            .find(name.split(' ').next_back().unwrap())
            .unwrap_or(0) as u32;
    let position = |line, character| lsp_types::Position::new(line, character);
    DocumentSymbol {
        name: name.to_owned(),
        detail: detail.map(str::to_owned),
        kind,
        tags: None,
        deprecated: None,
        range: lsp_types::Range::new(position(start_line, 0), position(end_line + 1, 0)),
        selection_range: lsp_types::Range::new(
            position(name_line, name_col),
            position(name_line, name_col + name.len() as u32),
        ),
        children: (!children.is_empty()).then_some(children),
    }
}

fn field(name: &str, ty: &str, line: &str) -> DocumentSymbol {
    symbol(
        name,
        SymbolKind::FIELD,
        Some(ty),
        line,
        line,
        line,
        Vec::new(),
    )
}

fn method(name: &str, signature: &str, kind: SymbolKind, start: &str) -> DocumentSymbol {
    symbol(
        name,
        kind,
        Some(signature),
        start,
        "    }",
        start,
        Vec::new(),
    )
}

/// The symbols of `store.rs`, as rust-analyzer reports them.
fn store_symbols() -> Vec<DocumentSymbol> {
    vec![
        symbol(
            "MAX_VALUE_LEN",
            SymbolKind::CONSTANT,
            Some("usize"),
            "pub const MAX_VALUE_LEN",
            "pub const MAX_VALUE_LEN",
            "MAX_VALUE_LEN",
            Vec::new(),
        ),
        symbol(
            "Entry",
            SymbolKind::ENUM,
            None,
            "pub enum Entry",
            "}",
            "Entry {",
            vec![
                symbol(
                    "Put",
                    SymbolKind::ENUM_MEMBER,
                    Some("{ key: String, value: Vec<u8> }"),
                    "Put {",
                    "Put {",
                    "Put {",
                    Vec::new(),
                ),
                symbol(
                    "Delete",
                    SymbolKind::ENUM_MEMBER,
                    Some("(String)"),
                    "Delete(String)",
                    "Delete(String)",
                    "Delete(String)",
                    Vec::new(),
                ),
            ],
        ),
        symbol(
            "Store",
            SymbolKind::STRUCT,
            None,
            "pub struct Store",
            "}",
            "Store<'a> {",
            vec![
                field("values", "HashMap<String, Vec<u8>>", "values: HashMap"),
                field("log", "Vec<Entry>", "log: Vec<Entry>"),
                field("name", "&'a str", "name: &'a str"),
            ],
        ),
        symbol(
            "impl<'a> Store<'a>",
            SymbolKind::OBJECT,
            None,
            "impl<'a> Store<'a>",
            "}",
            "impl<'a> Store<'a>",
            vec![
                method(
                    "new",
                    "fn(name: &'a str) -> Self",
                    SymbolKind::FUNCTION,
                    "pub fn new(",
                ),
                method(
                    "put",
                    "fn(&mut self, key: &str, value: &[u8]) -> Result<(), String>",
                    SymbolKind::METHOD,
                    "pub fn put(",
                ),
                method(
                    "delete",
                    "fn(&mut self, key: &str) -> bool",
                    SymbolKind::METHOD,
                    "pub fn delete(",
                ),
                method(
                    "replay",
                    "fn(&self) -> HashMap<String, Vec<u8>>",
                    SymbolKind::METHOD,
                    "pub fn replay(",
                ),
            ],
        ),
        symbol(
            "impl Display for Store<'_>",
            SymbolKind::OBJECT,
            None,
            "impl fmt::Display",
            "}",
            "impl fmt::Display",
            vec![method(
                "fmt",
                "fn(&self, f: &mut Formatter<'_>) -> Result",
                SymbolKind::METHOD,
                "fn fmt(",
            )],
        ),
        symbol(
            "main",
            SymbolKind::FUNCTION,
            Some("fn()"),
            "fn main()",
            "}",
            "main()",
            Vec::new(),
        ),
    ]
}

/// Answers document symbols for the sample.
struct SampleSymbols;

impl LanguageService for SampleSymbols {
    fn id(&self) -> SharedString {
        "snapshot-symbols".into()
    }

    fn supports(&self, capability: Capability) -> bool {
        capability == Capability::DocumentSymbols
    }

    fn open_document(&self, _: &DocumentSnapshot) -> anyhow::Result<()> {
        Ok(())
    }

    fn change_document(&self, _: &DocumentId, _: &DocumentChange) -> anyhow::Result<()> {
        Ok(())
    }

    fn close_document(&self, _: &DocumentId) -> anyhow::Result<()> {
        Ok(())
    }

    fn document_symbols(&self, _: &DocumentId) -> LangFuture<Option<DocumentSymbolResponse>> {
        let symbols = store_symbols();
        Box::pin(async move { Ok(Some(DocumentSymbolResponse::Nested(symbols))) })
    }
}

fn diagnostic(needle: &str, word: &str, severity: DiagnosticSeverity, message: &str) -> Diagnostic {
    let (row, column) = locate(needle);
    let column = column + needle.find(word).expect("word in needle") as u32;
    Diagnostic::new(
        Position::new(row, column)..Position::new(row, column + word.len() as u32),
        message.to_owned(),
    )
    .with_severity(severity)
}

pub fn build(window: &mut Window, cx: &mut App) -> AnyView {
    let root = write_fixture().expect("write the project fixture");
    intelicraft::init(AppOptions::in_memory(), cx);
    ServiceRegistry::global_mut(cx).register(
        "rust".into(),
        ServicePriority::NATIVE,
        Arc::new(SampleSymbols),
    );
    let workspace = intelicraft::project_workspace(&root, window, cx);
    intelicraft::open_file(&workspace, &root.join("src/main.rs"), window, cx);
    let tab = intelicraft::open_file(&workspace, &root.join("src/store.rs"), window, cx);
    let editor = tab.read(cx).editor().clone();

    // Once the file is in the editor: its problems, and the caret in `put`.
    cx.subscribe(&editor, |editor, event: &FileEditorEvent, cx| {
        if let FileEditorEvent::Loaded = event {
            let caret = STORE_RS
                .find("self.log.push(entry)")
                .map_or(0, |offset| offset + "self.log.push(".len());
            editor.update(cx, |editor, cx| {
                editor.set_diagnostics(
                    [
                        diagnostic(
                            "let checksum",
                            "checksum",
                            DiagnosticSeverity::Warning,
                            "unused variable: `checksum`",
                        ),
                        diagnostic(
                            "written += ",
                            "written",
                            DiagnosticSeverity::Error,
                            "cannot find value `written` in this scope",
                        ),
                        diagnostic(
                            "pub fn delete",
                            "delete",
                            DiagnosticSeverity::Info,
                            "method `delete` is never used",
                        ),
                    ],
                    cx,
                );
                editor.select(caret..caret, cx);
            });
        }
    })
    .detach();

    if let Some(session) = Intelicraft::session(window.window_handle(), cx) {
        let structure = session.read(cx).structure_view().clone();
        structure.update(cx, |view, cx| view.set_follow_caret(true, cx));
    }
    let manager = workspace.read(cx).tool_windows().clone();
    manager.update(cx, |manager, cx| {
        manager.show(STRUCTURE_TOOL_WINDOW, window, cx);
        manager.show(PROBLEMS_TOOL_WINDOW, window, cx);
    });
    let focus = editor.read(cx).focus_handle(cx);
    window.defer(cx, move |window, cx| window.focus(&focus, cx));
    workspace.into()
}
