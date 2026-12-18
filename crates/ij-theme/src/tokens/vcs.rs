//! The VCS token groups: the Commit tool window, the branch popup, the diff
//! viewer ([`VcsTokens`]) and the Git log ([`VcsLogTokens`]).

use super::Source;
use crate::value::{IjColor, IjInsets};

token_group! {
    /// The Commit tool window, the branch popup, change markers' popup and
    /// the diff viewer.
    VcsTokens {
        /// The background of inserted lines in a diff: the `DIFF_INSERTED`
        /// scheme attributes.
        diff_inserted: IjColor,
        /// `DIFF_MODIFIED`.
        diff_modified: IjColor,
        /// `DIFF_DELETED`.
        diff_deleted: IjColor,
        /// The share of the Commit tool window's body (below its header)
        /// the changes tree takes; the commit panel gets the rest
        /// (`ChangesViewCommitPanelSplitter`'s
        /// `COMMIT_TOOL_WINDOW_DEFAULT_PROPORTION`, 0.6).
        commit_splitter_proportion: f32,
        /// The sides and bottom of the commit panel: the message field and
        /// buttons sit 12px in from the island's sides and 7px above its
        /// visible bottom, 5px above the content's (measured on IDEA 2026.3).
        commit_panel_insets: IjInsets,
        /// The row of the Amend check box, its "last commit" link and the
        /// history button: a toolbar row (5 + 24 + 5).
        commit_options_height: i32,
        /// Between the options row and the message field.
        commit_message_top_gap: i32,
        /// Between the message field and the buttons.
        commit_buttons_top_gap: i32,
        /// Around the text in the commit message field, inside its border,
        /// less the extra-small text area's own 4px side padding (measured:
        /// the text starts 8px in, its first line 5px down).
        commit_message_insets: IjInsets,
        /// Between the Commit and Commit and Push… buttons.
        commit_button_gap: i32,
        /// Between the Amend label and the "last commit" link.
        commit_amend_link_gap: i32,
        /// Between the "last commit" link's text and its chevron.
        commit_link_icon_gap: i32,
        /// Between the link's chevron and the history button.
        commit_history_gap: i32,
        /// The side padding of the Commit buttons inside their 1px border
        /// (measured: "Commit" is 75px wide).
        push_button_insets: IjInsets,
        /// Between a change row's chevron and its check box, and between
        /// the box and the icon or text (`ChangesTreeCellRenderer`, measured
        /// on IDEA 2026.3).
        check_box_gap: i32,
        /// The side of a check box: the New UI `checkBox.svg` box, 16px
        /// with its border.
        check_box_size: i32,
        /// The width of the branch popup: `GitBranchesTreePopup`'s default
        /// size in the New UI.
        branch_popup_width: i32,
        /// The height of the branch popup's tree before it scrolls.
        branch_popup_max_height: i32,
        /// The width of the New Branch dialog's name field
        /// (`GitNewBranchDialog`'s `JBUI.scale(300)` column).
        new_branch_field_width: i32,
        /// The border of the change marker popup:
        /// `VersionControl.MarkerPopup.borderColor`.
        marker_popup_border_color: IjColor,
        /// Between the rows of a small VCS dialog (`UI.PanelFactory`'s
        /// vertical gap, `JBUI.scale(8)`-like).
        dialog_gap: i32,
        /// The width of the branch popup's second step (a branch's
        /// actions).
        popup_step_width: i32,
        /// Between the branch popup and its second step.
        popup_step_gap: i32,
        /// Around an empty list's text.
        empty_text_padding: i32,
        /// The indent of one level of the changes tree (measured: 19, a
        /// pixel more than the tree's 7 + 11 child indents).
        change_tree_indent: i32,
        /// Above the first row of the changes tree: the tree's 1px top
        /// border and its 4px inset (measured).
        commit_tree_top: i32,
        /// The splitter's divider, which the proportion leaves out
        /// (`OnePixelSplitter`'s 1px).
        splitter_divider: i32,
        /// Between the controls of a horizontal toolbar row that holds more
        /// than icon buttons (`ActionToolbar` component gap).
        toolbar_gap: i32,
        /// Around a horizontal action toolbar: `ToolBar.horizontalToolbarInsets`,
        /// New UI default 5,7 (`JBUI.CurrentTheme.Toolbar`).
        toolbar_insets: IjInsets,
        /// Around each button of an action toolbar: `Toolbar.Button.buttonInsets`,
        /// default 1,2, which makes a 22px button 26 wide and 24 high.
        toolbar_button_insets: IjInsets,
        /// The side gaps of a toolbar separator (`ActionToolbarImpl`'s
        /// separator, 3px each side of a 1px line).
        toolbar_separator_gap: i32,
        /// The height of a toolbar separator line.
        toolbar_separator_height: i32,
        /// `ToolBar.separatorColor`.
        toolbar_separator_color: IjColor,
        /// Between a check box and its label (`CheckBox.textIconGap`
        /// with the box's own margin).
        check_box_label_gap: i32,
        /// The check box border (`DarculaCheckBoxBorder`'s 1px line).
        check_box_border_width: f32,
        /// The bar of an indeterminate check box.
        check_box_dash_thickness: f32,
        /// Between a change row's file icon and its name (measured).
        change_icon_text_gap: i32,
        /// Between a change row's name and its gray location text
        /// (`ChangesBrowserNodeRenderer`'s spacing).
        secondary_text_gap: i32,
        /// The change popup's toolbar background:
        /// `VersionControl.MarkerPopup.Toolbar.background`.
        marker_popup_toolbar_background: IjColor,
        /// The border width of the change popup (`LineStatusMarkerPopupPanel`'s
        /// 1px line border).
        marker_popup_border_width: f32,
        /// Around the old text in the change popup.
        marker_popup_text_insets: IjInsets,
        /// The change popup's widest text before it is cut
        /// (`LineStatusMarkerPopupPanel.getEditorTextWidth` caps it to the
        /// editor's visible width; this is a typical cap).
        marker_popup_max_width: i32,
        /// Between the branch popup and the VCS widget above it
        /// (`JBPopup.showUnderneathOf`'s gap).
        branch_popup_offset: i32,
        /// Around the diff viewer's side titles (`DiffContentTitle`
        /// `Diff.ContentTitle.insets`).
        diff_title_insets: IjInsets,
        /// The annotation gutter's age colors: the scheme's
        /// `VCS_ANNOTATIONS_COLOR_1`..`5` anchors, newest first
        /// (`AnnotationsSettings.ANCHOR_COLOR_KEYS`).
        annotation_anchors: [IjColor; 5],
        /// The annotation text: the scheme's `ANNOTATIONS_COLOR`.
        annotation_foreground: IjColor,
        /// The text of the lines of the newest commit:
        /// `ANNOTATIONS_LAST_COMMIT_COLOR`
        /// (`AnnotationSource.LOCAL.getColor(true)`).
        annotation_last_commit_foreground: IjColor,
        /// The gap each annotation column adds, half on each side of its
        /// text (`EditorGutterComponentImpl.GAP_BETWEEN_ANNOTATIONS`, 5).
        annotation_column_gap: i32,
        /// The gap after the annotations, before the line numbers' own gap
        /// (`EditorGutterLayout.createNewUILayout`'s `areaGap()`, the
        /// gutter's 5px gap between areas).
        annotation_area_gap: i32,
    }
}

token_group! {
    /// The Git tool window's Log tab: the commit table with its graph, the
    /// branches panel and the details pane.
    VcsLogTokens {
        /// `VersionControl.Log.Commit.rowHeight`
        /// (`JBUI.CurrentTheme.VersionControl.Log.rowHeight()`, 26).
        row_height: i32,
        /// The width of one graph lane at [`PaintParameters.ROW_HEIGHT`] 22
        /// (`PaintParameters.WIDTH_NODE`); it scales with the row height.
        lane_width: i32,
        /// `PaintParameters.CIRCLE_RADIUS` at row height 22.
        circle_radius: i32,
        /// `PaintParameters.THICK_LINE` at row height 22.
        line_thickness: f32,
        /// `PaintParameters.ROW_HEIGHT`, the height the graph metrics are
        /// given for.
        graph_base_row_height: i32,
        /// `PaintParameters.GRAPH_TEXT_GAP` at row height 22.
        graph_text_gap: i32,
        /// `VersionControl.Log.Graph.saturation`.
        graph_saturation: f32,
        /// `VersionControl.Log.Graph.brightness`.
        graph_brightness: f32,
        /// `VersionControl.Log.Commit.currentBranchBackground`: rows of
        /// commits on the current branch.
        current_branch_background: IjColor,
        /// `VersionControl.Log.Commit.unmatchedForeground`: commits a
        /// filter does not match.
        unmatched_foreground: IjColor,
        /// `VersionControl.Log.Commit.hoveredBackground`.
        hovered_background: IjColor,
        /// `VersionControl.Log.Commit.Reference.foreground`: ref label text.
        reference_foreground: IjColor,
        /// `VersionControl.GitLog.headIconColor`.
        head_color: IjColor,
        /// `VersionControl.GitLog.localBranchIconColor`.
        local_branch_color: IjColor,
        /// `VersionControl.GitLog.remoteBranchIconColor`.
        remote_branch_color: IjColor,
        /// `VersionControl.GitLog.tagIconColor`.
        tag_color: IjColor,
        /// Between ref labels (`LabelPainter.MIDDLE_PADDING`, 12).
        label_gap: i32,
        /// Between a ref label's icon and its name
        /// (`LabelPainter.ICON_TEXT_PADDING`, 1 in the New UI).
        label_icon_text_gap: i32,
        /// The side of a ref label's tag icon: the reference font's line
        /// height (`LabelIcon`, drawn by `TagPainter` on a 16px grid).
        label_icon_size: i32,
        /// How much smaller than the table font ref names are
        /// (`LabelPainter.getReferenceFont`, 1).
        label_font_size_decrease: i32,
        /// How much larger the current commit's ring is than a node
        /// (`HeadNodePainter.RADIUS_DELTA`, 2 at row height 22).
        head_node_radius_delta: i32,
        /// The author column's width: IntelliJ fits it to the longest
        /// visible author; this is the fit of the fixture's authors.
        author_column_width: i32,
        /// The date column's width, fitted to `dd/MM/yyyy, HH:mm` dates and
        /// the table's scroll bar.
        date_column_width: i32,
        /// The branches panel's width when the log opens, its tool strip
        /// aside.
        branches_panel_width: i32,
        /// The details pane's width when the log opens.
        details_width: i32,
        /// The share of the details pane the changed files take, over the
        /// commit details (measured).
        details_proportion: f32,
        /// The filter field's width.
        filter_field_width: i32,
        /// Around the branch and filter search fields (measured, 3).
        search_field_margin: i32,
        /// The height of the branch and filter search fields (measured, 30).
        search_field_height: i32,
        /// Between a search field's icon and its text (measured).
        search_field_icon_gap: i32,
        /// The filter bar's height: the search field, 3px above it and 4
        /// below (measured).
        filter_bar_height: i32,
        /// Between the filter field and the first filter button.
        filter_bar_gap: i32,
        /// Before the right toolbar, after the filter overflow chevron.
        filter_overflow_gap: i32,
        /// The branches tree: the first row's top below the search field.
        branch_tree_top: i32,
        /// The branches tree's left inset before the first chevron.
        branch_tree_left: i32,
        /// The indent of one level of the branches tree.
        branch_tree_indent: i32,
        /// Between a branch row's chevron slot and its icon.
        branch_icon_gap: i32,
        /// Between a branch row's icon and its name.
        branch_text_gap: i32,
        /// Between a group row's chevron slot and its name (no icon).
        branch_group_text_gap: i32,
        /// The current branch's tag icon (`expui/vcs/currentBranch.svg`:
        /// #FFAF0F light, #F2C55C dark).
        current_branch_icon_color: IjColor,
        /// The top of the changes pane's empty text below the area's top.
        empty_text_top: i32,
        /// The top of the commit details' empty text below the splitter.
        details_empty_text_top: i32,
        /// Between the header's title and its first content tab.
        header_tabs_start: i32,
        /// Between two content tabs.
        header_tab_gap: i32,
        /// Inside a content tab's pill, beside its 1px border.
        header_tab_padding: i32,
        /// Between a content tab's name and its close button.
        header_tab_close_gap: i32,
        /// Between the lines of the details pane's commit text.
        details_gap: i32,
        /// The side padding of a filter bar button
        /// (`VcsLogPopupComponent`'s border).
        filter_button_padding: i32,
        /// The cell padding of the table (`VcsLogGraphTable`'s
        /// `JBUI.Borders.empty(0, 7)`-like cell inset).
        cell_padding: i32,
    }
}

impl VcsLogTokens {
    /// The color of graph line `color_id`: `DefaultColorGenerator`, the
    /// id hashed to a hue and drawn at the theme's saturation and
    /// brightness. Id 0 is a head without a ref, drawn black upstream.
    pub fn graph_color(&self, color_id: i32) -> IjColor {
        if color_id == 0 {
            return IjColor::from_rgb(0, 0, 0);
        }
        // `rangeFix(n) = abs(n % 100) + 70`, in Java's wrapping int math.
        let fix = |n: i32| (n % 100).abs() + 70;
        let r = fix(color_id.wrapping_mul(200).wrapping_add(30));
        let g = fix(color_id.wrapping_mul(130).wrapping_add(50));
        let b = fix(color_id.wrapping_mul(90).wrapping_add(100));
        let hue = rgb_hue(r, g, b);
        hsb_to_rgb(
            hue,
            self.graph_saturation.clamp(0., 1.),
            self.graph_brightness.clamp(0., 1.),
        )
    }
}

/// The hue of `Color.RGBtoHSB`, in `0.0..1.0`.
fn rgb_hue(r: i32, g: i32, b: i32) -> f32 {
    let max = r.max(g).max(b) as f32;
    let min = r.min(g).min(b) as f32;
    if max == 0. || max == min {
        return 0.;
    }
    let range = max - min;
    let (r, g, b) = (r as f32, g as f32, b as f32);
    let redc = (max - r) / range;
    let greenc = (max - g) / range;
    let bluec = (max - b) / range;
    let mut hue = if r == max {
        bluec - greenc
    } else if g == max {
        2.0 + redc - bluec
    } else {
        4.0 + greenc - redc
    } / 6.0;
    if hue < 0. {
        hue += 1.0;
    }
    hue
}

/// `Color.HSBtoRGB`.
fn hsb_to_rgb(hue: f32, saturation: f32, brightness: f32) -> IjColor {
    let channel = |value: f32| (value * 255.0 + 0.5) as u8;
    if saturation == 0. {
        let v = channel(brightness);
        return IjColor::from_rgb(v, v, v);
    }
    let h = (hue - hue.floor()) * 6.0;
    let f = h - h.floor();
    let p = brightness * (1.0 - saturation);
    let q = brightness * (1.0 - saturation * f);
    let t = brightness * (1.0 - saturation * (1.0 - f));
    let (r, g, b) = match h as i32 {
        0 => (brightness, t, p),
        1 => (q, brightness, p),
        2 => (p, brightness, t),
        3 => (p, q, brightness),
        4 => (t, p, brightness),
        _ => (brightness, p, q),
    };
    IjColor::from_rgb(channel(r), channel(g), channel(b))
}

impl Source<'_> {
    fn scheme_background(&self, key: &str, light: u32, dark: u32) -> IjColor {
        self.scheme
            .and_then(|scheme| scheme.attributes(key))
            .and_then(|attributes| attributes.background())
            .unwrap_or_else(|| self.pick(light, dark))
    }

    pub(super) fn vcs(&self) -> VcsTokens {
        VcsTokens {
            // Default and Darcula scheme values.
            diff_inserted: self.scheme_background("DIFF_INSERTED", 0xBEE6BE, 0x294436),
            diff_modified: self.scheme_background("DIFF_MODIFIED", 0xCAD9FA, 0x385570),
            diff_deleted: self.scheme_background("DIFF_DELETED", 0xD6D6D6, 0x484A4A),
            commit_splitter_proportion: 0.6,
            commit_panel_insets: IjInsets::new(0, 12, 5, 12),
            commit_options_height: 34,
            commit_message_top_gap: 4,
            commit_buttons_top_gap: 10,
            commit_message_insets: IjInsets::new(5, 3, 5, 3),
            commit_button_gap: 6,
            commit_amend_link_gap: 5,
            commit_link_icon_gap: 2,
            commit_history_gap: 6,
            push_button_insets: IjInsets::new(0, 13, 0, 13),
            check_box_gap: 7,
            check_box_size: 16,
            branch_popup_width: 400,
            branch_popup_max_height: 520,
            new_branch_field_width: 300,
            marker_popup_border_color: self.color(
                &[
                    "VersionControl.MarkerPopup.borderColor",
                    "Popup.borderColor",
                ],
                self.pick(0xDFE1E5, 0x43454A),
            ),
            dialog_gap: 8,
            popup_step_width: 300,
            popup_step_gap: 2,
            empty_text_padding: 8,
            change_tree_indent: 19,
            commit_tree_top: 5,
            splitter_divider: 1,
            toolbar_gap: 4,
            toolbar_insets: self
                .insets("ToolBar.horizontalToolbarInsets", IjInsets::new(5, 7, 5, 7)),
            toolbar_button_insets: self
                .insets("Toolbar.Button.buttonInsets", IjInsets::new(1, 2, 1, 2)),
            toolbar_separator_gap: 3,
            toolbar_separator_height: 20,
            toolbar_separator_color: self
                .color(&["ToolBar.separatorColor"], self.pick(0xDFE1E5, 0x43454A)),
            check_box_label_gap: 8,
            check_box_border_width: 1.0,
            check_box_dash_thickness: 1.5,
            change_icon_text_gap: 2,
            secondary_text_gap: 7,
            marker_popup_toolbar_background: self.color(
                &[
                    "VersionControl.MarkerPopup.Toolbar.background",
                    "Editor.background",
                ],
                self.pick(0xF7F8FA, 0x2B2D30),
            ),
            marker_popup_border_width: 1.0,
            marker_popup_text_insets: IjInsets::new(4, 8, 4, 8),
            marker_popup_max_width: 640,
            branch_popup_offset: 2,
            diff_title_insets: self.insets("Diff.ContentTitle.insets", IjInsets::uniform(6)),
            // Islands Dark scheme values; Islands Light inherits the
            // expUI light scheme's.
            annotation_anchors: [
                self.scheme_color("VCS_ANNOTATIONS_COLOR_1", 0xA1BEF7, 0x2F5194),
                self.scheme_color("VCS_ANNOTATIONS_COLOR_2", 0xC9DAFB, 0x2D416B),
                self.scheme_color("VCS_ANNOTATIONS_COLOR_3", 0xDEE8FC, 0x283754),
                self.scheme_color("VCS_ANNOTATIONS_COLOR_4", 0xEDF2FA, 0x242D42),
                self.scheme_color("VCS_ANNOTATIONS_COLOR_5", 0xF7F8FA, 0x22252E),
            ],
            annotation_foreground: self.scheme_color("ANNOTATIONS_COLOR", 0x5A5D6B, 0x8D9199),
            annotation_last_commit_foreground: self.scheme_color(
                "ANNOTATIONS_LAST_COMMIT_COLOR",
                0x000000,
                0xCED0D6,
            ),
            annotation_column_gap: 5,
            annotation_area_gap: 5,
        }
    }

    /// A color of the editor scheme (not an attribute), else the default.
    fn scheme_color(&self, key: &str, light: u32, dark: u32) -> IjColor {
        self.scheme
            .and_then(|scheme| scheme.color(key))
            .unwrap_or_else(|| self.pick(light, dark))
    }

    pub(super) fn vcs_log(&self) -> VcsLogTokens {
        // `VcsLogStandardColors.Refs` give the defaults of the icon colors.
        VcsLogTokens {
            row_height: self.int("VersionControl.Log.Commit.rowHeight", 26),
            lane_width: 16,
            circle_radius: 4,
            line_thickness: 1.5,
            graph_base_row_height: 22,
            graph_text_gap: 2,
            graph_saturation: self.float("VersionControl.Log.Graph.saturation", 0.4),
            graph_brightness: self.float("VersionControl.Log.Graph.brightness", 0.65),
            current_branch_background: self.color(
                &["VersionControl.Log.Commit.currentBranchBackground"],
                self.pick(0xE9EEF5, 0x313335),
            ),
            unmatched_foreground: self.color(
                &["VersionControl.Log.Commit.unmatchedForeground"],
                self.pick(0x999999, 0x808080),
            ),
            hovered_background: self.color(
                &[
                    "VersionControl.Log.Commit.hoveredBackground",
                    "Table.hoverBackground",
                ],
                self.pick(0xE9EAEC, 0x2E3033),
            ),
            reference_foreground: self.color(
                &["VersionControl.Log.Commit.Reference.foreground"],
                self.pick(0x6C707E, 0x6F737A),
            ),
            head_color: self.color(
                &["VersionControl.GitLog.headIconColor"],
                self.pick(0xFFD100, 0xE1C731),
            ),
            local_branch_color: self.color(
                &["VersionControl.GitLog.localBranchIconColor"],
                self.pick(0x3CB45C, 0x3CB45C),
            ),
            remote_branch_color: self.color(
                &["VersionControl.GitLog.remoteBranchIconColor"],
                self.pick(0x9F79B5, 0x9F79B5),
            ),
            tag_color: self.color(
                &["VersionControl.GitLog.tagIconColor"],
                self.pick(0x7A7A7A, 0x999999),
            ),
            label_gap: 12,
            label_icon_text_gap: 1,
            label_icon_size: 16,
            label_font_size_decrease: 1,
            head_node_radius_delta: 2,
            author_column_width: 94,
            date_column_width: 156,
            branches_panel_width: 346,
            details_width: 244,
            details_proportion: 0.7,
            filter_field_width: 175,
            search_field_margin: 3,
            search_field_height: 30,
            search_field_icon_gap: 8,
            filter_bar_height: 37,
            filter_bar_gap: 8,
            filter_overflow_gap: 13,
            branch_tree_top: 8,
            branch_tree_left: 11,
            branch_tree_indent: 20,
            branch_icon_gap: 5,
            branch_text_gap: 3,
            branch_group_text_gap: 7,
            current_branch_icon_color: self.pick(0xFFAF0F, 0xF2C55C),
            empty_text_top: 35,
            details_empty_text_top: 14,
            header_tabs_start: 4,
            header_tab_gap: 7,
            header_tab_padding: 8,
            header_tab_close_gap: 8,
            cell_padding: 7,
            details_gap: 4,
            filter_button_padding: 6,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hsb_round_trips_primary_colors() {
        assert_eq!(hsb_to_rgb(0., 1., 1.), IjColor::from_rgb(255, 0, 0));
        assert_eq!(rgb_hue(0, 255, 0), 1. / 3.);
    }
}
