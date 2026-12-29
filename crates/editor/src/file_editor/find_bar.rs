//! A view of the base editor's search session. The base editor paints
//! matches but leaves the fields, focus and commands to its host.

use gpui_kit::base::input::{Enter, Escape, InputEvent, Replace, Search};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, Focusable, IntoElement, Subscription, Window, div};
use ij_assets::icons;
use ij_theme::{ActiveIjTheme as _, ij_px};
use ij_ui::{ActionButton, PushButton, SearchField};

use super::FileEditor;

pub(super) struct FindBar {
    revision: u64,
    query: Entity<InputState>,
    replacement: Entity<InputState>,
    _subscription: Subscription,
}

impl FileEditor {
    pub(super) fn sync_find_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        let session = state.search_session();
        if !session.open {
            if self.find_bar.take().is_some() {
                cx.notify();
            }
            return;
        }
        let revision = state.search_activation_revision();
        if self
            .find_bar
            .as_ref()
            .is_none_or(|bar| bar.revision != revision)
        {
            let text = session.query.clone();
            let bar = self.find_bar.get_or_insert_with(|| {
                let query = cx.new(|cx| InputState::new(window, cx).placeholder("Find"));
                let replacement =
                    cx.new(|cx| InputState::new(window, cx).placeholder("Replace with"));
                let subscription = cx.subscribe(&query, |this, input, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change)
                        && this.state.read(cx).search_session().open
                    {
                        let query = input.read(cx).value();
                        this.state.update(cx, |state, cx| {
                            let insensitive = state.search_session().case_insensitive;
                            state.set_search_query(query.to_string(), insensitive, cx);
                        });
                    }
                });
                FindBar {
                    revision,
                    query,
                    replacement,
                    _subscription: subscription,
                }
            });
            bar.revision = revision;
            bar.query.update(cx, |input, cx| {
                input.set_value(text, window, cx);
                input.focus(window, cx);
                input.select_all(window, cx);
            });
        }
        cx.notify();
    }

    // Switching modes from a field must keep the typed query even if the
    // document still has the original selection that seeded the search.
    fn focus_find(&mut self, replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.state
            .update(cx, |state, cx| state.set_search_replace_mode(replace, cx));
        if let Some(bar) = &self.find_bar {
            bar.query.update(cx, |input, cx| {
                input.focus(window, cx);
                input.select_all(window, cx);
            });
        }
    }

    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| state.close_search(cx));
        self.state.focus_handle(cx).focus(window, cx);
    }

    pub(super) fn step_match(&mut self, previous: bool, cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| {
            if previous {
                state.previous_search_match(cx);
            } else {
                state.next_search_match(cx);
            }
            cx.notify();
        });
    }

    fn replace_match(&mut self, all: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bar) = &self.find_bar else { return };
        let replacement = bar.replacement.read(cx).value();
        self.state.update(cx, |state, cx| {
            if all {
                state.replace_all_search_matches(&replacement, window, cx);
            } else {
                state.replace_current_search_match(&replacement, window, cx);
            }
        });
    }

    pub(super) fn render_find_bar(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let bar = self.find_bar.as_ref()?;
        let session = self.state.read(cx).search_session();
        let no_match = session.matcher.matched_ranges().is_empty();
        let replace_mode = session.replace_mode;
        let insensitive = session.case_insensitive;
        let words = session.is_whole_word();
        let gap = ij_px(cx.ij_tokens().component().text_field_icon_gap(), cx) * 2.;
        let row = || div().flex().items_center().gap(gap).w_full();
        let controls = row()
            .child(div().flex_1().min_w_0().child(SearchField::new(&bar.query)))
            .child(session.matcher.label())
            .child(
                ActionButton::new("editor-find-case", icons::inline::MATCH_CASE)
                    .selected(!insensitive)
                    .tooltip("Match Case")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.state.update(cx, |state, cx| {
                            state.set_search_query(
                                state.search_session().query.clone(),
                                !insensitive,
                                cx,
                            );
                        });
                    })),
            )
            .child(
                ActionButton::new("editor-find-words", icons::inline::EXACT_WORDS)
                    .selected(words)
                    .tooltip("Words")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.state
                            .update(cx, |state, cx| state.set_search_whole_word(!words, cx));
                    })),
            )
            .child(
                ActionButton::new("editor-find-previous", icons::general::UP)
                    .tooltip("Previous occurrence")
                    .disabled(no_match)
                    .on_click(cx.listener(|this, _, _, cx| this.step_match(true, cx))),
            )
            .child(
                ActionButton::new("editor-find-next", icons::general::DOWN)
                    .tooltip("Next occurrence")
                    .disabled(no_match)
                    .on_click(cx.listener(|this, _, _, cx| this.step_match(false, cx))),
            )
            .child(
                ActionButton::new("editor-find-close", icons::general::CLOSE)
                    .tooltip("Close")
                    .on_click(cx.listener(|this, _, window, cx| this.close_find(window, cx))),
            );
        Some(
            div()
                .id("editor-find-bar")
                .key_context("FileFindBar")
                .on_action(
                    cx.listener(|this, action: &actions::RunAction, window, cx| {
                        match action.id().as_str() {
                            "Find" => this.focus_find(false, window, cx),
                            "Replace" => this.focus_find(true, window, cx),
                            _ => cx.propagate(),
                        }
                    }),
                )
                .capture_action(cx.listener(|this, _: &Search, window, cx| {
                    this.focus_find(false, window, cx);
                    cx.stop_propagation();
                }))
                .capture_action(cx.listener(|this, _: &Replace, window, cx| {
                    this.focus_find(true, window, cx);
                    cx.stop_propagation();
                }))
                .flex()
                .flex_col()
                .flex_none()
                .gap(gap)
                .p(gap)
                .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                    this.close_find(window, cx);
                    cx.stop_propagation();
                }))
                .capture_action(cx.listener(|this, event: &Enter, window, cx| {
                    if this
                        .find_bar
                        .as_ref()
                        .is_some_and(|bar| bar.replacement.focus_handle(cx).is_focused(window))
                    {
                        this.replace_match(false, window, cx);
                    } else {
                        this.step_match(event.shift, cx);
                    }
                    cx.stop_propagation();
                }))
                .child(controls)
                .when(replace_mode, |this| {
                    this.child(
                        row()
                            .child(div().flex_1().min_w_0().child(Input::new(&bar.replacement)))
                            .child(
                                PushButton::new("editor-replace-one", "Replace")
                                    .disabled(no_match)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.replace_match(false, window, cx)
                                    })),
                            )
                            .child(
                                PushButton::new("editor-replace-all", "Replace All")
                                    .disabled(no_match)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.replace_match(true, window, cx)
                                    })),
                            ),
                    )
                }),
        )
    }
}
