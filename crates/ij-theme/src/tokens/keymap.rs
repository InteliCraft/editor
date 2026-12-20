//! The keymap token group: Settings › Keymap (`KeymapPanel`), the Keyboard
//! Shortcut dialog and the Find Shortcut popup ([`KeymapTokens`]).
//!
//! Paths are under `platform/platform-impl/src/com/intellij/` unless noted.

use super::Source;
use crate::value::{IjColor, IjInsets};

token_group! {
    /// Settings › Keymap: the keymap selector, the actions tree with its
    /// shortcut "key caps", the Keyboard Shortcut dialog and the Find
    /// Shortcut popup.
    KeymapTokens {
        /// A key cap's text, `Shortcut.foreground`, default
        /// `JBColor(0x000000, 0xDFE1E5)` (`openapi/keymap/impl/ui/
        /// ShortcutTextUi.kt`).
        shortcut_foreground: IjColor,
        /// A key cap's fill, `Shortcut.background`, default
        /// `CustomFrameDecorations.paneBackground` (`Panel.background`),
        /// with `Shortcut.backgroundOpacity` percent (0 in Islands: no
        /// fill).
        shortcut_background: IjColor,
        /// A key cap's outline, `Shortcut.borderColor`.
        shortcut_border: IjColor,
        /// A key cap's height, 18 (`ShortcutTextList.height`).
        shortcut_height: i32,
        /// A key cap's corner arc, 8 (`ShortcutTextList.round`).
        shortcut_arc: i32,
        /// The width of a one-character key cap, 20 (`fixedWidth`).
        shortcut_min_width: i32,
        /// The padding on each side of a longer key cap's text, 4
        /// (`textGap`).
        shortcut_text_gap: i32,
        /// Between the key caps of one shortcut, 3 (`betweenGapElement`).
        shortcut_gap: i32,
        /// Around the "or" between two shortcuts, 8 (`textSeparatorGap`).
        shortcut_separator_gap: i32,
        /// The key caps' font size offset: `JBFont.medium()`, one less than
        /// the label font. `asBold()` of the bundled Inter draws at about
        /// its medium weight (`ij-look/settings-keymap-dark.png`).
        shortcut_font_delta: i32,
        /// Between the shortcuts and the row's right edge, 19
        /// (`ActionsTree.SHORTCUTS_RIGHT_GAP`).
        shortcuts_right_gap: i32,
        /// The least gap between an action's text and its shortcuts, 6
        /// (`NewKeymapsRenderer.TEXT_SHORTCUTS_GAP`).
        text_shortcuts_gap: i32,
        /// The text of an action whose shortcuts differ from the parent
        /// keymap's, `Tree.modifiedItemForeground`, default `JBColor.BLUE`
        /// (`ActionsTree.KeymapsRenderer`).
        modified_foreground: IjColor,
        /// The schemes row: before the gear, 4; after it, 9
        /// (`AbstractSchemesPanel.createControlsPanel`).
        gear_gap_before: i32,
        /// See [`gear_gap_before`](Self::gear_gap_before).
        gear_gap_after: i32,
        /// Above the "Get more keymaps" link, 5, and below it, 12; the
        /// link's own indent, 2 (`KeymapSelector.createTopComponent`).
        link_top_gap: i32,
        /// See [`link_top_gap`](Self::link_top_gap).
        link_bottom_gap: i32,
        /// See [`link_top_gap`](Self::link_top_gap).
        link_indent: i32,
        /// The width every row's icon is evened out to, 18
        /// (`ActionsTree.EMPTY_ICON`, `EmptyIcon.ICON_18`).
        icon_width: i32,
        /// The keymap combo box: as wide as its longest name, 194 with the
        /// bundled keymaps (measured in `ij-look/settings-keymap-dark.png`).
        combo_width: i32,
        /// Before the scheme description's "?" (`ContextHelpLabel` after
        /// the combo box in `AbstractSchemesPanel.createControlsPanel`), 6
        /// (measured in `ij-look/settings-keymap-dark.png`).
        help_gap: i32,
        /// Around the edit and the search toolbars:
        /// `ToolBar.horizontalToolbarInsets`, New UI default 5,7
        /// (`JBUI.CurrentTheme.Toolbar`).
        toolbar_insets: IjInsets,
        /// Around each toolbar button: `Toolbar.Button.buttonInsets`,
        /// default 1,2.
        toolbar_button_insets: IjInsets,
        /// The Keyboard Shortcut dialog's title bar height, 28 (the
        /// window title of `ij-look/keyboard-shortcut-dialog-dark.png`).
        dialog_title_height: i32,
        /// Beside the title bar's close button, 3.
        dialog_title_inset: i32,

        /// The Keyboard Shortcut dialog's preferred width, 300
        /// (`ShortcutDialog.createNorthPanel`).
        dialog_width: i32,
        /// The action name's `ipad(10, 10, 5, 10)` above the strokes.
        dialog_action_insets: IjInsets,
        /// The stroke fields' `empty(0, 10)` border.
        dialog_strokes_inset: i32,
        /// Above the second-stroke row, 5 (`KeyboardShortcutDialog`).
        dialog_second_stroke_gap: i32,
        /// The conflicts panel's `empty(10, 10, 0, 10)` border.
        dialog_conflicts_insets: IjInsets,
        /// The conflicts panel's height, 64 (`withPreferredHeight(64)`).
        dialog_conflicts_height: i32,
        /// The south panel's `empty(8, 12)` (`ShortcutDialog.createSouthPanel`).
        dialog_south_insets: IjInsets,
        /// A stroke field's height: the text field's 34 less the focus ring
        /// room, as the Settings search field.
        field_height: i32,
        /// The Find Shortcut popup's `empty(4)` panel border and its
        /// `VerticalLayout(2)` gap (`ShortcutFilteringPanel`).
        filter_inset: i32,
        /// See [`filter_inset`](Self::filter_inset).
        filter_gap: i32,
        /// The Find Shortcut popup's stroke fields: 20 columns, about 230.
        filter_field_width: i32,
    }
}

impl Source<'_> {
    pub(super) fn keymap(&self) -> KeymapTokens {
        let opacity = self.int("Shortcut.backgroundOpacity", 100).clamp(0, 100);
        let fill = self.color(
            &["Shortcut.background", "Panel.background"],
            IjColor::from_rgb_u32(0xCDCDCD),
        );
        let alpha = (u32::from(fill.alpha()) * opacity as u32 / 100) as u8;
        KeymapTokens {
            shortcut_foreground: self
                .color(&["Shortcut.foreground"], self.pick(0x000000, 0xDFE1E5)),
            shortcut_background: fill.with_alpha(alpha),
            shortcut_border: self.color(
                &["Shortcut.borderColor", "Component.borderColor"],
                self.pick(0xC9CCD6, 0x4E5157),
            ),
            shortcut_height: 18,
            shortcut_arc: 8,
            shortcut_min_width: 20,
            shortcut_text_gap: 4,
            shortcut_gap: 3,
            shortcut_separator_gap: 8,
            shortcut_font_delta: -1,
            shortcuts_right_gap: 19,
            text_shortcuts_gap: 6,
            modified_foreground: self.color(
                &["Tree.modifiedItemForeground"],
                self.pick(0x0000FF, 0x0000FF),
            ),
            gear_gap_before: 4,
            gear_gap_after: 9,
            link_top_gap: 5,
            link_bottom_gap: 12,
            link_indent: 2,
            icon_width: 18,
            combo_width: 194,
            help_gap: 6,
            toolbar_insets: self
                .insets("ToolBar.horizontalToolbarInsets", IjInsets::new(5, 7, 5, 7)),
            toolbar_button_insets: self
                .insets("Toolbar.Button.buttonInsets", IjInsets::new(1, 2, 1, 2)),
            dialog_title_height: 28,
            dialog_title_inset: 3,

            dialog_width: 300,
            dialog_action_insets: IjInsets::new(10, 10, 5, 10),
            dialog_strokes_inset: 10,
            dialog_second_stroke_gap: 5,
            dialog_conflicts_insets: IjInsets::new(10, 10, 0, 10),
            dialog_conflicts_height: 64,
            dialog_south_insets: IjInsets::new(8, 12, 8, 12),
            field_height: 28,
            filter_inset: 4,
            filter_gap: 2,
            filter_field_width: 230,
        }
    }
}
