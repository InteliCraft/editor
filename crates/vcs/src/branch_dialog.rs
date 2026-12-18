//! The small branch dialogs: Create New Branch (`GitNewBranchDialog`: a
//! name field and "Checkout branch"), Rename Branch, and Checkout Tag or
//! Revision.

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::dialog::DialogEntrance;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, Entity, FocusHandle, Focusable, IntoElement, Render, SharedString, Subscription,
    Window, div,
};
use ij_theme::{ActiveIjTheme as _, ij_px, ij_px_f};

use crate::Repository;
use crate::git::model::BranchKind;
use crate::widgets::{CheckBox, PushButton};

/// What the dialog does with the name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BranchDialogKind {
    /// Create a branch at `start` (or `HEAD`).
    Create { start: Option<String> },
    /// Rename the local branch `old`.
    Rename { old: String },
    /// Check out a tag, branch or commit.
    CheckoutRevision,
}

/// The dialog's content.
pub struct BranchDialog {
    kind: BranchDialogKind,
    repository: Entity<Repository>,
    name: Entity<InputState>,
    checkout: bool,
    error: Option<SharedString>,
    _subscription: Subscription,
}

impl BranchDialog {
    pub fn new(
        kind: BranchDialogKind,
        repository: Entity<Repository>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial = match &kind {
            BranchDialogKind::Rename { old } => old.clone(),
            _ => String::new(),
        };
        let name = cx.new(|cx| {
            let mut state = InputState::new(window, cx);
            if !initial.is_empty() {
                state.set_value(initial, window, cx);
            }
            state
        });
        let subscription =
            cx.subscribe_in(&name, window, |this, _, event, window, cx| match event {
                InputEvent::PressEnter { .. } => this.confirm(window, cx),
                InputEvent::Change => {
                    this.error = None;
                    cx.notify();
                }
                _ => {}
            });
        Self {
            kind,
            repository,
            name,
            checkout: true,
            error: None,
            _subscription: subscription,
        }
    }

    /// The name field.
    pub fn name_input(&self) -> &Entity<InputState> {
        &self.name
    }

    pub fn set_checkout(&mut self, checkout: bool, cx: &mut Context<Self>) {
        self.checkout = checkout;
        cx.notify();
    }

    /// Why the name cannot be used (`GitRefNameValidator` and the existing
    /// branch check).
    fn validate(&self, name: &str, cx: &App) -> Option<SharedString> {
        if name.is_empty() {
            return Some("Enter a name".into());
        }
        if matches!(self.kind, BranchDialogKind::CheckoutRevision) {
            return None;
        }
        if name
            .chars()
            .any(|c| c.is_whitespace() || "~^:?*[\\".contains(c))
            || name.starts_with('-')
            || name.ends_with('/')
            || name.ends_with(".lock")
            || name.contains("..")
        {
            return Some(format!("Branch name {name} is not valid").into());
        }
        let exists = self
            .repository
            .read(cx)
            .branches()
            .iter()
            .any(|branch| branch.kind() == BranchKind::Local && branch.name() == name);
        exists.then(|| format!("Branch name {name} already exists").into())
    }

    /// Runs the dialog's command and closes it, or shows why it cannot.
    pub fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().trim().to_owned();
        if let Some(error) = self.validate(&name, cx) {
            self.error = Some(error);
            cx.notify();
            return;
        }
        let kind = self.kind.clone();
        let checkout = self.checkout;
        self.repository.update(cx, |repository, cx| match kind {
            BranchDialogKind::Create { start } => {
                repository.run(
                    format!("Branch {name} created"),
                    move |git| async move { git.new_branch(&name, start.as_deref(), checkout).await },
                    cx,
                );
            }
            BranchDialogKind::Rename { old } => {
                repository.run(
                    format!("Branch {old} renamed to {name}"),
                    move |git| async move { git.rename_branch(&old, &name).await },
                    cx,
                );
            }
            BranchDialogKind::CheckoutRevision => {
                repository.run(
                    format!("Checked out {name}"),
                    move |git| async move { git.checkout(&name).await },
                    cx,
                );
            }
        });
        window.close_dialog(cx);
    }

    fn button_text(&self) -> &'static str {
        match self.kind {
            BranchDialogKind::Create { .. } => "Create",
            BranchDialogKind::Rename { .. } => "Rename",
            BranchDialogKind::CheckoutRevision => "Checkout",
        }
    }
}

impl Focusable for BranchDialog {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.name.read(cx).focus_handle(cx)
    }
}

impl Render for BranchDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = cx.ij_tokens();
        let vcs = *tokens.vcs();
        let text = *tokens.text();
        let label = match self.kind {
            BranchDialogKind::CheckoutRevision => "Git reference:",
            _ => "New branch name:",
        };
        let this = cx.entity().downgrade();
        let confirm = this.clone();
        div()
            .flex()
            .flex_col()
            .gap(ij_px(vcs.dialog_gap(), cx))
            .text_color(text.foreground())
            .child(div().child(label))
            .child(
                div()
                    .w(ij_px(vcs.new_branch_field_width(), cx))
                    .child(Input::new(&self.name)),
            )
            .when_some(self.error.clone(), |this, error| {
                this.child(div().text_color(text.error_foreground()).child(error))
            })
            .when(matches!(self.kind, BranchDialogKind::Create { .. }), |el| {
                el.child(
                    CheckBox::new("new-branch-checkout")
                        .label("Checkout branch")
                        .checked(self.checkout)
                        .on_click(move |checked, _, cx| {
                            let checked = *checked;
                            let _ = this.update(cx, |this, cx| this.set_checkout(checked, cx));
                        }),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(ij_px(vcs.commit_button_gap(), cx))
                    .pt(ij_px(vcs.dialog_gap(), cx))
                    .child(
                        PushButton::new("branch-dialog-cancel", "Cancel")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        PushButton::new("branch-dialog-confirm", self.button_text())
                            .default_button(true)
                            .on_click(move |_, window, cx| {
                                let _ = confirm.update(cx, |this, cx| this.confirm(window, cx));
                            }),
                    ),
            )
    }
}

/// Opens the dialog titled `title` over the window.
pub fn open(
    kind: BranchDialogKind,
    title: String,
    repository: Entity<Repository>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<BranchDialog> {
    let view = cx.new(|cx| BranchDialog::new(kind, repository, window, cx));
    let popup = *cx.ij_tokens().popup();
    let content = view.clone();
    let focus = std::cell::Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        if focus.replace(false) {
            let input = content.read(cx).name_input().clone();
            input.update(cx, |input, cx| input.focus(window, cx));
        }
        // Enter confirms, as the dialog's default button does.
        let confirm = content.downgrade();
        dialog
            .title(title.clone())
            .on_ok(move |_, window, cx| {
                confirm.update(cx, |this, cx| this.confirm(window, cx)).ok();
                false
            })
            .centered()
            .entrance(DialogEntrance::None)
            .bg(popup.background())
            .border(ij_px_f(popup.border_width(), cx))
            .border_color(popup.border_color())
            .rounded(ij_px(popup.corner_radius(), cx))
            .child(content.clone())
    });
    view
}
