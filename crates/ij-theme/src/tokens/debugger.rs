//! The debugger token group: the Debug tool window's frames list and
//! variables tree, and the debugger dialogs ([`DebuggerTokens`]).

use super::Source;
use crate::value::{IjColor, IjInsets, IjSize};

token_group! {
    /// The Debug tool window (`XDebugSessionTab`, `XFramesView`,
    /// `XVariablesView`), the Evaluate Expression dialog and the
    /// Breakpoints dialog.
    DebuggerTokens {
        /// A variable's name: `Debugger.Variables.valueForeground`, default
        /// `JBColor(#800000, DarculaColors.RED.brighter())`
        /// (`XDebuggerUIConstants.VALUE_NAME_ATTRIBUTES`).
        value_name_foreground: IjColor,
        /// A value that changed since the last stop:
        /// `Debugger.Variables.changedValueForeground`, default
        /// `JBColor.blue` (`CHANGED_VALUE_ATTRIBUTES`).
        changed_value_foreground: IjColor,
        /// A value's type: `Debugger.Variables.typeForeground`, default
        /// `JBColor.gray` (`TYPE_ATTRIBUTES`).
        type_foreground: IjColor,
        /// An evaluation error: `Debugger.Variables.errorMessageForeground`,
        /// default `JBColor.red` (`ERROR_MESSAGE_ATTRIBUTES`).
        error_message_foreground: IjColor,
        /// "Collecting data…" and "Evaluating…":
        /// `Debugger.Variables.collectingDataForeground`, default light gray
        /// (`COLLECTING_DATA_HIGHLIGHT_ATTRIBUTES`).
        collecting_data_foreground: IjColor,
        /// A string value: the scheme's `DEFAULT_STRING` foreground
        /// (`XValueTextRendererImpl.renderStringValue`).
        string_value_foreground: IjColor,
        /// A numeric value: the scheme's `DEFAULT_NUMBER` foreground
        /// (`XValueTextRendererImpl.renderNumericValue`).
        number_value_foreground: IjColor,
        /// A keyword value (`true`, `null`): the scheme's `DEFAULT_KEYWORD`
        /// foreground (`renderKeywordValue`).
        keyword_value_foreground: IjColor,
        /// The frames list's share of the Threads & Variables layout
        /// (`XDebugSessionTab`'s default splitter): 0.2, measured in 2026.3.
        frames_proportion: f32,
        /// Between the frames list's edges and its rows' rounded
        /// selection: 8, measured in 2026.3.
        frames_inset: i32,
        /// The most characters of a thread's `"name"@id` the selector shows
        /// before its state; longer ones end in "..." (`XFramesView`'s
        /// combo, measured: `"main"@1...: RUNNING`).
        thread_label_chars: i32,
        /// The height of the thread selector row over the frames list and of
        /// the evaluate field row over the variables: a toolbar row
        /// (`XFramesView`'s combo sits in a toolbar-height panel).
        selector_height: i32,
        /// Around the thread selector's text and the evaluate field
        /// (`JBUI.Borders.empty(0, 8)` of both rows).
        selector_insets: IjInsets,
        /// The gap between the debugger toolbar and the layout tabs after
        /// it (`XDebugSessionTab` in the New UI places the toolbar in the
        /// tab header): 16, measured in 2026.3.
        toolbar_gap: i32,
        /// A layout tab pill's height (`DebuggerTabs.tabHeight` less the
        /// row's insets): 27, measured. Its arc, padding, gap and colours
        /// are Search Everywhere's tab pill's.
        layout_tab_height: i32,
        /// The Evaluate Expression dialog's initial size
        /// (`XDebuggerEvaluationDialog.getPreferredSize`: 500 by 250).
        evaluate_dialog_size: IjSize,
        /// The Breakpoints dialog's initial size (`BreakpointsDialog`
        /// dimension service default: 910 by 400).
        breakpoints_dialog_size: IjSize,
        /// The width of the Breakpoints dialog's list
        /// (`BreakpointsDialog`: `JBSplitter(0.3f)` of the dialog).
        breakpoints_list_width: i32,
        /// Around a dialog's content and between its form rows
        /// (`DialogWrapper` content insets, `UIUtil.DEFAULT_VGAP`).
        dialog_insets: IjInsets,
        /// Between a dialog's form rows.
        dialog_row_gap: i32,
        /// The width of the "Debugger is not configured" message
        /// (`StatusText` wraps at `JBUI.scale(400)`).
        message_width: i32,
    }
}

impl Source<'_> {
    pub(super) fn debugger(&self) -> DebuggerTokens {
        let scheme_foreground = self
            .scheme
            .and_then(|scheme| scheme.default_foreground())
            .unwrap_or_else(|| self.pick(0x000000, 0xBBBBBB));
        let foreground_of = |key: &str| {
            self.scheme
                .and_then(|scheme| scheme.attributes(key))
                .and_then(|attributes| attributes.foreground())
                .unwrap_or(scheme_foreground)
        };
        DebuggerTokens {
            value_name_foreground: self.color(
                &["Debugger.Variables.valueForeground"],
                self.pick(0x800000, 0xFF8E8E),
            ),
            changed_value_foreground: self.color(
                &["Debugger.Variables.changedValueForeground"],
                self.pick(0x0000FF, 0x589DF6),
            ),
            type_foreground: self.color(
                &["Debugger.Variables.typeForeground"],
                self.pick(0x808080, 0x808080),
            ),
            error_message_foreground: self.color(
                &["Debugger.Variables.errorMessageForeground"],
                self.pick(0xFF0000, 0xFF6464),
            ),
            collecting_data_foreground: self.color(
                &["Debugger.Variables.collectingDataForeground"],
                self.pick(0xC0C0C0, 0xC0C0C0),
            ),
            string_value_foreground: foreground_of("DEFAULT_STRING"),
            number_value_foreground: foreground_of("DEFAULT_NUMBER"),
            keyword_value_foreground: foreground_of("DEFAULT_KEYWORD"),
            frames_proportion: 0.2,
            frames_inset: 8,
            thread_label_chars: 10,
            selector_height: 30,
            selector_insets: IjInsets::new(0, 8, 0, 8),
            toolbar_gap: 16,
            layout_tab_height: 27,
            evaluate_dialog_size: IjSize::new(500, 250),
            breakpoints_dialog_size: IjSize::new(910, 400),
            breakpoints_list_width: 273,
            dialog_insets: IjInsets::new(10, 12, 10, 12),
            dialog_row_gap: 8,
            message_width: 400,
        }
    }
}
