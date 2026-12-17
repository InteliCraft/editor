//! GPUI tests of the editor's language popups against a fake language
//! service: completion, documentation and intentions, driven by the keys
//! IntelliJ binds them to.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use editor::FileEditor;
use gpui_kit::{Entity, Focusable as _, SharedString, TestAppContext, VisualTestContext};
use lang_api::{
    Capability, DocumentChange, DocumentId, DocumentSnapshot, LangFuture, LanguageService,
};
use lsp_types::{
    CodeAction, CodeActionContext, CodeActionKind, CodeActionOrCommand, CompletionContext,
    CompletionItem, CompletionItemKind, CompletionResponse, Hover, HoverContents, MarkupContent,
    MarkupKind, Position, Range, TextEdit, WorkspaceEdit,
};

/// Answers completion with three fixed items, hover with a fixed text, and
/// offers one code action that renames `old` to `new` on the first line.
#[derive(Default)]
struct FakeService {
    completions: Mutex<usize>,
}

fn ready<T: Send + 'static>(value: T) -> LangFuture<T> {
    Box::pin(futures::future::ready(Ok(value)))
}

impl LanguageService for FakeService {
    fn id(&self) -> SharedString {
        "fake".into()
    }

    fn supports(&self, capability: Capability) -> bool {
        matches!(
            capability,
            Capability::Completion | Capability::Hover | Capability::CodeActions
        )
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

    fn completion(
        &self,
        _: &DocumentId,
        _: Position,
        _: Option<CompletionContext>,
    ) -> LangFuture<Option<CompletionResponse>> {
        *self.completions.lock().unwrap() += 1;
        let item = |label: &str, kind| CompletionItem {
            label: label.to_owned(),
            kind: Some(kind),
            detail: Some("u32".to_owned()),
            ..CompletionItem::default()
        };
        ready(Some(CompletionResponse::Array(vec![
            item("alpha", CompletionItemKind::VARIABLE),
            item("beta", CompletionItemKind::FUNCTION),
            item("bravo", CompletionItemKind::FIELD),
        ])))
    }

    fn hover(&self, _: &DocumentId, _: Position) -> LangFuture<Option<Hover>> {
        ready(Some(Hover {
            contents: HoverContents::Markup(MarkupContent {
                kind: MarkupKind::Markdown,
                value: "```rust\nfn old()\n```\n\nThe old function.".to_owned(),
            }),
            range: None,
        }))
    }

    fn code_actions(
        &self,
        document: &DocumentId,
        _: Range,
        _: CodeActionContext,
    ) -> LangFuture<Vec<CodeActionOrCommand>> {
        let rename = TextEdit::new(
            Range::new(Position::new(0, 3), Position::new(0, 6)),
            "new".to_owned(),
        );
        ready(vec![CodeActionOrCommand::CodeAction(CodeAction {
            title: "Rename to new".to_owned(),
            kind: Some(CodeActionKind::QUICKFIX),
            edit: Some(WorkspaceEdit {
                changes: Some(HashMap::from([(document.uri().clone(), vec![rename])])),
                ..WorkspaceEdit::default()
            }),
            ..CodeAction::default()
        })])
    }
}

const PATH: &str = "/project/src/main.rs";

fn setup(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        ij_theme::init(cx);
        actions::init(cx);
        let keymap = actions::KeymapLibrary::bundled()
            .and_then(|library| library.resolve(actions::LINUX_DEFAULT_KEYMAP))
            .unwrap();
        actions::install_keymap(&keymap, cx);
        editor::init(cx);
    });
}

/// An editor on `text` with the fake service attached, focused, the caret
/// at `caret`.
fn open<'a>(
    cx: &'a mut TestAppContext,
    text: &str,
    caret: usize,
) -> (
    Entity<FileEditor>,
    Arc<FakeService>,
    &'a mut VisualTestContext,
) {
    setup(cx);
    let text = text.to_owned();
    let (editor, cx) = cx.add_window_view(move |window, cx| {
        FileEditor::from_text(Some(PATH.into()), &text, window, cx)
    });
    let service = Arc::new(FakeService::default());
    let shared = service.clone();
    editor.update(cx, |editor, cx| {
        editor.attach_language_service(shared, cx).unwrap();
        editor.select(caret..caret, cx);
    });
    cx.update(|window, cx| {
        let focus = editor.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
    });
    draw(cx);
    (editor, service, cx)
}

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    cx.run_until_parked();
}

fn text(editor: &Entity<FileEditor>, cx: &mut VisualTestContext) -> String {
    editor.read_with(cx, |editor, cx| {
        editor.editor_state().read(cx).text().to_string()
    })
}

fn labels(editor: &Entity<FileEditor>, cx: &mut VisualTestContext) -> Vec<SharedString> {
    editor.read_with(cx, |editor, cx| editor.completion_labels(cx))
}

#[gpui_kit::test]
fn typing_opens_the_completion_list_and_enter_inserts_the_selection(cx: &mut TestAppContext) {
    let (editor, service, cx) = open(cx, "fn main() {\n    \n}\n", 16);

    cx.simulate_input("b");
    draw(cx);
    assert!(
        *service.completions.lock().unwrap() > 0,
        "typing asks the service"
    );
    assert_eq!(labels(&editor, cx), ["beta", "bravo"]);

    cx.simulate_keystrokes("down enter");
    draw(cx);
    assert_eq!(text(&editor, cx), "fn main() {\n    bravo\n}\n");
    assert!(labels(&editor, cx).is_empty(), "inserting closes the list");

    cx.simulate_input(" a");
    draw(cx);
    assert_eq!(labels(&editor, cx), ["alpha"]);
    cx.simulate_keystrokes("escape");
    draw(cx);
    assert!(labels(&editor, cx).is_empty(), "Escape closes the list");
    assert_eq!(text(&editor, cx), "fn main() {\n    bravo a\n}\n");
}

#[gpui_kit::test]
fn ctrl_space_completes_and_tab_replaces_the_rest_of_the_word(cx: &mut TestAppContext) {
    // The caret after `be` in `bexyz`.
    let (editor, _, cx) = open(cx, "fn main() {\n    bexyz\n}\n", 18);

    cx.simulate_keystrokes("ctrl-space");
    draw(cx);
    assert_eq!(labels(&editor, cx), ["beta"]);

    cx.simulate_keystrokes("tab");
    draw(cx);
    assert_eq!(text(&editor, cx), "fn main() {\n    beta\n}\n");
}

#[gpui_kit::test]
fn quick_documentation_shows_the_hover(cx: &mut TestAppContext) {
    let (editor, _, cx) = open(cx, "fn old() {}\n", 4);
    assert!(!editor.read_with(cx, |editor, cx| editor.is_documentation_shown(cx)));

    cx.simulate_keystrokes("ctrl-q");
    draw(cx);
    assert!(editor.read_with(cx, |editor, cx| editor.is_documentation_shown(cx)));

    cx.simulate_keystrokes("escape");
    draw(cx);
    assert!(!editor.read_with(cx, |editor, cx| editor.is_documentation_shown(cx)));
}

#[gpui_kit::test]
fn resting_the_pointer_on_a_symbol_shows_its_documentation_after_the_delay(
    cx: &mut TestAppContext,
) {
    let (editor, _, cx) = open(cx, "fn old() {}\n", 0);
    let position = editor.read_with(cx, |editor, cx| {
        editor
            .editor_state()
            .read(cx)
            .range_to_bounds(&(4..5))
            .unwrap()
            .center()
    });
    cx.simulate_mouse_move(position, None, gpui_kit::Modifiers::none());
    // The engine asks the provider after 150ms; IntelliJ's tooltip delay is
    // 500ms in all.
    cx.executor().advance_clock(Duration::from_millis(200));
    draw(cx);
    assert!(!editor.read_with(cx, |editor, cx| editor.is_documentation_shown(cx)));
    cx.executor().advance_clock(Duration::from_millis(400));
    draw(cx);
    assert!(editor.read_with(cx, |editor, cx| editor.is_documentation_shown(cx)));
}

#[gpui_kit::test]
fn alt_enter_lists_intentions_and_enter_applies_one(cx: &mut TestAppContext) {
    let (editor, _, cx) = open(cx, "fn old() {}\n", 4);

    cx.simulate_keystrokes("alt-enter");
    draw(cx);
    let titles = editor.read_with(cx, |editor, cx| editor.intention_titles(cx));
    assert_eq!(titles, ["Rename to new"]);

    cx.simulate_keystrokes("enter");
    draw(cx);
    assert_eq!(text(&editor, cx), "fn new() {}\n");
    assert!(
        editor
            .read_with(cx, |editor, cx| editor.intention_titles(cx))
            .is_empty()
    );
}

#[gpui_kit::test]
fn the_light_bulb_shows_once_the_caret_rests(cx: &mut TestAppContext) {
    let (editor, _, cx) = open(cx, "fn old() {}\nfn other() {}\n", 4);
    editor.update(cx, |editor, cx| editor.select(20..20, cx));
    cx.executor().advance_clock(Duration::from_millis(400));
    draw(cx);
    let bulb = editor.read_with(cx, |editor, _| editor.intention_bulb());
    assert_eq!(
        bulb.map(|(row, icon)| (row, icon.name())),
        Some((1, "codeInsight/quickfixBulb"))
    );
}
