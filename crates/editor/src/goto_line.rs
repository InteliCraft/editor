//! Navigate | Line/Column (`GotoLine`, Ctrl+G): IntelliJ's "Go to
//! Line:Column" dialog (`GotoLineNumberDialog`).

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::{DialogAction, DialogClose, DialogFooter};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{App, Entity, Focusable as _, Window, div};
use ij_theme::{ActiveIjTheme as _, ij_px};

use crate::FileEditor;

/// What OK and Enter run.
type Submit = Rc<dyn Fn(&mut Window, &mut App)>;

/// The dialog's title (`dialog.title.go.to.line.column`).
pub const GOTO_LINE_TITLE: &str = "Go to Line:Column";

/// Parses the field as `GotoLineNumberDialog.getCoordinates` does: an
/// optional line, then an optional column after `:` or `,`, both one-based.
/// A missing line keeps `current_row`. Returns the zero-based row and
/// column, or `None` when the text is not coordinates or the line is 0.
pub fn parse_coordinates(text: &str, current_row: usize) -> Option<(usize, usize)> {
    let text = text.trim();
    let (line, column) = match text.find([':', ',']) {
        Some(ix) => (text[..ix].trim(), Some(text[ix + 1..].trim())),
        None => match text.split_once(char::is_whitespace) {
            Some((line, column)) => (line.trim(), Some(column.trim())),
            None => (text, None),
        },
    };
    let number = |part: &str| -> Result<Option<usize>, ()> {
        if part.is_empty() {
            Ok(None)
        } else {
            part.parse::<usize>().map(Some).map_err(|_| ())
        }
    };
    let line = number(line).ok()?.unwrap_or(current_row + 1);
    let column = match column {
        Some(column) => number(column).ok()?.unwrap_or(0),
        None => 0,
    };
    (line > 0).then(|| (line - 1, column.saturating_sub(1)))
}

/// Opens the dialog over `editor`'s window, filled with the caret's
/// `line:column` and selected; OK moves the caret there and centers it
/// (`GotoLineAction`: `scrollToCaret(ScrollType.CENTER)`).
pub fn open_goto_line(editor: Entity<FileEditor>, window: &mut Window, cx: &mut App) {
    let (line, column) = editor.read(cx).caret();
    let initial = format!("{line}:{column}");
    let input = cx.new(|cx| {
        let mut state = InputState::new(window, cx);
        state.set_value(initial.clone(), window, cx);
        state.set_selections(vec![(0..initial.len(), false)], cx);
        state
    });
    let submitted = Rc::new(Cell::new(false));
    let submit: Submit = {
        let input = input.clone();
        let editor = editor.clone();
        Rc::new(move |window, cx| {
            let text = input.read(cx).value().to_string();
            let current_row = editor.read(cx).caret().0.saturating_sub(1);
            let Some((row, column)) = parse_coordinates(&text, current_row) else {
                return;
            };
            if submitted.replace(true) {
                return;
            }
            window.close_dialog(cx);
            editor.update(cx, |editor, cx| {
                let offset = editor.row_column_offset(row, column, cx);
                editor.navigate_to(offset, cx);
            });
            let focus = editor.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
        })
    };
    let subscription = {
        let submit = submit.clone();
        window.subscribe(&input, cx, move |_, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                let submit = submit.clone();
                window.defer(cx, move |window, cx| submit(window, cx));
            }
        })
    };
    let focus_input = Cell::new(true);
    let width = ij_px(cx.ij_tokens().code_editor().goto_line_field_width(), cx);
    window.open_dialog(cx, move |dialog, window, cx| {
        // Keeps the Enter subscription alive as long as the dialog.
        let _ = &subscription;
        if focus_input.replace(false) {
            input.update(cx, |input, cx| input.focus(window, cx));
        }
        let submit = submit.clone();
        dialog
            .title(GOTO_LINE_TITLE)
            .on_ok(move |_, window, cx| {
                submit(window, cx);
                false
            })
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(ij_px(
                        cx.ij_tokens().code_editor().goto_line_label_gap(),
                        cx,
                    ))
                    .child("[Line] [:column]:")
                    .child(div().w(width).child(Input::new(&input))),
            )
            .footer(
                DialogFooter::new()
                    .child(DialogClose::new().trigger(|button| button.label("Cancel")))
                    .child(
                        DialogAction::new()
                            .child(Button::new("goto-line-ok").primary().label("OK")),
                    ),
            )
    });
}

#[cfg(test)]
mod tests {
    use super::parse_coordinates;

    #[test]
    fn parses_like_goto_line_number_dialog() {
        assert_eq!(parse_coordinates("12", 0), Some((11, 0)));
        assert_eq!(parse_coordinates("12:5", 0), Some((11, 4)));
        assert_eq!(parse_coordinates(" 12 , 5 ", 0), Some((11, 4)));
        assert_eq!(parse_coordinates("12 5", 0), Some((11, 4)));
        // A missing line keeps the caret's.
        assert_eq!(parse_coordinates(":7", 3), Some((3, 6)));
        assert_eq!(parse_coordinates("", 3), Some((3, 0)));
        assert_eq!(parse_coordinates("0", 3), None);
        assert_eq!(parse_coordinates("abc", 3), None);
    }
}
