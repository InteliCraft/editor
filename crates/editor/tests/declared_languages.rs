//! Languages plugins declare (API 0.3): a WebAssembly grammar with extra
//! queries (outline, brackets, folds, indents), comment tokens, the indent
//! unit, first-line detection and languages on a bundled grammar.
//!
//! Grammar names are registry-wide, so each test uses its own.

use std::path::PathBuf;

use editor::{FileEditor, LanguageQuerySources};
use gpui_kit::{Entity, Focusable as _, TestAppContext, VisualTestContext};
use lang_api::{LanguageConfig, LanguageRegistry};
use regex::Regex;

/// A query file of the sample `lang-xml` plugin.
fn read(name: &str) -> String {
    std::fs::read_to_string(plugin_pack::testing::xml_queries().join(name)).unwrap()
}

/// Registers the sample XML grammar and its queries as `name`, for files
/// with the extension `name`. The grammar is the one `lang-xml` declares,
/// built from source on first use; `false` when it cannot be built here
/// (see `plugin_pack::testing`), and the test passes without running.
#[must_use]
fn register_xml(name: &str, cx: &mut TestAppContext) -> bool {
    let Some(wasm) = plugin_pack::testing::xml_grammar_wasm() else {
        return false;
    };
    editor::register_wasm_grammar(name, "xml", &wasm, &read("highlights.scm")).unwrap();
    editor::register_language_queries(
        name,
        LanguageQuerySources::new()
            .outline(read("outline.scm"))
            .brackets(read("brackets.scm"))
            .folds(read("folds.scm"))
            .indents(read("indents.scm")),
    )
    .unwrap();
    let name = name.to_owned();
    cx.update(|cx| {
        let language = LanguageConfig::new(lang_api::LanguageId::new(name.clone()), "XML")
            .extensions([name.clone()])
            .block_comment("<!--", "-->")
            .brackets([("<", ">")])
            .indent_unit("  ")
            .first_line(Regex::new(r"^<\?xml").unwrap())
            .grammar(name);
        editor::apply_language_editing(&language, cx);
        LanguageRegistry::global_mut(cx).register(language);
    });
    true
}

fn setup(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        ij_theme::init(cx);
        editor::init(cx);
        let keymap = actions::KeymapLibrary::bundled()
            .unwrap()
            .resolve(actions::LINUX_DEFAULT_KEYMAP)
            .unwrap();
        actions::install_keymap(&keymap, cx);
    });
}

fn open<'a>(
    cx: &'a mut TestAppContext,
    path: &str,
    text: &str,
    caret: usize,
) -> (Entity<FileEditor>, &'a mut VisualTestContext) {
    let path = PathBuf::from(path);
    let text = text.to_owned();
    let (editor, cx) =
        cx.add_window_view(move |window, cx| FileEditor::from_text(Some(path), &text, window, cx));
    draw(cx);
    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| editor.select(caret..caret, cx));
        let focus = editor.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
    });
    draw(cx);
    (editor, cx)
}

fn draw(cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    cx.run_until_parked();
}

fn text_of(editor: &Entity<FileEditor>, cx: &mut VisualTestContext) -> String {
    editor.read_with(cx, |editor, cx| {
        editor.editor_state().read(cx).text().to_string()
    })
}

const POM: &str =
    "<project>\n  <name>demo</name>\n  <build>\n    <plugin/>\n  </build>\n</project>\n";

#[gpui_kit::test]
fn outline_brackets_and_folds_come_from_the_queries(cx: &mut TestAppContext) {
    setup(cx);
    if !register_xml("xml-outline", cx) {
        return;
    }
    let caret = POM.find("<plugin").unwrap();
    let (editor, cx) = open(cx, "pom.xml-outline", POM, caret);

    // outline.scm: nested symbols for Structure, named by tag.
    let symbols = editor
        .read_with(cx, |editor, cx| editor.outline_symbols(cx))
        .expect("the grammar has an outline query");
    assert_eq!(symbols.len(), 1);
    assert_eq!(symbols[0].name, "project");
    let children: Vec<&str> = symbols[0]
        .children
        .as_deref()
        .unwrap()
        .iter()
        .map(|child| child.name.as_str())
        .collect();
    assert_eq!(children, ["name", "build"]);
    let build = &symbols[0].children.as_ref().unwrap()[1];
    assert_eq!(build.children.as_ref().unwrap()[0].name, "plugin");
    // The selection range is the name, on line 2.
    assert_eq!(build.selection_range.start.line, 2);
    assert_eq!(build.selection_range.start.character, 3);

    // The breadcrumbs follow the outline.
    let crumbs: Vec<String> = editor.read_with(cx, |editor, cx| {
        editor
            .breadcrumbs(cx)
            .iter()
            .map(|crumb| crumb.label().to_string())
            .collect()
    });
    assert_eq!(crumbs, ["project", "build", "plugin"]);

    // brackets.scm: the caret before `<plugin/>` pairs `<` with `/>`.
    let (first, second) = editor
        .read_with(cx, |editor, cx| editor.matching_brackets(cx))
        .expect("a bracket pair at the caret");
    assert_eq!(first, caret..caret + 1);
    assert_eq!(&POM[second.clone()], "/>");

    // folds.scm: elements over several lines fold, one-line ones do not.
    let folds: Vec<usize> = editor.read_with(cx, |editor, cx| {
        editor
            .editor_state()
            .read(cx)
            .fold_candidates()
            .iter()
            .map(|fold| fold.start_line)
            .collect()
    });
    assert!(folds.contains(&0), "{folds:?}");
    assert!(folds.contains(&2), "{folds:?}");
    assert!(!folds.contains(&1), "{folds:?}");
}

#[gpui_kit::test]
fn enter_indents_by_the_indents_query(cx: &mut TestAppContext) {
    setup(cx);
    if !register_xml("xml-indent", cx) {
        return;
    }
    let text = "<a>\n  <b></b>\n</a>\n";
    let caret = text.find("</b>").unwrap();
    let (editor, cx) = open(cx, "doc.xml-indent", text, caret);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    // Inside `<b>`: one level more, and `</b>` on its own line back at the
    // line's indent.
    assert_eq!(text_of(&editor, cx), "<a>\n  <b>\n    \n  </b>\n</a>\n");
    let caret = editor.read_with(cx, |editor, cx| editor.editor_state().read(cx).cursor());
    assert_eq!(caret, "<a>\n  <b>\n    ".len());

    // Typing goes on the indented line.
    cx.simulate_input("x");
    cx.run_until_parked();
    assert_eq!(text_of(&editor, cx), "<a>\n  <b>\n    x\n  </b>\n</a>\n");
}

#[gpui_kit::test]
fn comment_line_uses_the_declared_block_comment(cx: &mut TestAppContext) {
    setup(cx);
    if !register_xml("xml-comment", cx) {
        return;
    }
    let text = "<a>\n  <b/>\n</a>\n";
    let (editor, cx) = open(cx, "doc.xml-comment", text, text.find("<b").unwrap());
    cx.simulate_keystrokes("ctrl-/");
    cx.run_until_parked();
    assert_eq!(text_of(&editor, cx), "<a>\n<!--  <b/>-->\n</a>\n");
}

#[gpui_kit::test]
fn the_first_line_picks_the_language_of_an_unclaimed_file(cx: &mut TestAppContext) {
    setup(cx);
    if !register_xml("xml-first-line", cx) {
        return;
    }
    let text = "<?xml version=\"1.0\"?>\n<root/>\n";
    let (editor, cx) = open(cx, "no-extension", text, 0);
    let (language, captures) = editor.read_with(cx, |editor, _| {
        (
            editor
                .language()
                .map(|language| language.id().as_str().to_owned()),
            editor.highlight_captures(),
        )
    });
    assert_eq!(language.as_deref(), Some("xml-first-line"));
    assert!(
        captures
            .iter()
            .any(|(range, name)| &text[range.clone()] == "root" && name == "tag"),
        "{captures:?}"
    );
}

#[gpui_kit::test]
fn a_language_on_a_bundled_grammar_highlights_with_it(cx: &mut TestAppContext) {
    setup(cx);
    editor::register_grammar_alias("djson", "json", None).unwrap();
    // A built-in grammar cannot be replaced, nor an unknown one borrowed.
    assert!(editor::register_grammar_alias("rust", "json", None).is_err());
    assert!(editor::register_grammar_alias("other", "no-such-grammar", None).is_err());
    cx.update(|cx| {
        LanguageRegistry::global_mut(cx).register(
            LanguageConfig::new("djson", "Dusk JSON")
                .extensions(["djson"])
                .line_comment("//")
                .grammar("djson"),
        );
    });
    let text = "{\"key\": 1}\n";
    let (editor, cx) = open(cx, "a.djson", text, 0);
    let captures = editor.read_with(cx, |editor, _| editor.highlight_captures());
    assert!(
        captures
            .iter()
            .any(|(range, _)| &text[range.clone()] == "\"key\""),
        "{captures:?}"
    );
    cx.simulate_keystrokes("ctrl-/");
    cx.run_until_parked();
    assert_eq!(text_of(&editor, cx), "// {\"key\": 1}\n");
    assert!(editor::unregister_wasm_grammar("djson"));
}

#[gpui_kit::test]
fn injections_highlight_an_embedded_language(cx: &mut TestAppContext) {
    setup(cx);
    if !register_xml("xml-inject", cx) {
        return;
    }
    // The text of `<data>` elements is JSON.
    editor::register_language_queries(
        "xml-inject",
        LanguageQuerySources::new().injections(
            "((element (STag (Name) @_tag) (content (CharData) @injection.content))\n \
             (#eq? @_tag \"data\")\n (#set! injection.language \"json\"))\n",
        ),
    )
    .unwrap();
    let text = "<root>\n<data>{\"key\": 1}</data>\n</root>\n";
    let (editor, cx) = open(cx, "doc.xml-inject", text, 0);
    let captures = editor.read_with(cx, |editor, _| editor.highlight_captures());
    let name_of = |snippet: &str| {
        captures
            .iter()
            .find(|(range, _)| &text[range.clone()] == snippet)
            .map(|(_, name)| name.to_string())
    };
    assert_eq!(name_of("data").as_deref(), Some("tag"), "{captures:?}");
    // JSON's own captures inside the element.
    assert!(name_of("\"key\"").is_some(), "{captures:?}");
    assert_eq!(name_of("1").as_deref(), Some("number"), "{captures:?}");
}

#[gpui_kit::test]
fn declared_brackets_close_automatically(cx: &mut TestAppContext) {
    setup(cx);
    if !register_xml("xml-brackets", cx) {
        return;
    }
    let text = "<a>\n\n</a>\n";
    let caret = "<a>\n".len();
    let (editor, cx) = open(cx, "doc.xml-brackets", text, caret);
    cx.simulate_input("<");
    cx.run_until_parked();
    assert_eq!(text_of(&editor, cx), "<a>\n<>\n</a>\n");
    let caret = editor.read_with(cx, |editor, cx| editor.editor_state().read(cx).cursor());
    assert_eq!(caret, "<a>\n<".len(), "the caret stays inside the pair");
}

#[gpui_kit::test]
fn enter_after_a_closed_element_keeps_the_indent(cx: &mut TestAppContext) {
    setup(cx);
    if !register_xml("xml-indent-keep", cx) {
        return;
    }
    let text = "<a>\n  <b></b>\n</a>\n";
    let caret = text.find("</b>").unwrap() + "</b>".len();
    let (editor, cx) = open(cx, "doc.xml-indent-keep", text, caret);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    // `<b>` is closed before the caret: the new line is its sibling's.
    assert_eq!(text_of(&editor, cx), "<a>\n  <b></b>\n  \n</a>\n");

    // At the end of `<a>`'s start tag the content indents one level.
    let caret = "<a>".len();
    editor.update(cx, |editor, cx| editor.select(caret..caret, cx));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(text_of(&editor, cx), "<a>\n  \n  <b></b>\n  \n</a>\n");
}
