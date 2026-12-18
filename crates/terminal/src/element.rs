//! [`TerminalElement`]: paints a [`Snapshot`] as a grid of monospace cells
//! and turns pointer events into the view's mouse calls.

use std::sync::Arc;

use editor::EditorMetrics;
use gpui_kit::{
    App, BorderStyle, Bounds, ContentMask, CursorStyle, DispatchPhase, Element, ElementId,
    ElementInputHandler, Entity, Font, FontStyle, FontWeight, GlobalElementId, Hitbox,
    HitboxBehavior, Hsla, InspectorElementId, LayoutId, ModifiersChangedEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Rgba, ScrollEvent, SharedString,
    StrikethroughStyle, Style, TextAlign, TextRun, UnderlineStyle, Window, fill, outline, point,
    px, relative, size,
};
use ij_theme::{ActiveIjTheme as _, ij_px};

use crate::core::{Cell, CellText, CursorShape, Kind, Rgb, Snapshot, flags};
use crate::view::{TerminalView, theme_colors};

fn hsla(color: Rgb) -> Hsla {
    Rgba {
        r: f32::from(color.0) / 255.,
        g: f32::from(color.1) / 255.,
        b: f32::from(color.2) / 255.,
        a: 1.,
    }
    .into()
}

/// The grid's geometry: the editor font on whole-pixel cells, inside the
/// terminal insets.
#[derive(Clone, Debug)]
pub(crate) struct Metrics {
    font: Font,
    font_size: Pixels,
    cell_width: Pixels,
    cell_height: Pixels,
    inset_left: Pixels,
    inset_top: Pixels,
    inset_right: Pixels,
    inset_bottom: Pixels,
}

impl Metrics {
    /// The geometry of a grid of `kind`. A console is an editor
    /// (`ConsoleViewImpl`): the editor's line height, the console insets. A
    /// terminal has its own line spacing and the terminal insets.
    pub(crate) fn resolve(kind: Kind, window: &Window, cx: &App) -> Self {
        let editor = EditorMetrics::resolve(cx);
        let tokens = cx.ij_tokens().terminal();
        // IntelliJ draws JetBrains Mono without ligatures by default.
        let mut font = EditorMetrics::font();
        font.features = gpui_kit::FontFeatures::disable_ligatures();
        let font_size = editor.font_size();
        let text_system = window.text_system();
        let font_id = text_system.resolve_font(&font);
        // The editor font is sized so that a column is a whole pixel wide.
        let advance = text_system.layout_width(font_id, font_size, 'm').as_f32();
        let cell_width = px(advance.round().max(1.));
        // `ceil(fontMetricsHeight * lineSpacing)`, as the editor's lines.
        let (cell_height, insets) = match kind {
            Kind::Console => (
                editor.line_height(window).max(px(1.)),
                cx.ij_tokens().run().console_insets(),
            ),
            Kind::Terminal => (
                px(
                    (editor.font_height(window).as_f32() * tokens.line_spacing())
                        .ceil()
                        .max(1.),
                ),
                tokens.insets(),
            ),
        };
        Self {
            font,
            font_size,
            cell_width,
            cell_height,
            inset_left: ij_px(insets.left, cx),
            inset_top: ij_px(insets.top, cx),
            inset_right: ij_px(insets.right, cx),
            inset_bottom: ij_px(insets.bottom, cx),
        }
    }

    fn origin(&self, bounds: Bounds<Pixels>) -> Point<Pixels> {
        point(
            bounds.origin.x + self.inset_left,
            bounds.origin.y + self.inset_top,
        )
    }

    /// Columns and rows that fit `bounds`.
    fn grid(&self, bounds: Bounds<Pixels>) -> (u16, u16) {
        let width = (bounds.size.width - self.inset_left - self.inset_right).as_f32();
        let height = (bounds.size.height - self.inset_top - self.inset_bottom).as_f32();
        let fit =
            |space: f32, cell: Pixels| (space / cell.as_f32()).floor().clamp(1., 2000.) as u16;
        (fit(width, self.cell_width), fit(height, self.cell_height))
    }

    /// The bounds of `span` cells from column `x` of row `y`.
    pub(crate) fn cell_bounds(
        &self,
        bounds: Bounds<Pixels>,
        x: u16,
        y: u16,
        span: usize,
    ) -> Bounds<Pixels> {
        let origin = self.origin(bounds);
        Bounds::new(
            point(
                origin.x + self.cell_width * f32::from(x),
                origin.y + self.cell_height * f32::from(y),
            ),
            size(self.cell_width * span as f32, self.cell_height),
        )
    }

    /// The cell under `position` (clamped to the grid) and the position in
    /// grid pixels.
    fn locate(
        &self,
        bounds: Bounds<Pixels>,
        position: Point<Pixels>,
        grid: (u16, u16),
    ) -> ((u16, u16), Point<Pixels>) {
        let at = position - self.origin(bounds);
        let index = |offset: Pixels, cell: Pixels, count: u16| {
            (offset.as_f32() / cell.as_f32())
                .floor()
                .clamp(0., f32::from(count.saturating_sub(1))) as u16
        };
        (
            (
                index(at.x, self.cell_width, grid.0),
                index(at.y, self.cell_height, grid.1),
            ),
            at,
        )
    }
}

/// The scroll bar while there is scrollback: the thumb, and the track it
/// moves in along the grid's right edge.
#[derive(Clone, Copy, Debug)]
struct ScrollbarGeometry {
    thumb: Bounds<Pixels>,
    track: Bounds<Pixels>,
    /// Rows the viewport can scroll over.
    scrollable: u64,
}

impl ScrollbarGeometry {
    fn new(
        snapshot: &Snapshot,
        bounds: Bounds<Pixels>,
        metrics: &Metrics,
        thumb_width: Pixels,
    ) -> Option<Self> {
        let rows = u64::from(snapshot.rows);
        if snapshot.total_rows <= rows || snapshot.alternate_screen {
            return None;
        }
        let track_height = bounds.size.height;
        let total = snapshot.total_rows as f32;
        let height = (track_height * (rows as f32 / total)).max(metrics.cell_height * 2.);
        let scrollable = snapshot.total_rows - rows;
        let top = (track_height - height) * (snapshot.scroll_offset as f32 / scrollable as f32);
        let thumb = Bounds::new(
            point(
                bounds.right() - thumb_width - thumb_width / 2.,
                bounds.origin.y + top,
            ),
            size(thumb_width, height),
        );
        let track = Bounds::new(
            point(bounds.right() - thumb_width * 2., bounds.origin.y),
            size(thumb_width * 2., track_height),
        );
        Some(Self {
            thumb,
            track,
            scrollable,
        })
    }

    /// The first row shown when the thumb's top is at `y`.
    fn row_at(&self, y: Pixels) -> usize {
        let travel = (self.track.size.height - self.thumb.size.height).as_f32();
        if travel <= 0. {
            return 0;
        }
        let fraction = ((y - self.track.origin.y).as_f32() / travel).clamp(0., 1.);
        (fraction * self.scrollable as f32).round() as usize
    }
}

/// The element of a [`TerminalView`].
pub(crate) struct TerminalElement {
    view: Entity<TerminalView>,
}

impl TerminalElement {
    pub(crate) fn new(view: Entity<TerminalView>) -> Self {
        Self { view }
    }
}

pub(crate) struct Prepaint {
    hitbox: Hitbox,
    metrics: Metrics,
    snapshot: Option<Arc<Snapshot>>,
    grid: (u16, u16),
    scrollbar: Option<ScrollbarGeometry>,
}

/// The style of a cell's text: what must match for cells to share a run.
#[derive(Clone, Copy, PartialEq)]
struct RunStyle {
    color: Hsla,
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
}

struct Paint<'a> {
    metrics: &'a Metrics,
    bounds: Bounds<Pixels>,
    selection_background: Hsla,
    selection_foreground: Option<Hsla>,
}

impl Paint<'_> {
    fn run_style(&self, cell: &Cell) -> RunStyle {
        let mut color = hsla(cell.fg);
        if cell.has(flags::SELECTED)
            && let Some(selected) = self.selection_foreground
        {
            color = selected;
        }
        if cell.has(flags::FAINT) {
            color.a *= 0.5;
        }
        RunStyle {
            color,
            bold: cell.has(flags::BOLD),
            italic: cell.has(flags::ITALIC),
            underline: cell.has(flags::UNDERLINE),
            strike: cell.has(flags::STRIKE),
        }
    }

    fn background(&self, cell: &Cell) -> Option<Hsla> {
        if cell.has(flags::SELECTED) {
            Some(self.selection_background)
        } else {
            cell.bg.map(hsla)
        }
    }

    fn text(&self, text: &str, style: RunStyle, x: u16, y: u16, window: &mut Window, cx: &mut App) {
        if text.is_empty() {
            return;
        }
        let mut font = self.metrics.font.clone();
        if style.bold {
            font.weight = FontWeight::BOLD;
        }
        if style.italic {
            font.style = FontStyle::Italic;
        }
        let run = TextRun {
            len: text.len(),
            font,
            color: style.color,
            background_color: None,
            underline: style.underline.then(|| UnderlineStyle {
                thickness: px(1.),
                color: Some(style.color),
                wavy: false,
            }),
            strikethrough: style.strike.then(|| StrikethroughStyle {
                thickness: px(1.),
                color: Some(style.color),
            }),
        };
        let line = window.text_system().shape_line(
            SharedString::from(text.to_string()),
            self.metrics.font_size,
            &[run],
            Some(self.metrics.cell_width),
        );
        let origin = self.metrics.cell_bounds(self.bounds, x, y, 1).origin;
        let _ = line.paint(
            origin,
            self.metrics.cell_height,
            TextAlign::Left,
            None,
            window,
            cx,
        );
    }

    fn row(&self, y: u16, cells: &[Cell], window: &mut Window, cx: &mut App) {
        // Backgrounds, one quad per run of a color.
        let mut start = 0;
        while start < cells.len() {
            let Some(background) = self.background(&cells[start]) else {
                start += 1;
                continue;
            };
            let mut end = start + 1;
            while end < cells.len() && self.background(&cells[end]) == Some(background) {
                end += 1;
            }
            window.paint_quad(fill(
                self.metrics
                    .cell_bounds(self.bounds, start as u16, y, end - start),
                background,
            ));
            start = end;
        }

        // Text: cells of one style become one shaped run on the cell grid.
        // A wide or clustered cell is a run of its own, so what follows it
        // starts on its column whatever the fallback font's advance.
        let decorated = |cell: &Cell| cell.has(flags::UNDERLINE) || cell.has(flags::STRIKE);
        let last = cells
            .iter()
            .rposition(|cell| !cell.is_blank() || decorated(cell))
            .map_or(0, |ix| ix + 1);
        let mut run = String::new();
        let mut run_start = 0u16;
        let mut run_style: Option<RunStyle> = None;
        for (x, cell) in cells[..last].iter().enumerate() {
            if cell.has(flags::SPACER) {
                continue;
            }
            let style = self.run_style(cell);
            let simple = match &cell.text {
                CellText::Empty => Some(' '),
                CellText::Char(c) if !cell.has(flags::WIDE) => Some(*c),
                _ => None,
            };
            let continues = simple.is_some() && run_style == Some(style);
            if !continues {
                if let Some(previous) = run_style.take() {
                    self.text(&run, previous, run_start, y, window, cx);
                }
                run.clear();
                run_start = x as u16;
            }
            match simple {
                Some(c) => {
                    run.push(c);
                    run_style = Some(style);
                }
                None => {
                    let mut text = String::new();
                    cell.push_text(&mut text);
                    self.text(&text, style, x as u16, y, window, cx);
                }
            }
        }
        if let Some(previous) = run_style {
            self.text(&run, previous, run_start, y, window, cx);
        }
    }
}

impl Element for TerminalElement {
    type RequestLayoutState = ();
    type PrepaintState = Prepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Prepaint {
        let kind = self.view.read(cx).kind();
        let metrics = Metrics::resolve(kind, window, cx);
        let colors = theme_colors(kind, cx);
        let unwrapped = cx.ij_tokens().terminal().console_unwrapped_columns();
        let (mut cols, rows) = metrics.grid(bounds);
        let cell = (
            metrics.cell_width.as_f32() as u32,
            metrics.cell_height.as_f32() as u32,
        );
        let snapshot = self.view.update(cx, |view, _| {
            if view.kind() == Kind::Console && !view.soft_wrap() {
                cols = cols.max(u16::try_from(unwrapped).unwrap_or(cols));
            }
            view.layout(cols, rows, cell, colors);
            view.snapshot().cloned()
        });
        let thumb_width = ij_px(cx.ij_tokens().terminal().scrollbar_thumb_width(), cx);
        let scrollbar = snapshot
            .as_deref()
            .and_then(|snapshot| ScrollbarGeometry::new(snapshot, bounds, &metrics, thumb_width));
        Prepaint {
            hitbox: window.insert_hitbox(bounds, HitboxBehavior::Normal),
            metrics,
            snapshot,
            grid: (cols, rows),
            scrollbar,
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        prepaint: &mut Prepaint,
        window: &mut Window,
        cx: &mut App,
    ) {
        let tokens = *cx.ij_tokens().terminal();
        let metrics = &prepaint.metrics;
        let view = self.view.read(cx);
        let focus = view.focus().clone();
        let focused = focus.is_focused(window);
        let marked = view.marked_text().map(str::to_string);
        let blink_visible = view.cursor_blink_visible();
        let hovered_link = view.hovered_link().cloned();
        let cursor_thickness = ij_px(tokens.cursor_thickness(), cx);
        let thumb_width = ij_px(tokens.scrollbar_thumb_width(), cx);

        window.paint_quad(fill(bounds, Hsla::from(tokens.background())));
        window.handle_input(
            &focus,
            ElementInputHandler::new(bounds, self.view.clone()),
            cx,
        );
        let pointer = if hovered_link.is_some() {
            CursorStyle::PointingHand
        } else {
            CursorStyle::IBeam
        };
        window.set_cursor_style(pointer, &prepaint.hitbox);

        if let Some(snapshot) = prepaint.snapshot.clone() {
            let paint = Paint {
                metrics,
                bounds,
                selection_background: tokens.selection_background().into(),
                selection_foreground: tokens.selection_foreground().map(Into::into),
            };
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                for (y, cells) in snapshot.lines.iter().enumerate() {
                    paint.row(y as u16, cells, window, cx);
                }

                // The link under the pointer while Ctrl is held, underlined
                // in its text's color (`TerminalHyperlinkHighlighter`).
                if let Some(link) = &hovered_link {
                    let color = snapshot
                        .lines
                        .get(usize::from(link.row))
                        .and_then(|line| line.get(usize::from(link.columns.start)))
                        .map_or(hsla(snapshot.foreground), |cell| {
                            paint.run_style(cell).color
                        });
                    let span = usize::from(link.columns.end - link.columns.start);
                    let at = metrics.cell_bounds(bounds, link.columns.start, link.row, span);
                    let thickness = px(1.);
                    window.paint_quad(fill(
                        Bounds::new(
                            point(at.origin.x, at.bottom() - thickness * 2.),
                            size(at.size.width, thickness),
                        ),
                        color,
                    ));
                }

                if let Some(cursor) = snapshot.cursor {
                    let cell = snapshot
                        .lines
                        .get(usize::from(cursor.y))
                        .and_then(|line| line.get(usize::from(cursor.x)));
                    let span = if cell.is_some_and(|cell| cell.has(flags::WIDE)) {
                        2
                    } else {
                        1
                    };
                    let at = metrics.cell_bounds(bounds, cursor.x, cursor.y, span);
                    let color = hsla(snapshot.cursor_color);
                    if let Some(marked) = &marked {
                        // The IME's composition, underlined at the cursor.
                        let style = RunStyle {
                            color: hsla(snapshot.foreground),
                            bold: false,
                            italic: false,
                            underline: true,
                            strike: false,
                        };
                        let width = metrics.cell_width * marked.chars().count() as f32;
                        window.paint_quad(fill(
                            Bounds::new(at.origin, size(width, metrics.cell_height)),
                            Hsla::from(tokens.background()),
                        ));
                        paint.text(marked, style, cursor.x, cursor.y, window, cx);
                    } else if !focused {
                        // A terminal without focus shows a hollow block.
                        window.paint_quad(outline(at, color, BorderStyle::Solid));
                    } else if !blink_visible {
                        // The hidden phase of the blink.
                    } else {
                        match cursor.shape {
                            CursorShape::Block => {
                                window.paint_quad(fill(at, color));
                                if let Some(cell) = cell.filter(|cell| !cell.is_blank()) {
                                    let mut text = String::new();
                                    cell.push_text(&mut text);
                                    let style = RunStyle {
                                        color: hsla(snapshot.background),
                                        ..paint.run_style(cell)
                                    };
                                    paint.text(&text, style, cursor.x, cursor.y, window, cx);
                                }
                            }
                            CursorShape::Bar => window.paint_quad(fill(
                                Bounds::new(at.origin, size(cursor_thickness, at.size.height)),
                                color,
                            )),
                            CursorShape::Underline => window.paint_quad(fill(
                                Bounds::new(
                                    point(at.origin.x, at.bottom() - cursor_thickness),
                                    size(at.size.width, cursor_thickness),
                                ),
                                color,
                            )),
                        }
                    }
                }

                // The scrollback thumb, while there is scrollback.
                if let Some(scrollbar) = prepaint.scrollbar {
                    window.paint_quad(
                        fill(scrollbar.thumb, Hsla::from(tokens.scrollbar_thumb()))
                            .corner_radii(thumb_width / 2.),
                    );
                }
            });
        }

        // Pointer events.
        let grid = prepaint.grid;
        let scrollbar = prepaint.scrollbar;
        let hitbox = prepaint.hitbox.clone();
        let view = self.view.clone();
        let geometry = metrics.clone();
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble || !hitbox.is_hovered(window) {
                return;
            }
            // The scroll bar: drag the thumb, or page toward a click on
            // the track.
            if event.button == MouseButton::Left
                && let Some(scrollbar) = scrollbar
                && scrollbar.track.contains(&event.position)
            {
                view.update(cx, |view, cx| {
                    let thumb = scrollbar.thumb;
                    if thumb.top() <= event.position.y && event.position.y < thumb.bottom() {
                        view.grab_thumb((event.position.y - thumb.top()).as_f32());
                    } else {
                        view.page_toward(event.position.y >= thumb.bottom());
                    }
                    cx.notify();
                });
                cx.stop_propagation();
                return;
            }
            let (cell, at) = geometry.locate(bounds, event.position, grid);
            view.update(cx, |view, cx| {
                view.mouse_down(event, cell, at, window, cx);
            });
        });
        let view = self.view.clone();
        let geometry = metrics.clone();
        let hitbox = prepaint.hitbox.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            let (cell, at) = geometry.locate(bounds, event.position, grid);
            let hovered = hitbox.is_hovered(window);
            view.update(cx, |view, cx| {
                if let (Some(grab), Some(scrollbar)) = (view.thumb_grab(), scrollbar) {
                    view.scroll_to_row(scrollbar.row_at(event.position.y - px(grab)));
                    return;
                }
                if view.is_selecting() {
                    let lines = if event.position.y < bounds.top() {
                        Some(-1)
                    } else if event.position.y >= bounds.bottom() {
                        Some(1)
                    } else {
                        None
                    };
                    view.set_autoscroll(lines, cx);
                }
                if hovered || view.is_selecting() {
                    view.mouse_move(cell, at, event.modifiers, cx);
                } else {
                    view.pointer_left(cx);
                }
            });
        });
        let view = self.view.clone();
        window.on_modifiers_changed(move |event: &ModifiersChangedEvent, _, cx| {
            view.update(cx, |view, cx| view.modifiers_changed(event.modifiers, cx));
        });
        let view = self.view.clone();
        let geometry = metrics.clone();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            let (_, at) = geometry.locate(bounds, event.position, grid);
            view.update(cx, |view, _| view.mouse_up(at, event.modifiers));
        });
        let view = self.view.clone();
        let geometry = metrics.clone();
        let hitbox = prepaint.hitbox.clone();
        window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble || !hitbox.is_hovered(window) {
                return;
            }
            let (_, at) = geometry.locate(bounds, event.position, grid);
            let delta = event.delta.pixel_delta(geometry.cell_height * 3.);
            // A positive delta scrolls the content down: toward history.
            let lines = -delta.y.as_f32() / geometry.cell_height.as_f32();
            view.update(cx, |view, _| view.scroll_wheel(lines, at, event.modifiers));
            cx.stop_propagation();
        });
    }
}
