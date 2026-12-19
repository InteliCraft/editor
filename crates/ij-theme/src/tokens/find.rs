//! The find token group: Find Usages, Show Usages, Find in Files and the
//! Go to target chooser ([`FindTokens`]).
//!
//! Where IntelliJ sizes a component from its content or the screen, the
//! values here are measured on IDEA 2026.3.1 at 100% scale (marked
//! "measured").

use super::Source;
use crate::value::{IjColor, IjInsets, IjSize};

token_group! {
    /// The usage views (`UsageViewImpl`, `ShowUsagesAction`,
    /// `ShowUsagesTable`), the Find in Files popup (`FindPopupPanel`) and
    /// the Go to target chooser (`PsiTargetNavigator`).
    FindTokens {
        /// The target chooser's minimum width (measured: the popup is at
        /// least 300 wide with short rows).
        chooser_min_width: i32,
        /// The Show Usages popup's minimum width (measured 440).
        show_usages_min_width: i32,
        /// The Show Usages header with the symbol and the count, its line
        /// included (measured 41).
        show_usages_header_height: i32,
        /// The Show Usages toolbar row with the scope (measured 37, its
        /// line included).
        show_usages_toolbar_height: i32,
        /// The Show Usages footer with the selected usage's file (measured
        /// 36).
        show_usages_footer_height: i32,
        /// The header's and toolbar's horizontal insets (measured 20 before
        /// the title, 20 after the last button).
        show_usages_header_inset: i32,
        /// The footer text's inset (measured 12).
        show_usages_footer_inset: i32,
        /// How many rows the Show Usages popup shows before it scrolls
        /// (`ShowUsagesAction`: the table's visible rows are capped at 20).
        show_usages_visible_rows: i32,
        /// The gap between the Show Usages columns (`ShowUsagesTable`
        /// cells: `JBUI.Borders.empty(0, 4)` on each side, measured 8).
        show_usages_column_gap: i32,
        /// The Find in Files popup's size (`FindPopupPanel` initial
        /// dimensions, measured 720×560).
        find_popup_size: IjSize,
        /// The share of the Find in Files popup the results table takes
        /// above the preview (`FindPopupPanel`'s vertical
        /// `OnePixelSplitter`, measured 0.4 with the default size).
        find_popup_results_proportion: f32,
        /// `FindPopup.scopesPanelInsets`, default 0,20 in the New UI
        /// (`JBUI.CurrentTheme.FindPopup.scopesPanelInsets`).
        find_popup_scopes_insets: IjInsets,
        /// `FindPopup.bottomPanelInsets`, default 4,18 in the New UI
        /// (`JBUI.CurrentTheme.FindPopup.bottomPanelInsets`).
        find_popup_bottom_insets: IjInsets,
        /// The Find in Files search field's height: the multi-line
        /// `SearchTextArea` with one line (measured 36).
        find_popup_field_height: i32,
        /// The gap between the field's toggles (`SearchTextArea` action
        /// buttons, measured 2).
        find_popup_toggle_gap: i32,
        /// A Find in Files scope tab's height (`FindPopupScopeUIImpl`'s
        /// toggle buttons, measured 22).
        find_popup_scope_height: i32,
        /// A scope tab's text padding (measured 6).
        find_popup_scope_padding: i32,
        /// Between scope tabs (measured 4).
        find_popup_scope_gap: i32,
        /// The scope tabs' font size offset (`JBFont.small()`, measured 12).
        find_popup_scope_font_delta: i32,
        /// The preview's header: the file name and its folder (measured 36
        /// high, the text 23 from the popup's edge).
        find_popup_preview_header_height: i32,
        /// See [`find_popup_preview_header_height`](Self::find_popup_preview_header_height).
        find_popup_preview_header_inset: i32,
        /// The File mask combo box's width (measured 78).
        find_popup_mask_width: i32,
        /// The share of the Find tool window the usage tree takes; the
        /// preview has the rest (`UsageViewImpl`'s preview splitter,
        /// default 0.5).
        find_window_tree_proportion: f32,
        /// The width of the Find tool window's vertical toolbar
        /// (`ActionToolbar.VERTICAL_ORIENTATION`, measured 30).
        find_window_toolbar_width: i32,
        /// The gray of usage counts and line numbers:
        /// `SimpleTextAttributes.GRAYED_ATTRIBUTES`, the inactive label
        /// foreground.
        count_foreground: IjColor,
    }
}

impl Source<'_> {
    pub(super) fn find(&self) -> FindTokens {
        FindTokens {
            chooser_min_width: 300,
            show_usages_min_width: 440,
            show_usages_header_height: 41,
            show_usages_toolbar_height: 37,
            show_usages_footer_height: 36,
            show_usages_header_inset: 20,
            show_usages_footer_inset: 12,
            show_usages_visible_rows: 20,
            show_usages_column_gap: 8,
            find_popup_size: IjSize::new(720, 560),
            find_popup_results_proportion: 0.4,
            find_popup_scopes_insets: self
                .insets("FindPopup.scopesPanelInsets", IjInsets::new(0, 20, 0, 20)),
            find_popup_bottom_insets: self
                .insets("FindPopup.bottomPanelInsets", IjInsets::new(4, 18, 4, 18)),
            find_popup_field_height: 36,
            find_popup_toggle_gap: 2,
            find_popup_scope_height: 22,
            find_popup_scope_padding: 6,
            find_popup_scope_gap: 4,
            find_popup_scope_font_delta: -1,
            find_popup_preview_header_height: 36,
            find_popup_preview_header_inset: 23,
            find_popup_mask_width: 78,
            find_window_tree_proportion: 0.5,
            find_window_toolbar_width: 30,
            count_foreground: self.color(
                &["Label.inactiveForeground", "Label.disabledForeground"],
                self.pick(0x8C8C8C, 0x6F737A),
            ),
        }
    }
}
