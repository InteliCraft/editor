//! The run token group: the Run tool window, its console stand-in, the test
//! results panel and the run configuration dialogs ([`RunTokens`]).

use super::Source;
use crate::value::{IjColor, IjInsets, IjSize};

token_group! {
    /// The Run tool window (`RunContentManagerImpl`, `ConsoleViewImpl`),
    /// the test results panel (`SMTestRunnerResultsForm`,
    /// `TestStatusLine`) and the Run/Debug Configurations dialog.
    RunTokens {
        /// `CONSOLE_BACKGROUND_KEY`, default the scheme's text background.
        console_background: IjColor,
        /// The foreground of `CONSOLE_NORMAL_OUTPUT`: stdout.
        console_normal_output: IjColor,
        /// The foreground of `CONSOLE_ERROR_OUTPUT`: stderr.
        console_error_output: IjColor,
        /// The foreground of `CONSOLE_SYSTEM_OUTPUT`: the command line and
        /// "Process finished with exit code".
        console_system_output: IjColor,
        /// Around the console text: the console editor's empty gutter on
        /// the left (`ConsoleViewImpl` turns line numbers and folding off
        /// but keeps a narrow gutter). Measured on IDEA 2026.3.1: the
        /// first column starts 4px into the tool window, the first line
        /// right under the toolbar.
        console_insets: IjInsets,
        /// The live indicator over a running tab's icon: a 4px dot
        /// (`IndicatorIcon.iSize`, `platform/core-ui/src/ui/icons/IndicatorIcon.kt`).
        live_indicator_size: i32,
        /// `Color.GREEN`, which `LiveIndicatorIcons` paints alive.
        live_indicator_color: IjColor,
        /// The dot's outline: black at 40% (`IndicatorIcon`).
        live_indicator_outline: IjColor,
        /// The alpha of a finished run's tab icon
        /// (`RunContentManagerImpl.processTerminated` sets
        /// `IconLoader.getTransparentIcon`, 0.5).
        finished_icon_alpha: f32,
        /// The gap between a content tab's icon and its name, and between
        /// the name and the close button (`ContentTabLabel` in the New UI).
        tab_gap: i32,
        /// The test tree's share of the test results panel
        /// (`SMTestRunnerResultsForm`: `SMTestRunner.Splitter.Proportion`
        /// default 0.2).
        test_tree_proportion: f32,
        /// The test status line's height: the tree toolbar's, which it
        /// matches (`SameHeightPanel`).
        status_line_height: i32,
        /// The status line's left inset (`JBUI.Borders.emptyLeft(2)`) plus
        /// the toolbar's own.
        status_line_inset: i32,
        /// The progress bar under the status line:
        /// `ProgressBar.stripeWidth` 3 (`TestStatusLine`).
        progress_height: i32,
        /// `ProgressBar.passedColor`, default `JBColor(0x55A76A, 0x4E8052)`
        /// (JBUI `CurrentTheme.ProgressBar.PASSED`).
        progress_passed: IjColor,
        /// `ProgressBar.failedColor`, default `JBColor(0xE55765, 0x9C4E4E)`.
        progress_failed: IjColor,
        /// `ProgressBar.trackColor`.
        progress_track: IjColor,
        /// Failed counts in the status line: `Label.errorForeground`,
        /// default `JBColor(0xC7222D, RED)` (`NamedColorUtil.getErrorForeground`).
        status_failed: IjColor,
        /// Ignored counts: `Label.warningForeground`, default
        /// `JBColor(0xA46704, 0xBA9752)` (JBUI `CurrentTheme.Label`).
        status_ignored: IjColor,
        /// The Run/Debug Configurations dialog's initial size
        /// (`RunConfigurable`'s default dialog dimensions).
        dialog_size: IjSize,
        /// The width of the dialog's configuration tree.
        dialog_tree_width: i32,
        /// The width of the form's label column: the widest label
        /// ("Application parameters:", about 150) and the gap before the
        /// fields, as IntelliJ aligns a form's fields after its widest label.
        form_label_width: i32,
        /// Between form rows (`UI.PanelFactory` vertical gap).
        form_row_gap: i32,
        /// Around the form and the tree.
        dialog_insets: IjInsets,
        /// The width of the run configurations popup
        /// (`RunConfigurationsComboBoxAction` popup minimum width).
        popup_width: i32,
    }
}

impl Source<'_> {
    pub(super) fn run(&self) -> RunTokens {
        let foreground_of = |key: &str| {
            self.scheme
                .and_then(|scheme| scheme.attributes(key))
                .and_then(|attributes| attributes.foreground())
        };
        let scheme_foreground = self
            .scheme
            .and_then(|scheme| scheme.default_foreground())
            .unwrap_or_else(|| self.pick(0x000000, 0xBBBBBB));
        let scheme_background = self
            .scheme
            .and_then(|scheme| scheme.default_background())
            .unwrap_or_else(|| self.pick(0xFFFFFF, 0x2B2B2B));
        RunTokens {
            console_background: self
                .scheme
                .and_then(|scheme| scheme.color("CONSOLE_BACKGROUND_KEY"))
                .unwrap_or(scheme_background),
            console_normal_output: foreground_of("CONSOLE_NORMAL_OUTPUT")
                .unwrap_or(scheme_foreground),
            // The Default and Darcula schemes' values.
            console_error_output: foreground_of("CONSOLE_ERROR_OUTPUT")
                .unwrap_or_else(|| self.pick(0xF50000, 0xFF6B68)),
            console_system_output: foreground_of("CONSOLE_SYSTEM_OUTPUT")
                .unwrap_or(scheme_foreground),
            console_insets: IjInsets::new(0, 4, 0, 0),
            live_indicator_size: 4,
            live_indicator_color: IjColor::from_rgb_u32(0x00FF00),
            live_indicator_outline: IjColor::from_rgb_u32(0x000000).with_alpha(102),
            finished_icon_alpha: 0.5,
            tab_gap: 4,
            test_tree_proportion: 0.2,
            status_line_height: 30,
            status_line_inset: 8,
            progress_height: 3,
            progress_passed: self
                .color(&["ProgressBar.passedColor"], self.pick(0x55A76A, 0x4E8052)),
            progress_failed: self
                .color(&["ProgressBar.failedColor"], self.pick(0xE55765, 0x9C4E4E)),
            progress_track: self.color(&["ProgressBar.trackColor"], self.pick(0xC4C4C4, 0x555555)),
            status_failed: self.color(&["Label.errorForeground"], self.pick(0xC7222D, 0xFF0000)),
            status_ignored: self.color(&["Label.warningForeground"], self.pick(0xA46704, 0xBA9752)),
            dialog_size: IjSize::new(860, 560),
            dialog_tree_width: 240,
            form_label_width: 166,
            form_row_gap: 8,
            dialog_insets: IjInsets::new(10, 12, 10, 12),
            popup_width: 300,
        }
    }
}
