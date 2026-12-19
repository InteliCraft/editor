//! The menu token group: the main menu bar and Swing popup menus
//! ([`MenuTokens`]).
//!
//! Swing sizes a menu item from its content; where no key names a value,
//! it is measured on IDEA 2026.3.1 at 100% scale (marked "measured").

use super::Source;
use crate::value::{IjColor, IjInsets};

token_group! {
    /// The expanded main menu bar (`ExpandableMenu`, `IdeJMenuBar`) and
    /// the popup menus of the main menu and of context menus
    /// (`IdeaPopupMenuUI`, `DarculaMenuItemUIBase`,
    /// `DarculaMenuSeparatorUI`).
    MenuTokens {
        /// `PopupMenu.background`, then `Menu.background`, default the
        /// popup background.
        background: IjColor,
        /// `Menu.borderColor`, default the popup border.
        border_color: IjColor,
        /// `MenuItem.foreground`, default the label foreground.
        foreground: IjColor,
        /// `MenuItem.disabledForeground`, default the disabled label
        /// foreground.
        disabled_foreground: IjColor,
        /// `MenuItem.acceleratorForeground`, default the info foreground:
        /// shortcuts.
        accelerator_foreground: IjColor,
        /// `MenuItem.selectionBackground`, default the list selection.
        selection_background: IjColor,
        /// `MenuItem.selectionForeground`, default the label foreground.
        selection_foreground: IjColor,
        /// `Menu.separatorColor`, default the popup separator color.
        separator_color: IjColor,
        /// A menu item's height (measured 26: a 24 high selection inside
        /// the outer insets' 1 above and below).
        item_height: i32,
        /// `Menu.borderInsets`, default 6,1 in the New UI
        /// (`DarculaPopupMenuBorder`): the main menu's popups, border
        /// included.
        main_border_insets: IjInsets,
        /// `PopupMenu.borderInsets`, default 1 (`DarculaPopupMenuBorder`)
        /// plus the 5 the New UI's context menus measure above and below
        /// their items (measured 6,1).
        popup_border_insets: IjInsets,
        /// `Menu.Selection.outerInsets`, default 1,4
        /// (`JBUI.CurrentTheme.Menu`): the main menu's items.
        main_selection_outer_insets: IjInsets,
        /// `PopupMenu.Selection.outerInsets`, default 1,7
        /// (`JBUI.CurrentTheme.PopupMenu`): context menu items.
        popup_selection_outer_insets: IjInsets,
        /// `Menu.Selection.innerInsets` / `PopupMenu.Selection.innerInsets`,
        /// default 0,6 in the New UI.
        selection_inner_insets: IjInsets,
        /// `Menu.Selection.arc` / `PopupMenu.Selection.arc`, default 8.
        selection_arc: i32,
        /// The icon column: 16 icons, and the gap to the text (measured
        /// 6, the text 22 after the icon's start).
        icon_gap: i32,
        /// The least gap between an item's text and its shortcut (measured
        /// 36; Jewel's `keybindingsPadding`).
        accelerator_gap: i32,
        /// The gap the main menu leaves between a shortcut and the arrow
        /// column (measured 8).
        main_accelerator_right_gap: i32,
        /// The main menu's separators, drawn to the popup's edges (measured
        /// 3: `DarculaMenuSeparatorUI` outside a popup menu).
        main_separator_height: i32,
        /// `PopupMenuSeparator.stripeWidth`, default 1: the separator line.
        separator_stripe_width: i32,
        /// `PopupMenuSeparator.height`, default 3 (9 in the bundled themes):
        /// a context menu's separators, the line in the middle.
        popup_separator_height: i32,
        /// `PopupMenuSeparator.withToEdge`, default 1 (10 in the bundled
        /// themes): how far a context menu's separator line stays from the
        /// popup's edges.
        popup_separator_inset: i32,
        /// `MainMenu.Selection.outerInsets`, default 5,0: the menu bar's
        /// selection inside the main toolbar.
        bar_selection_outer_insets: IjInsets,
        /// A menu bar item's padding around its text (measured 6: the
        /// `menuBarItemInnerInsets` 2 plus Swing's menu margin).
        bar_item_padding: i32,
        /// The space after the menu bar's last group
        /// (`ExpandableMenu.HeaderColorfulPanel`: its preferred width plus
        /// 12).
        bar_panel_right_padding: i32,
        /// How far below the main toolbar the menu bar's popups open
        /// (measured 1).
        bar_popup_offset: i32,
        /// `MainToolbar.Dropdown.hoverArc`, default 12: the menu bar's
        /// selection.
        bar_selection_arc: i32,
        /// The alpha of the main toolbar color laid over the toolbar's
        /// other widgets while the menu bar is expanded
        /// (`ExpandableMenu.ALPHA`: `255 * 0.6`, 153).
        bar_shadow_alpha: u8,
    }
}

impl Source<'_> {
    pub(super) fn menu(&self, popup: &super::PopupTokens, list: &super::RowTokens) -> MenuTokens {
        let label = self.label_foreground();
        MenuTokens {
            background: self.color(
                &["PopupMenu.background", "Menu.background"],
                popup.background(),
            ),
            border_color: self.color(&["Menu.borderColor"], popup.border_color()),
            foreground: self.color(&["MenuItem.foreground"], label),
            disabled_foreground: self.color(
                &["MenuItem.disabledForeground"],
                self.label_disabled_foreground(),
            ),
            accelerator_foreground: self.color(
                &["MenuItem.acceleratorForeground", "Label.infoForeground"],
                self.pick(0x787878, 0x8C8C8C),
            ),
            selection_background: self.color(
                &["MenuItem.selectionBackground"],
                list.selection_background(),
            ),
            selection_foreground: self.color(&["MenuItem.selectionForeground"], label),
            separator_color: self.color(&["Menu.separatorColor"], popup.separator_color()),
            item_height: 26,
            main_border_insets: self.insets("Menu.borderInsets", IjInsets::new(6, 1, 6, 1)),
            popup_border_insets: IjInsets::new(6, 1, 6, 1),
            main_selection_outer_insets: self
                .insets("Menu.Selection.outerInsets", IjInsets::new(1, 4, 1, 4)),
            popup_selection_outer_insets: self
                .insets("PopupMenu.Selection.outerInsets", IjInsets::new(1, 7, 1, 7)),
            selection_inner_insets: self
                .insets("PopupMenu.Selection.innerInsets", IjInsets::new(0, 6, 0, 6)),
            selection_arc: self.int("PopupMenu.Selection.arc", 8),
            icon_gap: 6,
            accelerator_gap: 36,
            main_accelerator_right_gap: 8,
            main_separator_height: 3,
            separator_stripe_width: self.int("PopupMenuSeparator.stripeWidth", 1),
            popup_separator_height: self.int("PopupMenuSeparator.height", 3),
            popup_separator_inset: self.int("PopupMenuSeparator.withToEdge", 1),
            bar_selection_outer_insets: self
                .insets("MainMenu.Selection.outerInsets", IjInsets::new(5, 0, 5, 0)),
            bar_item_padding: 6,
            bar_panel_right_padding: 12,
            bar_popup_offset: 1,
            bar_selection_arc: self.int("MainToolbar.Dropdown.hoverArc", 12),
            bar_shadow_alpha: 153,
        }
    }
}
