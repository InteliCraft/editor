//! The plugins token group: Settings › Plugins, IntelliJ's
//! `PluginManagerConfigurable` ([`PluginsTokens`]).
//!
//! The classes live in
//! `platform/platform-impl/src/com/intellij/ide/plugins/newui/`
//! (`ListPluginComponent`, `PluginDetailsPageComponent`,
//! `PluginsGroupComponent`, `PluginLogo`). Colors read the `Plugins.*` and
//! `Counter.*` theme keys of the Islands themes; metrics the Java code
//! hard-codes are cited, and the ones IntelliJ derives from its layout are
//! marked "measured" (IDEA 2026.3 at 100%).

use super::Source;
use crate::value::{IjColor, IjInsets};

token_group! {
    /// Settings › Plugins, the unified page of IDEA 2026.3
    /// (`UnifiedPluginsPageView`): the search in the banner, the sectioned
    /// plugin list and the detail pane.
    PluginsTokens {
        /// The banner's height on this page, which holds the search field
        /// (measured 45: the line under it).
        banner_height: i32,
        /// The search field's width (`SEARCH_COMPONENT_WIDTH`, 340).
        search_width: i32,
        /// The list's width: half the page, up to this
        /// (`PLUGIN_LIST_DEFAULT_WIDTH`, 350).
        list_width: i32,
        /// The list's least width (`PLUGIN_LIST_MIN_WIDTH`, 280).
        list_min_width: i32,
        /// The logo in a list row (measured 32).
        list_icon_size: i32,
        /// A list row's height (measured 52: the selection's).
        row_height: i32,
        /// Between rows (`ROW_GAP`, 4).
        row_gap: i32,
        /// How far a row's selection stays from the list's sides (measured
        /// 8, `SECTION_HEADER_HOVER_HORIZONTAL_INSET`).
        row_inset: i32,
        /// Inside a row's selection, before the logo and after the control
        /// (measured 8).
        row_padding: i32,
        /// Between the logo and the text (measured 12).
        row_icon_gap: i32,
        /// A row's selection arc (measured 10).
        row_arc: i32,
        /// Between the name and the metadata line of a row (measured 4).
        list_line_gap: i32,
        /// A section header's height (`SECTION_HEADER_HEIGHT`, 40).
        section_header_height: i32,
        /// A section header's insets (`SECTION_HEADER_TOP_INSET` 8,
        /// `SECTION_HEADER_LEFT_INSET` 16, `SECTION_HEADER_BOTTOM_INSET` 4,
        /// `SECTION_HEADER_RIGHT_INSET` 12).
        section_header_insets: IjInsets,
        /// Between a section's title and its count
        /// (`SECTION_HEADER_TEXT_GAP`, 6).
        section_header_text_gap: i32,
        /// After a section's last row, before the line to the next
        /// (`SECTION_GAP`, 8).
        section_gap: i32,
        /// The rows a collapsed section shows
        /// (`PluginSectionState.COLLAPSED_ITEM_LIMIT`, 3).
        collapsed_limit: i32,
        /// The detail pane's insets (measured 14 above the name, 16 at the
        /// sides).
        detail_insets: IjInsets,
        /// The detail name's font size offset (`JBFont.h2()`: +5 at 13).
        detail_name_font_delta: i32,
        /// Under the name, before the homepage link (measured 10).
        detail_name_gap: i32,
        /// Between the homepage link, the button row and the tabs
        /// (measured 11).
        detail_row_gap: i32,
        /// Between the button row and the version beside it (measured 16).
        detail_version_gap: i32,
        /// The detail tabs' height (measured 28).
        detail_tab_height: i32,
        /// A detail tab's text padding (measured 10).
        detail_tab_padding: i32,
        /// The selected detail tab's arc (measured 10).
        detail_tab_arc: i32,
        /// Under the tabs, before their line (measured 5), and under the
        /// line, before the content (measured 16).
        detail_tabs_bottom_gap: i32,
        /// See [`detail_tabs_bottom_gap`](Self::detail_tabs_bottom_gap).
        detail_body_top_gap: i32,
        /// The metadata font size offset (`JBFont.small()`: -1 at 13 in the
        /// New UI, measured 12).
        meta_font_delta: i32,
        /// Between metadata items (measured 8).
        meta_gap: i32,
        /// A tag chip's insets (`TagComponent`: `JBUI.Borders.empty(1, 8)`).
        tag_insets: IjInsets,
        /// A tag chip's arc (`TagComponent`: 8).
        tag_arc: i32,
        /// The width of the permission prompt's text (`Messages` dialogs
        /// wrap their message at about 400, measured).
        dialog_width: i32,
        /// The detail pane's version selector (measured 100 wide).
        version_combo_width: i32,
        /// The URL field of Manage Plugin Repositories
        /// (`PluginHostsConfigurable`'s table, measured 450 wide).
        url_field_width: i32,
        /// The toggle's track (`DarculaOnOffButtonUI`: 26×16).
        toggle_width: i32,
        /// See [`toggle_width`](Self::toggle_width).
        toggle_height: i32,
        /// The on toggle's notch, a 10 disc 3 from the track's end.
        toggle_on_notch: i32,
        /// The off toggle's notch, an 8 ring of 2 stroke 4 from the start.
        toggle_off_notch: i32,
        /// See [`toggle_off_notch`](Self::toggle_off_notch).
        toggle_off_stroke: i32,
        /// The page's background: `Plugins.background`, else the list
        /// background (`PluginManagerConfigurable.MAIN_BG_COLOR`).
        background: IjColor,
        /// `Plugins.hoverBackground`: a list row under the pointer.
        hover_background: IjColor,
        /// The selected list row: `Plugins.lightSelectionBackground`, else
        /// `List.selectionBackground` in the New UI.
        selection_background: IjColor,
        /// `Plugins.SectionHeader.foreground`: a section's count and its
        /// Show more / Show less.
        section_header_foreground: IjColor,
        /// The line between sections and under the tabs: the separator.
        divider_color: IjColor,
        /// `Plugins.Button.updateBackground`: the filled Update button.
        update_background: IjColor,
        /// `Plugins.Button.updateBorderColor`.
        update_border_color: IjColor,
        /// `Plugins.Button.updateForeground`.
        update_foreground: IjColor,
        /// `Plugins.tagBackground`.
        tag_background: IjColor,
        /// `Plugins.tagForeground`.
        tag_foreground: IjColor,
        /// `Plugins.disabledForeground`: a disabled plugin's name.
        disabled_foreground: IjColor,
        /// `Counter.background`: the update count in the Settings tree.
        counter_background: IjColor,
        /// `Counter.foreground`.
        counter_foreground: IjColor,
        /// The selected detail tab's fill and line (measured: the button
        /// fill and border).
        detail_tab_background: IjColor,
        /// See [`detail_tab_background`](Self::detail_tab_background).
        detail_tab_border_color: IjColor,
        /// An unselected detail tab's text: the info foreground.
        detail_tab_foreground: IjColor,
        /// The on toggle's track: the palette's `toggle-on-bg`
        /// (`accent-brand-bg`, 0x3871E1).
        toggle_on_background: IjColor,
        /// The off toggle's track: `toggle-off-bg` (white at 16% in dark,
        /// black at 27% in light).
        toggle_off_background: IjColor,
        /// The toggle's notch: white.
        toggle_notch: IjColor,
        /// The verified badge and "Unverified build" warning colors: the
        /// label's success and warning foregrounds
        /// (`Label.successForeground`, `Label.warningForeground`).
        verified_foreground: IjColor,
        /// See [`verified_foreground`](Self::verified_foreground).
        warning_foreground: IjColor,
    }
}

impl Source<'_> {
    pub(super) fn plugins(&self) -> PluginsTokens {
        let selection = self.color(
            &[
                "Plugins.lightSelectionBackground",
                "List.selectionBackground",
            ],
            self.pick(0xD5E1FF, 0x2E436E),
        );
        PluginsTokens {
            banner_height: 45,
            search_width: 340,
            list_width: 350,
            list_min_width: 280,
            list_icon_size: 32,
            row_height: 52,
            row_gap: 4,
            row_inset: 8,
            row_padding: 8,
            row_icon_gap: 12,
            row_arc: 10,
            list_line_gap: 4,
            section_header_height: 40,
            section_header_insets: IjInsets::new(8, 16, 4, 12),
            section_header_text_gap: 6,
            section_gap: 8,
            collapsed_limit: 3,
            detail_insets: IjInsets::new(14, 16, 0, 16),
            detail_name_font_delta: 5,
            detail_name_gap: 10,
            detail_row_gap: 11,
            detail_version_gap: 16,
            detail_tab_height: 28,
            detail_tab_padding: 10,
            detail_tab_arc: 10,
            detail_tabs_bottom_gap: 5,
            detail_body_top_gap: 16,
            meta_font_delta: -1,
            meta_gap: 8,
            tag_insets: IjInsets::new(1, 8, 1, 8),
            tag_arc: 8,
            dialog_width: 400,
            version_combo_width: 100,
            url_field_width: 450,
            toggle_width: 26,
            toggle_height: 16,
            toggle_on_notch: 10,
            toggle_off_notch: 8,
            toggle_off_stroke: 2,
            background: self.color(
                &["Plugins.background", "List.background"],
                self.pick(0xFFFFFF, 0x2B2D30),
            ),
            hover_background: self.color(
                &["Plugins.hoverBackground", "List.hoverBackground"],
                self.pick(0xEDF3FF, 0x2B2D30),
            ),
            selection_background: selection,
            section_header_foreground: self.color(
                &["Plugins.SectionHeader.foreground", "Label.infoForeground"],
                self.pick(0x818594, 0x6F737A),
            ),
            update_background: self.color(
                &["Plugins.Button.updateBackground"],
                self.pick(0x3574F0, 0x3574F0),
            ),
            update_border_color: self.color(
                &["Plugins.Button.updateBorderColor"],
                self.pick(0x3574F0, 0x3574F0),
            ),
            update_foreground: self.color(
                &["Plugins.Button.updateForeground"],
                self.pick(0xFFFFFF, 0xFFFFFF),
            ),
            tag_background: self.color(&["Plugins.tagBackground"], self.pick(0xEBECF0, 0x393B40)),
            tag_foreground: self.color(
                &["Plugins.tagForeground", "Label.infoForeground"],
                self.pick(0x818594, 0x6F737A),
            ),
            disabled_foreground: self.color(
                &["Plugins.disabledForeground", "Label.disabledForeground"],
                self.pick(0xA8ADBD, 0x5A5D63),
            ),
            divider_color: self.color(
                &["Separator.separatorColor", "Borders.color"],
                self.pick(0xEBECF0, 0x393B40),
            ),
            detail_tab_background: self.color(
                &["Button.startBackground", "Button.background"],
                self.pick(0xFFFFFF, 0x2B2D30),
            ),
            detail_tab_border_color: self.color(
                &["Button.startBorderColor", "Button.borderColor"],
                self.pick(0xC9CCD6, 0x4E5157),
            ),
            detail_tab_foreground: self
                .color(&["Label.infoForeground"], self.pick(0x818594, 0x6F737A)),
            toggle_on_background: self
                .icon_palette_color("toggle-on-bg", IjColor::from_rgb_u32(0x3871E1)),
            toggle_off_background: self.icon_palette_color(
                "toggle-off-bg",
                if self.theme.is_dark() {
                    IjColor::from_rgb_u32(0xFFFFFF).with_alpha(41)
                } else {
                    IjColor::from_rgb_u32(0x000000).with_alpha(69)
                },
            ),
            toggle_notch: IjColor::from_rgb_u32(0xFFFFFF),
            counter_background: self.color(&["Counter.background"], self.pick(0x8F95A1, 0x8F95A1)),
            counter_foreground: self.color(&["Counter.foreground"], self.pick(0xFFFFFF, 0x000000)),
            verified_foreground: self
                .color(&["Label.successForeground"], self.pick(0x208A3C, 0x57965C)),
            warning_foreground: self
                .color(&["Label.warningForeground"], self.pick(0xA46704, 0xD6AE58)),
        }
    }
}
