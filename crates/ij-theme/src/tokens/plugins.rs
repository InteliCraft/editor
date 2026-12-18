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
    /// Settings › Plugins: the Marketplace and Installed tabs, the plugin
    /// list and the detail pane.
    PluginsTokens {
        /// The share of the page the plugin list takes; the detail pane has
        /// the rest (measured: the list is about 45% of the page).
        list_proportion: f32,
        /// The logo in a list row (`PluginLogo`: the small logo is 40×40).
        list_icon_size: i32,
        /// The logo in the detail header (`PluginLogo`: the big logo is
        /// 80×80).
        detail_icon_size: i32,
        /// A list row's insets (`ListPluginComponent`:
        /// `JBUI.Borders.empty(10)`).
        list_row_insets: IjInsets,
        /// Between the logo and the text, and between the row's text and
        /// its button (`ListPluginComponent`: `JBUI.scale(10)`).
        list_row_gap: i32,
        /// Between the name and the metadata line of a row (measured 4).
        list_line_gap: i32,
        /// A section header's height (`PluginsGroupComponent` title,
        /// measured 28).
        section_header_height: i32,
        /// The detail pane's insets (`PluginDetailsPageComponent`,
        /// measured 16 above and 20 at the sides).
        detail_insets: IjInsets,
        /// The detail name's font size offset (`JBFont.h2()`: +5 at 13).
        detail_name_font_delta: i32,
        /// The metadata font size offset (`JBFont.small()`: -2 at 13).
        meta_font_delta: i32,
        /// Between metadata items (`ListPluginComponent` metrics panel,
        /// measured 8).
        meta_gap: i32,
        /// A tag chip's insets (`TagComponent`: `JBUI.Borders.empty(1, 8)`).
        tag_insets: IjInsets,
        /// A tag chip's arc (`TagComponent`: 8).
        tag_arc: i32,
        /// The height of the header tab strip and its underline
        /// (`TabbedPaneHeaderComponent`, measured 40 and 3 like the tool
        /// window content tabs).
        tab_underline_height: i32,
        /// The horizontal padding of a header tab (measured 10).
        tab_padding: i32,
        /// The width of the permission prompt's text (`Messages` dialogs
        /// wrap their message at about 400, measured).
        dialog_width: i32,
        /// The detail header's version selector (`PluginDetailsPageComponent`
        /// version combo, measured 100 wide).
        version_combo_width: i32,
        /// The URL field of Manage Plugin Repositories
        /// (`PluginHostsConfigurable`'s table, measured 450 wide).
        url_field_width: i32,
        /// The page's background: `Plugins.background`, else the list
        /// background (`PluginManagerConfigurable.MAIN_BG_COLOR`).
        background: IjColor,
        /// `Plugins.hoverBackground`: a list row under the pointer.
        hover_background: IjColor,
        /// The selected list row: `Plugins.lightSelectionBackground`, else
        /// `List.selectionBackground` in the New UI.
        selection_background: IjColor,
        /// `Plugins.SectionHeader.background`.
        section_header_background: IjColor,
        /// `Plugins.SectionHeader.foreground`.
        section_header_foreground: IjColor,
        /// `Plugins.Button.installForeground`: the outlined Install button.
        install_foreground: IjColor,
        /// `Plugins.Button.installBorderColor`.
        install_border_color: IjColor,
        /// `Plugins.Button.installFillBackground`: Install when focused or
        /// hovered.
        install_fill_background: IjColor,
        /// `Plugins.Button.installFillForeground`.
        install_fill_foreground: IjColor,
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
        /// `Counter.background`: the update count on the Installed tab and
        /// the Settings tree.
        counter_background: IjColor,
        /// `Counter.foreground`.
        counter_foreground: IjColor,
        /// The tab underline: `DefaultTabs.underlineColor`.
        tab_underline_color: IjColor,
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
            list_proportion: 0.45,
            list_icon_size: 40,
            detail_icon_size: 80,
            list_row_insets: IjInsets::new(10, 10, 10, 10),
            list_row_gap: 10,
            list_line_gap: 4,
            section_header_height: 28,
            detail_insets: IjInsets::new(16, 20, 0, 20),
            detail_name_font_delta: 5,
            meta_font_delta: -2,
            meta_gap: 8,
            tag_insets: IjInsets::new(1, 8, 1, 8),
            tag_arc: 8,
            tab_underline_height: 3,
            tab_padding: 10,
            dialog_width: 400,
            version_combo_width: 100,
            url_field_width: 450,
            background: self.color(
                &["Plugins.background", "List.background"],
                self.pick(0xFFFFFF, 0x2B2D30),
            ),
            hover_background: self.color(
                &["Plugins.hoverBackground", "List.hoverBackground"],
                self.pick(0xEDF3FF, 0x2B2D30),
            ),
            selection_background: selection,
            section_header_background: self.color(
                &["Plugins.SectionHeader.background"],
                self.pick(0xF7F8FA, 0x2B2D30),
            ),
            section_header_foreground: self.color(
                &["Plugins.SectionHeader.foreground", "Label.infoForeground"],
                self.pick(0x818594, 0x6F737A),
            ),
            install_foreground: self.color(
                &["Plugins.Button.installForeground"],
                self.pick(0x208A3C, 0x57965C),
            ),
            install_border_color: self.color(
                &["Plugins.Button.installBorderColor"],
                self.pick(0x208A3C, 0x57965C),
            ),
            install_fill_background: self.color(
                &["Plugins.Button.installFillBackground"],
                self.pick(0x208A3C, 0x57965C),
            ),
            install_fill_foreground: self.color(
                &["Plugins.Button.installFillForeground"],
                self.pick(0xFFFFFF, 0xFFFFFF),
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
            counter_background: self.color(&["Counter.background"], self.pick(0x8F95A1, 0x8F95A1)),
            counter_foreground: self.color(&["Counter.foreground"], self.pick(0xFFFFFF, 0x000000)),
            tab_underline_color: self.color(
                &["DefaultTabs.underlineColor", "TabbedPane.underlineColor"],
                self.pick(0x3574F0, 0x3574F0),
            ),
            verified_foreground: self
                .color(&["Label.successForeground"], self.pick(0x208A3C, 0x57965C)),
            warning_foreground: self
                .color(&["Label.warningForeground"], self.pick(0xA46704, 0xD6AE58)),
        }
    }
}
