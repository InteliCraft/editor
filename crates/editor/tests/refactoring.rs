//! GPUI tests of the editor's refactoring and code insight actions against
//! a fake language service, driven by IntelliJ's keys: Rename (in place
//! and the dialog), Reformat Code, Optimize Imports, the Actions on Save,
//! Parameter Info, Quick Definition and Refactor This.

// `WorkspaceEdit` itself keys its changes by `Uri`.
#![allow(clippy::mutable_key_type)]

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use anyhow::Result;
use editor::{FileEditor, SaveActions, set_save_actions, track_open_editor};
use gpui_kit::base::input::Rope;
use gpui_kit::component::WindowExt as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Context, Entity, Focusable as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, TestAppContext, Window, WindowBounds,
    WindowOptions, div, px, size,
};
use lang_api::{
    Capability, DocumentChange, DocumentId, DocumentSnapshot, LangFuture, LanguageService,
    path_to_uri,
};
use lang_lsp::bridge::{lsp_position_to_offset, offset_to_lsp_position};
use lsp_types::{
    CodeAction, CodeActionContext, CodeActionKind, CodeActionOrCommand, DocumentHighlight,
    FormattingOptions, GotoDefinitionResponse, Location, ParameterInformation, ParameterLabel,
    Position, PrepareRenameResponse, Range, SignatureHelp, SignatureHelpContext,
    SignatureInformation, TextEdit, Uri, WorkspaceEdit,
};

fn ready<T: Send + 'static>(value: T) -> LangFuture<T> {
    Box::pin(futures::future::ready(Ok(value)))
}

/// A language service over the documents it is sent and the files on disk:
/// identifiers are words, a rename replaces every whole-word occurrence in
/// every file it knows, and formatting collapses repeated spaces.
#[derive(Default)]
struct FakeService {
    documents: Mutex<HashMap<Uri, String>>,
    /// Files the rename also edits when they are not open.
    files: Mutex<Vec<PathBuf>>,
    definition: Mutex<Option<Location>>,
    /// What the service was sent, in order: `change <text>` and
    /// `rename <name>`.
    log: Mutex<Vec<String>>,
}

fn is_word(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// The word around `offset`.
fn word_at(text: &str, offset: usize) -> Option<std::ops::Range<usize>> {
    let start = text[..offset]
        .char_indices()
        .rev()
        .take_while(|(_, ch)| is_word(*ch))
        .last()
        .map_or(offset, |(ix, _)| ix);
    let end = text[offset..]
        .char_indices()
        .find(|(_, ch)| !is_word(*ch))
        .map_or(text.len(), |(ix, _)| offset + ix);
    (start < end).then_some(start..end)
}

/// Every whole-word occurrence of `word`, as LSP ranges.
fn occurrences(text: &str, word: &str) -> Vec<Range> {
    let rope = Rope::from(text);
    text.match_indices(word)
        .filter(|(ix, _)| {
            let before = text[..*ix]
                .chars()
                .next_back()
                .is_none_or(|ch| !is_word(ch));
            let after = text[ix + word.len()..]
                .chars()
                .next()
                .is_none_or(|ch| !is_word(ch));
            before && after
        })
        .map(|(ix, _)| {
            Range::new(
                offset_to_lsp_position(&rope, ix),
                offset_to_lsp_position(&rope, ix + word.len()),
            )
        })
        .collect()
}

fn whole(text: &str) -> Range {
    let rope = Rope::from(text);
    Range::new(
        Position::new(0, 0),
        offset_to_lsp_position(&rope, text.len()),
    )
}

impl FakeService {
    fn text(&self, document: &DocumentId) -> String {
        self.documents
            .lock()
            .unwrap()
            .get(document.uri())
            .cloned()
            .unwrap_or_default()
    }

    fn word(&self, document: &DocumentId, position: Position) -> Option<(String, Range)> {
        let text = self.text(document);
        let rope = Rope::from(text.as_str());
        let range = word_at(&text, lsp_position_to_offset(&rope, position))?;
        Some((
            text[range.clone()].to_owned(),
            Range::new(
                offset_to_lsp_position(&rope, range.start),
                offset_to_lsp_position(&rope, range.end),
            ),
        ))
    }
}

impl LanguageService for FakeService {
    fn id(&self) -> SharedString {
        "fake".into()
    }

    fn supports(&self, capability: Capability) -> bool {
        matches!(
            capability,
            Capability::Rename
                | Capability::PrepareRename
                | Capability::DocumentHighlight
                | Capability::Formatting
                | Capability::RangeFormatting
                | Capability::CodeActions
                | Capability::CodeActionResolve
                | Capability::SignatureHelp
                | Capability::Definition
        )
    }

    fn open_document(&self, document: &DocumentSnapshot) -> Result<()> {
        self.documents
            .lock()
            .unwrap()
            .insert(document.id().uri().clone(), document.text().to_string());
        Ok(())
    }

    fn change_document(&self, document: &DocumentId, change: &DocumentChange) -> Result<()> {
        self.log
            .lock()
            .unwrap()
            .push(format!("change {}", change.text()));
        self.documents
            .lock()
            .unwrap()
            .insert(document.uri().clone(), change.text().to_string());
        Ok(())
    }

    fn close_document(&self, _: &DocumentId) -> Result<()> {
        Ok(())
    }

    fn prepare_rename(
        &self,
        document: &DocumentId,
        position: Position,
    ) -> LangFuture<Option<PrepareRenameResponse>> {
        ready(
            self.word(document, position)
                .map(|(_, range)| PrepareRenameResponse::Range(range)),
        )
    }

    fn document_highlight(
        &self,
        document: &DocumentId,
        position: Position,
    ) -> LangFuture<Vec<DocumentHighlight>> {
        let Some((word, _)) = self.word(document, position) else {
            return ready(Vec::new());
        };
        ready(
            occurrences(&self.text(document), &word)
                .into_iter()
                .map(|range| DocumentHighlight { range, kind: None })
                .collect(),
        )
    }

    fn rename(
        &self,
        document: &DocumentId,
        position: Position,
        new_name: String,
    ) -> LangFuture<Option<WorkspaceEdit>> {
        self.log.lock().unwrap().push(format!("rename {new_name}"));
        let Some((word, _)) = self.word(document, position) else {
            return ready(None);
        };
        let mut texts = self.documents.lock().unwrap().clone();
        for file in self.files.lock().unwrap().iter() {
            let uri = path_to_uri(file).unwrap();
            texts
                .entry(uri)
                .or_insert_with(|| std::fs::read_to_string(file).unwrap_or_default());
        }
        let changes = texts
            .into_iter()
            .map(|(uri, text)| {
                let edits = occurrences(&text, &word)
                    .into_iter()
                    .map(|range| TextEdit::new(range, new_name.clone()))
                    .collect::<Vec<_>>();
                (uri, edits)
            })
            .filter(|(_, edits)| !edits.is_empty())
            .collect();
        ready(Some(WorkspaceEdit::new(changes)))
    }

    fn formatting(&self, document: &DocumentId, _: FormattingOptions) -> LangFuture<Vec<TextEdit>> {
        let text = self.text(document);
        let mut formatted = text.clone();
        while formatted.contains("  ") {
            formatted = formatted.replace("  ", " ");
        }
        if formatted == text {
            return ready(Vec::new());
        }
        ready(vec![TextEdit::new(whole(&text), formatted)])
    }

    fn range_formatting(
        &self,
        document: &DocumentId,
        _: Range,
        options: FormattingOptions,
    ) -> LangFuture<Vec<TextEdit>> {
        self.formatting(document, options)
    }

    fn code_actions(
        &self,
        document: &DocumentId,
        _: Range,
        context: CodeActionContext,
    ) -> LangFuture<Vec<CodeActionOrCommand>> {
        let only = context.only.unwrap_or_default();
        let text = self.text(document);
        let mut actions = Vec::new();
        if only.contains(&CodeActionKind::SOURCE_ORGANIZE_IMPORTS) {
            // Sorts the `use` lines at the top.
            let lines: Vec<&str> = text.lines().collect();
            let count = lines
                .iter()
                .take_while(|line| line.starts_with("use "))
                .count();
            let mut uses = lines[..count].to_vec();
            uses.sort();
            let mut sorted = uses.join("\n");
            sorted.push('\n');
            let rope = Rope::from(text.as_str());
            let end = lines[..count]
                .iter()
                .map(|line| line.len() + 1)
                .sum::<usize>();
            actions.push(CodeActionOrCommand::CodeAction(CodeAction {
                title: "Organize imports".to_owned(),
                kind: Some(CodeActionKind::SOURCE_ORGANIZE_IMPORTS),
                edit: Some(WorkspaceEdit::new(HashMap::from([(
                    document.uri().clone(),
                    vec![TextEdit::new(
                        Range::new(Position::new(0, 0), offset_to_lsp_position(&rope, end)),
                        sorted,
                    )],
                )]))),
                ..CodeAction::default()
            }));
        }
        if only.contains(&CodeActionKind::REFACTOR) {
            // Resolved lazily, as rust-analyzer's assists are.
            actions.push(CodeActionOrCommand::CodeAction(CodeAction {
                title: "Extract into function".to_owned(),
                kind: Some(CodeActionKind::REFACTOR_EXTRACT),
                data: Some(serde_json::json!(document.uri().as_str())),
                ..CodeAction::default()
            }));
        }
        ready(actions)
    }

    fn resolve_code_action(&self, mut action: CodeAction) -> LangFuture<CodeAction> {
        let uri: Uri = action
            .data
            .as_ref()
            .and_then(|data| data.as_str())
            .unwrap()
            .parse()
            .unwrap();
        action.edit = Some(WorkspaceEdit::new(HashMap::from([(
            uri,
            vec![TextEdit::new(
                Range::new(Position::new(0, 0), Position::new(0, 0)),
                "// extracted\n".to_owned(),
            )],
        )])));
        ready(action)
    }

    fn signature_help(
        &self,
        document: &DocumentId,
        position: Position,
        _: Option<SignatureHelpContext>,
    ) -> LangFuture<Option<SignatureHelp>> {
        let text = self.text(document);
        let rope = Rope::from(text.as_str());
        let offset = lsp_position_to_offset(&rope, position);
        let before = &text[..offset];
        // In `add(…)` until its `)`.
        let Some(open) = before.rfind("add(") else {
            return ready(None);
        };
        let args = &before[open + 4..];
        if args.contains(')') {
            return ready(None);
        }
        let parameter = |label: &str| ParameterInformation {
            label: ParameterLabel::Simple(label.to_owned()),
            documentation: None,
        };
        ready(Some(SignatureHelp {
            signatures: vec![SignatureInformation {
                label: "fn add(a: i32, b: i32) -> i32".to_owned(),
                documentation: None,
                parameters: Some(vec![parameter("a: i32"), parameter("b: i32")]),
                active_parameter: None,
            }],
            active_signature: Some(0),
            active_parameter: Some(args.matches(',').count() as u32),
        }))
    }

    fn signature_help_trigger_characters(&self) -> Vec<String> {
        vec!["(".to_owned(), ",".to_owned()]
    }

    fn definition(
        &self,
        _: &DocumentId,
        _: Position,
    ) -> LangFuture<Option<GotoDefinitionResponse>> {
        ready(
            self.definition
                .lock()
                .unwrap()
                .clone()
                .map(GotoDefinitionResponse::Scalar),
        )
    }
}

/// The editors under test, side by side.
struct Editors {
    editors: Vec<Entity<FileEditor>>,
}

impl Render for Editors {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().flex().children(
            self.editors
                .iter()
                .map(|editor| div().size_full().child(editor.clone())),
        )
    }
}

struct Fixture {
    dir: PathBuf,
    window: AnyWindowHandle,
    editors: Vec<Entity<FileEditor>>,
    service: Arc<FakeService>,
}

fn scratch_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "intelicraft-refactoring-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Opens `files` (name, text) in editors with the fake service, focuses
/// the first with the caret at `caret`. The files are written to disk too.
async fn open(
    cx: &mut TestAppContext,
    name: &str,
    files: &[(&str, &str)],
    caret: usize,
) -> Fixture {
    cx.update(|cx| {
        gpui_kit::init(cx);
        ij_theme::init(cx);
        actions::init(cx);
        let keymap = actions::KeymapLibrary::bundled()
            .and_then(|library| library.resolve(actions::LINUX_DEFAULT_KEYMAP))
            .unwrap();
        actions::install_keymap(&keymap, cx);
        ij_ui::init(cx);
        editor::init(cx);
    });
    let dir = scratch_dir(name);
    let files: Vec<(PathBuf, String)> = files
        .iter()
        .map(|(name, text)| {
            let path = dir.join(name);
            std::fs::write(&path, text).unwrap();
            (path, (*text).to_owned())
        })
        .collect();
    let opened = files.clone();
    let (window, view) = cx
        .update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Default::default(),
                        size(px(1200.), px(700.)),
                    ))),
                    ..Default::default()
                },
                cx,
                move |window, cx| {
                    let editors = opened
                        .iter()
                        .map(|(path, text)| {
                            cx.new(|cx| FileEditor::from_text(Some(path.clone()), text, window, cx))
                        })
                        .collect();
                    cx.new(|_| Editors { editors })
                },
            )
        })
        .await
        .expect("open test window");
    let editors = view.read_with(cx, |view, _| view.editors.clone());
    let service = Arc::new(FakeService::default());
    for editor in &editors {
        let shared = service.clone();
        editor.update(cx, |editor, cx| {
            editor.attach_language_service(shared, cx).unwrap();
        });
        cx.update(|cx| track_open_editor(editor, cx));
    }
    let first = editors[0].clone();
    cx.update_window(window, |_, window, cx| {
        first.update(cx, |editor, cx| editor.select(caret..caret, cx));
        let focus = first.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
    })
    .unwrap();
    let fixture = Fixture {
        dir,
        window,
        editors,
        service,
    };
    settle(&fixture, cx);
    fixture
}

fn settle(fixture: &Fixture, cx: &mut TestAppContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update_window(fixture.window, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .unwrap();
        cx.background_executor.run_until_parked();
    }
    cx.run_until_parked();
}

fn press(fixture: &Fixture, keys: &str, cx: &mut TestAppContext) {
    for key in keys.split(' ') {
        cx.update_window(fixture.window, |_, window, cx| window.press(key, cx))
            .unwrap();
        settle(fixture, cx);
    }
}

fn input(fixture: &Fixture, text: &str, cx: &mut TestAppContext) {
    cx.update_window(fixture.window, |_, window, cx| window.input(text, cx))
        .unwrap();
    settle(fixture, cx);
}

fn text(editor: &Entity<FileEditor>, cx: &mut TestAppContext) -> String {
    editor.read_with(cx, |editor, cx| {
        editor.editor_state().read(cx).text().to_string()
    })
}

fn selections(
    editor: &Entity<FileEditor>,
    cx: &mut TestAppContext,
) -> Vec<(std::ops::Range<usize>, bool)> {
    editor.read_with(cx, |editor, cx| editor.editor_state().read(cx).selections())
}

fn focus(fixture: &Fixture, editor: &Entity<FileEditor>, cx: &mut TestAppContext) {
    let editor = editor.clone();
    cx.update_window(fixture.window, |_, window, cx| {
        let focus = editor.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
    })
    .unwrap();
    settle(fixture, cx);
}

fn has_dialog(fixture: &Fixture, cx: &mut TestAppContext) -> bool {
    cx.update_window(fixture.window, |_, window, cx| window.has_active_dialog(cx))
        .unwrap()
}

const A: &str = "fn old() {}\nfn main() { old(); }\n";
const B: &str = "use crate::old;\nfn f() { old(); }\n";

#[gpui_kit::test]
async fn in_place_rename_changes_both_files_and_one_undo_reverts_them(cx: &mut TestAppContext) {
    let fixture = open(cx, "inplace", &[("a.rs", A), ("b.rs", B)], 4).await;
    let (a, b) = (fixture.editors[0].clone(), fixture.editors[1].clone());

    press(&fixture, "shift-f6", cx);
    assert!(a.read_with(cx, |editor, _| editor.is_renaming_in_place()));
    assert_eq!(
        a.read_with(cx, |editor, _| editor.inplace_rename_ranges()),
        [3..6, 24..27],
        "the name at the caret first, then its other occurrence"
    );

    assert_eq!(
        selections(&a, cx),
        [(3..6, false)],
        "only the name at the caret is selected"
    );

    // Typing in it edits every occurrence in the file.
    input(&fixture, "fresh", cx);
    assert_eq!(text(&a, cx), "fn fresh() {}\nfn main() { fresh(); }\n");
    assert_eq!(
        selections(&a, cx),
        [(8..8, false)],
        "one caret, in the name"
    );
    assert_eq!(text(&b, cx), B, "other files wait for Enter");

    press(&fixture, "enter", cx);
    assert!(!a.read_with(cx, |editor, _| editor.is_renaming_in_place()));
    assert_eq!(text(&a, cx), "fn fresh() {}\nfn main() { fresh(); }\n");
    assert_eq!(text(&b, cx), "use crate::fresh;\nfn f() { fresh(); }\n");
    assert_eq!(
        cx.update(|cx| cx.default_global::<editor::UndoJournal>().labels()),
        [SharedString::from("Rename")]
    );

    // One Undo in a reverts the rename in both files.
    focus(&fixture, &a, cx);
    press(&fixture, "ctrl-z", cx);
    assert_eq!(text(&a, cx), A);
    assert_eq!(text(&b, cx), B);
}

#[gpui_kit::test]
async fn in_place_rename_is_sent_for_the_reverted_text_and_nothing_overtakes_it(
    cx: &mut TestAppContext,
) {
    let fixture = open(cx, "reverted", &[("a.rs", A)], 4).await;
    let a = fixture.editors[0].clone();
    press(&fixture, "shift-f6", cx);
    // Several undo steps of typing, which the commit undoes one by one.
    input(&fixture, "frx", cx);
    press(&fixture, "backspace", cx);
    input(&fixture, "esh", cx);
    assert_eq!(text(&a, cx), "fn fresh() {}\nfn main() { fresh(); }\n");
    fixture.service.log.lock().unwrap().clear();

    press(&fixture, "enter", cx);
    assert_eq!(text(&a, cx), "fn fresh() {}\nfn main() { fresh(); }\n");
    let log = fixture.service.log.lock().unwrap().clone();
    let rename = log
        .iter()
        .position(|entry| entry == "rename fresh")
        .expect("the rename was sent");
    // The server has the old name back when the rename reaches it.
    assert_eq!(
        log[..rename].last(),
        Some(&format!("change {A}")),
        "{log:#?}"
    );
    // No stale typing follows it: only the rename's own edit.
    assert_eq!(
        log[rename + 1..],
        ["change fn fresh() {}\nfn main() { fresh(); }\n".to_owned()],
        "{log:#?}"
    );
}

#[gpui_kit::test]
async fn escape_puts_the_old_name_back(cx: &mut TestAppContext) {
    let fixture = open(cx, "escape", &[("a.rs", A)], 4).await;
    let a = fixture.editors[0].clone();
    press(&fixture, "shift-f6", cx);
    input(&fixture, "zzz", cx);
    assert_eq!(text(&a, cx), "fn zzz() {}\nfn main() { zzz(); }\n");

    press(&fixture, "escape", cx);
    assert!(!a.read_with(cx, |editor, _| editor.is_renaming_in_place()));
    assert_eq!(text(&a, cx), A);
    assert!(
        cx.update(|cx| cx.default_global::<editor::UndoJournal>().labels())
            .is_empty()
    );
}

#[gpui_kit::test]
async fn in_place_rename_edits_only_the_name_at_the_caret(cx: &mut TestAppContext) {
    let fixture = open(cx, "segment", &[("a.rs", A)], 4).await;
    let a = fixture.editors[0].clone();
    press(&fixture, "shift-f6", cx);

    // Home and End stop at the name's ends; Backspace and Delete there
    // delete nothing outside it.
    press(&fixture, "home", cx);
    assert_eq!(selections(&a, cx), [(3..3, false)]);
    press(&fixture, "backspace", cx);
    assert_eq!(text(&a, cx), A);
    press(&fixture, "end", cx);
    assert_eq!(selections(&a, cx), [(6..6, false)]);
    press(&fixture, "delete", cx);
    assert_eq!(text(&a, cx), A);
    assert!(a.read_with(cx, |editor, _| editor.is_renaming_in_place()));

    // Each change reaches the other occurrence, which has no caret.
    press(&fixture, "backspace", cx);
    assert_eq!(text(&a, cx), "fn ol() {}\nfn main() { ol(); }\n");
    input(&fixture, "ive", cx);
    assert_eq!(text(&a, cx), "fn olive() {}\nfn main() { olive(); }\n");
    assert_eq!(selections(&a, cx), [(8..8, false)]);

    // A word deletion stops at the name's start.
    press(&fixture, "ctrl-backspace", cx);
    assert_eq!(text(&a, cx), "fn () {}\nfn main() { (); }\n");
    press(&fixture, "ctrl-backspace", cx);
    assert_eq!(text(&a, cx), "fn () {}\nfn main() { (); }\n");
    input(&fixture, "ab", cx);
    assert_eq!(text(&a, cx), "fn ab() {}\nfn main() { ab(); }\n");

    // Undo steps back through the names, in every occurrence.
    press(&fixture, "ctrl-z", cx);
    assert_eq!(text(&a, cx), "fn a() {}\nfn main() { a(); }\n");
    assert!(a.read_with(cx, |editor, _| editor.is_renaming_in_place()));
    press(&fixture, "ctrl-shift-z", cx);
    assert_eq!(text(&a, cx), "fn ab() {}\nfn main() { ab(); }\n");

    press(&fixture, "escape", cx);
    assert!(!a.read_with(cx, |editor, _| editor.is_renaming_in_place()));
    assert_eq!(text(&a, cx), A);
}

#[gpui_kit::test]
async fn shift_f6_twice_opens_the_rename_dialog(cx: &mut TestAppContext) {
    let fixture = open(cx, "dialog", &[("a.rs", A), ("b.rs", B)], 4).await;
    let (a, b) = (fixture.editors[0].clone(), fixture.editors[1].clone());
    press(&fixture, "shift-f6", cx);
    press(&fixture, "shift-f6", cx);
    assert!(has_dialog(&fixture, cx));
    assert!(!a.read_with(cx, |editor, _| editor.is_renaming_in_place()));
    assert_eq!(text(&a, cx), A, "the in-place edit is undone");

    // The name is selected: typing replaces it, Enter refactors.
    input(&fixture, "renamed", cx);
    press(&fixture, "enter", cx);
    assert!(!has_dialog(&fixture, cx));
    assert_eq!(text(&a, cx), "fn renamed() {}\nfn main() { renamed(); }\n");
    assert_eq!(text(&b, cx), "use crate::renamed;\nfn f() { renamed(); }\n");
}

#[gpui_kit::test]
async fn rename_edits_files_that_are_not_open_on_disk(cx: &mut TestAppContext) {
    let fixture = open(cx, "disk", &[("a.rs", A)], 4).await;
    let c = fixture.dir.join("c.rs");
    std::fs::write(&c, "use crate::old;\n").unwrap();
    fixture.service.files.lock().unwrap().push(c.clone());
    press(&fixture, "shift-f6", cx);
    input(&fixture, "fresh", cx);
    press(&fixture, "enter", cx);
    assert_eq!(std::fs::read_to_string(&c).unwrap(), "use crate::fresh;\n");
}

#[gpui_kit::test]
async fn renaming_outside_a_symbol_shows_the_error_hint(cx: &mut TestAppContext) {
    // The caret on the space after `fn`.
    let fixture = open(cx, "refused", &[("a.rs", "fn  old() {}\n")], 3).await;
    let a = fixture.editors[0].clone();
    press(&fixture, "shift-f6", cx);
    assert!(!a.read_with(cx, |editor, _| editor.is_renaming_in_place()));
    assert_eq!(
        a.read_with(cx, |editor, _| editor.error_hint()),
        Some(SharedString::from(
            "Cannot perform refactoring.\nCaret should be positioned at symbol to be renamed"
        ))
    );
    press(&fixture, "escape", cx);
    assert_eq!(a.read_with(cx, |editor, _| editor.error_hint()), None);
}

#[gpui_kit::test]
async fn ctrl_alt_l_reformats_as_one_undo_step(cx: &mut TestAppContext) {
    let messy = "fn  main()  {\n    let  x = 1;\n}\n";
    let fixture = open(cx, "reformat", &[("a.rs", messy)], 0).await;
    let a = fixture.editors[0].clone();
    press(&fixture, "ctrl-alt-l", cx);
    assert_eq!(text(&a, cx), "fn main() {\n let x = 1;\n}\n");
    press(&fixture, "ctrl-z", cx);
    assert_eq!(text(&a, cx), messy);
}

#[gpui_kit::test]
async fn ctrl_alt_o_organizes_imports_without_asking(cx: &mut TestAppContext) {
    let source = "use std::io;\nuse std::fmt;\nfn main() {}\n";
    let fixture = open(cx, "organize", &[("a.rs", source)], 0).await;
    let a = fixture.editors[0].clone();
    press(&fixture, "ctrl-alt-o", cx);
    assert!(!has_dialog(&fixture, cx));
    assert_eq!(text(&a, cx), "use std::fmt;\nuse std::io;\nfn main() {}\n");
}

#[gpui_kit::test]
async fn the_reformat_file_dialog_can_optimize_imports_too(cx: &mut TestAppContext) {
    let source = "use std::io;\nuse std::fmt;\nfn  main() {}\n";
    let fixture = open(cx, "reformat-dialog", &[("a.rs", source)], 0).await;
    let a = fixture.editors[0].clone();
    press(&fixture, "ctrl-alt-shift-l", cx);
    assert!(has_dialog(&fixture, cx));
    cx.update_window(fixture.window, |_, window, cx| {
        window.click("reformat-optimize-imports", cx);
    })
    .unwrap();
    settle(&fixture, cx);
    press(&fixture, "enter", cx);
    assert!(!has_dialog(&fixture, cx));
    assert_eq!(text(&a, cx), "use std::fmt;\nuse std::io;\nfn main() {}\n");
}

#[gpui_kit::test]
async fn actions_on_save_reformat_and_organize_before_writing(cx: &mut TestAppContext) {
    let source = "use std::io;\nuse std::fmt;\nfn  main() {}\n";
    let fixture = open(cx, "on-save", &[("a.rs", source)], 0).await;
    let a = fixture.editors[0].clone();
    let path = fixture.dir.join("a.rs");
    cx.update(|cx| set_save_actions(SaveActions::new(true, true), cx));
    let save = a.update(cx, |editor, cx| editor.save(cx));
    settle(&fixture, cx);
    futures::executor::block_on(save).unwrap();
    let expected = "use std::fmt;\nuse std::io;\nfn main() {}\n";
    assert_eq!(text(&a, cx), expected);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), expected);
    assert!(!a.read_with(cx, |editor, _| editor.is_dirty()));
}

const CALL: &str = "fn add(a: i32, b: i32) -> i32 { a + b }\nfn main() {\n    \n}\n";

#[gpui_kit::test]
async fn parameter_info_follows_the_call(cx: &mut TestAppContext) {
    let caret = CALL.find("    \n").unwrap() + 4;
    let fixture = open(cx, "parameter-info", &[("a.rs", CALL)], caret).await;
    let a = fixture.editors[0].clone();

    // `(` is a trigger character: the hint opens on its own.
    input(&fixture, "add(", cx);
    assert_eq!(
        a.read_with(cx, |editor, _| editor.parameter_info()),
        ["[a: i32], b: i32"]
    );
    input(&fixture, "1, ", cx);
    assert_eq!(
        a.read_with(cx, |editor, _| editor.parameter_info()),
        ["a: i32, [b: i32]"]
    );
    // Leaving the call closes it.
    input(&fixture, "2)", cx);
    assert!(
        a.read_with(cx, |editor, _| editor.parameter_info())
            .is_empty()
    );

    // Ctrl+P inside the call shows it again; Escape closes it.
    press(&fixture, "left", cx);
    press(&fixture, "ctrl-p", cx);
    assert_eq!(
        a.read_with(cx, |editor, _| editor.parameter_info()),
        ["a: i32, [b: i32]"]
    );
    press(&fixture, "escape", cx);
    assert!(
        a.read_with(cx, |editor, _| editor.parameter_info())
            .is_empty()
    );
}

#[gpui_kit::test]
async fn ctrl_shift_i_shows_the_definition_source(cx: &mut TestAppContext) {
    let lib = "pub fn add(a: i32, b: i32) -> i32 {\n    a + b\n}\n\npub fn other() {}\n";
    let fixture = open(
        cx,
        "quick-definition",
        &[("a.rs", "fn main() { add(1, 2); }\n")],
        13,
    )
    .await;
    let a = fixture.editors[0].clone();
    let lib_path = fixture.dir.join("lib.rs");
    std::fs::write(&lib_path, lib).unwrap();
    *fixture.service.definition.lock().unwrap() = Some(Location::new(
        path_to_uri(&lib_path).unwrap(),
        Range::new(Position::new(0, 7), Position::new(0, 10)),
    ));
    press(&fixture, "ctrl-shift-i", cx);
    assert_eq!(
        a.read_with(cx, |editor, _| editor.quick_definition()),
        Some((
            lib_path,
            "pub fn add(a: i32, b: i32) -> i32 {\n    a + b\n}".to_owned()
        ))
    );
    press(&fixture, "escape", cx);
    assert_eq!(a.read_with(cx, |editor, _| editor.quick_definition()), None);
}

#[gpui_kit::test]
async fn refactor_this_lists_rename_and_the_servers_refactorings(cx: &mut TestAppContext) {
    let fixture = open(cx, "refactor-this", &[("a.rs", A)], 4).await;
    let a = fixture.editors[0].clone();
    press(&fixture, "ctrl-alt-shift-t", cx);
    assert_eq!(
        a.read_with(cx, |editor, _| editor.refactor_this_titles()),
        [
            SharedString::from("Rename…"),
            SharedString::from("Extract into function")
        ]
    );
    press(&fixture, "down enter", cx);
    assert!(
        a.read_with(cx, |editor, _| editor.refactor_this_titles())
            .is_empty()
    );
    assert_eq!(text(&a, cx), format!("// extracted\n{A}"));

    // Rename… starts the in-place rename.
    press(&fixture, "ctrl-alt-shift-t", cx);
    press(&fixture, "enter", cx);
    assert!(a.read_with(cx, |editor, _| editor.is_renaming_in_place()));
}

#[gpui_kit::test]
async fn extract_method_offers_the_matching_server_action(cx: &mut TestAppContext) {
    let fixture = open(cx, "extract-method", &[("a.rs", A)], 4).await;
    let editor = fixture.editors[0].clone();
    cx.update_window(fixture.window, |_, window, cx| {
        window.dispatch_action(Box::new(actions::RunAction::new("ExtractMethod")), cx);
    })
    .unwrap();
    settle(&fixture, cx);
    assert_eq!(
        editor.read_with(cx, |editor, _| editor.refactor_this_titles()),
        [SharedString::from("Extract into function")]
    );
    press(&fixture, "enter", cx);
    assert_eq!(text(&editor, cx), format!("// extracted\n{A}"));
}
