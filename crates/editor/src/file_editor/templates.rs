//! File templates live in the user's data directory. Expanding one is a single editor edit.
use std::{
    cell::Cell,
    collections::BTreeMap,
    fs,
    ops::Range,
    path::{Path, PathBuf},
};

use super::{FileEditor, TextEdit};
use gpui_kit::base::input::RopeExt as _;
use gpui_kit::component::{
    WindowExt as _,
    button::{Button, ButtonVariants as _},
    dialog::{DialogAction, DialogClose, DialogFooter},
    input::{Input, InputState},
};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Focusable as _, Global, SharedString, Window, div};

#[derive(Default)]
struct Templates {
    directory: Option<PathBuf>,
    custom: BTreeMap<(String, String), String>,
}
impl Global for Templates {}

fn valid_key(key: &str) -> bool {
    !key.is_empty() && key.len() <= 64 && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Loads user templates off the UI thread.
pub fn init_templates(directory: Option<PathBuf>, cx: &mut App) {
    cx.set_global(Templates {
        directory: directory.clone(),
        ..Default::default()
    });
    let Some(directory) = directory else { return };
    cx.spawn(async move |cx| {
        let templates = cx
            .background_spawn(async move { load_templates(&directory) })
            .await;
        cx.update(|cx| {
            for (key, body) in templates {
                cx.global_mut::<Templates>()
                    .custom
                    .entry(key)
                    .or_insert(body);
            }
        });
    })
    .detach();
}

fn load_templates(dir: &Path) -> BTreeMap<(String, String), String> {
    let mut templates = BTreeMap::new();
    for file in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = file.path();
        let Some((language, abbr)) = path
            .file_name()
            .and_then(|s| s.to_str())
            .and_then(|s| s.split_once('.'))
        else {
            continue;
        };
        if valid_key(language)
            && valid_key(abbr)
            && file.file_type().is_ok_and(|t| t.is_file())
            && file.metadata().is_ok_and(|m| m.len() <= 65536)
            && let Ok(body) = fs::read_to_string(&path)
        {
            templates.insert((language.to_string(), abbr.to_string()), body);
        }
    }
    templates
}

fn available(language: &str, cx: &App) -> BTreeMap<String, String> {
    let builtins: &[(&str, &str)] = match language {
        "rust" => &[
            ("main", "fn main() {\n\t$END$\n}"),
            ("sout", r#"println!("$END$");"#),
            ("fori", "for i in 0..$END$ {\n\t\n}"),
        ],
        "python" => &[
            ("main", "if __name__ == \"__main__\":\n\t$END$"),
            ("sout", "print($END$)"),
            ("fori", "for i in range($END$):\n\tpass"),
        ],
        "javascript" | "typescript" | "tsx" => &[
            ("log", "console.log($END$);"),
            ("sout", "console.log($END$);"),
            ("fori", "for (let i = 0; i < $END$; i++) {\n\t\n}"),
        ],
        "java" => &[
            (
                "psvm",
                "public static void main(String[] args) {\n\t$END$\n}",
            ),
            ("sout", "System.out.println($END$);"),
            ("fori", "for (int i = 0; i < $END$; i++) {\n\t\n}"),
        ],
        "go" => &[
            ("main", "func main() {\n\t$END$\n}"),
            ("sout", "fmt.Println($END$)"),
        ],
        "cpp" | "c" => &[
            ("main", "int main(void) {\n\t$END$\n\treturn 0;\n}"),
            ("fori", "for (int i = 0; i < $END$; ++i) {\n\t\n}"),
        ],
        "kotlin" => &[
            ("main", "fun main() {\n\t$END$\n}"),
            ("sout", "println($END$)"),
        ],
        _ => &[],
    };
    let mut rows: BTreeMap<_, _> = builtins
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    if let Some(store) = cx.try_global::<Templates>() {
        for ((lang, key), body) in &store.custom {
            if lang == language {
                rows.insert(key.clone(), body.clone());
            }
        }
    }
    rows
}

fn expansion(body: &str, indent: &str, unit: &str, range: Range<usize>) -> TextEdit {
    let mut text = body
        .replace('\t', unit)
        .replace('\n', &format!("\n{indent}"));
    let offset = if let Some(ix) = text.find("$END$") {
        text.replace_range(ix..ix + 5, "");
        ix
    } else {
        text.len()
    };
    let caret = range.start + offset;
    TextEdit {
        range,
        text,
        selection: caret..caret,
    }
}

impl FileEditor {
    fn template_language(&self) -> String {
        self.language
            .as_ref()
            .map_or("text", |lang| lang.id().as_str())
            .to_string()
    }
    pub(super) fn expand_template(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let state = self.state.read(cx);
        if !state.focus_handle(cx).is_focused(window)
            || !state.selected_range().is_empty()
            || state.selections().len() != 1
        {
            return false;
        }
        let end = state.cursor();
        let row = state.text().offset_to_point(end).row;
        let start = state.text().slice(state.text().line_start_offset(row)..end);
        let prefix = start.to_string();
        let abbr = prefix
            .rsplit(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .next()
            .unwrap_or("");
        if !valid_key(abbr) {
            return false;
        }
        let Some(body) = available(&self.template_language(), cx).remove(abbr) else {
            return false;
        };
        self.insert_template(&body, end - abbr.len()..end, window, cx);
        true
    }

    fn insert_template(
        &mut self,
        body: &str,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = self.state.read(cx);
        let tab = state.indent_tab_size();
        let unit = if tab.hard_tabs {
            "\t".to_string()
        } else {
            super::languages::indent_unit(self.language.as_ref(), tab.tab_size)
        };
        let row = state.text().offset_to_point(range.start).row;
        let before = state
            .text()
            .slice(state.text().line_start_offset(row)..range.start)
            .to_string();
        let line = before.rsplit('\n').next().unwrap_or_default();
        let indent = &line[..line.len() - line.trim_start_matches([' ', '\t']).len()];
        self.apply_text_edit(expansion(body, indent, &unit, range), window, cx);
    }

    pub(super) fn choose_template(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let items = available(&self.template_language(), cx);
        if items.is_empty() {
            self.show_error_hint(
                "No live templates for this language. Use Save File as Template to create one.",
                cx,
            );
            return;
        }
        let editor = cx.weak_entity();
        window.open_dialog(cx, move |dialog, _, _| {
            dialog.title("Insert Live Template").child(
                div()
                    .id("live-templates")
                    .max_h_96()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .children(items.iter().map(|(abbr, body)| {
                        let editor = editor.clone();
                        let preview = body
                            .lines()
                            .next()
                            .unwrap_or_default()
                            .replace("$END$", "…");
                        let body = body.clone();
                        Button::new(SharedString::from(format!("insert-template-{abbr}")))
                            .ghost()
                            .label(format!(
                                "{abbr}    {}",
                                preview.chars().take(45).collect::<String>()
                            ))
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                let _ = editor.update(cx, |file, cx| {
                                    let range = file.state.read(cx).selected_range();
                                    file.insert_template(&body, range, window, cx);
                                });
                            })
                    })),
            )
        });
    }

    pub(super) fn save_template(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let language = self.template_language();
        let Some(directory) = cx
            .try_global::<Templates>()
            .and_then(|s| s.directory.clone())
        else {
            self.show_error_hint("Template storage is unavailable", cx);
            return;
        };
        let state = self.state.read(cx);
        let body = if state.selected_range().is_empty() {
            state.text().to_string()
        } else {
            state.selected_value().to_string()
        };
        if body.is_empty() || body.len() > 65536 || !valid_key(&language) {
            self.show_error_hint("Choose a nonempty template up to 64 KiB", cx);
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx));
        let focus = Cell::new(true);
        let editor = cx.weak_entity();
        window.open_dialog(cx, move |dialog, window, cx| {
            if focus.replace(false) {
                input.update(cx, |field, cx| field.focus(window, cx));
            }
            let input = input.clone();
            let editor = editor.clone();
            let language = language.clone();
            let directory = directory.clone();
            let body = body.clone();
            dialog
                .title("Save File as Template")
                .child("Abbreviation (1–64 letters, numbers or underscores)")
                .child(Input::new(&input))
                .child("Type the abbreviation and press Tab. Use $END$ in the template to place the caret.")
                .on_ok(move |_, window, cx| {
                    let abbr = input.read(cx).value().trim().to_string();
                    if !valid_key(&abbr) {
                        return false;
                    }
                    let body = body.clone();
                    let language = language.clone();
                    let directory = directory.clone();
                    let editor = editor.clone();
                    window.close_dialog(cx);
                    cx.spawn(async move |cx| {
                        let data = body.clone();
                        let path = directory.join(format!("{language}.{abbr}"));
                        let result = cx
                            .background_spawn(async move {
                                use std::io::Write;
                                fs::create_dir_all(directory)?;
                                fs::File::create_new(path)?.write_all(data.as_bytes())
                            })
                            .await;
                        cx.update(|cx| {
                            if let Err(e) = result {
                                let _ = editor.update(cx, |file, cx| file.show_error_hint(format!("Could not save template. {e}"), cx));
                            } else {
                                cx.global_mut::<Templates>().custom.insert((language, abbr), body);
                            }
                        });
                    })
                    .detach();
                    false
                })
                .footer(
                    DialogFooter::new()
                        .child(DialogClose::new().trigger(|b| b.label("Cancel")))
                        .child(DialogAction::new().child(Button::new("save-template").primary().label("Save"))),
                )
        });
    }
}
