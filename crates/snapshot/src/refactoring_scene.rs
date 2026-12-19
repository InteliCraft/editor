//! The refactoring and code insight scenes, fed by a fake language service
//! over the editor sample:
//!
//! - `rename-inplace`: Shift+F6 on `entry` in `Store::put`: the name
//!   selected and boxed at the caret, its other occurrence highlighted.
//! - `parameter-info`: Ctrl+P in `store.put("answer", b"42")`, on the
//!   second argument.
//! - `intentions`: Alt+Enter on `entry` in `Store::put`: the intentions
//!   popup with rust-analyzer's assists.
//! - `call-hierarchy`: the IDE frame with the Hierarchy tool window on the
//!   callers of `Store::put`.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use actions::RunAction;
use code_views::HIERARCHY_TOOL_WINDOW;
use editor::{FileEditor, FileEditorEvent};
use gpui_kit::base::input::{Rope, RopeExt as _};
use gpui_kit::{AnyView, App, AppContext as _, Focusable as _, SharedString, Window};
use intelicraft::{AppOptions, Intelicraft};
use lang_api::{
    Capability, DocumentChange, DocumentId, DocumentSnapshot, LangFuture, LanguageService,
};
use lsp_types::{
    CallHierarchyIncomingCall, CallHierarchyItem, CodeAction, CodeActionContext, CodeActionKind,
    CodeActionOrCommand, DocumentHighlight, DocumentHighlightKind, ParameterInformation,
    ParameterLabel, Position, PrepareRenameResponse, Range, SignatureHelp, SignatureHelpContext,
    SignatureInformation, SymbolKind,
};

/// About sixty lines of ordinary Rust.
const SAMPLE: &str = include_str!("../fixtures/editor_sample.rs.txt");

fn ready<T: Send + 'static>(value: T) -> LangFuture<T> {
    Box::pin(futures_ready(value))
}

async fn futures_ready<T>(value: T) -> anyhow::Result<T> {
    Ok(value)
}

/// The zero-based line and column of `needle` on the first line holding
/// it, searching from line `from`.
fn locate_from(needle: &str, from: usize) -> (u32, u32) {
    SAMPLE
        .lines()
        .enumerate()
        .skip(from)
        .find_map(|(row, line)| line.find(needle).map(|col| (row as u32, col as u32)))
        .unwrap_or_else(|| panic!("{needle:?} is not in the sample"))
}

fn word(needle: &str, word: &str, from: usize) -> Range {
    let (line, column) = locate_from(needle, from);
    let column = column + needle.find(word).expect("word in needle") as u32;
    Range::new(
        Position::new(line, column),
        Position::new(line, column + word.len() as u32),
    )
}

fn offset(position: Position) -> usize {
    line_offset(&Rope::from(SAMPLE), position)
}

fn line_offset(text: &Rope, position: Position) -> usize {
    text.line_start_offset(position.line as usize) + position.character as usize
}

/// What rust-analyzer would answer over the sample.
struct SampleService;

fn put_item() -> CallHierarchyItem {
    CallHierarchyItem {
        name: "put".to_owned(),
        kind: SymbolKind::METHOD,
        tags: None,
        detail: Some("impl<'a> Store<'a>".to_owned()),
        uri: sample_uri(),
        range: word("pub fn put(", "put", 0),
        selection_range: word("pub fn put(", "put", 0),
        data: None,
    }
}

fn sample_uri() -> lsp_types::Uri {
    lang_api::path_to_uri(&fixture_root().join("src/store.rs")).expect("a file URI")
}

impl LanguageService for SampleService {
    fn id(&self) -> SharedString {
        "snapshot-refactoring".into()
    }

    fn supports(&self, capability: Capability) -> bool {
        matches!(
            capability,
            Capability::Rename
                | Capability::PrepareRename
                | Capability::DocumentHighlight
                | Capability::SignatureHelp
                | Capability::CallHierarchy
                | Capability::CodeActions
        )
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

    fn prepare_rename(
        &self,
        _: &DocumentId,
        _: Position,
    ) -> LangFuture<Option<PrepareRenameResponse>> {
        ready(Some(PrepareRenameResponse::Range(word(
            "self.log.push(entry)",
            "entry",
            0,
        ))))
    }

    fn document_highlight(
        &self,
        _: &DocumentId,
        _: Position,
    ) -> LangFuture<Vec<DocumentHighlight>> {
        let highlight = |range, kind| DocumentHighlight {
            range,
            kind: Some(kind),
        };
        ready(vec![
            highlight(word("let entry", "entry", 0), DocumentHighlightKind::WRITE),
            highlight(
                word("self.log.push(entry)", "entry", 0),
                DocumentHighlightKind::READ,
            ),
        ])
    }

    fn signature_help(
        &self,
        _: &DocumentId,
        _: Position,
        _: Option<SignatureHelpContext>,
    ) -> LangFuture<Option<SignatureHelp>> {
        let parameter = |label: &str| ParameterInformation {
            label: ParameterLabel::Simple(label.to_owned()),
            documentation: None,
        };
        ready(Some(SignatureHelp {
            signatures: vec![SignatureInformation {
                label: "pub fn put(&mut self, key: &str, value: &[u8]) -> Result<(), String>"
                    .to_owned(),
                documentation: None,
                parameters: Some(vec![parameter("key: &str"), parameter("value: &[u8]")]),
                active_parameter: None,
            }],
            active_signature: Some(0),
            active_parameter: Some(1),
        }))
    }

    fn code_actions(
        &self,
        _: &DocumentId,
        _: Range,
        _: CodeActionContext,
    ) -> LangFuture<Vec<CodeActionOrCommand>> {
        let action = |title: &str, kind: CodeActionKind| {
            CodeActionOrCommand::CodeAction(CodeAction {
                title: title.to_owned(),
                kind: Some(kind),
                ..CodeAction::default()
            })
        };
        ready(vec![
            action("Inline variable", CodeActionKind::REFACTOR_INLINE),
            action("Extract into variable", CodeActionKind::REFACTOR_EXTRACT),
            action("Extract into function", CodeActionKind::REFACTOR_EXTRACT),
            action(
                "Add explicit type `Entry`",
                CodeActionKind::REFACTOR_REWRITE,
            ),
            action(
                "Convert to guarded return",
                CodeActionKind::REFACTOR_REWRITE,
            ),
        ])
    }

    fn prepare_call_hierarchy(
        &self,
        _: &DocumentId,
        _: Position,
    ) -> LangFuture<Vec<CallHierarchyItem>> {
        ready(vec![put_item()])
    }

    fn incoming_calls(
        &self,
        item: CallHierarchyItem,
    ) -> LangFuture<Vec<CallHierarchyIncomingCall>> {
        let main = CallHierarchyItem {
            name: "main".to_owned(),
            kind: SymbolKind::FUNCTION,
            tags: None,
            detail: Some("inventory".to_owned()),
            uri: sample_uri(),
            range: word("fn main()", "main", 0),
            selection_range: word("fn main()", "main", 0),
            data: None,
        };
        ready(match item.name.as_str() {
            "put" => vec![CallHierarchyIncomingCall {
                from: main,
                from_ranges: vec![word("store.put(", "put", 0)],
            }],
            _ => Vec::new(),
        })
    }
}

/// An editor on the sample with the fake service, focused, the caret at
/// `caret`, then `action` run in it.
fn editor_scene(caret: usize, action: &'static str, window: &mut Window, cx: &mut App) -> AnyView {
    editor::init(cx);
    let view = cx.new(|cx| {
        let mut file = FileEditor::from_text(
            Some(fixture_root().join("src/store.rs")),
            SAMPLE,
            window,
            cx,
        );
        file.attach_language_service(Arc::new(SampleService), cx)
            .expect("attach the sample service");
        // `Entry` and `Store` folded, so `put` and `main` fit the window.
        let (entry_row, _) = locate_from("pub enum Entry", 0);
        let (store_row, _) = locate_from("pub struct Store", 0);
        file.fold_rows([entry_row as usize, store_row as usize], cx);
        file.select(caret..caret, cx);
        file
    });
    let focus = view.focus_handle(cx);
    window.activate_window();
    window.defer(cx, move |window, cx| {
        window.focus(&focus, cx);
        window.dispatch_action(Box::new(RunAction::new(action)), cx);
    });
    view.into()
}

pub fn build_rename_inplace(window: &mut Window, cx: &mut App) -> AnyView {
    let caret = offset(word("self.log.push(entry)", "entry", 0).start) + 2;
    editor_scene(caret, "RenameElement", window, cx)
}

pub fn build_intentions(window: &mut Window, cx: &mut App) -> AnyView {
    let caret = offset(word("let entry", "entry", 0).start) + 2;
    editor_scene(caret, "ShowIntentionActions", window, cx)
}

pub fn build_parameter_info(window: &mut Window, cx: &mut App) -> AnyView {
    let (line, column) = locate_from("store.put(\"answer\", b\"42\")", 0);
    let caret = offset(Position::new(line, column)) + "store.put(\"answer\", b".len();
    editor_scene(caret, "ParameterInfo", window, cx)
}

fn fixture_root() -> PathBuf {
    std::env::temp_dir()
        .join("intelicraft-snapshot-refactoring")
        .join("inventory")
}

fn write_fixture() -> std::io::Result<PathBuf> {
    let root = fixture_root();
    if root.exists() {
        fs::remove_dir_all(&root)?;
    }
    let files = [
        (
            "Cargo.toml",
            "[package]\nname = \"inventory\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        ),
        ("src/main.rs", "mod store;\n\nfn main() {}\n"),
        ("src/store.rs", SAMPLE),
    ];
    for (path, text) in files {
        let file = root.join(path);
        if let Some(dir) = file.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(file, text)?;
    }
    Ok(root)
}

pub fn build_call_hierarchy(window: &mut Window, cx: &mut App) -> AnyView {
    let root = write_fixture().expect("write the project fixture");
    intelicraft::init(AppOptions::in_memory(), cx);
    let workspace = intelicraft::project_workspace(&root, window, cx);
    let tab = intelicraft::open_file(&workspace, &root.join("src/store.rs"), window, cx);
    let editor = tab.read(cx).editor().clone();
    let hierarchy = Intelicraft::session(window.window_handle(), cx)
        .map(|session| session.read(cx).hierarchy_view().clone());
    cx.subscribe(&editor, move |editor, event: &FileEditorEvent, cx| {
        if let FileEditorEvent::Loaded = event {
            let caret = offset(word("pub fn put(", "put", 0).start);
            editor.update(cx, |editor, cx| {
                editor
                    .attach_language_service(Arc::new(SampleService), cx)
                    .ok();
                editor.select(caret..caret, cx);
            });
            if let Some(hierarchy) = &hierarchy {
                hierarchy.update(cx, |view, cx| view.show_call_hierarchy(&editor, cx));
            }
        }
    })
    .detach();
    let manager = workspace.read(cx).tool_windows().clone();
    manager.update(cx, |manager, cx| {
        manager.show(HIERARCHY_TOOL_WINDOW, window, cx)
    });
    let focus = editor.read(cx).focus_handle(cx);
    window.defer(cx, move |window, cx| window.focus(&focus, cx));
    workspace.into()
}
