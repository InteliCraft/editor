//! [`ListRow`] and [`TreeRow`]: the rows of lists and trees.

use std::ops::Range;
use std::rc::Rc;

use gpui_kit::IntoElement;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, ElementId, FontWeight, HighlightStyle, Hsla, SharedString,
    StyledText, UnderlineStyle, Window, div,
};
use ij_assets::{IconKey, IconSize, IjIcon, icons};
use ij_theme::tokens::RowTokens;
use ij_theme::{ActiveIjTheme as _, IjColor, IjTokens, ij_px, ij_radius};

use crate::style::{label_baseline_padding, ui_font_size};

type ToggleHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// How a row's main text is painted, as IntelliJ's tree and list renderers
/// color a node by its state (`SimpleTextAttributes`, `FileStatus`).
///
/// Each style resolves to theme tokens, so call sites never name a color.
/// The secondary text keeps the info color whatever the style.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RowTextStyle {
    /// The row foreground.
    #[default]
    Normal,
    /// Grayed text (`SimpleTextAttributes.GRAYED_ATTRIBUTES`).
    Dim,
    /// An ignored file: `FILESTATUS_IDEA_FILESTATUS_IGNORED`.
    Ignored,
    /// An excluded folder. IntelliJ paints it in the ignored color too.
    Excluded,
    /// A file with problems: the row foreground with the wavy
    /// `FILESTATUS_ERRORS` underline.
    Error,
    /// A modified file: `FILESTATUS_MODIFIED`.
    Modified,
    /// An added file: `FILESTATUS_ADDED`.
    Added,
    /// An unversioned file: `FILESTATUS_UNKNOWN`.
    Unversioned,
    /// A setting changed from its default, such as an action whose
    /// shortcuts differ from the parent keymap: `Tree.modifiedItemForeground`.
    ModifiedItem,
}

impl RowTextStyle {
    /// The text color, or `None` to keep the row foreground.
    pub fn foreground(self, tokens: &IjTokens) -> Option<IjColor> {
        let status = tokens.file_status();
        match self {
            Self::Normal | Self::Error => None,
            Self::Dim => Some(tokens.text().info_foreground()),
            Self::Ignored | Self::Excluded => Some(status.ignored()),
            Self::Modified => Some(status.modified()),
            Self::Added => Some(status.added()),
            Self::Unversioned => Some(status.unknown()),
            Self::ModifiedItem => Some(tokens.keymap().modified_foreground()),
        }
    }

    /// The color of a wavy underline, if the style draws one.
    pub fn wavy_underline(self, tokens: &IjTokens) -> Option<IjColor> {
        match self {
            Self::Error => Some(tokens.file_status().errors_effect_color()),
            _ => None,
        }
    }
}

/// What rows of lists and trees share.
struct RowContent {
    id: ElementId,
    text: SharedString,
    secondary: Option<SharedString>,
    prefix: Option<SharedString>,
    emphasis: Vec<Range<usize>>,
    icon: Option<IconKey>,
    selected: bool,
    focused: bool,
    hovered: bool,
    bold: bool,
    style: RowTextStyle,
    matches: Vec<Range<usize>>,
    trailing: Option<AnyElement>,
    /// Whether text that does not fit ends in an ellipsis. A list cell does
    /// (`SimpleColoredComponent` in a `JBList`); a tree row keeps its
    /// preferred width and is cut off by the viewport.
    ellipsis: bool,
    /// A width the icon is centered in, when a tree evens its icons out.
    icon_width: Option<i32>,
}

impl RowContent {
    fn new(id: ElementId, text: SharedString) -> Self {
        Self {
            id,
            text,
            secondary: None,
            prefix: None,
            emphasis: Vec::new(),
            icon: None,
            selected: false,
            focused: true,
            hovered: false,
            bold: false,
            style: RowTextStyle::Normal,
            matches: Vec::new(),
            trailing: None,
            ellipsis: true,
            icon_width: None,
        }
    }

    /// The row background, or `None` when it follows the pointer.
    fn colors(&self, tokens: &RowTokens) -> (Option<Hsla>, Hsla) {
        match (self.selected, self.focused) {
            (true, true) => (
                Some(tokens.selection_background().into()),
                tokens.selection_foreground().into(),
            ),
            (true, false) => (
                Some(tokens.selection_inactive_background().into()),
                tokens.selection_inactive_foreground().into(),
            ),
            (false, _) if self.hovered => (
                Some(hover_color(tokens, self.focused)),
                tokens.foreground().into(),
            ),
            (false, _) => (None, tokens.foreground().into()),
        }
    }

    /// The main text's own style: bold and the [`RowTextStyle`].
    fn text_highlight(&self, cx: &App) -> HighlightStyle {
        let tokens = cx.ij_tokens();
        HighlightStyle {
            color: self.style.foreground(tokens).map(Into::into),
            font_weight: self.bold.then_some(FontWeight::SEMIBOLD),
            underline: self
                .style
                .wavy_underline(tokens)
                .map(|color| UnderlineStyle {
                    thickness: ij_px(tokens.file_status().wave_thickness(), cx),
                    color: Some(color.into()),
                    wavy: true,
                }),
            ..HighlightStyle::default()
        }
    }

    /// The label: the text in its style, then the secondary text in the
    /// info color, with speed search matches highlighted
    /// (`SpeedSearchUtil`).
    fn label(&self, cx: &App) -> StyledText {
        let text_tokens = cx.ij_tokens().text();
        let match_style = HighlightStyle {
            background_color: Some(text_tokens.search_match_background().into()),
            color: Some(text_tokens.search_match_foreground().into()),
            ..HighlightStyle::default()
        };
        let base = self.text_highlight(cx);
        let bold = HighlightStyle {
            font_weight: Some(FontWeight::BOLD),
            ..HighlightStyle::default()
        };
        // Split the main text at every match and emphasis boundary; each
        // piece keeps the base weight and underline. Highlights must be
        // sorted and disjoint.
        let valid = |range: &&Range<usize>| range.end <= self.text.len() && range.start < range.end;
        let mut cuts: Vec<usize> = vec![0, self.text.len()];
        for range in self.matches.iter().chain(&self.emphasis).filter(valid) {
            cuts.extend([range.start, range.end]);
        }
        cuts.retain(|cut| self.text.is_char_boundary(*cut));
        cuts.sort_unstable();
        cuts.dedup();
        let inside = |ranges: &[Range<usize>], start: usize| {
            ranges
                .iter()
                .any(|range| range.start <= start && start < range.end)
        };
        let offset = self.prefix.as_ref().map_or(0, |prefix| prefix.len() + 1);
        let mut highlights: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
        if let Some(prefix) = &self.prefix {
            highlights.push((
                0..prefix.len(),
                HighlightStyle {
                    color: Some(text_tokens.info_foreground().into()),
                    ..HighlightStyle::default()
                },
            ));
        }
        for pair in cuts.windows(2) {
            let (start, end) = (pair[0], pair[1]);
            if start >= end {
                continue;
            }
            let mut style = base;
            if inside(&self.emphasis, start) {
                style = style.highlight(bold);
            }
            if inside(&self.matches, start) {
                style = style.highlight(match_style);
            }
            highlights.push((start + offset..end + offset, style));
        }
        let main = match &self.prefix {
            Some(prefix) => format!("{prefix} {}", self.text),
            None => self.text.to_string(),
        };
        let text = match &self.secondary {
            Some(secondary) => {
                let start = main.len() + 1;
                let text = format!("{main} {secondary}");
                highlights.push((
                    start..text.len(),
                    HighlightStyle {
                        color: Some(text_tokens.info_foreground().into()),
                        ..HighlightStyle::default()
                    },
                ));
                SharedString::from(text)
            }
            None => SharedString::from(main),
        };
        StyledText::new(text).with_highlights(highlights)
    }

    /// The cell renderer: padding, icon, and label
    /// (`SimpleColoredComponent`).
    fn renderer(&self, tokens: &RowTokens, icon_gap: i32, cx: &App) -> gpui_kit::Div {
        div()
            .flex()
            .flex_row()
            .items_center()
            .min_w_0()
            .flex_1()
            .pl(ij_px(tokens.renderer_padding(), cx))
            .gap(ij_px(icon_gap, cx))
            .whitespace_nowrap()
            .when_some(self.icon, |this, icon| match self.icon_width {
                Some(width) => this.child(
                    div()
                        .flex()
                        .flex_none()
                        .justify_center()
                        .w(ij_px(width, cx))
                        .child(IjIcon::new(icon)),
                ),
                None => this.child(IjIcon::new(icon)),
            })
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .when(self.ellipsis, |this| this.text_ellipsis())
                    .pt(label_baseline_padding(tokens.row_height(), cx))
                    .child(self.label(cx)),
            )
    }
}

fn hover_color(tokens: &RowTokens, focused: bool) -> Hsla {
    if focused {
        tokens.hover_background().into()
    } else {
        tokens.hover_inactive_background().into()
    }
}

macro_rules! row_builders {
    () => {
        /// An icon before the text.
        pub fn icon(mut self, icon: IconKey) -> Self {
            self.content.icon = Some(icon);
            self
        }

        /// Centers the icon in `width`, for rows whose icons are evened out
        /// to one width (a `ColoredTreeCellRenderer` with an 18px
        /// `EmptyIcon`, as the keymap tree's `getEvenIcon`).
        pub fn icon_width(mut self, width: i32) -> Self {
            self.content.icon_width = Some(width);
            self
        }

        /// Dimmer text after the main text, such as a path.
        pub fn secondary(mut self, text: impl Into<SharedString>) -> Self {
            self.content.secondary = Some(text.into());
            self
        }

        /// Dimmer text before the main text, such as a line number.
        pub fn prefix(mut self, text: impl Into<SharedString>) -> Self {
            self.content.prefix = Some(text.into());
            self
        }

        /// Byte ranges of the main text drawn bold.
        pub fn emphasis(mut self, ranges: impl IntoIterator<Item = Range<usize>>) -> Self {
            self.content.emphasis = ranges.into_iter().collect();
            self
        }

        /// Marks the row selected.
        pub fn selected(mut self, selected: bool) -> Self {
            self.content.selected = selected;
            self
        }

        /// Whether the list or tree has focus: a selected row of an
        /// unfocused component uses the inactive selection colors. Default
        /// `true`.
        pub fn focused(mut self, focused: bool) -> Self {
            self.content.focused = focused;
            self
        }

        /// Pins the hover look.
        pub fn hovered(mut self, hovered: bool) -> Self {
            self.content.hovered = hovered;
            self
        }

        /// Draws the main text bold, as IntelliJ shows a project root.
        pub fn bold(mut self, bold: bool) -> Self {
            self.content.bold = bold;
            self
        }

        /// Paints the main text in a semantic style, such as a file status.
        pub fn text_style(mut self, style: RowTextStyle) -> Self {
            self.content.style = style;
            self
        }

        /// Byte ranges of the text that match the speed search query.
        pub fn matches(mut self, matches: impl IntoIterator<Item = Range<usize>>) -> Self {
            self.content.matches = matches.into_iter().collect();
            self
        }

        /// An element at the end of the row, such as a shortcut or a count.
        pub fn trailing(mut self, element: impl IntoElement) -> Self {
            self.content.trailing = Some(element.into_any_element());
            self
        }
    };
}

/// A list row: 24px (22 compact), an optional icon, text, and secondary
/// text, with IntelliJ's rounded selection in focused and unfocused colors.
///
/// The row is presentation only; a list owns selection and clicks.
#[derive(IntoElement)]
pub struct ListRow {
    content: RowContent,
}

impl ListRow {
    /// A row showing `text`.
    pub fn new(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Self {
        Self {
            content: RowContent::new(id.into(), text.into()),
        }
    }

    row_builders!();
}

impl RenderOnce for ListRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = *cx.ij_tokens().list();
        render_row(self.content, &tokens, None, cx)
    }
}

/// Where a tree row's chevron and renderer go
/// (`ClassicPainter.getControlOffset` / `getRendererOffset`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TreeGeometry {
    control_offset: i32,
    renderer_offset: i32,
    control_width: i32,
}

impl TreeGeometry {
    /// `depth` 0 is a top-level node.
    fn new(tokens: &RowTokens, depth: usize) -> Self {
        let control = IconSize::Small.base_size() as i32;
        let half = control / 2;
        let left = tokens.left_child_indent().max(half);
        let right = tokens.right_child_indent();
        let level = left + right;
        let nested = depth as i32 * level;
        Self {
            control_offset: nested + left - half,
            renderer_offset: nested
                + (control + left - half + tokens.expand_control_gap()).max(left + right),
            control_width: control,
        }
    }
}

/// A tree row: a [`ListRow`] indented by depth with an expand chevron
/// (`Tree.leftChildIndent` / `Tree.rightChildIndent`, `ClassicPainter`).
/// Where the renderer (the icon, then the text) of a [`TreeRow`] at `depth`
/// starts, from the row's left edge: for a row a tree draws itself beside
/// its [`TreeRow`]s, such as a separator line.
pub fn tree_renderer_offset(tokens: &RowTokens, depth: usize) -> i32 {
    TreeGeometry::new(tokens, depth).renderer_offset
}

#[derive(IntoElement)]
pub struct TreeRow {
    content: RowContent,
    depth: usize,
    expandable: bool,
    expanded: bool,
    on_toggle: Option<ToggleHandler>,
}

impl TreeRow {
    /// A row showing `text`.
    pub fn new(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Self {
        Self {
            content: RowContent::new(id.into(), text.into()),
            depth: 0,
            expandable: false,
            expanded: false,
            on_toggle: None,
        }
    }

    /// Nesting depth; 0 is a top-level node.
    pub fn depth(mut self, depth: usize) -> Self {
        self.depth = depth;
        self
    }

    /// Whether the node has children and shows a chevron.
    pub fn expandable(mut self, expandable: bool) -> Self {
        self.expandable = expandable;
        self
    }

    /// Whether the node's children are shown.
    pub fn expanded(mut self, expanded: bool) -> Self {
        self.expanded = expanded;
        self
    }

    /// Runs `handler` when the chevron is clicked. The click does not reach
    /// the row.
    pub fn on_toggle(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_toggle = Some(Rc::new(handler));
        self
    }

    row_builders!();
}

impl RenderOnce for TreeRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = *cx.ij_tokens().tree();
        let options = crate::AppearanceOptions::get(cx);
        let geometry = TreeGeometry::new(&tokens, self.depth);
        let on_toggle = self.on_toggle;
        let chevron = self.expandable.then(|| {
            div()
                .id("chevron")
                .when_some(on_toggle, |this, handler| {
                    this.on_click(move |event, window, cx| {
                        cx.stop_propagation();
                        handler(event, window, cx);
                    })
                })
                .flex_none()
                .w(ij_px(geometry.control_width, cx))
                .child(IjIcon::new(if self.expanded {
                    icons::general::CHEVRON_DOWN
                } else {
                    icons::general::CHEVRON_RIGHT
                }))
        });
        let lead = div()
            .relative()
            .when(
                options.enabled(crate::AppearanceOption::IndentGuides),
                |lead| {
                    lead.children((0..self.depth).map(|depth| {
                        let guide = TreeGeometry::new(&tokens, depth);
                        div()
                            .absolute()
                            .top_0()
                            .h_full()
                            .w(ij_px(1, cx))
                            .left(ij_px(guide.control_offset + guide.control_width / 2, cx))
                            .bg(cx.ij_tokens().separator().color())
                    }))
                },
            )
            .flex()
            .flex_row()
            .flex_none()
            .h_full()
            .items_center()
            .map(|this| match chevron {
                Some(chevron) => this
                    .pl(ij_px(geometry.control_offset, cx))
                    .child(chevron)
                    .pr(ij_px(
                        geometry.renderer_offset - geometry.control_offset - geometry.control_width,
                        cx,
                    )),
                None => this.pl(ij_px(geometry.renderer_offset, cx)),
            });
        let mut content = self.content;
        content.ellipsis = false;
        render_row(content, &tokens, Some(lead.into_any_element()), cx)
    }
}

fn render_row(
    content: RowContent,
    tokens: &RowTokens,
    lead: Option<AnyElement>,
    cx: &App,
) -> AnyElement {
    let (background, foreground) = content.colors(tokens);
    let hover = hover_color(tokens, content.focused);
    let follows_pointer = background.is_none();
    let renderer = content.renderer(tokens, tokens.icon_text_gap(), cx);
    div()
        .id(content.id)
        .flex()
        .flex_row()
        .items_center()
        .w_full()
        .flex_none()
        .h(ij_px(tokens.row_height(), cx))
        .rounded(ij_radius(tokens.selection_arc(), cx))
        .text_size(ui_font_size(0, cx))
        .text_color(foreground)
        .when_some(background, |this, color| this.bg(color))
        .when(follows_pointer, |this| this.hover(|style| style.bg(hover)))
        .children(lead)
        .child(renderer)
        .children(content.trailing)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ij_theme::{IjDensity, IjThemeKind, IjThemes};

    #[test]
    fn tree_geometry_follows_the_classic_painter() {
        let themes = IjThemes::builtin().unwrap();
        let tokens = *themes
            .get(IjThemeKind::IslandsDark)
            .tokens(IjDensity::Default)
            .tree();
        // leftChildIndent 7 is less than half the 16px chevron, so the left
        // indent is 8 and a level is 8 + 11.
        assert_eq!(
            TreeGeometry::new(&tokens, 0),
            TreeGeometry {
                control_offset: 0,
                renderer_offset: 19,
                control_width: 16
            }
        );
        let nested = TreeGeometry::new(&tokens, 2);
        assert_eq!(nested.control_offset, 38);
        assert_eq!(nested.renderer_offset, 57);
    }

    #[test]
    fn row_text_styles_resolve_to_file_status_tokens() {
        let themes = IjThemes::builtin().unwrap();
        for kind in [IjThemeKind::IslandsDark, IjThemeKind::IslandsLight] {
            let tokens = themes.get(kind).tokens(IjDensity::Default);
            let status = tokens.file_status();
            let fg = |style: RowTextStyle| style.foreground(tokens);
            assert_eq!(fg(RowTextStyle::Normal), None);
            assert_eq!(fg(RowTextStyle::Dim), Some(tokens.text().info_foreground()));
            assert_eq!(fg(RowTextStyle::Ignored), Some(status.ignored()));
            assert_eq!(
                fg(RowTextStyle::Excluded),
                Some(status.ignored()),
                "excluded folders use the ignored color"
            );
            assert_eq!(fg(RowTextStyle::Modified), Some(status.modified()));
            assert_eq!(fg(RowTextStyle::Added), Some(status.added()));
            assert_eq!(fg(RowTextStyle::Unversioned), Some(status.unknown()));
            assert_eq!(fg(RowTextStyle::Error), None, "errors keep the text color");
            assert_eq!(
                RowTextStyle::Error.wavy_underline(tokens),
                Some(status.errors_effect_color())
            );
            assert_eq!(RowTextStyle::Ignored.wavy_underline(tokens), None);
        }
    }
}
