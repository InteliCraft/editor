//! Reusable names for the project-relative patterns File Colors supports.

use gpui_kit::component::input::Input;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Window, div};
use ij_assets::icons;
use ij_theme::{ActiveIjTheme as _, ij_px};
use ij_ui::ActionButton;

use crate::dialog::SettingsDialog;
use crate::proxy::element_id;
use crate::widgets::{PushButton, comment};
use crate::{NON_PROJECT_SCOPE, SettingsPage, TESTS_SCOPE};

const NAME: &str = "settings-scope-name";
const PATTERN: &str = "settings-scope-pattern";

impl SettingsDialog {
    pub(crate) fn create_scope_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for (id, placeholder) in [
            (NAME, "Scope name"),
            (PATTERN, "Project path pattern, e.g. docs/**"),
        ] {
            self.text_input(id, "", window, cx, |_, _| {});
            self.input(id).unwrap().update(cx, |input, cx| {
                input.set_placeholder(placeholder, window, cx)
            });
        }
    }

    fn set_scope_field(&self, id: &str, value: &str, window: &mut Window, cx: &mut App) {
        self.input(id).unwrap().update(cx, |input, cx| {
            input.set_value(value.to_owned(), window, cx)
        });
    }

    pub(crate) fn render_scopes(&self, cx: &mut Context<Self>) -> AnyElement {
        let tokens = *cx.ij_tokens().settings();
        let name_field = self.input(NAME).unwrap();
        let pattern_field = self.input(PATTERN).unwrap();
        let name = name_field.read(cx).value().trim().to_owned();
        let pattern = pattern_field.read(cx).value().trim().to_owned();
        let row = || {
            div()
                .flex()
                .items_center()
                .gap(ij_px(tokens.label_gap(), cx))
        };
        let existing = self.pending.scopes.get(&name);
        let invalid = if matches!(name.as_str(), TESTS_SCOPE | NON_PROJECT_SCOPE)
            || name.contains(['*', '?', '/', '\\'])
        {
            Some("Choose a name without wildcards, path separators or a built-in scope name.")
        } else if pattern.starts_with('/')
            || pattern.contains('\\')
            || pattern.split('/').any(|p| p == ".." || p == ".")
        {
            Some("Use a project-relative path with forward slashes.")
        } else {
            None
        };
        let add = PushButton::new(
            "settings-scope-add",
            if existing.is_some() { "Update" } else { "Add" },
        )
        .disabled(
            invalid.is_some()
                || name.is_empty()
                || pattern.is_empty()
                || existing == Some(&pattern),
        )
        .on_click(cx.listener(move |this, _, window, cx| {
            this.pending.scopes.insert(name.clone(), pattern.clone());
            this.set_scope_field(NAME, "", window, cx);
            this.set_scope_field(PATTERN, "", window, cx);
            cx.notify();
        }));
        div()
            .flex()
            .flex_col()
            .gap(ij_px(tokens.row_gap(), cx))
            .child(
                row()
                    .child(
                        div()
                            .w(ij_px(tokens.combo_width(), cx))
                            .child(Input::new(name_field).id(NAME)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(pattern_field).id(PATTERN)),
                    )
                    .child(add),
            )
            .when_some(invalid, |this, error| this.child(error))
            .child(comment(
                &[
                    "Patterns match paths relative to each project. Use * within a name,",
                    "** across folders and ? for one character. A file name matches in any folder.",
                ],
                cx,
            ))
            .children(self.pending.scopes.iter().map(|(scope, pattern)| {
                let in_use = self
                    .pending
                    .file_colors
                    .rules
                    .iter()
                    .any(|rule| &rule.scope == scope);
                let edit_name = scope.clone();
                let edit_pattern = pattern.clone();
                let remove = scope.clone();
                let use_scope = scope.clone();
                row()
                    .child(
                        div()
                            .w(ij_px(tokens.combo_width(), cx))
                            .text_ellipsis()
                            .child(scope.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_ellipsis()
                            .child(pattern.clone()),
                    )
                    .child(
                        PushButton::new(
                            element_id("settings-scope-color", scope),
                            if in_use { "File Colors" } else { "Add Color" },
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                if !in_use {
                                    this.set_scope_field(
                                        crate::file_colors::NEW_SCOPE,
                                        &use_scope,
                                        window,
                                        cx,
                                    );
                                    this.add_file_color_rule(window, cx);
                                }
                                this.select_page(SettingsPage::FileColors, cx);
                            },
                        )),
                    )
                    .child(
                        ActionButton::new(
                            element_id("settings-scope-edit", scope),
                            icons::general::EDIT,
                        )
                        .tooltip("Edit Pattern")
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.set_scope_field(NAME, &edit_name, window, cx);
                                this.set_scope_field(PATTERN, &edit_pattern, window, cx);
                            },
                        )),
                    )
                    .child(
                        ActionButton::new(
                            element_id("settings-scope-remove", scope),
                            icons::general::REMOVE,
                        )
                        .disabled(in_use)
                        .tooltip(if in_use {
                            "Remove the File Colors rule first"
                        } else {
                            "Remove Scope"
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.pending.scopes.remove(&remove);
                            cx.notify();
                        })),
                    )
            }))
            .into_any_element()
    }
}
