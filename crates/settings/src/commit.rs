//! Version Control › Commit (`CommitDialogConfigurable`): the commit
//! message inspections the Commit tool window checks before committing,
//! and wrapping the body while typing.

use gpui_kit::component::input::Input;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Window, div};
use ij_theme::{ActiveIjTheme as _, ij_px};

use crate::dialog::SettingsDialog;
use crate::sections::CommitSettings;
use crate::widgets::{CheckBox, comment, line};

pub(crate) const SUBJECT_LENGTH: &str = "settings-commit-subject-length";
pub(crate) const BODY_LENGTH: &str = "settings-commit-body-length";

fn margin(text: &str) -> Option<u32> {
    text.trim()
        .parse::<u32>()
        .ok()
        .filter(|margin| (10..=500).contains(margin))
}

impl SettingsDialog {
    pub(crate) fn create_commit_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let commit = self.pending.commit.clone();
        self.text_input(
            SUBJECT_LENGTH,
            &commit.subject_line_length.to_string(),
            window,
            cx,
            |settings, text| {
                if let Some(margin) = margin(text) {
                    settings.commit.subject_line_length = margin;
                }
            },
        );
        self.text_input(
            BODY_LENGTH,
            &commit.body_line_length.to_string(),
            window,
            cx,
            |settings, text| {
                if let Some(margin) = margin(text) {
                    settings.commit.body_line_length = margin;
                }
            },
        );
    }

    fn commit_box(
        &self,
        id: &'static str,
        label: &'static str,
        checked: bool,
        cx: &mut Context<Self>,
        set: fn(&mut CommitSettings, bool),
    ) -> CheckBox {
        CheckBox::new(id)
            .label(label)
            .checked(checked)
            .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                set(&mut this.pending.commit, *checked);
                cx.notify();
            }))
    }

    pub(crate) fn render_commit(&self, cx: &mut Context<Self>) -> AnyElement {
        let tokens = *cx.ij_tokens().settings();
        let commit = self.pending.commit.clone();
        let gap = ij_px(tokens.row_gap(), cx);
        let indent = ij_px(tokens.check_box_indent(), cx);
        let narrow = ij_px(tokens.combo_width(), cx) / 5.;
        let margin_row = |id: &'static str, enabled: bool, cx: &Context<Self>| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .pl(indent)
                .gap(ij_px(cx.ij_tokens().settings().label_gap(), cx))
                .child("Right margin:")
                .child(
                    div().w(narrow).children(
                        self.input(id)
                            .map(|input| Input::new(input).id(id).disabled(!enabled)),
                    ),
                )
        };
        div()
            .flex()
            .flex_col()
            .gap(gap)
            .child("Commit message inspections:")
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(gap)
                    .pl(indent)
                    .child(line(self.commit_box(
                        "settings-commit-blank-line",
                        "Blank line between subject and body",
                        commit.blank_line_between_subject_and_body,
                        cx,
                        |commit, on| commit.blank_line_between_subject_and_body = on,
                    )))
                    .child(line(self.commit_box(
                        "settings-commit-limit-body",
                        "Limit body line",
                        commit.limit_body_line,
                        cx,
                        |commit, on| commit.limit_body_line = on,
                    )))
                    .child(margin_row(BODY_LENGTH, commit.limit_body_line, cx))
                    .child(
                        line(div().pl(indent)).child(
                            self.commit_box(
                                "settings-commit-wrap-body",
                                "Wrap when typing reaches right margin",
                                commit.wrap_body,
                                cx,
                                |commit, on| commit.wrap_body = on,
                            )
                            .disabled(!commit.limit_body_line),
                        ),
                    )
                    .child(line(self.commit_box(
                        "settings-commit-limit-subject",
                        "Limit subject line",
                        commit.limit_subject_line,
                        cx,
                        |commit, on| commit.limit_subject_line = on,
                    )))
                    .child(margin_row(SUBJECT_LENGTH, commit.limit_subject_line, cx)),
            )
            .child(div().pt(ij_px(tokens.group_gap(), cx)).child(comment(
                &["A commit whose message has problems asks before it is made."],
                cx,
            )))
            .into_any_element()
    }
}
