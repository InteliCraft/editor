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
        /// The height of the commit message editor when the window opens:
        /// IntelliJ's `CommitMessage` starts at about four lines.
        commit_message_height: i32,
        /// Around the commit message editor and the buttons under it
        /// (`ChangesViewCommitPanel`'s `JBUI.Borders.empty(6, 10)`-like
        /// inset in the New UI).
        commit_panel_insets: IjInsets,
        /// Between the Commit and Commit and Push… buttons.
        commit_button_gap: i32,
        /// Between a change row's check box and its icon.
        check_box_gap: i32,
        /// The side of a change row's check box (`DarculaCheckBoxUI` 14px
        /// box).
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
        /// Between the controls of a horizontal toolbar row that holds more
        /// than icon buttons (`ActionToolbar` component gap).
        toolbar_gap: i32,
        /// Between a check box and its label (`CheckBox.textIconGap`
        /// with the box's own margin).
        check_box_label_gap: i32,
        /// The check box border (`DarculaCheckBoxBorder`'s 1px line).
        check_box_border_width: f32,
        /// The bar of an indeterminate check box.
        check_box_dash_thickness: f32,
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
        /// The padding inside a ref label (`LabelPainter.LEFT_PADDING` /
        /// `RIGHT_PADDING`, 4).
        label_padding: i32,
        /// Between ref labels (`LabelPainter.MIDDLE_PADDING`, 2).
        label_gap: i32,
        /// The label's corner arc.
        label_arc: i32,
        /// The author column's width: IntelliJ fits it to the longest
        /// visible author; this is a typical fit.
        author_column_width: i32,
        /// The date column's width, fitted to `dd.MM.yy, HH:mm` style dates.
        date_column_width: i32,
        /// The branches panel's width when the log opens.
        branches_panel_width: i32,
        /// The details pane's width when the log opens.
        details_width: i32,
        /// The filter field's width.
        filter_field_width: i32,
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
            commit_message_height: 80,
            commit_panel_insets: IjInsets::new(6, 10, 10, 10),
            commit_button_gap: 8,
            check_box_gap: 4,
            check_box_size: 14,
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
            toolbar_gap: 4,
            check_box_label_gap: 6,
            check_box_border_width: 1.0,
            check_box_dash_thickness: 1.5,
            secondary_text_gap: 8,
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
        }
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
            label_padding: 4,
            label_gap: 2,
            label_arc: 6,
            author_column_width: 150,
            date_column_width: 130,
            branches_panel_width: 200,
            details_width: 340,
            filter_field_width: 200,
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
