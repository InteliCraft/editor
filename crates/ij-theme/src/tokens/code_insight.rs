//! The code insight token group: editor hints, Parameter Info, Quick
//! Definition, in-place rename and the Hierarchy tool window
//! ([`CodeInsightTokens`]).

use super::Source;
use crate::value::{IjColor, IjInsets};

token_group! {
    /// The editor's error hint (`HintManager.showErrorHint`), the Parameter
    /// Info hint (`ParameterInfoComponent`), the Quick Definition popup
    /// (`ImplementationViewComponent`) and the Hierarchy tool window
    /// (`HierarchyBrowserBaseEx`).
    CodeInsightTokens {
        /// An error hint's background: `HintHint.Status.Error` in the New UI
        /// uses `JBUI.CurrentTheme.Editor.Tooltip.ERROR_BACKGROUND`, the key
        /// `Editor.ToolTip.errorBackground`; without it the scheme key
        /// `ERROR_HINT`, default `JBColor(0xffdcdc, 0x781732)`
        /// (`HintUtil.ERROR_COLOR_KEY`).
        error_hint_background: IjColor,
        /// `Editor.ToolTip.errorBorder`; without it the scheme key
        /// `HINT_BORDER`, default `JBColor(0xC9CCD6, 0x5A5D63)`
        /// (`HintUtil.HINT_BORDER_COLOR_KEY`).
        error_hint_border: IjColor,
        /// A hint's text: `Editor.ToolTip.foreground`, default
        /// `ToolTip.foreground` (`JBUI.CurrentTheme.Editor.Tooltip.FOREGROUND`).
        hint_foreground: IjColor,
        /// Around a status hint's text: `HintHint.applyStatus` sets
        /// `JBUI.insets(12, 12, 14, 12)`.
        hint_insets: IjInsets,
        /// Between a hint's status icon and its text: `HintLabel`'s
        /// `BorderLayout(6, 0)` in the New UI.
        hint_icon_gap: i32,
        /// The Parameter Info hint's padding: `ParameterInfoController.showHint`
        /// sets `JBUI.insets(6, 12, 6, 12)` in the New UI.
        parameter_info_insets: IjInsets,
        /// Above and below one signature: `OneElementComponent.setupBorder`,
        /// 6 (3 in compact mode).
        parameter_info_line_gap: i32,
        /// Left and right of one signature: `OneElementComponent.LEFT_RIGHT_PADDING`, 8.
        parameter_info_side_padding: i32,
        /// The hint's border: the editor background blended with
        /// `JBColor.GRAY` at 0.1 (`ParameterInfoController.showHint`).
        parameter_info_border: IjColor,
        /// The background of the matched overload when several are shown:
        /// the editor background blended with
        /// `ParameterInfo.matchedOverloadBackgroundBase` (default green) at
        /// `selectedSignatureAlpha`, 0.15 light and 0.05 dark.
        parameter_info_matched_overload_background: IjColor,
        /// The parameters other than the current one: the text blended into
        /// the background at `deselectedParameterAlpha`, 0.9 light and 0.6
        /// dark (`ParameterInfoControlPresentationUtil`).
        parameter_info_other_foreground: IjColor,
        /// "Press … to show dialog with more options" and the overload
        /// shortcuts: `ParameterInfo.infoForeground`, default
        /// `JBColor(0x787878, 0x878787)`.
        parameter_info_hint_foreground: IjColor,
        /// The Quick Definition popup's preferred size:
        /// `ImplementationViewComponent`'s `JBUI.size(600, 400)`.
        quick_definition_width: i32,
        /// See [`Self::quick_definition_width`].
        quick_definition_height: i32,
        /// Around the popup's header: `toolbarPanel.setBorder(JBUI.Borders.empty(3))`.
        quick_definition_header_padding: i32,
        /// Around the file name in the header:
        /// `mySingleEntryPanel.setBorder(JBUI.Borders.empty(4, 3))`.
        quick_definition_entry_insets: IjInsets,
        /// Around the source: `myEditor.setBorder(JBUI.Borders.empty(12, 6))`.
        quick_definition_editor_insets: IjInsets,
        /// The hierarchy toolbar's padding: `ActionToolbarImpl`'s horizontal
        /// toolbar border in the New UI, `JBUI.insets(2)`-like (measured on
        /// IDEA 2026.3: buttons 2px from the edges).
        hierarchy_toolbar_insets: IjInsets,
        /// Between the scope label and its combo box
        /// (`HierarchyBrowserBaseEx.ChangeScopeAction`, `JBUI.Borders.emptyRight(4)`-like).
        hierarchy_scope_gap: i32,
    }
}

impl Source<'_> {
    pub(super) fn code_insight(&self) -> CodeInsightTokens {
        let scheme_color = |key: &str| self.scheme.and_then(|scheme| scheme.color(key));
        let editor_background = self
            .scheme
            .and_then(|scheme| scheme.default_background())
            .unwrap_or_else(|| self.pick(0xFFFFFF, 0x2B2B2B));
        let editor_foreground = self
            .scheme
            .and_then(|scheme| scheme.default_foreground())
            .unwrap_or_else(|| self.pick(0x000000, 0xA9B7C6));
        let dark = self.theme.is_dark();
        // `ColorUtil.blendColorsInRgb(base, over, ratio)`.
        let blend = |base: IjColor, over: IjColor, ratio: f32| {
            over.with_alpha((ratio * 255.0).round() as u8).over(base)
        };
        let tooltip_foreground = self.color(&["ToolTip.foreground"], self.pick(0x000000, 0xBFBFBF));
        CodeInsightTokens {
            error_hint_background: self
                .find_color("Editor.ToolTip.errorBackground")
                .or_else(|| scheme_color("ERROR_HINT"))
                .unwrap_or_else(|| self.pick(0xFFDCDC, 0x781732)),
            error_hint_border: self
                .find_color("Editor.ToolTip.errorBorder")
                .or_else(|| scheme_color("HINT_BORDER"))
                .unwrap_or_else(|| self.pick(0xC9CCD6, 0x5A5D63)),
            hint_foreground: self.color(&["Editor.ToolTip.foreground"], tooltip_foreground),
            hint_insets: IjInsets::new(12, 12, 14, 12),
            hint_icon_gap: 6,
            parameter_info_insets: IjInsets::new(6, 12, 6, 12),
            parameter_info_line_gap: if self.density.is_compact() { 3 } else { 6 },
            parameter_info_side_padding: 8,
            parameter_info_border: blend(editor_background, IjColor::from_rgb_u32(0x808080), 0.1),
            parameter_info_matched_overload_background: blend(
                editor_background,
                self.color(
                    &["ParameterInfo.matchedOverloadBackgroundBase"],
                    IjColor::from_rgb_u32(0x00FF00),
                ),
                if dark { 0.05 } else { 0.15 },
            ),
            parameter_info_other_foreground: blend(
                editor_background,
                editor_foreground,
                if dark { 0.6 } else { 0.9 },
            ),
            parameter_info_hint_foreground: self.color(
                &["ParameterInfo.infoForeground"],
                self.pick(0x787878, 0x878787),
            ),
            quick_definition_width: 600,
            quick_definition_height: 400,
            quick_definition_header_padding: 3,
            quick_definition_entry_insets: IjInsets::new(4, 3, 4, 3),
            quick_definition_editor_insets: IjInsets::new(12, 6, 12, 6),
            hierarchy_toolbar_insets: IjInsets::new(2, 2, 2, 2),
            hierarchy_scope_gap: 4,
        }
    }
}
