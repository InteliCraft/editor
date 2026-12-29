//! A merge is a draft until Save and Stage. Git owns the original three
//! inputs, while the result starts at the user's current working copy.

use std::sync::Arc;

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::dialog::DialogEntrance;
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, Entity, IntoElement, Render, SharedString, Subscription, Task, Window, div,
};
use ij_assets::EDITOR_FONT_FAMILY;
use ij_theme::ActiveIjTheme as _;

use crate::git::conflict::{Choice, Conflict, Hunk, has_markers};
use crate::{PushButton, Repository, RepositoryEvent};

const SAVE: &str = "Resolve and stage conflict";

struct MergeDialog {
    repository: Entity<Repository>,
    path: String,
    conflict: Option<Arc<Conflict>>,
    sources: [Entity<TextareaState>; 3],
    result: Entity<TextareaState>,
    error: Option<SharedString>,
    saving: bool,
    _load: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl MergeDialog {
    fn new(
        repository: Entity<Repository>,
        path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let sources = std::array::from_fn(|_| cx.new(|cx| TextareaState::new(window, cx)));
        let result = cx.new(|cx| TextareaState::new(window, cx));
        let root = repository.read(cx).root().to_owned();
        let file = path.clone();
        let load = cx.spawn_in(window, async move |this, cx| {
            let loaded = cx
                .background_spawn(async move { Conflict::load(&root, &file) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                match loaded {
                    Ok(conflict) => {
                        for (source, text) in this.sources.iter().zip(conflict.sources()) {
                            source.update(cx, |source, cx| {
                                source.set_value(text.unwrap_or_default().to_owned(), window, cx);
                            });
                        }
                        this.result.update(cx, |result, cx| {
                            result.set_value(conflict.working().to_owned(), window, cx);
                            result.focus(window, cx);
                            if let Some(hunk) = Hunk::first(&result.value()) {
                                result.set_selected_range(hunk.range.start..hunk.range.start, cx);
                            }
                        });
                        this.conflict = Some(Arc::new(conflict));
                    }
                    Err(error) => this.error = Some(format!(
                        "{error:#} Resolve and stage this path in Git, then refresh the Commit window."
                    ).into()),
                }
                cx.notify();
            });
        });
        let subscriptions = vec![
            cx.subscribe(&result, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.error = None;
                    cx.notify();
                }
            }),
            cx.subscribe_in(&repository, window, |this, _, event, window, cx| {
                if let RepositoryEvent::OperationFinished { title, result } = event
                    && this.saving
                    && title.as_ref() == SAVE
                {
                    this.saving = false;
                    match result {
                        Err(error) => this.error = Some(error.clone().into()),
                        Ok(_) => {
                            let path = this.repository.read(cx).absolute(&this.path);
                            for editor in editor::open_editors(cx) {
                                if editor.read(cx).path() == Some(path.as_path()) {
                                    editor.update(cx, |editor, cx| {
                                        editor.reload_from_disk(window, cx)
                                    });
                                }
                            }
                            window.close_dialog(cx);
                        }
                    }
                    cx.notify();
                }
            }),
        ];
        Self {
            repository,
            path,
            conflict: None,
            sources,
            result,
            error: None,
            saving: false,
            _load: load,
            _subscriptions: subscriptions,
        }
    }

    fn set_result(&mut self, value: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.result.update(cx, |result, cx| {
            result.replace_all(value, window, cx);
            result.focus(window, cx);
            if let Some(hunk) = Hunk::first(&result.value()) {
                result.set_selected_range(hunk.range.start..hunk.range.start, cx);
            }
        });
    }

    fn save(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let Some(conflict) = self.conflict.clone() else {
            return;
        };
        let result = self.result.read(cx).value().to_string();
        if self.saving || has_markers(&result) {
            return;
        }
        let path = self.repository.read(cx).absolute(&self.path);
        if editor::open_editors(cx).iter().any(|editor| {
            let editor = editor.read(cx);
            editor.path() == Some(path.as_path()) && editor.is_dirty()
        }) {
            self.error = Some("Save or discard this file’s unsaved editor changes first.".into());
        } else {
            self.saving = self.repository.update(cx, |repository, cx| {
                repository.run(
                    SAVE,
                    move |git| async move { conflict.resolve(&git, result).await },
                    cx,
                )
            });
            self.error = (!self.saving)
                .then(|| "Another Git command is running. Try again when it finishes.".into());
        }
        cx.notify();
    }
}

impl Render for MergeDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let text = *cx.ij_tokens().text();
        let mut content = div()
            .flex()
            .flex_col()
            .gap_2()
            .text_color(text.foreground());
        let mut unresolved = true;
        if let Some(conflict) = &self.conflict {
            let value = self.result.read(cx).value();
            unresolved = has_markers(&value);
            let first = Hunk::first(&value);
            let incomplete = unresolved && first.is_none();
            let sources = conflict.sources();
            let panes = ["Base", "Ours", "Theirs"]
                .into_iter()
                .enumerate()
                .map(|(ix, title)| {
                    let present = sources[ix].is_some();
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(title)
                                .when(!present, |row| {
                                    row.child(
                                        div().text_color(text.info_foreground()).child("Absent"),
                                    )
                                })
                                .when(present, |row| {
                                    row.child(
                                        PushButton::new(title, "Use Entire File")
                                            .disabled(self.saving)
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let value =
                                                    this.sources[ix].read(cx).value().to_string();
                                                this.set_result(value, window, cx);
                                            })),
                                    )
                                }),
                        )
                        .child(
                            div().flex_1().min_h_0().child(
                                Textarea::new(&self.sources[ix])
                                    .aria_label(title)
                                    .readonly(true)
                                    .font_family(EDITOR_FONT_FAMILY)
                                    .h_full(),
                            ),
                        )
                });
            let actions = [
                ("Accept Ours", Choice::Ours),
                ("Accept Theirs", Choice::Theirs),
                ("Accept Both", Choice::Both),
            ]
            .into_iter()
            .map(|(label, choice)| {
                PushButton::new(label, label)
                    .disabled(self.saving)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let value = this.result.read(cx).value().to_string();
                        if let Some(hunk) = Hunk::first(&value) {
                            this.set_result(hunk.accept(value, choice), window, cx);
                        }
                    }))
            });
            content = content
                .child(
                    div()
                        .flex()
                        .items_stretch()
                        .gap_2()
                        .h(window.viewport_size().height * 0.26)
                        .children(panes),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .items_center()
                        .child("Result")
                        .when_some(first, |row, hunk| {
                            let line = value[..hunk.range.start].lines().count() + 1;
                            row.child(
                                div()
                                    .text_color(text.info_foreground())
                                    .child(format!("First conflict at line {line}")),
                            )
                            .children(actions)
                        })
                        .when(incomplete, |row| {
                            row.child(
                                div()
                                    .text_color(text.error_foreground())
                                    .child("Remove remaining markers manually."),
                            )
                        }),
                )
                .child(
                    div().h(window.viewport_size().height * 0.29).child(
                        Textarea::new(&self.result)
                            .aria_label("Merge result")
                            .readonly(self.saving)
                            .font_family(EDITOR_FONT_FAMILY)
                            .h_full(),
                    ),
                );
        } else if self.error.is_none() {
            content = content.child("Loading conflict…");
        }
        content
            .when_some(self.error.clone(), |el, error| {
                el.child(div().text_color(text.error_foreground()).child(error))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .child(
                        PushButton::new("merge-cancel", "Cancel")
                            .disabled(self.saving)
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .when(self.conflict.is_some(), |row| {
                        row.child(
                            PushButton::new(
                                "merge-save",
                                if self.saving {
                                    "Staging…"
                                } else {
                                    "Save and Stage"
                                },
                            )
                            .disabled(self.saving || unresolved)
                            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                        )
                    }),
            )
    }
}

pub(crate) fn open(
    repository: Entity<Repository>,
    path: String,
    window: &mut Window,
    cx: &mut App,
) {
    let title = format!("Resolve Conflict — {path}");
    let view = cx.new(|cx| MergeDialog::new(repository, path, window, cx));
    window.open_dialog(cx, move |dialog, window, cx| {
        let cancel = view.clone();
        dialog
            .title(title.clone())
            .width(window.viewport_size().width * 0.92)
            .centered()
            .bg(cx.ij_tokens().popup().background())
            .entrance(DialogEntrance::None)
            .overlay_closable(false)
            .on_ok(|_, _, _| false)
            .on_cancel(move |_, _, cx| !cancel.read(cx).saving)
            .child(view.clone())
    });
}

/// Show the entire staged set, including files outside the project root.
/// The draft message is independent of the ordinary Commit panel.
pub(crate) fn review(
    repository: Entity<Repository>,
    merge: crate::git::conflict::StagedMerge,
    window: &mut Window,
    cx: &mut App,
) {
    let summary = cx.new(|cx| {
        let mut state = TextareaState::new(window, cx);
        state.set_value(merge.summary().to_owned(), window, cx);
        state
    });
    let message = cx.new(|cx| {
        let mut state = TextareaState::new(window, cx);
        state.set_value(merge.message(), window, cx);
        state
    });
    let merge = Arc::new(merge);
    window.open_alert_dialog(cx, move |alert, window, _| {
        let repository = repository.clone();
        let merge = merge.clone();
        let message = message.clone();
        alert
            .title("Commit Staged Merge")
            .width(window.viewport_size().width * 0.6)
            .description(div().flex().flex_col().gap_2()
                .child("All staged changes in this repository will be committed. Unstaged changes are excluded.")
                .child(div().h(window.viewport_size().height * 0.24).child(
                    Textarea::new(&summary).aria_label("Staged changes").readonly(true).font_family(EDITOR_FONT_FAMILY).h_full()
                ))
                .child("Merge commit message")
                .child(div().h(window.viewport_size().height * 0.16).child(
                    Textarea::new(&message).aria_label("Merge commit message").h_full()
                )))
            .ok_text("Commit Staged Merge")
            .show_cancel(true)
            .on_ok(move |_, window, cx| {
                let text = message.read(cx).value().to_string();
                let merge = merge.clone();
                let problem = if text.trim().is_empty() {
                    "Specify a merge commit message."
                } else if repository.update(cx, |repository, cx| {
                    repository.run("Commit staged merge", move |git| async move {
                        merge.commit(&git, &text).await
                    }, cx)
                }) {
                    return true;
                } else {
                    "Another Git command is running."
                };
                window.push_notification(crate::balloon("merge-error", problem, None, true, cx), cx);
                false
            })
    });
}
