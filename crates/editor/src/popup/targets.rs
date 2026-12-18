//! The "Choose Declaration" / "Choose Implementation of …" list popup
//! (`PsiTargetNavigator`'s list): one row per target with the file's icon,
//! the code on the target's line, and the file and line in gray on the
//! right. Up and Down move the selection, Enter or a click opens the
//! target, Escape closes the popup.

use gpui_kit::component::WindowExt as _;
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, ElementId, Entity, EventEmitter, FocusHandle, Focusable, Pixels, Point, Render,
    SharedString, Window, div,
};
use ij_theme::{ActiveIjTheme as _, ij_px};
use ij_ui::{JbPopup, PopupList, PopupListRow};

use crate::Place;

/// One target of the chooser.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TargetRow {
    place: Place,
    code: SharedString,
}

impl TargetRow {
    pub(crate) fn new(place: Place, code: impl Into<SharedString>) -> Self {
        Self {
            place,
            code: code.into(),
        }
    }

    fn location(&self) -> SharedString {
        let name = self
            .place
            .path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        format!("{name}:{}", self.place.position.line + 1).into()
    }

    fn id(&self) -> ElementId {
        ElementId::from(SharedString::from(format!(
            "target-{}-{}-{}",
            self.place.path.display(),
            self.place.position.line,
            self.place.position.character
        )))
    }
}

/// The key context of the chooser.
const KEY_CONTEXT: &str = "TargetChooser";

gpui_kit::actions!(
    target_chooser,
    [
        /// Selects the next target.
        SelectNext,
        /// Selects the previous target.
        SelectPrevious,
        /// Opens the selected target.
        Confirm,
    ]
);

/// Binds the chooser's keys.
pub(crate) fn bind_keys(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        gpui_kit::KeyBinding::new("down", SelectNext, context),
        gpui_kit::KeyBinding::new("up", SelectPrevious, context),
        gpui_kit::KeyBinding::new("enter", Confirm, context),
    ]);
}

/// The chooser last opened, while it lives.
struct OpenChooser(gpui_kit::WeakEntity<TargetChooser>);

impl gpui_kit::Global for OpenChooser {}

/// The target chooser open now, if any: the last one opened, while its
/// popup shows.
pub fn open_target_chooser(cx: &App) -> Option<Entity<TargetChooser>> {
    cx.try_global::<OpenChooser>()?.0.upgrade()
}

/// The chooser's state: the targets, the selection, and the caret to go
/// back to.
pub struct TargetChooser {
    title: SharedString,
    rows: Vec<TargetRow>,
    selected: usize,
    from: Option<Place>,
    focus: FocusHandle,
}

impl EventEmitter<gpui_kit::DismissEvent> for TargetChooser {}

impl TargetChooser {
    pub(crate) fn new(
        title: impl Into<SharedString>,
        rows: Vec<TargetRow>,
        from: Option<Place>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            title: title.into(),
            rows,
            selected: 0,
            from,
            focus: cx.focus_handle(),
        }
    }

    /// Opens `chooser` with its top-left corner at `position`.
    pub(crate) fn open(
        chooser: Entity<Self>,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus = chooser.read(cx).focus.clone();
        cx.set_global(OpenChooser(chooser.downgrade()));
        ij_ui::open_anchored_popup(position, chooser.into(), focus, window, cx);
    }

    /// The popup's title.
    pub fn title(&self) -> &SharedString {
        &self.title
    }

    /// The targets, as their rows show them: code and `file:line`.
    pub fn rows(&self) -> Vec<(SharedString, SharedString)> {
        self.rows
            .iter()
            .map(|row| (row.code.clone(), row.location()))
            .collect()
    }

    fn confirm(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(index) else {
            return;
        };
        let to = row.place.clone();
        let from = self.from.clone();
        window.close_dialog(cx);
        cx.emit(gpui_kit::DismissEvent);
        window.defer(cx, move |window, cx| {
            crate::navigate(from, &to, window, cx);
        });
    }

    fn on_select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        if !self.rows.is_empty() {
            self.selected = (self.selected + 1) % self.rows.len();
            cx.notify();
        }
    }

    fn on_select_previous(&mut self, _: &SelectPrevious, _: &mut Window, cx: &mut Context<Self>) {
        let count = self.rows.len();
        if count > 0 {
            self.selected = (self.selected + count - 1) % count;
            cx.notify();
        }
    }

    fn on_confirm(&mut self, _: &Confirm, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.selected;
        self.confirm(selected, window, cx);
    }
}

impl Focusable for TargetChooser {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for TargetChooser {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let width = ij_px(cx.ij_tokens().find().chooser_min_width(), cx);
        let rows = self.rows.iter().enumerate().map(|(index, row)| {
            let icon = project::file_icon(
                &row.place
                    .path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            );
            div()
                .id(row.id())
                .on_click(cx.listener(move |this, _, window, cx| this.confirm(index, window, cx)))
                .child(
                    PopupListRow::new("row", row.code.clone())
                        .icon(icon)
                        .shortcut(row.location())
                        .selected(index == self.selected),
                )
        });
        div()
            .id("target-chooser")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::on_select_next))
            .on_action(cx.listener(Self::on_select_previous))
            .on_action(cx.listener(Self::on_confirm))
            .child(
                JbPopup::new()
                    .title(self.title.clone())
                    .min_w(width)
                    .child(PopupList::new().children(rows)),
            )
    }
}
