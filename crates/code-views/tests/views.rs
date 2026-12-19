//! UI integration tests of the Structure and Problems views: real views
//! beside real file editors in a headless window, a fake language service
//! for the symbols, driven by keys.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use code_views::{ProblemsView, StructureView};
use editor::FileEditor;
use gpui_kit::base::input::{Diagnostic, DiagnosticSeverity, Position};
use gpui_kit::prelude::*;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    Context, Entity, Focusable as _, IntoElement, Render, SharedString, TestAppContext,
    VisualTestContext, Window, div,
};
use lang_api::lsp_types::{self, DocumentSymbol, DocumentSymbolResponse, SymbolKind};
use lang_api::{
    Capability, DocumentChange, DocumentId, DocumentSnapshot, LangFuture, LanguageService,
    ServicePriority, ServiceRegistry,
};

const MAIN: &str = "/project/src/main.rs";
const OTHER: &str = "/project/src/other.rs";
const NOTES: &str = "/project/notes.txt";

const MAIN_TEXT: &str = "\
struct Store {
    name: String,
}

impl Store {
    fn new() -> Self {
        todo!()
    }

    fn len(&self) -> usize {
        0
    }
}
";

const OTHER_TEXT: &str = "fn helper() {}\n";

fn range(start: (u32, u32), end: (u32, u32)) -> lsp_types::Range {
    lsp_types::Range::new(
        lsp_types::Position::new(start.0, start.1),
        lsp_types::Position::new(end.0, end.1),
    )
}

#[allow(deprecated)]
fn symbol(
    name: &str,
    kind: SymbolKind,
    detail: Option<&str>,
    whole: lsp_types::Range,
    name_at: (u32, u32),
    children: Vec<DocumentSymbol>,
) -> DocumentSymbol {
    DocumentSymbol {
        name: name.to_owned(),
        detail: detail.map(str::to_owned),
        kind,
        tags: None,
        deprecated: None,
        range: whole,
        selection_range: range(name_at, (name_at.0, name_at.1 + name.len() as u32)),
        children: (!children.is_empty()).then_some(children),
    }
}

/// Answers document symbols from a per-file table.
#[derive(Default)]
struct FakeSymbols {
    symbols: Mutex<HashMap<String, Vec<DocumentSymbol>>>,
}

impl FakeSymbols {
    fn with_fixture() -> Self {
        let main = vec![
            symbol(
                "Store",
                SymbolKind::STRUCT,
                None,
                range((0, 0), (2, 1)),
                (0, 7),
                vec![symbol(
                    "name",
                    SymbolKind::FIELD,
                    Some("String"),
                    range((1, 4), (1, 17)),
                    (1, 4),
                    vec![],
                )],
            ),
            symbol(
                "impl Store",
                SymbolKind::OBJECT,
                None,
                range((4, 0), (12, 1)),
                (4, 5),
                vec![
                    symbol(
                        "new",
                        SymbolKind::FUNCTION,
                        Some("fn() -> Self"),
                        range((5, 4), (7, 5)),
                        (5, 7),
                        vec![],
                    ),
                    symbol(
                        "len",
                        SymbolKind::METHOD,
                        Some("fn(&self) -> usize"),
                        range((9, 4), (11, 5)),
                        (9, 7),
                        vec![],
                    ),
                ],
            ),
        ];
        let other = vec![symbol(
            "helper",
            SymbolKind::FUNCTION,
            Some("fn()"),
            range((0, 0), (0, 14)),
            (0, 3),
            vec![],
        )];
        Self {
            symbols: Mutex::new(HashMap::from([
                (MAIN.to_owned(), main),
                (OTHER.to_owned(), other),
            ])),
        }
    }
}

impl LanguageService for FakeSymbols {
    fn id(&self) -> SharedString {
        "fake-symbols".into()
    }

    fn supports(&self, capability: Capability) -> bool {
        capability == Capability::DocumentSymbols
    }

    fn open_document(&self, _: &DocumentSnapshot) -> Result<()> {
        Ok(())
    }

    fn change_document(&self, _: &DocumentId, _: &DocumentChange) -> Result<()> {
        Ok(())
    }

    fn close_document(&self, _: &DocumentId) -> Result<()> {
        Ok(())
    }

    fn document_symbols(
        &self,
        document: &DocumentId,
    ) -> LangFuture<Option<DocumentSymbolResponse>> {
        let path = document.to_path().unwrap().to_string_lossy().into_owned();
        let symbols = self.symbols.lock().unwrap().get(&path).cloned();
        Box::pin(futures::future::ready(Ok(
            symbols.map(DocumentSymbolResponse::Nested)
        )))
    }
}

/// Two editors and both views, as a window would hold them.
struct Host {
    main: Entity<FileEditor>,
    other: Entity<FileEditor>,
    notes: Entity<FileEditor>,
    structure: Entity<StructureView>,
    problems: Entity<ProblemsView>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_row()
            .child(div().w_1_3().h_full().child(self.main.clone()))
            .child(div().w_1_3().h_full().child(self.structure.clone()))
            .child(div().w_1_3().h_full().child(self.problems.clone()))
    }
}

fn open(cx: &mut TestAppContext) -> (Entity<Host>, &mut VisualTestContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        ij_theme::init(cx);
        actions::init(cx);
        ij_ui::init(cx);
        editor::init(cx);
        ServiceRegistry::global_mut(cx).register(
            "rust".into(),
            ServicePriority::LSP,
            Arc::new(FakeSymbols::with_fixture()),
        );
    });
    let (host, cx) = cx.add_window_view(|window, cx| {
        let editor = |path: &str, text: &str, window: &mut Window, cx: &mut Context<Host>| {
            let path = PathBuf::from(path);
            let text = text.to_owned();
            cx.new(|cx| FileEditor::from_text(Some(path), &text, window, cx))
        };
        Host {
            main: editor(MAIN, MAIN_TEXT, window, cx),
            other: editor(OTHER, OTHER_TEXT, window, cx),
            notes: editor(NOTES, "just text\n", window, cx),
            structure: cx.new(|cx| StructureView::new(window, cx)),
            problems: cx.new(|cx| ProblemsView::new(window, cx)),
        }
    });
    cx.run_until_parked();
    (host, cx)
}

fn structure_labels(host: &Entity<Host>, cx: &mut VisualTestContext) -> Vec<String> {
    host.read_with(cx, |host, cx| {
        let tree = host.structure.read(cx).tree().read(cx);
        tree.visible_nodes()
            .map(|node| tree.node(node).unwrap().label().to_string())
            .collect()
    })
}

fn problem_labels(host: &Entity<Host>, cx: &mut VisualTestContext) -> Vec<String> {
    host.read_with(cx, |host, cx| {
        let tree = host.problems.read(cx).tree().read(cx);
        tree.visible_nodes()
            .map(|node| {
                let node = tree.node(node).unwrap();
                match node.secondary_text() {
                    Some(secondary) => format!("{} {secondary}", node.label()),
                    None => node.label().to_string(),
                }
            })
            .collect()
    })
}

fn press(key: &str, cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.press(key, cx));
    cx.run_until_parked();
}

#[gpui_kit::test]
async fn structure_shows_symbols_and_enter_moves_the_caret(cx: &mut TestAppContext) {
    let (host, cx) = open(cx);
    let (main, structure) =
        host.read_with(cx, |host, _| (host.main.clone(), host.structure.clone()));
    structure.update(cx, |view, cx| view.set_editor(Some(main.clone()), cx));
    cx.run_until_parked();
    assert_eq!(
        structure_labels(&host, cx),
        ["main.rs", "Store", "name", "impl Store", "new", "len"],
        "the file and its top-level symbols open, in source order"
    );
    let detail = structure.read_with(cx, |view, cx| {
        let tree = view.tree().read(cx);
        let len = tree.visible_nodes().last().unwrap().clone();
        tree.node(&len).unwrap().secondary_text().cloned()
    });
    assert_eq!(detail.as_deref(), Some("fn(&self) -> usize"));

    // Select `len` without navigating, then Enter.
    structure.update(cx, |view, cx| view.set_navigate_on_select(false, cx));
    let tree = structure.read_with(cx, |view, _| view.tree().clone());
    cx.update(|window, cx| {
        let len = tree.read(cx).visible_nodes().last().unwrap().clone();
        tree.update(cx, |tree, cx| tree.select(&len, cx));
        let focus = tree.read(cx).focus_handle().clone();
        window.focus(&focus, cx);
    });
    cx.run_until_parked();
    assert_eq!(main.read_with(cx, |editor, _| editor.caret()), (1, 1));
    press("enter", cx);
    assert_eq!(
        main.read_with(cx, |editor, _| editor.caret()),
        (10, 8),
        "the caret is on the name of `len`"
    );
    let focused = cx.update(|window, cx| main.read(cx).focus_handle(cx).is_focused(window));
    assert!(focused, "Enter focuses the editor");

    // Enter on a symbol with children navigates too, instead of folding it.
    cx.update(|window, cx| {
        let store = tree.read(cx).visible_nodes().nth(1).unwrap().clone();
        tree.update(cx, |tree, cx| tree.select(&store, cx));
        let focus = tree.read(cx).focus_handle().clone();
        window.focus(&focus, cx);
    });
    press("enter", cx);
    assert_eq!(main.read_with(cx, |editor, _| editor.caret()), (1, 8));
    assert_eq!(structure_labels(&host, cx).len(), 6, "nothing collapsed");
}

#[gpui_kit::test]
async fn structure_follows_the_active_file(cx: &mut TestAppContext) {
    let (host, cx) = open(cx);
    let (main, other, notes, structure) = host.read_with(cx, |host, _| {
        (
            host.main.clone(),
            host.other.clone(),
            host.notes.clone(),
            host.structure.clone(),
        )
    });
    structure.update(cx, |view, cx| view.set_editor(Some(main), cx));
    cx.run_until_parked();
    assert_eq!(structure_labels(&host, cx)[0], "main.rs");

    structure.update(cx, |view, cx| view.set_editor(Some(other), cx));
    cx.run_until_parked();
    assert_eq!(structure_labels(&host, cx), ["other.rs", "helper"]);

    // A file no service understands shows nothing.
    structure.update(cx, |view, cx| view.set_editor(Some(notes), cx));
    cx.run_until_parked();
    assert!(structure_labels(&host, cx).is_empty());
    assert!(structure.read_with(cx, |view, cx| view.tree().read(cx).delegate().is_empty()));

    structure.update(cx, |view, cx| view.set_editor(None, cx));
    cx.run_until_parked();
    assert!(structure_labels(&host, cx).is_empty());
}

#[gpui_kit::test]
async fn structure_sorts_and_selects_the_symbol_under_the_caret(cx: &mut TestAppContext) {
    let (host, cx) = open(cx);
    let (main, structure) =
        host.read_with(cx, |host, _| (host.main.clone(), host.structure.clone()));
    structure.update(cx, |view, cx| view.set_editor(Some(main.clone()), cx));
    cx.run_until_parked();

    structure.update(cx, |view, cx| view.set_sorted_alphabetically(true, cx));
    assert_eq!(
        structure_labels(&host, cx),
        ["main.rs", "impl Store", "len", "new", "Store", "name"]
    );

    structure.update(cx, |view, cx| view.set_follow_caret(true, cx));
    let caret = MAIN_TEXT.find("todo!").unwrap();
    main.update(cx, |editor, cx| editor.select(caret..caret, cx));
    cx.run_until_parked();
    let selected = structure.read_with(cx, |view, cx| {
        let tree = view.tree().read(cx);
        tree.selection()
            .iter()
            .map(|node| tree.node(node).unwrap().label().to_string())
            .collect::<Vec<_>>()
    });
    assert_eq!(selected, ["new"]);
    assert_eq!(
        main.read_with(cx, |editor, _| editor.caret()),
        (7, 9),
        "selecting from the caret does not move it"
    );
}

#[gpui_kit::test]
async fn structure_refreshes_after_edits_settle(cx: &mut TestAppContext) {
    let (host, cx) = open(cx);
    let (other, structure) =
        host.read_with(cx, |host, _| (host.other.clone(), host.structure.clone()));
    let service = Arc::new(FakeSymbols::with_fixture());
    let lookup = service.clone();
    structure.update(cx, |view, cx| {
        view.set_service_lookup(move |_, _| Some(lookup.clone()), cx);
        view.set_editor(Some(other.clone()), cx);
    });
    cx.run_until_parked();
    assert_eq!(structure_labels(&host, cx), ["other.rs", "helper"]);

    service.symbols.lock().unwrap().insert(
        OTHER.to_owned(),
        vec![
            symbol(
                "helper",
                SymbolKind::FUNCTION,
                None,
                range((0, 0), (0, 14)),
                (0, 3),
                vec![],
            ),
            symbol(
                "added",
                SymbolKind::FUNCTION,
                None,
                range((1, 0), (1, 13)),
                (1, 3),
                vec![],
            ),
        ],
    );
    cx.update(|window, cx| {
        let end = OTHER_TEXT.len();
        other.update(cx, |editor, cx| editor.select(end..end, cx));
        let state = other.read(cx).editor_state().clone();
        state.update(cx, |state, cx| state.insert("x", window, cx));
    });
    cx.run_until_parked();
    let typed = other.read_with(cx, |editor, cx| {
        editor.editor_state().read(cx).text().to_string()
    });
    assert_eq!(typed, "fn helper() {}\nx");
    assert_eq!(
        structure_labels(&host, cx),
        ["other.rs", "helper"],
        "typing does not ask at once"
    );
    cx.executor().advance_clock(Duration::from_millis(300));
    cx.run_until_parked();
    assert_eq!(structure_labels(&host, cx), ["other.rs", "helper", "added"]);
}

fn diagnostic(
    start: (u32, u32),
    end: (u32, u32),
    severity: DiagnosticSeverity,
    message: &str,
) -> Diagnostic {
    Diagnostic::new(
        Position::new(start.0, start.1)..Position::new(end.0, end.1),
        message.to_owned(),
    )
    .with_severity(severity)
}

#[gpui_kit::test]
async fn problems_follow_the_editor_and_enter_navigates(cx: &mut TestAppContext) {
    let (host, cx) = open(cx);
    let (main, problems) = host.read_with(cx, |host, _| (host.main.clone(), host.problems.clone()));
    assert_eq!(
        problems
            .read_with(cx, |view, cx| view.empty_text(cx))
            .as_deref(),
        Some("Open file in editor to see problems")
    );
    problems.update(cx, |view, cx| view.set_editor(Some(main.clone()), cx));
    cx.run_until_parked();
    assert_eq!(
        problems
            .read_with(cx, |view, cx| view.empty_text(cx))
            .as_deref(),
        Some("No problems in main.rs")
    );
    assert!(problem_labels(&host, cx).is_empty());

    main.update(cx, |editor, cx| {
        editor.set_diagnostics(
            [
                diagnostic(
                    (9, 7),
                    (9, 10),
                    DiagnosticSeverity::Warning,
                    "method `len` is never used",
                ),
                diagnostic(
                    (6, 8),
                    (6, 15),
                    DiagnosticSeverity::Error,
                    "mismatched types",
                ),
                diagnostic((1, 4), (1, 8), DiagnosticSeverity::Hint, "a hint"),
            ],
            cx,
        )
    });
    cx.run_until_parked();
    let labels = problem_labels(&host, cx);
    assert_eq!(labels.len(), 3, "hints are not problems: {labels:?}");
    assert!(labels[0].starts_with("main.rs "));
    assert!(labels[0].ends_with("2 problems"));
    assert_eq!(
        labels[1..],
        ["mismatched types :7", "method `len` is never used :10"],
        "errors first"
    );
    assert_eq!(problems.read_with(cx, |view, cx| view.count(cx)), 2);
    assert_eq!(problems.read_with(cx, |view, cx| view.empty_text(cx)), None);

    // Enter on the warning moves the caret there and focuses the editor.
    let tree = problems.read_with(cx, |view, _| view.tree().clone());
    cx.update(|window, cx| {
        let warning = tree.read(cx).visible_nodes().nth(2).unwrap().clone();
        tree.update(cx, |tree, cx| tree.select(&warning, cx));
        let focus = tree.read(cx).focus_handle().clone();
        window.focus(&focus, cx);
    });
    press("enter", cx);
    assert_eq!(main.read_with(cx, |editor, _| editor.caret()), (10, 8));
    let focused = cx.update(|window, cx| main.read(cx).focus_handle(cx).is_focused(window));
    assert!(focused);

    // New diagnostics replace the list.
    main.update(cx, |editor, cx| {
        editor.set_diagnostics(
            [diagnostic(
                (0, 7),
                (0, 12),
                DiagnosticSeverity::Warning,
                "struct `Store` is never constructed",
            )],
            cx,
        )
    });
    cx.run_until_parked();
    let labels = problem_labels(&host, cx);
    assert!(labels[0].ends_with("1 problem"));
    assert_eq!(labels[1..], ["struct `Store` is never constructed :1"]);

    main.update(cx, |editor, cx| editor.set_diagnostics([], cx));
    cx.run_until_parked();
    assert!(problem_labels(&host, cx).is_empty());
    assert_eq!(
        problems
            .read_with(cx, |view, cx| view.empty_text(cx))
            .as_deref(),
        Some("No problems in main.rs")
    );
}

#[gpui_kit::test]
async fn structure_falls_back_to_the_grammars_outline_query(cx: &mut TestAppContext) {
    // A plugin grammar with an `outline.scm` and no language server: the
    // sample `lang-xml` grammar and queries.
    let grammar =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/lang-xml/grammar");
    let read = |name: &str| std::fs::read_to_string(grammar.join(name)).unwrap();
    let wasm = std::fs::read(grammar.join("tree-sitter-xml.wasm")).unwrap();
    editor::register_wasm_grammar("xml-structure", "xml", &wasm, &read("highlights.scm")).unwrap();
    editor::register_language_queries(
        "xml-structure",
        editor::LanguageQuerySources::new().outline(read("outline.scm")),
    )
    .unwrap();
    let (host, cx) = open(cx);
    cx.update(|_, cx| {
        lang_api::LanguageRegistry::global_mut(cx).register(
            lang_api::LanguageConfig::new("xml-structure", "XML")
                .extensions(["xml-structure"])
                .grammar("xml-structure"),
        );
    });
    let (structure, xml) = host.update_in(cx, |host, window, cx| {
        let text = "<project>\n  <name>demo</name>\n  <build/>\n</project>\n";
        let xml = cx.new(|cx| {
            FileEditor::from_text(Some("/ws/pom.xml-structure".into()), text, window, cx)
        });
        // Shown, so the engine parses it.
        host.main = xml.clone();
        cx.notify();
        (host.structure.clone(), xml)
    });
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    cx.run_until_parked();
    structure.update(cx, |view, cx| view.set_editor(Some(xml), cx));
    cx.run_until_parked();
    assert_eq!(
        structure_labels(&host, cx),
        ["pom.xml-structure", "project", "name", "build"]
    );
}
