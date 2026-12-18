//! The annotation area: text columns at the outer edge of the gutter,
//! before the line numbers, such as VCS blame (IntelliJ's
//! `TextAnnotationGutterProvider`s in `EditorGutterComponentImpl`).
//!
//! A [`GutterAnnotations`] holds one optional [`AnnotationLine`] per
//! document row. The editor widens the gutter by the columns' width (each
//! column is its widest text plus `GAP_BETWEEN_ANNOTATIONS`), paints each
//! row's background and cells in its own colors, shows the row's tooltip
//! on hover, reports clicks as [`crate::FileEditorEvent::AnnotationClicked`]
//! and opens the context menu its owner builds.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::base::input::EditorState;
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::{
    App, Bounds, Context, Font, Hsla, Pixels, Point, SharedString, TextRun, WeakEntity, Window,
    fill, point, size,
};
use ij_assets::UI_FONT_FAMILY;

/// Builds the annotation area's context menu for a row.
pub type AnnotationMenuBuilder =
    Rc<dyn Fn(PopupMenu, usize, &mut Window, &mut Context<PopupMenu>) -> PopupMenu>;

/// The measured column widths at a font size.
type MeasuredWidths = Rc<RefCell<Option<(Pixels, Vec<Pixels>)>>>;

/// Reports a click on a row's annotation.
pub(crate) type AnnotationClick = Rc<dyn Fn(usize, &mut App)>;

/// One row's annotation.
#[derive(Clone, Debug, PartialEq)]
pub struct AnnotationLine {
    cells: Vec<SharedString>,
    foreground: Hsla,
    background: Option<Hsla>,
    tooltip: SharedString,
}

impl AnnotationLine {
    /// A row showing `cells`, one per column, in `foreground`.
    pub fn new(cells: Vec<SharedString>, foreground: Hsla) -> Self {
        Self {
            cells,
            foreground,
            background: None,
            tooltip: SharedString::default(),
        }
    }

    /// Fills the row's part of the area (`getBgColor`).
    pub fn background(mut self, background: Option<Hsla>) -> Self {
        self.background = background;
        self
    }

    /// The text shown while the pointer is over the row.
    pub fn tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        self.tooltip = tooltip.into();
        self
    }

    pub fn cells(&self) -> &[SharedString] {
        &self.cells
    }

    pub fn tooltip_text(&self) -> &SharedString {
        &self.tooltip
    }
}

/// Text annotations for the rows of one editor.
#[derive(Clone)]
pub struct GutterAnnotations {
    lines: Rc<Vec<Option<AnnotationLine>>>,
    columns: usize,
    menu: Option<AnnotationMenuBuilder>,
    /// The column widths at a font size, measured once.
    widths: MeasuredWidths,
}

impl GutterAnnotations {
    /// `lines[row]` annotates `row`; `columns` is the number of cells per
    /// line.
    pub fn new(lines: Vec<Option<AnnotationLine>>, columns: usize) -> Self {
        Self {
            lines: Rc::new(lines),
            columns,
            menu: None,
            widths: Rc::default(),
        }
    }

    /// The context menu of the area.
    pub fn with_menu(
        mut self,
        menu: impl Fn(PopupMenu, usize, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
    ) -> Self {
        self.menu = Some(Rc::new(menu));
        self
    }

    /// The annotation of `row`.
    pub fn line(&self, row: usize) -> Option<&AnnotationLine> {
        self.lines.get(row)?.as_ref()
    }

    pub(crate) fn menu(&self) -> Option<&AnnotationMenuBuilder> {
        self.menu.as_ref()
    }

    pub(crate) fn font() -> Font {
        gpui_kit::font(UI_FONT_FAMILY)
    }

    fn run(text: &str, color: Hsla) -> TextRun {
        TextRun {
            len: text.len(),
            font: Self::font(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        }
    }

    /// Each column's width: its widest cell plus `gap`.
    pub(crate) fn column_widths(
        &self,
        font_size: Pixels,
        gap: Pixels,
        window: &Window,
    ) -> Vec<Pixels> {
        if let Some((size, widths)) = self.widths.borrow().as_ref()
            && *size == font_size
        {
            return widths.clone();
        }
        let mut widths = vec![Pixels::ZERO; self.columns];
        let mut seen: Vec<std::collections::HashSet<&str>> = vec![Default::default(); self.columns];
        for line in self.lines.iter().flatten() {
            for (column, cell) in line.cells.iter().enumerate().take(self.columns) {
                if cell.is_empty() || !seen[column].insert(cell.as_ref()) {
                    continue;
                }
                let shaped = window.text_system().shape_line(
                    cell.clone(),
                    font_size,
                    &[Self::run(cell, line.foreground)],
                    None,
                );
                widths[column] = widths[column].max(shaped.width.ceil());
            }
        }
        for width in &mut widths {
            if *width > Pixels::ZERO {
                *width += gap;
            }
        }
        *self.widths.borrow_mut() = Some((font_size, widths.clone()));
        widths
    }

    /// The row under `position` in the last layout.
    pub(crate) fn row_at(state: &EditorState, position: Point<Pixels>) -> Option<usize> {
        let range = state.visible_row_range()?;
        range.into_iter().find(|&row| {
            state
                .row_bounds(row)
                .is_some_and(|bounds| bounds.top() <= position.y && position.y < bounds.bottom())
        })
    }
}

/// Where and how the area is painted.
#[derive(Clone, Copy)]
pub(crate) struct AnnotationLook {
    pub(crate) font_size: Pixels,
    pub(crate) gap: Pixels,
}

/// Paints the annotations of the visible rows in `[left, left + width)`.
pub(crate) fn paint_annotations(
    annotations: &GutterAnnotations,
    state: &WeakEntity<EditorState>,
    left: Pixels,
    look: AnnotationLook,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(state) = state.upgrade() else {
        return;
    };
    let widths = annotations.column_widths(look.font_size, look.gap, window);
    let total: Pixels = widths.iter().copied().fold(Pixels::ZERO, |a, b| a + b);
    let rows: Vec<(usize, Bounds<Pixels>)> = {
        let state = state.read(cx);
        let Some(range) = state.visible_row_range() else {
            return;
        };
        range
            .filter_map(|row| Some((row, state.row_bounds(row)?)))
            .collect()
    };
    let font_id = window
        .text_system()
        .resolve_font(&GutterAnnotations::font());
    let ascent = window.text_system().ascent(font_id, look.font_size);
    let descent = window.text_system().descent(font_id, look.font_size).abs();
    for (row, bounds) in rows {
        let Some(line) = annotations.line(row) else {
            continue;
        };
        if let Some(background) = line.background {
            window.paint_quad(fill(
                Bounds::new(point(left, bounds.top()), size(total, bounds.size.height)),
                background,
            ));
        }
        let mut x = left;
        for (column, width) in widths.iter().enumerate() {
            if let Some(cell) = line.cells.get(column).filter(|cell| !cell.is_empty()) {
                let shaped = window.text_system().shape_line(
                    cell.clone(),
                    look.font_size,
                    &[GutterAnnotations::run(cell, line.foreground)],
                    None,
                );
                // Centered in the row, as the line numbers are.
                let y = bounds.top() + (bounds.size.height - (ascent + descent)) / 2.;
                let _ = shaped.paint(
                    point(x + (look.gap / 2.).floor(), y),
                    ascent + descent,
                    gpui_kit::TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            }
            x += *width;
        }
    }
}

/// The annotation area over the editor's gutter padding: the painted
/// columns, with hover tooltips, clicks and the context menu.
pub(crate) fn annotation_area(
    annotations: GutterAnnotations,
    state: WeakEntity<EditorState>,
    on_click: AnnotationClick,
    width: Pixels,
    look: AnnotationLook,
) -> gpui_kit::AnyElement {
    use gpui_kit::component::menu::ContextMenuExt as _;
    use gpui_kit::prelude::*;
    use gpui_kit::{canvas, div};

    let paint_state = state.clone();
    let paint_annotations_of = annotations.clone();
    let click_state = state.clone();
    let tooltip_state = state.clone();
    let tooltip_annotations = annotations.clone();
    let menu = annotations.menu().cloned();
    let menu_state = state;
    let area = div()
        .id("editor-annotations")
        .absolute()
        .top_0()
        .left_0()
        .h_full()
        .w(width)
        .occlude()
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, cx| {
                    paint_annotations(
                        &paint_annotations_of,
                        &paint_state,
                        bounds.left(),
                        look,
                        window,
                        cx,
                    )
                },
            )
            .size_full(),
        )
        .on_click(move |event, _, cx| {
            let Some(state) = click_state.upgrade() else {
                return;
            };
            if let Some(row) = GutterAnnotations::row_at(state.read(cx), event.position()) {
                on_click(row, cx);
            }
        })
        .tooltip(move |window, cx| {
            let text = tooltip_state
                .upgrade()
                .and_then(|state| {
                    GutterAnnotations::row_at(state.read(cx), window.mouse_position())
                })
                .and_then(|row| tooltip_annotations.line(row))
                .map(|line| line.tooltip.clone())
                .unwrap_or_default();
            ij_ui::IjTooltip::new(text).build(window, cx)
        });
    match menu {
        Some(menu) => area
            .context_menu(move |popup, window, cx| {
                let row = menu_state.upgrade().and_then(|state| {
                    GutterAnnotations::row_at(state.read(cx), window.mouse_position())
                });
                menu(popup, row.unwrap_or_default(), window, cx)
            })
            .into_any_element(),
        None => area.into_any_element(),
    }
}

/// The id of the action that toggles VCS annotations (IntelliJ's
/// `AnnotateToggleAction`).
pub const ANNOTATE_ACTION: &str = "Annotate";

/// The gutter's context menu: Annotate with Git Blame, checked while the
/// editor is annotated, when a VCS handles it.
pub(crate) fn gutter_menu(
    annotated: bool,
    cx: &App,
) -> Option<gpui_kit::component::native_menu::NativeMenu> {
    if !cx.has_global::<actions::ActionRegistry>()
        || !actions::ActionRegistry::global(cx).has_handler(ANNOTATE_ACTION)
    {
        return None;
    }
    Some(
        gpui_kit::component::native_menu::NativeMenu::new().menu_with_check(
            "Annotate with Git Blame",
            annotated,
            gpui_kit::Action::boxed_clone(&actions::RunAction::new(ANNOTATE_ACTION)),
        ),
    )
}
