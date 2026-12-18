//! The New File / New Directory / Rename prompts and the Delete
//! confirmation of the Project view.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::{DialogAction, DialogClose, DialogFooter};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Subscription, Window};

use super::ProjectView;

/// Submits a name prompt.
type Submit = Rc<dyn Fn(&mut Window, &mut App)>;

/// What a name prompt does with the name.
#[derive(Clone, Debug)]
enum NameAction {
    NewFile(PathBuf),
    NewDir(PathBuf),
    Rename(PathBuf),
}

/// An open name prompt: its input and the Enter subscription.
pub(super) struct NameDialog {
    _input: Entity<InputState>,
    _subscription: Subscription,
}

impl ProjectView {
    /// Opens the New File or New Directory prompt for the target folder.
    pub(super) fn open_new_dialog(
        &mut self,
        dir: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = self.target_dir(cx);
        let action = if dir {
            NameAction::NewDir(target)
        } else {
            NameAction::NewFile(target)
        };
        self.open_name_dialog(action, window, cx);
    }

    /// Opens the Rename prompt for the selected entry.
    pub(super) fn open_rename_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.selected_entries(cx).into_iter().next() else {
            return;
        };
        self.open_name_dialog(NameAction::Rename(path), window, cx);
    }

    fn open_name_dialog(
        &mut self,
        action: NameAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (title, placeholder, initial) = match &action {
            NameAction::NewFile(_) => ("New File", "Name", String::new()),
            NameAction::NewDir(_) => ("New Directory", "Name", String::new()),
            NameAction::Rename(path) => (
                "Rename",
                "New name",
                path.file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            ),
        };
        let input = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder(placeholder);
            if !initial.is_empty() {
                // IntelliJ preselects the name without its extension.
                let stem = Path::new(&initial)
                    .file_stem()
                    .map_or(initial.len(), |stem| stem.len());
                state.set_value(initial.clone(), window, cx);
                state.set_selections(vec![(0..stem, false)], cx);
            }
            state
        });
        let view = cx.entity().downgrade();
        let submitted = Rc::new(Cell::new(false));
        let submit: Submit = {
            let input = input.clone();
            let submitted = submitted.clone();
            Rc::new(move |window, cx| {
                let name = input.read(cx).value().trim().to_owned();
                if name.is_empty() || submitted.replace(true) {
                    return;
                }
                window.close_dialog(cx);
                let action = action.clone();
                view.update(cx, |view, cx| {
                    view.dialog = None;
                    match action {
                        NameAction::NewFile(dir) => view.create_file(&dir, &name, cx),
                        NameAction::NewDir(dir) => view.create_dir(&dir, &name, cx),
                        NameAction::Rename(path) => {
                            view.rename_with_refactoring(&path, &name, window, cx)
                        }
                    }
                })
                .ok();
            })
        };
        let subscription = {
            let submit = submit.clone();
            cx.subscribe_in(
                &input,
                window,
                move |_, _, event: &InputEvent, window, cx| {
                    if let InputEvent::PressEnter { .. } = event {
                        // The view is locked while it handles this event; submit
                        // after it, since submitting updates the view.
                        let submit = submit.clone();
                        window.defer(cx, move |window, cx| submit(window, cx));
                    }
                },
            )
        };
        let focus_input = Cell::new(true);
        let dialog_input = input.clone();
        window.open_dialog(cx, move |dialog, window, cx| {
            if focus_input.replace(false) {
                dialog_input.update(cx, |input, cx| input.focus(window, cx));
            }
            let submit = submit.clone();
            dialog
                .title(title)
                .on_ok(move |_, window, cx| {
                    submit(window, cx);
                    false
                })
                .child(Input::new(&dialog_input))
                .footer(
                    DialogFooter::new()
                        .child(DialogClose::new().trigger(|button| button.label("Cancel")))
                        .child(
                            DialogAction::new()
                                .child(Button::new("name-dialog-ok").primary().label("OK")),
                        ),
                )
        });
        self.dialog = Some(NameDialog {
            _input: input,
            _subscription: subscription,
        });
    }

    /// Asks before deleting the selected entries.
    pub(super) fn open_delete_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = self.selected_entries(cx);
        if paths.is_empty() {
            return;
        }
        let message = match paths.as_slice() {
            [path] => {
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let kind = if self.tree.read(cx).delegate().is_dir(path, cx) {
                    "directory"
                } else {
                    "file"
                };
                format!("Delete {kind} \"{name}\"?")
            }
            _ => format!("Delete {} items?", paths.len()),
        };
        let view = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let view = view.clone();
            let paths = paths.clone();
            alert
                .title("Delete")
                .description(message.clone())
                .show_cancel(true)
                .ok_text("Delete")
                .on_ok(move |_, _, cx| {
                    view.update(cx, |view, cx| view.delete(paths.clone(), cx))
                        .ok();
                    true
                })
        });
    }
}
