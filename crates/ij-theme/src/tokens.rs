//! Typed design tokens for the application shell.
//!
//! Every value is resolved once from a [`ResolvedTheme`] (and, for the
//! scrollbar, its editor color scheme) for one [`IjDensity`]. Metrics are
//! unscaled JBUI integers; convert them with [`crate::ij_px`].
//!
//! Each token names the theme key it reads. When no theme file defines the
//! key, the default is the one IntelliJ's own Java or Kotlin code passes to
//! `JBUI.getInt` / `JBColor.namedColor`, and the comment next to it cites the
//! upstream source. Paths are relative to the `intellij-community`
//! repository; "JBUI" is `platform/util/ui/src/com/intellij/util/ui/JBUI.java`
//! and names its nested `CurrentTheme` classes.
//!
//! A `JBColor(light, dark)` default is written `self.pick(light, dark)`.
//!
//! # Arcs are diameters
//!
//! A token named `*_arc` is a Swing arc: the width of the ellipse that rounds
//! a corner, so the corner radius is half of it (`Island.arc` 20 is a 10px
//! radius; JetBrains' own Compose port, Jewel, halves the same keys). Convert
//! with [`crate::ij_radius`]. A token named `*_corner_radius` is already a
//! radius; convert it with [`crate::ij_px`].

use crate::loader::ResolvedTheme;
use crate::scheme::EditorColorScheme;
use crate::value::{IjColor, IjDensity, IjInsets, IjSize};

/// The UI font family of the New UI (`JBFont.label()` resolves to Inter).
pub const UI_FONT_FAMILY: &str = "Inter";
/// The editor font family, `FontPreferences.JETBRAINS_MONO`.
pub const EDITOR_FONT_FAMILY: &str = "JetBrains Mono";
/// The unscaled UI font size of the New UI. One JBUI unit is one pixel at
/// this size, which makes it the reference for [`crate::scale`].
pub const UI_FONT_SIZE: i32 = 13;
/// `FontPreferences.DEFAULT_FONT_SIZE` when the editor font is JetBrains
/// Mono.
pub const EDITOR_FONT_SIZE: i32 = 13;
/// `FontPreferences.DEFAULT_LINE_SPACING`.
pub const EDITOR_LINE_SPACING: f32 = 1.2;

/// Defines a token group: private fields with one reader each.
macro_rules! token_group {
    (
        $(#[$meta:meta])*
        $name:ident {
            $( $(#[$field_meta:meta])* $field:ident : $ty:ty ),* $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub struct $name {
            $( $field: $ty, )*
        }

        impl $name {
            $(
                $(#[$field_meta])*
                pub fn $field(&self) -> $ty {
                    self.$field
                }
            )*
        }
    };
}

/// Reads theme values with upstream defaults.
struct Source<'a> {
    theme: &'a ResolvedTheme,
    scheme: Option<&'a EditorColorScheme>,
    density: IjDensity,
}

impl Source<'_> {
    /// A color of the theme's icon `ColorPalette` (the ids drawn into the
    /// expUI control icons, such as `Checkbox.Background.Default`), or
    /// `default`.
    fn icon_palette_color(&self, key: &str, default: IjColor) -> IjColor {
        self.theme
            .icon_palette()
            .find(|(name, _)| *name == key)
            .map_or(default, |(_, color)| color)
    }

    /// `new JBColor(light, dark)` from `0xRRGGBB` values.
    fn pick(&self, light: u32, dark: u32) -> IjColor {
        IjColor::from_rgb_u32(if self.theme.is_dark() { dark } else { light })
    }

    /// `new JBColor(light, dark)` from `0xAARRGGBB` values, as the scrollbar
    /// color keys are written upstream.
    fn pick_argb(&self, light: u32, dark: u32) -> IjColor {
        let argb = if self.theme.is_dark() { dark } else { light };
        IjColor::from_rgb_u32(argb & 0x00FF_FFFF).with_alpha((argb >> 24) as u8)
    }

    fn find_color(&self, key: &str) -> Option<IjColor> {
        self.theme.color(key, self.density)
    }

    /// The first key that resolves to a color, else `default`:
    /// `JBColor.namedColor(a, JBColor.namedColor(b, default))`.
    fn color(&self, keys: &[&str], default: IjColor) -> IjColor {
        keys.iter()
            .find_map(|key| self.find_color(key))
            .unwrap_or(default)
    }

    fn int(&self, key: &str, default: i32) -> i32 {
        self.theme.int(key, self.density).unwrap_or(default)
    }

    fn float(&self, key: &str, default: f32) -> f32 {
        self.theme.float(key, self.density).unwrap_or(default)
    }

    fn insets(&self, key: &str, default: IjInsets) -> IjInsets {
        self.theme.insets(key, self.density).unwrap_or(default)
    }

    fn size(&self, key: &str, default: IjSize) -> IjSize {
        self.theme.size(key, self.density).unwrap_or(default)
    }

    /// `JBColor.border()`: `Borders.color`, default `JBColor(Gray._192,
    /// Gray._50)` (`platform/util/ui/src/com/intellij/ui/JBColor.java`).
    fn border(&self) -> IjColor {
        self.color(&["Borders.color"], self.pick(0xC0C0C0, 0x323232))
    }

    /// `JBColor.PanelBackground`: `Panel.background`, default white.
    fn panel_background(&self) -> IjColor {
        self.color(&["Panel.background"], IjColor::from_rgb_u32(0xFFFFFF))
    }

    /// `JBColor.foreground()` / `UIUtil.getLabelForeground()`:
    /// `Label.foreground`, default `JBColor(Gray._0, Gray.xBB)`.
    fn label_foreground(&self) -> IjColor {
        self.color(&["Label.foreground"], self.pick(0x000000, 0xBBBBBB))
    }

    /// JBUI `Label.disabledForeground()`: `Label.disabledForeground`, then
    /// `Label.disabledText`, default 0x999999.
    fn label_disabled_foreground(&self) -> IjColor {
        self.color(
            &["Label.disabledForeground", "Label.disabledText"],
            IjColor::from_rgb_u32(0x999999),
        )
    }

    /// JBUI `ActionButton.hoverBackground()`, default `Gray.xDF`.
    fn action_hover_background(&self) -> IjColor {
        self.color(
            &["ActionButton.hoverBackground"],
            IjColor::from_rgb_u32(0xDFDFDF),
        )
    }

    /// JBUI `ActionButton.pressedBackground()`, default `Gray.xCF`.
    fn action_pressed_background(&self) -> IjColor {
        self.color(
            &["ActionButton.pressedBackground"],
            IjColor::from_rgb_u32(0xCFCFCF),
        )
    }

    /// JBUI `Separator.color()`, default `JBColor(0xcdcdcd, 0x515151)`.
    fn separator(&self) -> IjColor {
        self.color(&["Separator.separatorColor"], self.pick(0xCDCDCD, 0x515151))
    }

    /// JBUI `DefaultTabs.underlineColor()`, default `JBColor(0x4083C9,
    /// 0x4A88C7)`.
    fn tabs_underline(&self) -> IjColor {
        self.color(
            &["DefaultTabs.underlineColor"],
            self.pick(0x4083C9, 0x4A88C7),
        )
    }

    /// JBUI `DefaultTabs.inactiveUnderlineColor()`, default
    /// `JBColor(0x9ca7b8, 0x747a80)`.
    fn tabs_inactive_underline(&self) -> IjColor {
        self.color(
            &["DefaultTabs.inactiveUnderlineColor"],
            self.pick(0x9CA7B8, 0x747A80),
        )
    }

    /// JBUI `DefaultTabs.borderColor()`, default `JBColor.border()`.
    fn tabs_border(&self) -> IjColor {
        self.color(&["DefaultTabs.borderColor"], self.border())
    }

    /// A scrollbar color: an editor scheme color key first, then the theme
    /// key of the same name, then the upstream ARGB default
    /// (`platform/platform-api/src/com/intellij/ui/components/ScrollBarPainter.java`).
    fn scrollbar(&self, key: &str, light_argb: u32, dark_argb: u32) -> IjColor {
        self.scheme
            .and_then(|scheme| scheme.color(key))
            .or_else(|| self.find_color(key))
            .unwrap_or_else(|| self.pick_argb(light_argb, dark_argb))
    }
}

token_group! {
    /// The frame behind every island.
    MainWindowTokens {
        /// `MainWindow.background`, default `JBColor.PanelBackground`
        /// (`IslandsUICustomization.getMainBackgroundColor`).
        background: IjColor,
        /// The line around a client-side decorated frame on Linux: the width
        /// of `Window.undecorated.border` ("1,1,1,1,#5A5D63" in the New UI
        /// themes; JBUI `CurrentTheme.Window.getBorder`). 0 when the theme
        /// sets no such border.
        frame_border_width: i32,
        /// The color of `Window.undecorated.border`.
        frame_border_color: IjColor,
    }
}

token_group! {
    /// The window header that holds the main toolbar and window controls.
    MainToolbarTokens {
        /// Header height: 40, compact 32. Not a theme key:
        /// `HEADER_HEIGHT_NORMAL` / `HEADER_HEIGHT_COMPACT` in
        /// `platform/platform-impl/src/com/intellij/openapi/wm/impl/customFrameDecorations/header/CustomHeader.kt`.
        height: i32,
        /// `MainToolbar.background`, then `TitlePane.background`, then
        /// `Panel.background` (JBUI `CustomFrameDecorations`).
        background: IjColor,
        /// `MainToolbar.inactiveBackground`, default the active background.
        inactive_background: IjColor,
        /// `MainToolbar.foreground`, default the label foreground.
        foreground: IjColor,
        /// `MainToolbar.borderColor`, default `JBColor.border()`. Transparent
        /// in the Islands themes.
        border_color: IjColor,
        /// `MainToolbar.separatorColor`, default `ToolBar.separatorColor`,
        /// then the separator color.
        separator_color: IjColor,
        /// `MainToolbar.Button.size`, default 30×30 (JBUI
        /// `Toolbar.defaultExperimentalToolbarButtonSize`).
        button_size: IjSize,
        /// `MainToolbar.Button.iconSize`, default 20.
        button_icon_size: i32,
        /// `MainToolbar.Button.arc`, default 12 (JBUI `MainToolbar.Button`).
        button_arc: i32,
        /// `MainToolbar.Icon.insets`, default empty (JBUI
        /// `Toolbar.mainToolbarButtonInsets`): the border around every
        /// action button of the main toolbar. 6,5,4,5 in the Islands themes,
        /// so a 30px button takes a 40px slot and sits 1px under the header's
        /// center.
        button_insets: IjInsets,
        /// The product icon's left inset, `CustomHeader.H`: 12
        /// (`ToolbarFrameHeader.fillContent`, `insetLeft(H)`).
        product_icon_inset: i32,
        /// The product icon's size: 16
        /// (`AppUIUtil.loadSmallApplicationIcon(size = 16)` in
        /// `CustomHeader`).
        product_icon_size: i32,
        /// The gap between the product icon and the main menu button: 16
        /// (`ToolbarFrameHeader.updateHeaderContentBorder`).
        product_icon_gap: i32,
        /// The left and right border of the toolbar placeholder beside the
        /// main menu button: 4 (`ToolbarFrameHeader.createToolbarPlaceholder`).
        placeholder_inset: i32,
        /// The gap between the widgets of the main toolbar: `layoutGap`, 10
        /// (`MainToolbar.kt`, `HorizontalLayout(layoutGap)`).
        layout_gap: i32,
        /// The gap before a toolbar combo's chevron: `BEFORE_CHEVRON_GAP`, 2
        /// (`ToolbarComboButtonUI`).
        dropdown_chevron_gap: i32,
        /// `RunWidget.toolbarBorderDirectionalGap`, default 2: the left and
        /// right border of the Run widget's buttons (`RedesignedRunWidget`,
        /// `buttonInsetsSupplier`).
        run_button_gap: i32,
        /// The right border of the Run widget's toolbar: 16
        /// (`RedesignedRunWidget`, `toolbarInsetsSupplier`).
        run_toolbar_right_inset: i32,
        /// `RunWidget.runningBackground`, default 0x599E5E: the fill of the
        /// Run or Debug button whose executor has a live process
        /// (`RunWidgetButtonLook.getStateBackground`).
        run_running_background: IjColor,
        /// `RunWidget.stopBackground`, default 0xC94F4F: the Stop button's
        /// fill.
        run_stop_background: IjColor,
        /// `RunWidget.runningIconColor`, default white: the icons on those
        /// fills.
        run_running_icon_color: IjColor,
        /// The live dot on the selected configuration's icon while it runs:
        /// `IconBadge.successBackground`, default `JBColor(0x55A76A,
        /// 0x5FAD65)` (`withLiveIndicatorIcon`).
        run_live_badge: IjColor,
        /// The margins of the run configuration selector: 0,10,0,6
        /// (`RedesignedRunConfigurationSelector.getMargins`).
        run_selector_margins: IjInsets,
        /// `MainToolbar.Icon.hoverBackground`, default the action button
        /// hover background.
        button_hover_background: IjColor,
        /// `MainToolbar.Icon.pressedBackground`, default the action button
        /// pressed background.
        button_pressed_background: IjColor,
        /// `MainToolbar.Dropdown.borderInsets`, default 5,10,5,6 (JBUI
        /// `MainToolbar.Dropdown`).
        dropdown_insets: IjInsets,
        /// `MainToolbar.Dropdown.arc`, default 12.
        dropdown_arc: i32,
        /// Gap between a toolbar combo's icons and its text: 6. Not a theme
        /// key: `AbstractToolbarCombo.iconTextGap` in
        /// `platform/platform-impl/src/com/intellij/openapi/wm/impl/AbstractToolbarCombo.kt`.
        dropdown_icon_text_gap: i32,
        /// `MainToolbar.Dropdown.maxWidth`: 350 in the New UI themes. 0 when
        /// the theme does not set it (`AbstractToolbarComboUI` reads it with
        /// `UIManager.getInt`), which means "no limit".
        dropdown_max_width: i32,
        /// `MainToolbar.Dropdown.transparentHoverBackground`, then
        /// `MainToolbar.Dropdown.hoverBackground`, default the action button
        /// hover background.
        dropdown_hover_background: IjColor,
        /// `MainToolbar.Dropdown.pressedBackground`, default the action
        /// button pressed background.
        dropdown_pressed_background: IjColor,
        /// `MainToolbar.fontSizeOffset`, default 0.
        font_size_offset: i32,
        /// `TitlePane.Button.preferredSize`: the minimize, maximize, and
        /// close buttons. Default 47×28 (JBUI `TitlePane`).
        window_button_size: IjSize,
        /// `TitlePane.Button.hoverBackground`, default black at 10% on light
        /// and white at 10% on dark (JBUI `CustomFrameDecorations`).
        window_button_hover_background: IjColor,
        /// The diameter of the close button's disc in the KDE icon pack: 18
        /// (`platform/icons/src/linux/theme/kde/close.svg`, `r="9"`).
        window_close_disc_size: i32,
        /// The disc's fill: light `#C9CCD6` (`close.svg`), dark `#F0F1F2`
        /// (`close_dark.svg`). `LinuxFrameButton` picks the dark set for a
        /// dark header.
        window_close_disc_background: IjColor,
        /// The cross on the disc: light white, dark `#393B40`.
        window_close_disc_foreground: IjColor,
        /// The minimize and maximize chevrons of the KDE icon pack: light
        /// `#6C707E` (`minimize.svg`), dark `#CED0D6` (`minimize_dark.svg`).
        window_button_foreground: IjColor,
    }
}

token_group! {
    /// The tool window stripes along the left and right window edges.
    StripeToolbarTokens {
        /// `ToolWindow.Stripe.background`, default the tool window
        /// background.
        background: IjColor,
        /// `ToolWindow.Stripe.borderColor`, default `JBColor.border()`.
        border_color: IjColor,
        /// The line between a stripe and the tool window pane: 1
        /// (`ToolWindowLeftToolbar.createBorder`, `customLineRight`; the
        /// right stripe has it on its left).
        border_width: i32,
        /// The line over a stripe's top group, in `MainToolbar.borderColor`:
        /// 1 (`ToolWindowToolbar.init`, `customLineTop`).
        top_border_width: i32,
        /// The height of the separator between a stripe's groups: the 1px
        /// line with 5px above and below (`StripeButtonSeparator`, the New
        /// UI's `JBUI.size(-1, 11)`).
        separator_height: i32,
        /// The separator line's inset from the stripe's icon shape on each
        /// side: 3, which leaves a 24px line under 30px shapes (measured on
        /// IDEA 2026.3: x 9..32 in a 37px stripe).
        separator_inset: i32,
        /// `ToolWindow.Stripe.separatorColor`, default `JBColor(0xC9CCD6,
        /// 0x43454A)` (JBUI `ToolWindow.stripeSeparatorColor`).
        separator_color: IjColor,
        /// `StripeToolbar.Button.size`, default 40×40. 37×40 in Islands.
        button_size: IjSize,
        /// `StripeToolbar.Button.iconSize`, default 20.
        button_icon_size: i32,
        /// `StripeToolbar.Button.leftStripeIcon.padding`, default 5 on every
        /// side: the hover and selection shape is the button minus this.
        left_icon_padding: IjInsets,
        /// `StripeToolbar.Button.rightStripeIcon.padding`, default 5.
        right_icon_padding: IjInsets,
        /// `Button.ToolWindow.arc`, default 12, compact 8 (JBUI
        /// `Toolbar.stripeButtonArc`).
        button_arc: i32,
        /// `ToolWindow.Button.foreground`, default `JBColor(0x5A5D6B,
        /// 0x9DA0A8)` (`StripeButtonUi`).
        button_foreground: IjColor,
        /// The action button hover background: `SquareStripeButtonLook` is
        /// an `IdeaActionButtonLook` and reads no stripe-specific hover key.
        button_hover_background: IjColor,
        /// The background of the button of an open tool window that does not
        /// have focus: the action button pressed background.
        button_pressed_background: IjColor,
        /// `ToolWindow.Button.selectedBackground`: the button of the focused
        /// tool window. `UIThemeBean.putDefaultsIfAbsent` guarantees 0x3573F0.
        button_selected_background: IjColor,
        /// `ToolWindow.Button.selectedForeground`, guaranteed white the same
        /// way.
        button_selected_foreground: IjColor,
    }
}

token_group! {
    /// A tool window and its header.
    ToolWindowTokens {
        /// `ToolWindow.background`, default `JBColor.PanelBackground`.
        background: IjColor,
        /// `ToolWindow.borderColor`, default `JBColor.border()`.
        border_color: IjColor,
        /// `ToolWindow.Header.height`, default 41 (JBUI
        /// `ToolWindow.defaultHeaderHeight`), compact 31 in the New UI
        /// themes.
        header_height: i32,
        /// `ToolWindow.Header.background`, the header of the focused tool
        /// window. Default 0xE2E6EC.
        header_background: IjColor,
        /// `ToolWindow.Header.inactiveBackground`, default 0xECECEC.
        header_inactive_background: IjColor,
        /// `ToolWindow.Header.borderColor`, default the tabs border color.
        header_border_color: IjColor,
        /// `ToolWindow.Header.labelLeftRightInsets`, default 0,12,0,16.
        header_label_insets: IjInsets,
        /// `ToolWindow.Header.toolbarLeftRightInsets`, default 0,12,0,8.
        header_toolbar_insets: IjInsets,
        /// `ToolWindow.Header.fontSizeOffset`, default 0.
        header_font_size_offset: i32,
        /// `ToolWindow.HeaderTab.leftRightInsets`, default 0,12 (New UI).
        header_tab_insets: IjInsets,
        /// `ToolWindow.HeaderTab.underlineHeight`, default 3.
        header_tab_underline_height: i32,
        /// `ToolWindow.HeaderTab.underlineArc`, default 4.
        header_tab_underline_arc: i32,
        /// `ToolWindow.HeaderTab.underlineColor`, default the tabs underline
        /// color.
        header_tab_underline_color: IjColor,
        /// `ToolWindow.HeaderTab.inactiveUnderlineColor`, default the tabs
        /// inactive underline color.
        header_tab_inactive_underline_color: IjColor,
        /// `ToolWindow.HeaderTab.hoverBackground`, default
        /// `DefaultTabs.hoverBackground` (10% black on light, 35% on dark).
        header_tab_hover_background: IjColor,
        /// `ToolBar.verticalToolbarInsets`, default 5,7 in the New UI (JBUI
        /// `Toolbar.verticalToolbarInsets`): the padding of a vertical
        /// toolbar beside tool window content, such as the Problems view's
        /// (`ProblemsViewPanel.updateBorders`).
        vertical_toolbar_insets: IjInsets,
        /// `ToolBar.horizontalToolbarInsets`, default 5,7 in the New UI
        /// (JBUI `Toolbar.horizontalToolbarInsets`): the padding of a
        /// toolbar row, such as the Run tool window's under its tabs.
        horizontal_toolbar_insets: IjInsets,
        /// `Toolbar.Button.buttonInsets`, default 1,2 (JBUI
        /// `Toolbar.toolbarButtonInsets`): around each button of a
        /// tool window toolbar.
        toolbar_button_insets: IjInsets,
        /// A toolbar separator's width: a 2px gap, the 3px center the line
        /// is drawn at, a 2px gap (`ActionToolbarImpl.MySeparator`).
        toolbar_separator_width: i32,
        /// Where the separator line is drawn across its width: 3.
        toolbar_separator_center: i32,
        /// The separator's length along the toolbar: 24
        /// (`ActionToolbarImpl.getSeparatorHeight`), the line leaving a 2px
        /// gap at the start and the end, plus one at the end for the
        /// one-pixel line (`MySeparator.paintComponent`).
        toolbar_separator_height: i32,
        /// The gap at each end of the separator line: 2.
        toolbar_separator_gap: i32,
        /// The gap between a content tab's name and its close button: 7,
        /// measured on IDEA 2026.3.1 (`ContentTabLabel` in the Islands
        /// themes: 4px wider than an editor tab's).
        header_tab_close_gap: i32,
    }
}

token_group! {
    /// The editor tab strip.
    ///
    /// The Islands themes draw each tab as a rounded shape
    /// (`IslandsTabPainter`) and no underline; the `shape_*` and `selected_*`
    /// tokens describe that shape. The underline tokens are kept for the
    /// non-island look.
    EditorTabsTokens {
        /// Tab height: 28 minus the vertical `EditorTabs.tabInsets`
        /// (`EditorTabLabel.getPreferredHeight` in
        /// `.../fileEditor/impl/EditorTabbedContainer.kt` with
        /// `SingleHeightTabs.UNSCALED_PREF_HEIGHT`). 40 in Islands, compact
        /// 32.
        height: i32,
        /// `EditorTabs.tabInsets`, default -7,8 (JBUI `EditorTabs`). The
        /// negative vertical values grow the tab beyond its 28 base height;
        /// only left and right are padding.
        tab_insets: IjInsets,
        /// `EditorTabs.background`, default `DefaultTabs.background`.
        background: IjColor,
        /// `EditorTabs.borderColor`, default the tabs border color.
        border_color: IjColor,
        /// `EditorTabs.underTabsBorderColor`, default the border color: the
        /// line between the strip and the editor.
        under_tabs_border_color: IjColor,
        /// `EditorTabs.underlinedTabForeground`, default the label
        /// foreground: the selected tab's text.
        selected_foreground: IjColor,
        /// `EditorTabs.underlinedTabBackground`: the selected tab's fill in
        /// the focused editor. Default `JBColor(0xE5EEFF, 0x343E51)`
        /// (`IslandsTabPainter`).
        selected_background: IjColor,
        /// `EditorTabs.underlinedBorderColor`: the selected tab's outline in
        /// the focused editor. Default 0x7F99C3.
        selected_border_color: IjColor,
        /// `EditorTabs.inactiveUnderlinedTabBackground`: the selected tab's
        /// fill when the editor is not focused. Default none.
        selected_inactive_background: IjColor,
        /// `EditorTabs.inactiveUnderlinedTabBorderColor`, default 0x7F99C3
        /// at 50%.
        selected_inactive_border_color: IjColor,
        /// `EditorTabs.hoverBackground`, default `JBColor(0xE5EEFF,
        /// 0x343E51)` at 50% (`IslandsTabPainter`).
        hover_background: IjColor,
        /// `EditorTabs.unselectedAlpha`, default 1.0: icon alpha of
        /// unselected tabs.
        unselected_alpha: f32,
        /// `EditorTabs.unselectedBlend`, default 1.0: how much of the text
        /// color unselected tabs keep over the background.
        unselected_blend: f32,
        /// `EditorTabs.fontSizeOffset`, default 0.
        font_size_offset: i32,
        /// Gap between the file icon and the name: 4. Not a theme key: the
        /// `UiDecoration` of `EditorTabbedContainer.kt`.
        icon_text_gap: i32,
        /// `EditorTabs.tabContentActionsRightInsets`: padding around a tab's
        /// content when its close button is on the right, default 0,4,0,6
        /// (JBUI `EditorTabs.tabContentInsets`, New UI).
        content_insets: IjInsets,
        /// The gap between a tab's name and its close button, and between
        /// the close button and the end of the tab shape: 3 each (measured on
        /// IDEA 2026.3 at Inter 13: 22px from the end of the name to the end
        /// of the shape, around the 16px button).
        close_button_gap: i32,
        /// The line under the tab strip (`JBTabsImpl` border thickness): 1,
        /// below the tabs' own height.
        under_tabs_border_width: i32,
        /// Height of the rounded tab shape: 28, compact 24
        /// (`IslandsTabPainter.tabShapeBounds`).
        shape_height: i32,
        /// Horizontal gap between the tab bounds and its shape on each side:
        /// 4, compact 2 (`IslandsTabPainter.getHOffsetUnscaled`).
        shape_horizontal_offset: i32,
        /// Corner arc of the tab shape: the main toolbar button arc.
        shape_arc: i32,
        /// Extra offset before the first tab: 3
        /// (`IslandsTabPainter.firstTabOffset`).
        first_tab_offset: i32,
        /// `EditorTabs.underlineHeight`, default 3.
        underline_height: i32,
        /// `EditorTabs.underlineArc`, default 4
        /// (`UIThemeBean.putDefaultsIfAbsent`).
        underline_arc: i32,
        /// `EditorTabs.underlineColor`, default the tabs underline color.
        underline_color: IjColor,
        /// `EditorTabs.inactiveUnderlineColor`, default the tabs inactive
        /// underline color.
        inactive_underline_color: IjColor,
    }
}

token_group! {
    /// The rounded "islands" the Islands themes group the UI into.
    IslandTokens {
        /// Whether the theme asks for islands: `Islands` is 1
        /// (`IslandsUICustomization`).
        enabled: bool,
        /// `Island.arc`: the corner arc diameter, default 20. The corner
        /// radius is half of it (`paintIslandBorder` scales `arc / 2`).
        arc: i32,
        /// `Island.borderWidth`, default 6. `paintIslandBorder` insets the
        /// rounded island outline by half of it from the component bounds
        /// and fills what lies outside with the main window background.
        border_width: i32,
        /// `Island.borderArcLength`, default 14.
        border_arc_length: i32,
        /// The outline `paintIslandBorder` strokes in `Island.borderColor`:
        /// a 1px `Graphics.drawLine` at `offset` on the left and top and at
        /// `size - offset` on the right and bottom. The left and top lines
        /// cover the island's first row; the right and bottom ones lie one
        /// pixel outside its fill. With the border color equal to the island
        /// background (Islands Dark and Light) an island therefore ends
        /// `borderWidth / 2 - 1` from its component's right and bottom edges.
        border_line_width: i32,
        /// `Island.borderColor`, default the main window background.
        border_color: IjColor,
        /// `Island.inactiveAlpha`, default 0.5: how strongly an inactive
        /// frame is dimmed.
        inactive_alpha: f32,
        /// `Islands.emptyGap`, default 4: the gap to the window edge where
        /// no stripe or status bar is shown.
        empty_gap: i32,
        /// `Island.ToolWindow.insets`, default 3 on every side.
        tool_window_insets: IjInsets,
        /// `Island.Editor.insets`, default 2 on every side.
        editor_insets: IjInsets,
    }
}

token_group! {
    /// The status bar at the bottom of the window.
    StatusBarTokens {
        /// `StatusBar.background`, default `JBColor.PanelBackground`.
        background: IjColor,
        /// `StatusBar.borderColor`, default `Gray.x91`.
        border_color: IjColor,
        /// `StatusBar.topBorderWidth`, default 1 (`IdeStatusBarImpl`). 0 in
        /// Islands.
        top_border_width: i32,
        /// Left and right padding of the whole bar: 10 (`IdeStatusBarImpl`
        /// sets `JBUI.Borders.empty(0, 10)`).
        horizontal_padding: i32,
        /// `StatusBar.Widget.widgetInsets`, default 6,8 (New UI): padding of
        /// each widget.
        widget_insets: IjInsets,
        /// Minimum content height: 20 (`minIconHeight` in
        /// `IdeStatusBarImpl`, an 18px icon plus 1px above and below).
        min_content_height: i32,
        /// The height of a line of widget text: the preferred height of a
        /// `JLabel` in the label font (`TextPanel.computeTextHeight`), 18 at
        /// Inter 13 (the bar of IDEA 2026.3 is 30 high: 18 plus the 6px
        /// widget insets above and below).
        text_height: i32,
        /// The gap between a navigation bar item's icon and its text, and
        /// around the chevron between two items: 4
        /// (`NavBarItemComponent`, measured on IDEA 2026.3).
        breadcrumbs_gap: i32,
        /// `StatusBar.Widget.foreground`, default the label foreground.
        widget_foreground: IjColor,
        /// `StatusBar.Widget.hoverForeground`, default the label foreground.
        widget_hover_foreground: IjColor,
        /// `StatusBar.Widget.hoverBackground`, default the action button
        /// hover background.
        widget_hover_background: IjColor,
        /// `StatusBar.Widget.pressedBackground`, default the action button
        /// pressed background.
        widget_pressed_background: IjColor,
        /// `StatusBar.Widget.hoverInsets`, default 3,4,1,4.
        widget_hover_insets: IjInsets,
        /// Corner arc of a widget's hover shape: 4. Not a theme key:
        /// `WidgetEffectRenderer.paintHover` in
        /// `platform/platform-impl/src/com/intellij/openapi/wm/impl/status/WidgetEffectRenderer.kt`.
        widget_hover_arc: i32,
        /// `StatusBar.Breadcrumbs.foreground`, default the widget
        /// foreground: the navigation bar in the status bar.
        breadcrumbs_foreground: IjColor,
        /// `StatusBar.Breadcrumbs.hoverBackground`, default the action
        /// button hover background.
        breadcrumbs_hover_background: IjColor,
        /// `StatusBar.Breadcrumbs.navBarInsets`, default 3,0,4,4.
        breadcrumbs_insets: IjInsets,
        /// `StatusBar.fontSizeOffset`, default 0.
        font_size_offset: i32,
    }
}

impl StatusBarTokens {
    /// The bar height for a text line of `text_height` unscaled units:
    /// top border plus the taller of the text with widget insets and the
    /// minimum content height (`IdeStatusBarImpl.getPreferredSize`).
    pub fn height(&self, text_height: i32) -> i32 {
        self.top_border_width
            + (text_height + self.widget_insets.vertical()).max(self.min_content_height)
    }
}

token_group! {
    /// Rows of a list or a tree: both read the same shape of keys.
    ///
    /// Inside a tool window the Islands themes repaint the component with
    /// the tool window background
    /// (`IslandsUICustomization.configureBackgroundPainting`), so use
    /// [`ToolWindowTokens::background`] there and [`Self::background`] in
    /// dialogs and popups.
    RowTokens {
        /// `<List|Tree>.rowHeight`, default 24. Compact 22 in the New UI
        /// themes.
        row_height: i32,
        /// `<List|Tree>.background`.
        background: IjColor,
        /// `<List|Tree>.foreground`, default the label foreground.
        foreground: IjColor,
        /// `<List|Tree>.selectionBackground`: the selection while the
        /// component has focus.
        selection_background: IjColor,
        /// `<List|Tree>.selectionForeground`.
        selection_foreground: IjColor,
        /// `<List|Tree>.selectionInactiveBackground`: the selection while
        /// the component does not have focus.
        selection_inactive_background: IjColor,
        /// `<List|Tree>.selectionInactiveForeground`, default the
        /// foreground.
        selection_inactive_foreground: IjColor,
        /// `<List|Tree>.hoverBackground`.
        hover_background: IjColor,
        /// `<List|Tree>.hoverInactiveBackground`.
        hover_inactive_background: IjColor,
        /// Corner arc of the selection: `Tree.Selection.arc` for trees and
        /// `Popup.Selection.arc` for lists (JBUI `Tree.ARC`,
        /// `Popup.Selection.ARC`), default 8.
        selection_arc: i32,
        /// Padding around the rows: the insets of `<List|Tree>.border`.
        /// The New UI themes set 4,12,4,12 for trees and 4,0,4,0 for lists.
        content_insets: IjInsets,
        /// Tree only: `Tree.leftChildIndent`. The bundled themes set 7, which
        /// is also the fallback here. 0 for lists.
        left_child_indent: i32,
        /// Tree only: `Tree.rightChildIndent`. The bundled themes set 11,
        /// which is also the fallback here. 0 for lists.
        right_child_indent: i32,
        /// Space before a cell renderer's icon: 3, the empty border of 1
        /// plus the left `ipad` of 2 that `SimpleColoredComponent` sets in
        /// its constructor
        /// (`platform/platform-api/src/com/intellij/ui/SimpleColoredComponent.java`).
        renderer_padding: i32,
        /// Gap between a cell renderer's icon and its text: 4, the
        /// `myIconTextGap` of 2 plus the left `ipad` of 2 that
        /// `SimpleColoredComponent.doPaintText` adds again before the text.
        icon_text_gap: i32,
        /// Minimal gap between the expand chevron and the renderer: 2
        /// (`ClassicPainter.GAP` in
        /// `platform/ui.tree/src/com/intellij/ui/tree/ui/ClassicPainter.java`).
        expand_control_gap: i32,
    }
}

token_group! {
    /// Popups: completion, pickers, menus.
    PopupTokens {
        /// `Popup.background`, default the list background.
        background: IjColor,
        /// `Popup.borderColor`, then `Popup.Border.color`, default 0x808080.
        border_color: IjColor,
        /// `Popup.inactiveBorderColor`, default 0xAAAAAA.
        inactive_border_color: IjColor,
        /// `Popup.borderWidth`, default 1.
        border_width: f32,
        /// `PopupMenu.borderCornerRadius`: the corner radius of popup menus
        /// and popup windows, default 8 (`IdeaPopupMenuUI.CORNER_RADIUS`,
        /// passed as a radius by `WindowRoundedCornersManager`).
        corner_radius: i32,
        /// `Popup.Header.activeBackground`, default 0xE6E6E6.
        header_background: IjColor,
        /// `Popup.Header.inactiveBackground`, default 0xEDEDED.
        header_inactive_background: IjColor,
        /// `Popup.Header.activeForeground`, default the label foreground.
        header_foreground: IjColor,
        /// `Popup.Header.inactiveForeground`, default the disabled label
        /// foreground.
        header_inactive_foreground: IjColor,
        /// `Popup.Header.insets`, default 12,10,10,10.
        header_insets: IjInsets,
        /// `Popup.separatorColor`, default `JBColor(Color.gray.brighter(),
        /// Gray.x51)`.
        separator_color: IjColor,
        /// `Popup.separatorForeground`, default gray: separator titles.
        separator_foreground: IjColor,
        /// `Popup.separatorInsets`, default 4,8.
        separator_insets: IjInsets,
        /// `Popup.Selection.arc`, default 8.
        selection_arc: i32,
        /// `Popup.Selection.leftRightInset`, default 8: the gap between the
        /// popup edge and a row's selection shape.
        selection_inset: i32,
        /// `Popup.Selection.innerInsets`, default 0,8: padding inside the
        /// selection shape. Upstream ignores top and bottom.
        selection_inner_insets: IjInsets,
        /// `ActionsList.icon.gap`, default 6 (JBUI
        /// `ActionsList.elementIconGap`): the gap between an item's icon and
        /// its text in popup lists.
        icon_gap: i32,
        /// `Popup.Body.topInsetNoHeader`, default 8.
        body_top_inset: i32,
        /// `Popup.Body.bottomInsetNoAd`, default 8.
        body_bottom_inset: i32,
        /// `Popup.Advertiser.background`, then
        /// `SearchEverywhere.Advertiser.background`, default 0xF2F2F2: the
        /// hint strip at the bottom.
        advertiser_background: IjColor,
        /// `Popup.Advertiser.foreground`, then
        /// `SearchEverywhere.Advertiser.foreground`, default gray.
        advertiser_foreground: IjColor,
        /// `Popup.Advertiser.borderInsets`, default 6,20 in the New UI (JBUI
        /// `Advertiser.borderInsets`).
        advertiser_insets: IjInsets,
        /// The drop shadow around a big popup's window, measured on the
        /// Search Everywhere references: black at 28%, blurred over 5px and
        /// moved 1px right and down, so it fades over 4px above and left of
        /// the popup and over 5px below and right.
        shadow_color: IjColor,
        /// See [`shadow_color`](Self::shadow_color).
        shadow_blur: i32,
        /// See [`shadow_color`](Self::shadow_color).
        shadow_offset: i32,
    }
}

token_group! {
    /// Push buttons.
    ButtonTokens {
        /// `Button.arc`, default 6 (`DarculaUIUtil.BUTTON_ARC`).
        arc: i32,
        /// `Button.minimumSize`, default 72×24 (JBUI `Button.minimumSize`).
        minimum_size: IjSize,
        /// `Button.foreground`, default `JBColor(0x000000, 0xDFE1E5)`.
        foreground: IjColor,
        /// `Button.startBackground`, then `Button.darcula.startColor`,
        /// default 0x555A5C. Buttons are flat in the New UI themes, so the
        /// end color is the same.
        background: IjColor,
        /// `Button.startBorderColor`, then
        /// `Button.darcula.outlineStartColor`, default `Gray.xBF`.
        border_color: IjColor,
        /// `Button.disabledText`, default the disabled label foreground.
        disabled_foreground: IjColor,
        /// `Button.disabledBorderColor`, then
        /// `Button.darcula.disabledOutlineColor`, default `Gray.xCF`.
        disabled_border_color: IjColor,
        /// `Button.default.foreground`, default white: the default (primary)
        /// button.
        default_foreground: IjColor,
        /// `Button.default.startBackground`, then
        /// `Button.darcula.defaultStartColor`, default 0x384F6B.
        default_background: IjColor,
        /// `Button.default.startBorderColor`, then
        /// `Button.darcula.outlineDefaultStartColor`, default `Gray.xBF`.
        default_border_color: IjColor,
        /// `Button.default.focusColor`, then
        /// `Focus.defaultButtonBorderColor`, default the focus color.
        default_focus_color: IjColor,
    }
}

token_group! {
    /// Shared control geometry and focus colors.
    ComponentTokens {
        /// `Component.arc`, default 5 (`DarculaUIUtil.COMPONENT_ARC`).
        arc: i32,
        /// `Component.focusWidth`, default 2 (`DarculaUIUtil.BW`): the
        /// thickness of the focus ring.
        focus_width: i32,
        /// `Component.borderColor`, then `Outline.color`, default
        /// `Gray.xBF`.
        border_color: IjColor,
        /// `Component.disabledBorderColor`, then `Outline.disabledColor`,
        /// default `Gray.xCF` (`DarculaUIUtil`).
        disabled_border_color: IjColor,
        /// `Component.focusedBorderColor`, default `JBColor(0x87AFDA,
        /// 0x466D94)`.
        focused_border_color: IjColor,
        /// `Component.focusColor`, then `Focus.borderColor`, default
        /// 0x8AB2EB: the focus ring.
        focus_color: IjColor,
        /// `Component.errorFocusColor`, default 0xE53E4D.
        error_focus_color: IjColor,
        /// `Component.warningFocusColor`, default 0xE2A53A.
        warning_focus_color: IjColor,
        /// `Panel.background`, default white (`JBColor.PanelBackground`):
        /// the surface of dialogs and settings pages.
        panel_background: IjColor,
        /// `TextField.background`. Upstream has no code default (it is a
        /// Swing look-and-feel key); the list background default stands in.
        text_field_background: IjColor,
        /// `TextField.minimumSize`, default 49×24 (JBUI `TextField`).
        text_field_minimum_size: IjSize,
        /// The text margin of a text field with the New UI border: 2,9,2,6
        /// (`DarculaTextFieldUI.getDefaultMargins`). It sits inside the
        /// border insets of 3, which include the focus ring width
        /// (`DarculaTextBorder.getBorderInsets`).
        text_field_margin: IjInsets,
        /// Gap between a search field's magnifier or clear icon and the
        /// text: 2 (`TextFieldWithPopupHandlerUI.getSearchIconGap`).
        text_field_icon_gap: i32,
    }
}

token_group! {
    /// Text colors of labels and links.
    TextTokens {
        /// The label font's `FontMetrics.getHeight()` as the JetBrains
        /// Runtime reports it for Inter 13: 18. Swing centers text with it
        /// (`SimpleColoredComponent.getTextBaseLine`,
        /// `(height - metrics.getHeight()) / 2 + metrics.getAscent()`), and
        /// the status bar is this plus its widget insets.
        label_font_height: i32,
        /// The label font's `FontMetrics.getAscent()` for Inter 13: 14. A
        /// 24px tree row has its baseline at 17 and a 40px editor tab at 25
        /// (IDEA 2026.3).
        label_font_ascent: i32,
        /// `Label.foreground`.
        foreground: IjColor,
        /// `Label.infoForeground`, default `JBColor(Gray.x78, Gray.x8C)`
        /// (JBUI `ContextHelp.FOREGROUND`): secondary text.
        info_foreground: IjColor,
        /// `Label.disabledForeground`.
        disabled_foreground: IjColor,
        /// `Label.errorForeground`, default `JBColor(0xC7222D,
        /// DarculaColors.RED)` (`NamedColorUtil.getErrorForeground`).
        error_foreground: IjColor,
        /// `Label.warningForeground`, default `JBColor(0xA46704, 0xBA9752)`.
        warning_foreground: IjColor,
        /// `Label.successForeground`, default `JBColor(0x368746, 0x50A661)`
        /// (`UIUtil.getLabelSuccessForeground`).
        success_foreground: IjColor,
        /// `Link.activeForeground`, then `link.foreground`, default 0x589DF6
        /// (JBUI `Link.Foreground.ENABLED`).
        link_foreground: IjColor,
        /// `Link.hoverForeground`, then `link.hover.foreground`, default the
        /// link foreground.
        link_hover_foreground: IjColor,
        /// `SearchMatch.startBackground`, then `SearchMatch.startColor`,
        /// default 0xFFEAA2 at 70% (`UIUtil.getSearchMatchGradientStartColor`):
        /// the speed search match highlight.
        search_match_background: IjColor,
        /// Text drawn over a speed search match: black
        /// (`SpeedSearchUtil.applySpeedSearchHighlighting` uses
        /// `JBColor.BLACK`).
        search_match_foreground: IjColor,
        /// `StatusText.DEFAULT_Y_GAP`, 2: the gap under each line of an
        /// empty state.
        status_text_line_gap: i32,
    }
}

token_group! {
    /// Toolbar icon buttons (`ActionButton`).
    ActionButtonTokens {
        /// `ActionButton.hoverBackground`, default `Gray.xDF`.
        hover_background: IjColor,
        /// `ActionButton.hoverBorderColor`, default `Gray.xDF`.
        hover_border_color: IjColor,
        /// `ActionButton.pressedBackground`, default `Gray.xCF`.
        pressed_background: IjColor,
        /// `ActionButton.pressedBorderColor`, default `Gray.xCF`.
        pressed_border_color: IjColor,
        /// `ActionButton.focusedBorderColor`, default `JBColor(0x62B8DE,
        /// 0x5EACD0)`.
        focused_border_color: IjColor,
        /// Minimum button size in a regular toolbar: 22×22
        /// (`ActionToolbar.DEFAULT_MINIMUM_BUTTON_SIZE`).
        size: IjSize,
        /// Corner arc of the hover shape: `Button.arc`, default 6
        /// (`IdeaActionButtonLook.getButtonArc` is
        /// `DarculaUIUtil.BUTTON_ARC`).
        arc: i32,
        /// `ToolBar.separatorColor`, default the separator color.
        separator_color: IjColor,
        /// The stroke of a disabled stroke icon: the theme's named color
        /// `icon-disabled` (gray-70 in Islands Dark, gray-120 in Islands
        /// Light), which the New UI's disabled icon variants are drawn in.
        /// Default `JBColor(0xA8ADBD, 0x5A5D63)`, the `Gray8`/`Gray6` disabled
        /// stroke of the expUI icon palette.
        disabled_icon_color: IjColor,
    }
}

token_group! {
    /// Tooltips.
    TooltipTokens {
        /// `ToolTip.background`, default `JBColor(Gray.xF2, 0x3C3F41)`.
        background: IjColor,
        /// `ToolTip.foreground`, default `JBColor(Gray.x00, Gray.xBF)`.
        foreground: IjColor,
        /// `ToolTip.borderColor`, default `JBColor(0xADADAD, 0x636569)`.
        border_color: IjColor,
        /// `ToolTip.shortcutForeground`, default `JBColor(0x787878,
        /// 0x999999)`.
        shortcut_foreground: IjColor,
        /// `ToolTip.borderCornerRadius`, default 4.
        corner_radius: i32,
        /// `ToolTip.multilineBorderCornerRadius`, default the single-line
        /// radius.
        multiline_corner_radius: i32,
        /// `HelpTooltip.smallTextBorderInsets`: padding of a one-line help
        /// tooltip such as a toolbar button's, default 8,12,9,12 in the New
        /// UI (JBUI `HelpTooltip.smallTextBorderInsets`).
        insets: IjInsets,
    }
}

token_group! {
    /// Separator lines.
    SeparatorTokens {
        /// `Separator.separatorColor`, default `JBColor(0xCDCDCD,
        /// 0x515151)`.
        color: IjColor,
        /// `Borders.color`, default `JBColor(Gray._192, Gray._50)`: the
        /// general border color, `JBColor.border()`.
        border_color: IjColor,
        /// `Borders.ContrastBorderColor`, default `JBColor(0xC9C9C9,
        /// 0x323232)` (`UIUtil.CONTRAST_BORDER_COLOR`): the border between
        /// major areas.
        contrast_border_color: IjColor,
    }
}

token_group! {
    /// Scrollbars. Colors are editor color scheme keys upstream
    /// (`ScrollBarPainter`); the names below are the non-macOS keys.
    ScrollbarTokens {
        /// Thickness of an opaque scrollbar: 10 (`DefaultScrollBarUI`; 13
        /// when the "small thumb" registry option is on, which it is not by
        /// default on Linux and Windows).
        thickness: i32,
        /// Thickness of a transparent (overlay) scrollbar when hovered: 14.
        hovered_thickness: i32,
        /// `ScrollBar.background`, default `JBColor(0xF5F5F5, 0x3F4244)`.
        background: IjColor,
        /// `ScrollBar.trackColor`, default transparent.
        track_color: IjColor,
        /// `ScrollBar.hoverTrackColor`, default transparent.
        hover_track_color: IjColor,
        /// `ScrollBar.thumbColor`, default 0x33737373 / 0x47A6A6A6 (ARGB).
        thumb_color: IjColor,
        /// `ScrollBar.thumbBorderColor`, default 0x33595959 / 0x47383838.
        thumb_border_color: IjColor,
        /// `ScrollBar.hoverThumbColor`, default 0x47737373 / 0x59A6A6A6.
        hover_thumb_color: IjColor,
        /// `ScrollBar.hoverThumbBorderColor`, default 0x47595959 /
        /// 0x59383838.
        hover_thumb_border_color: IjColor,
        /// `ScrollBar.Transparent.thumbColor`: the thumb of an overlay
        /// scrollbar, as in the editor. Default 0x33737373 / 0x47A6A6A6.
        transparent_thumb_color: IjColor,
        /// `ScrollBar.Transparent.hoverThumbColor`, default 0x47737373 /
        /// 0x59A6A6A6.
        transparent_hover_thumb_color: IjColor,
        /// `ScrollBar.Transparent.hoverTrackColor`, default 0x1A808080.
        transparent_hover_track_color: IjColor,
    }
}

token_group! {
    /// The File Colors palette (`FileColor.*`), the backgrounds Settings ›
    /// File Colors gives a scope in the Project view and editor tabs.
    FileColorTokens {
        /// `FileColor.Yellow`, default `JBColor(0xFFFFE4, 0x494539)`.
        yellow: IjColor,
        /// `FileColor.Green`, default `JBColor(0xEFFAE7, 0x3D4B40)`.
        green: IjColor,
        /// `FileColor.Orange`, default `JBColor(0xF6E9DC, 0x4F4038)`.
        orange: IjColor,
        /// `FileColor.Rose`, default `JBColor(0xF2DCDA, 0x50383B)`.
        rose: IjColor,
        /// `FileColor.Violet`, default `JBColor(0xE6E0F1, 0x433D4F)`.
        violet: IjColor,
        /// `FileColor.Blue`, default `JBColor(0xEAF6FF, 0x3A4452)`.
        blue: IjColor,
        /// `FileColor.Gray`, default `JBColor(0xF5F5F5, 0x3C3F41)`.
        gray: IjColor,
    }
}

token_group! {
    /// Notification balloons and tool window notifications.
    NotificationTokens {
        /// `Notification.background`, default `JBColor(0xFFF8D1, 0x1D3857)`.
        background: IjColor,
        /// `Notification.foreground`, default the label foreground.
        foreground: IjColor,
        /// `Notification.borderColor`, default `JBColor(0xB2B2B2, 0x565A5C)`
        /// (`NotificationsManagerImpl.BORDER_COLOR`).
        border_color: IjColor,
        /// `Notification.linkForeground`, default the link foreground.
        link_foreground: IjColor,
        /// `Notification.errorBackground`, default `JBColor(0xF5E6E7,
        /// 0x593D41)`.
        error_background: IjColor,
        /// `Notification.errorForeground`, default the notification
        /// foreground.
        error_foreground: IjColor,
        /// `Notification.errorBorderColor`, default `JBColor(0xE0A8A9,
        /// 0x73454B)`.
        error_border_color: IjColor,
        /// `Notification.ToolWindow.informativeBackground`, default
        /// `JBColor(0xBAEEBA, 0x33412E)`.
        tool_window_info_background: IjColor,
        /// `Notification.ToolWindow.informativeBorderColor`, default
        /// `JBColor(0xA0BF9D, 0x85997A)`.
        tool_window_info_border_color: IjColor,
        /// `Notification.ToolWindow.warningBackground`, default
        /// `JBColor(0xF9F78E, 0x5A5221)`.
        tool_window_warning_background: IjColor,
        /// `Notification.ToolWindow.warningBorderColor`, default
        /// `JBColor(0xBAB824, 0xA69F63)`.
        tool_window_warning_border_color: IjColor,
        /// `Notification.ToolWindow.errorBackground`, default
        /// `JBColor(0xFFCCCC, 0x704745)`.
        tool_window_error_background: IjColor,
        /// `Notification.ToolWindow.errorBorderColor`, default
        /// `JBColor(0xD69696, 0x998A8A)`.
        tool_window_error_border_color: IjColor,
        /// `Notification.arc`, default 12. Despite the key name upstream
        /// uses it as a radius
        /// (`NotificationBalloonRoundShadowBorderProvider.CORNER_RADIUS`).
        corner_radius: i32,
        /// An unread item of the Notifications tool window:
        /// `NotificationsToolwindow.newNotification.background`, default
        /// `JBColor(0xE6EEF7, 0x45494A)` (`NotificationComponent.NEW_COLOR`).
        new_background: IjColor,
        /// `NotificationsToolwindow.Notification.hoverBackground`, default
        /// the tool window background.
        hover_background: IjColor,
        /// The group titles and timestamps: `Label.infoForeground`
        /// (`NotificationComponent.INFO_COLOR`).
        info_foreground: IjColor,
        /// The group panel's top inset and the gap under its title
        /// (`NotificationGroupComponent`, 8 and 8).
        group_top: i32,
        /// The group title's left inset (18) and the "Clear all" link's
        /// right inset (20).
        group_title_insets: IjInsets,
        /// The list's insets (`JBUI.Borders.empty(0, 8, 0, 10)`).
        list_insets: IjInsets,
        /// Between the items of the list (`VerticalLayout(10)`).
        item_gap: i32,
        /// Around an item (`JBUI.Borders.empty(10, 10, 10, 0)`).
        item_insets: IjInsets,
        /// Between an item's icon and its text (`BorderLayout(7, 0)`).
        item_icon_gap: i32,
        /// Between an item's title, content and actions
        /// (`VerticalLayout(8)`), and the text's right inset (10).
        item_text_gap: i32,
        /// Between action links (`HorizontalLayout(16)`).
        action_gap: i32,
        /// The timestamp's right inset (`JBUI.Borders.emptyRight(10)`).
        time_right_inset: i32,
        /// The stripe icon's unread dot: `IconBadge.infoBackground`,
        /// default `JBColor(0x588CF3, 0x548AF7)`.
        badge_info: IjColor,
        /// `IconBadge.errorBackground`, default `JBColor(0xE55765,
        /// 0xDB5C5C)`.
        badge_error: IjColor,
        /// The dot's center and radius, and the ring cut around it, in
        /// twentieths of the icon (`BadgeDotProvider`: `IconBadge.dotX`
        /// 16.5, `dotY` 3.5, `dotRadius` 3.5, `borderWidth` 1.5).
        badge_dot_x: f32,
        badge_dot_y: f32,
        badge_dot_radius: f32,
        badge_border: f32,
    }
}

token_group! {
    /// Inline banners (`Banner.*`): the semantic status surfaces.
    BannerTokens {
        /// `Banner.arc`, default 12 (JBUI `Banner.arc`), compact 8 in the
        /// Islands themes.
        arc: i32,
        /// `Banner.infoBackground`, default `JBColor(0xF5F8FE, 0x25324D)`.
        info_background: IjColor,
        /// `Banner.infoBorderColor`, default `JBColor(0xC2D6FC, 0x35538F)`.
        info_border_color: IjColor,
        /// `Banner.successBackground`, default `JBColor(0xF2FCF3,
        /// 0x253627)`.
        success_background: IjColor,
        /// `Banner.successBorderColor`, default `JBColor(0xC5E5CC,
        /// 0x375239)`.
        success_border_color: IjColor,
        /// `Banner.warningBackground`, default `JBColor(0xFFFAEB,
        /// 0x3D3223)`.
        warning_background: IjColor,
        /// `Banner.warningBorderColor`, default `JBColor(0xFED277,
        /// 0x5E4D33)`.
        warning_border_color: IjColor,
        /// `Banner.errorBackground`, default `JBColor(0xFFF7F7, 0x402929)`.
        error_background: IjColor,
        /// `Banner.errorBorderColor`, default `JBColor(0xFAD4D8, 0x5E3838)`.
        error_border_color: IjColor,
    }
}

token_group! {
    /// The editor area as the theme (not the color scheme) sees it.
    EditorTokens {
        /// `Editor.background`: the empty editor area with no file open.
        background: IjColor,
        /// `Editor.foreground`, default the label foreground: the hint text
        /// on the empty editor area.
        foreground: IjColor,
        /// `Editor.SearchField.background`, default the text field
        /// background: the find bar.
        search_field_background: IjColor,
        /// `Editor.Toolbar.borderColor`, default `JBColor.border()`.
        toolbar_border_color: IjColor,
        /// The empty editor hints ("Search Everywhere Shift Shift"):
        /// `JBUI.Fonts.label(16f)` in `EditorEmptyTextPainter.createTextPainter`.
        empty_text_font_size: i32,
        /// The hints' line spacing, `withLineSpacing(1.8f)`.
        empty_text_line_spacing: f32,
        /// Where the hints start, as a share of the editor area height:
        /// `EditorEmptyTextPainter.heightRatio()`, 0.375.
        empty_text_height_ratio: f32,
        /// The hint text, `Label.infoForeground`, default
        /// `JBColor(Gray._80, Gray._160)` (`EditorEmptyTextPainter`).
        empty_text_foreground: IjColor,
        /// The shortcuts in the hints, `Shortcut.foreground`, default
        /// `JBColor(0x0, 0xDFE1E5)` (`EditorEmptyTextPainter`).
        empty_text_shortcut_foreground: IjColor,
        /// Where a dragged tab would land: `DragAndDrop.areaBackground`,
        /// default `JBColor(0x3D7DCC, 0x404A57)` (`JBUI.CurrentTheme.DragAndDrop.Area`).
        drop_area_background: IjColor,
        /// The line before a tab a dragged tab would be inserted at:
        /// `DragAndDrop.borderColor`, default `JBColor(0x2675BF, 0x2F65CA)`.
        drop_border_color: IjColor,
    }
}

token_group! {
    /// The project color: the frame gradient of the Islands themes
    /// (`IslandsGradientPainter.doGradientPaint`) and the project avatar of
    /// the project widget (`ProjectIconPalette`, `AvatarUtils`).
    ///
    /// IntelliJ gives each project one of nine palette entries; the arrays
    /// are indexed by that entry.
    ProjectColorTokens {
        /// `RecentProject.MainToolbarGradient.width`, default 700: how far
        /// right of the project widget the gradient fades out.
        gradient_width: i32,
        /// `RecentProject.MainToolbarGradient.height`, default 200: how far
        /// down the gradient fades into the frame color.
        gradient_height: i32,
        /// `ProjectWidgetGradientLocationService.DEFAULT_GRADIENT_OFFSET`,
        /// 150: the gradient center when there is no project widget.
        gradient_default_offset: i32,
        /// How much of the project color the gradient center takes:
        /// `GradientCache.getBlendedColor` blends 0.85 of it into the frame
        /// color.
        gradient_blend: f32,
        /// `RecentProject.Color{1..9}.MainToolbarGradientStart`
        /// (`RecentProjectColorPalette`).
        gradient_starts: [IjColor; 9],
        /// `RecentProject.Color{1..9}.Avatar.Start`.
        avatar_starts: [IjColor; 9],
        /// `RecentProject.Color{1..9}.Avatar.End`.
        avatar_ends: [IjColor; 9],
        /// The avatar's arc as a share of its size: `arcRatio = 0.4` in
        /// `RecentProjectIconHelper`.
        avatar_arc_ratio: f32,
        /// The initials' size as a share of the avatar size: `13 * size / 20`
        /// in `AvatarUtils.getFont`.
        avatar_font_ratio: f32,
        /// The initials' color, `Color.WHITE` in
        /// `AvatarUtils.generateColoredAvatar`.
        avatar_foreground: IjColor,
    }
}

token_group! {
    /// The code editor (`EditorImpl`): editor defaults, the gutter, and the
    /// inspection widget in the editor's top-right corner. Colors of the
    /// text itself come from the editor color scheme, not from here.
    CodeEditorTokens {
        /// `FontPreferences.DEFAULT_FONT_SIZE` for JetBrains Mono, 13.
        font_size: i32,
        /// `FontPreferences.DEFAULT_LINE_SPACING`, 1.2. The line height is
        /// `ceil(fontMetricsHeight * lineSpacing)` (`EditorView.getLineHeight`).
        line_spacing: f32,
        /// `CodeStyleSettings.RIGHT_MARGIN` (`CommonCodeStyleSettings`), 120
        /// columns: where the right margin line is drawn.
        right_margin_columns: i32,
        /// `CommonCodeStyleSettings.IndentOptions.TAB_SIZE` and
        /// `INDENT_SIZE`, 4.
        tab_size: i32,
        /// The advanced setting `editor.gutter.linenumber.font.size.delta`,
        /// default -1 (`EditorUIUtil.getLineNumberFont`): line numbers are one
        /// point smaller than the editor font.
        line_number_font_size_delta: i32,
        /// `Editor.Gutter.gapAfterLineNumbersWidth`, default 4
        /// (JBUI `CurrentTheme.Editor.Gutter`).
        gutter_gap_after_line_numbers: i32,
        /// `Editor.Gutter.gapAfterIconsWidth`, default 4.
        gutter_gap_after_icons: i32,
        /// `EditorGutterComponentImpl.GAP_BETWEEN_AREAS`, 5: the margin before
        /// the line numbers at the outer edge of the gutter.
        gutter_gap_between_areas: i32,
        /// `Editor.Gutter.emptyAnnotationAreaWidth`, default 4: the New UI's
        /// gutter starts with it while nothing is annotated
        /// (`EditorGutterLayout.createNewUILayout`).
        gutter_empty_annotation_area_width: i32,
        /// `Editor.Gutter.gapAfterVcsMarkersWidth`, default 4: the gap before
        /// the line numbers.
        gutter_gap_after_vcs_markers: i32,
        /// The narrowest line number area: the breakpoint icon it holds a
        /// place for, 14 (`EditorGutterComponentImpl.getInitialLineNumberWidth`,
        /// `expui/breakpoints/breakpoint.svg`).
        gutter_line_number_min_width: i32,
        /// The gap that ends the gutter after the extra free painters area:
        /// 1 (`areaGap(1)` in `createNewUILayout`).
        gutter_end_gap: i32,
        /// The width of a VCS change bar, in the New UI's last gutter area
        /// before the text: the `gutter.vcs.changes.width` registry value, 4
        /// (`LineStatusMarkerDrawUtil.getGutterArea`).
        gutter_change_marker_width: i32,
        /// The Go to Line:Column dialog's field width
        /// (`GotoLineNumberDialog`: 200).
        goto_line_field_width: i32,
        /// Between that dialog's label and field (its insets' 8 right).
        goto_line_label_gap: i32,
        /// How far before its column an indent guide is drawn: 2, half of the
        /// 4px tab gap (`EditorPainter.getIndentGuideShift`,
        /// `-Session.getTabGap(scale) / 2`).
        indent_guide_shift: i32,
        /// How far before the text the New UI's gutter separator is drawn: 3
        /// (`EditorGutterComponentImpl.getWhitespaceSeparatorOffset`,
        /// `getWidth() - JBUI.scale(3)`).
        gutter_separator_inset: i32,
        /// The fill of the breakpoint glyph, `expui/breakpoints/breakpoint.svg`
        /// (light `#E55765`) and `breakpoint_dark.svg` (dark `#DB5C5C`). The
        /// editor draws the SVG itself in full color; this is for one-color
        /// renderings of a breakpoint.
        breakpoint_color: IjColor,
        /// The fold markers, `expui/gutter/fold.svg` and `unfold.svg`: 9px
        /// glyphs (`EditorGutterComponentImpl.getFoldingAnchorWidth`).
        fold_icon_size: i32,
        /// The fold markers' stroke: light `#A8ADBD`, dark `#6F737A`
        /// (`fold.svg`, `fold_dark.svg`); painted as a one-color mask.
        fold_icon_color: IjColor,
        /// The inspection widget's labels: the label font minus 2 on Linux and
        /// macOS (`TrafficLightButton.createStyledLabel` in
        /// `EditorMarkupModelImpl`).
        inspection_widget_font_size_delta: i32,
        /// The gap between a status icon and its count, `setIconTextGap(scale(1))`.
        inspection_widget_icon_text_gap: i32,
        /// The gap between status groups, `INTER_GROUP_OFFSET`, 6.
        inspection_widget_group_gap: i32,
        /// The padding at both ends of the status row, `LEFT_RIGHT_INDENT`, 5.
        inspection_widget_side_indent: i32,
        /// The status toolbar's border, `JBUI.Borders.empty(2)`, plus the
        /// button's own `JBUI.insets(2)`: 4 from the editor corner.
        inspection_widget_inset: i32,
        /// The counts' color: the scheme key `ActionButton.iconTextForeground`,
        /// default `UIUtil.getContextHelpForeground()` (`Label.infoForeground`,
        /// default `JBColor(Gray.x78, Gray.x8C)`).
        inspection_widget_foreground: IjColor,
        /// The line caret's width: the registry key `editor.caret.width`,
        /// default 2 (`platform/util/resources/misc/registry.properties`),
        /// read by `EditorUtil.getDefaultCaretWidth` into
        /// `EditorSettingsState.myLineCursorWidth` and painted by
        /// `EditorCaretPainter.paintCaret`.
        caret_width: i32,
        /// How long the caret stays shown, then hidden, in milliseconds:
        /// `EditorSettingsExternalizable.BLINKING_RANGE`, default 500.
        caret_blink_period_ms: i32,
        /// How long the pointer rests on a symbol before its documentation
        /// pops up, in milliseconds: `EditorSettingsExternalizable.TOOLTIPS_DELAY_RANGE`,
        /// default 500.
        tooltip_delay_ms: i32,
        /// How long after a caret move the editor looks for intentions, in
        /// milliseconds: `DaemonCodeAnalyzerSettings.AUTOREPARSE_DELAY_DEFAULT`,
        /// 300.
        daemon_delay_ms: i32,
        /// The invisible border around the intention light bulb,
        /// `IntentionHintComponent.LightBulbPanel.NORMAL_BORDER_SIZE`, 6. The
        /// bulb sits this far into the text area and shows on the caret line
        /// when the line's indent fits the border, the 16px icon and the border
        /// again.
        intention_bulb_border: i32,
    }
}

token_group! {
    /// The code completion popup (`LookupImpl`, `LookupUi`,
    /// `LookupCellRenderer` in `platform/lang-impl/src/com/intellij/codeInsight/lookup/impl/`).
    /// The items use the editor font.
    CompletionPopupTokens {
        /// The scheme key `LOOKUP_COLOR`, then `CompletionPopup.background`,
        /// default `JBColor(new Color(235, 244, 254), JBColor.background())`
        /// (`LookupCellRenderer.BACKGROUND_COLOR`).
        background: IjColor,
        /// `CompletionPopup.foreground`, default the list foreground.
        foreground: IjColor,
        /// The matched part of an item, `CompletionPopup.matchForeground`,
        /// default the link color (`LookupCellRenderer.MATCHED_FOREGROUND_COLOR`).
        match_foreground: IjColor,
        /// The tail and type text, `UIUtil.getContextHelpForeground()`
        /// (`Label.infoForeground`; `LookupCellRenderer.getGrayedForeground`).
        grayed_foreground: IjColor,
        /// `CompletionPopup.selectionBackground`, default
        /// `JBColor(0xc5dffc, 0x113a5c)`.
        selection_background: IjColor,
        /// `CompletionPopup.selectionInactiveBackground`, default
        /// `JBColor(0xE0E0E0, 0x515457)`: the selection before the popup
        /// takes the keyboard.
        selection_inactive_background: IjColor,
        /// `CompletionPopup.Body.insets`, default 4 on every side
        /// (`LookupCellRenderer.bodyInsets`): around the rows, and the inset
        /// of the selection shape from the popup edges.
        body_insets: IjInsets,
        /// `CompletionPopup.selectionInnerInsets`, default 2 on every side
        /// (`JBUI.CurrentTheme.CompletionPopup.selectionInnerInsets`).
        selection_inner_insets: IjInsets,
        /// The space before an item's icon, `JBUI.insetsLeft(6)`
        /// (`LookupCellRenderer.getIconInsets`).
        icon_inset: i32,
        /// The gap between an item's icon and its text, `setIconTextGap(scale(4))`.
        icon_text_gap: i32,
        /// The right padding of the tail and type text,
        /// `JBUI.Borders.emptyRight(10)`.
        text_right_padding: i32,
        /// `UISettingsState.maxLookupListHeight`, default 11 rows.
        max_visible_rows: i32,
    }
}

token_group! {
    /// The documentation popup: Quick Documentation and the hover popup
    /// (`DocumentationHtmlUtil` in `platform/lang-impl/src/com/intellij/codeInsight/documentation/`).
    DocumentationTokens {
        /// The scheme key `DOCUMENTATION_COLOR`, default the popup
        /// background (`DocumentationComponent.getColor`).
        background: IjColor,
        /// `DocumentationHtmlUtil.contentOuterPadding`, 14: the horizontal
        /// padding of the content.
        outer_padding: i32,
        /// `DocumentationHtmlUtil.contentInnerPadding`, 2.
        inner_padding: i32,
        /// `JBHtmlPaneStyleConfiguration.defaultSpaceBeforeParagraph` and
        /// `defaultSpaceAfterParagraph`, 4.
        paragraph_space: i32,
        /// `DocumentationHtmlUtil.docPopupPreferredMinWidth`, 300.
        min_width: i32,
        /// `DocumentationHtmlUtil.docPopupPreferredMaxWidth`, 500.
        max_width: i32,
        /// `DocumentationHtmlUtil.docPopupMaxHeight`, 500.
        max_height: i32,
        /// The definition separator and section titles: the tooltip's grayed
        /// foreground (`JBUI.CurrentTheme.Tooltip.grayedForeground`), default
        /// `Label.infoForeground`.
        grayed_foreground: IjColor,
    }
}

token_group! {
    /// The Welcome screen (`TabbedWelcomeScreen`, `WelcomeScreenUIManager`,
    /// `ProjectsTabFactory`, `RecentProjectFilteringTree`,
    /// `EmptyStateProjectsPanel`; all under
    /// `platform/platform-impl/src/com/intellij/openapi/wm/impl/welcomeScreen/`).
    WelcomeTokens {
        /// `WelcomeScreen.SidePanel.background`, default
        /// `JBColor(0xF2F2F2, 0x3C3F41)` (`getMainTabListBackground`).
        side_panel_background: IjColor,
        /// `WelcomeScreen.Details.background`, default `JBColor(white,
        /// 0x313335)` (`getMainAssociatedComponentBackground`).
        details_background: IjColor,
        /// `WelcomeScreen.separatorColor`, default `JBColor(Gray.xEC,
        /// new Color(72, 75, 78))` (`getSeparatorColor`).
        separator_color: IjColor,
        /// `WelcomeScreen.Projects.actions.background`, default
        /// `JBColor(0xDCEDFE, 0x3C5C86)`: the large empty-state buttons.
        actions_background: IjColor,
        /// `WelcomeScreen.Projects.actions.selectionBorderColor`, default
        /// 0x3574F0: their focus outline.
        actions_selection_border_color: IjColor,
        /// `List.Button.hoverBackground` (`CurrentTheme.List.buttonHoverBackground`),
        /// the hovered recent project; default the action button hover.
        project_hover_background: IjColor,
        /// `updateLeftSidebarHolderSize`: the side panel is 224 wide.
        side_panel_width: i32,
        /// `createSmallLogo`: the logo is scaled to 28.
        logo_size: i32,
        /// The logo's border, `empty(29, 0, 27, 0)` plus `emptyLeft(16)`.
        logo_insets: IjInsets,
        /// The product name and version panel, `empty(28, 10, 25, 10)`.
        title_insets: IjInsets,
        /// The version label uses `UIUtil.FontSize.SMALL`: two points under
        /// the label font.
        version_font_size_offset: i32,
        /// The navigation tree's `emptyLeft(16)` border.
        nav_left_inset: i32,
        /// A navigation item's `empty(8, 0)` border, above and below.
        nav_item_vertical_inset: i32,
        /// The Projects tab's `empty(13, 12)` border.
        content_insets: IjInsets,
        /// The search row's `insetsBottom(12)` above its separator.
        search_bottom_gap: i32,
        /// The project list's `emptyTop(10)`.
        list_top_gap: i32,
        /// `Button.margin`, default `insets(2, 14, 2, 14)`
        /// (`DarculaButtonUI`): the text inset of the top-right buttons.
        button_insets: IjInsets,
        /// Between the top-right buttons: each `DarculaButtonUI` button keeps
        /// a transparent focus margin, so neighbours sit 8 apart.
        toolbar_button_gap: i32,
        /// `RENDERER_BORDER_SIZE`, 4: the recent project row's border.
        project_row_inset: i32,
        /// The `ide.project.icon.size` registry default, 20.
        project_icon_size: i32,
        /// The icon cell's New UI gaps, `UnscaledGaps(6, 6, 0, 8)`.
        project_icon_insets: IjInsets,
        /// The name cell's `UnscaledGaps(4, 4, 4, 4)`.
        project_text_inset: i32,
        /// The name panel's `VerticalLayout(4)`: between name and path.
        project_text_gap: i32,
        /// `SelectablePanel.selectionArc = JBUI.scale(6)` of a hovered row.
        project_row_arc: i32,
        /// The empty state's title gaps, `UnscaledGaps(top = 105, bottom = 21)`.
        empty_title_insets: IjInsets,
        /// The title is the label font plus 13, bold.
        empty_title_font_size_offset: i32,
        /// `UnscaledGapsY(bottom = 7)` under each comment line.
        empty_comment_gap: i32,
        /// `UnscaledGaps(27)` around the large action buttons.
        empty_actions_gap: i32,
        /// `LargeIconWithTextPanel`: a 60x60 button.
        large_button_size: i32,
        /// Its icon wrapper's `empty(0, 30)` border.
        large_button_side_inset: i32,
        /// Its `VerticalFlowLayout` gap of 12 between button and label.
        large_button_label_gap: i32,
        /// The Customize tab's `empty(23, 30, 20, 20)` border
        /// (`CustomizeTabFactory`).
        customize_insets: IjInsets,
        /// Its section headers: the label font plus 3, bold.
        customize_header_font_size_offset: i32,
        /// Kotlin UI DSL `verticalComponentGap`, 6 (`SpacingConfiguration`).
        dsl_row_gap: i32,
        /// Kotlin UI DSL `verticalMediumGap`, 20: between groups.
        dsl_group_gap: i32,
        /// Kotlin UI DSL `horizontalSmallGap`, 6: after a row label.
        dsl_label_gap: i32,
        /// The welcome frame's default size: `FlatWelcomeFrame.MAX_DEFAULT_WIDTH`
        /// (800) by `DEFAULT_HEIGHT` (650 for the tabbed welcome screen).
        frame_size: IjSize,
        /// The Home frame (`platform/non-modal-welcome-screen`, 2026.3): the
        /// "Projects and Files" tool window's share of the frame: the island
        /// is 417 wide at 1280 (416 of the 1186 between the stripes, plus
        /// the island's own inset).
        home_projects_weight: f32,
        /// The left panel's buttons (`WelcomeScreenLeftPanelActions`): 34
        /// high.
        home_button_height: i32,
        /// Between two buttons: 8.
        home_button_gap: i32,
        /// Around the buttons: 8 under the header line, 20 left, 21 right,
        /// 9 under the last one.
        home_buttons_insets: IjInsets,
        /// A button's arc: 12.
        home_button_arc: i32,
        /// A button's left and right text inset: 12.
        home_button_padding: i32,
        /// Between a button's icon and its text: 14.
        home_button_icon_gap: i32,
        /// A button's fill: the island background lifted a step, measured
        /// (0xF4F4F4, 0x292A2C) in Islands.
        home_button_background: IjColor,
        /// The hovered button's fill: `ActionButton.hoverBackground`.
        home_button_hover_background: IjColor,
        /// The separator above the project search: `UnscaledGapsY(top = 17)`.
        home_separator_top_gap: i32,
        /// The lines between the panel's parts: `WelcomeScreen.separatorColor`
        /// drawn in the tool window, the separator color.
        home_separator_color: IjColor,
        /// The project search row with its lines above and below:
        /// `UnscaledGaps(4, 20, 4, 20)` around a 34px borderless search
        /// field, plus the two 1px lines: 44.
        home_search_height: i32,
        /// The search row's left inset to the magnifier: 25.
        home_search_inset: i32,
        /// Between the magnifier and the text: 9.
        home_search_icon_gap: i32,
        /// Above the first recent project: 16.
        home_list_top_gap: i32,
        /// A recent project's left inset to its avatar: 22.
        home_project_inset: i32,
        /// The recent project avatar: 20.
        home_avatar_size: i32,
        /// Between the avatar and the text: 12.
        home_avatar_gap: i32,
        /// A recent project's line (name, path, branch): 20.
        home_project_line_height: i32,
        /// Between two recent projects: 8.
        home_project_gap: i32,
        /// The branch icon's gap to the branch name: 6.
        home_branch_gap: i32,
        /// A quick action in the right island ("New Markdown File"): 48 high.
        home_action_height: i32,
        /// Between two quick actions: 17.
        home_action_gap: i32,
        /// A quick action's left inset to its icon: 14, and its right
        /// inset: 18.
        home_action_padding: IjInsets,
        /// Between a quick action's icon and text: 12.
        home_action_icon_gap: i32,
        /// A quick action's arc: 12.
        home_action_arc: i32,
        /// The bottom row (Plugins, Theme, Keymap): its centre is 35 above
        /// the island's bottom.
        home_footer_bottom_inset: i32,
        /// Between the bottom row's items: 36.
        home_footer_gap: i32,
        /// Between a bottom row item's icon and text: 6.
        home_footer_icon_gap: i32,
        /// The room the bottom row keeps under the quick actions, which
        /// center above it: 56.
        home_actions_bottom_inset: i32,
    }
}

token_group! {
    /// VCS file-status colors (`FileStatus`) that trees and lists paint
    /// file names in. They are editor color scheme keys upstream.
    FileStatusTokens {
        /// `FILESTATUS_ADDED`.
        added: IjColor,
        /// `FILESTATUS_MODIFIED`.
        modified: IjColor,
        /// `FILESTATUS_IDEA_FILESTATUS_IGNORED`: ignored files, and excluded
        /// folders in the Project view.
        ignored: IjColor,
        /// `FILESTATUS_UNKNOWN`: unversioned files.
        unknown: IjColor,
        /// The `EFFECT_COLOR` of the `FILESTATUS_ERRORS` attributes: the wavy
        /// underline of files with problems.
        errors_effect_color: IjColor,
        /// The thickness of that wavy underline.
        wave_thickness: i32,
    }
}

token_group! {
    /// The terminal and the console: IntelliJ's reworked terminal
    /// (`plugins/terminal`) and `ConsoleViewImpl`. Colors come from the
    /// editor color scheme, as `JBTerminalSchemeColorPalette` and
    /// `ConsoleViewContentType` read them.
    TerminalTokens {
        /// The space around the grid. Top and bottom are
        /// `TerminalUi.blockTopInset` / `blockBottomInset` (the insets
        /// `TerminalEditorFactory.addTopAndBottomInsets` adds); right is
        /// `TerminalUi.blockRightInset`. Left is the output editor's gutter
        /// before the text: 13, measured on IDEA 2026.3.1 (the first column
        /// starts 13px into the tool window).
        insets: IjInsets,
        /// `DEFAULT_TERMINAL_LINE_SPACING` in
        /// `plugins/terminal/src/org/jetbrains/plugins/terminal/TerminalFontSettingsService.kt`.
        line_spacing: f32,
        /// The terminal font size: the editor's, as
        /// `TerminalFontSettingsService` defaults to it.
        font_size: i32,
        /// The width of a bar cursor and the height of an underline cursor
        /// (`TerminalCursorPainter`'s 2px line).
        cursor_thickness: i32,
        /// The width of the scrollback thumb (`ScrollBar.thumb` in the New
        /// UI is 7px wide inside a 14px track).
        scrollbar_thumb_width: i32,
        /// Columns of a console with soft wraps off.
        console_unwrapped_columns: i32,
        /// `CONSOLE_BACKGROUND_KEY`.
        background: IjColor,
        /// The foreground of `CONSOLE_NORMAL_OUTPUT`.
        foreground: IjColor,
        /// The foreground of `CONSOLE_ERROR_OUTPUT`: stderr.
        error_output: IjColor,
        /// The foreground of `CONSOLE_SYSTEM_OUTPUT`: "Process finished".
        system_output: IjColor,
        /// The foreground of `CONSOLE_USER_INPUT`.
        user_input: IjColor,
        /// `SELECTION_BACKGROUND`.
        selection_background: IjColor,
        /// `SELECTION_FOREGROUND`, when the scheme sets one.
        selection_foreground: Option<IjColor>,
        /// `CARET_COLOR`.
        cursor: IjColor,
        /// The scrollback thumb.
        scrollbar_thumb: IjColor,
        /// ANSI colors 0-15: `CONSOLE_BLACK_OUTPUT` … `CONSOLE_GRAY_OUTPUT`,
        /// then `CONSOLE_DARKGRAY_OUTPUT`, the `_BRIGHT_` ones and
        /// `CONSOLE_WHITE_OUTPUT`.
        ansi: [IjColor; 16],
        /// The Terminal tool window's ANSI colors 0-15: the reworked
        /// terminal reads `BLOCK_TERMINAL_BLACK` … `BLOCK_TERMINAL_WHITE_BRIGHT`
        /// (`BlockTerminalColors.KEYS`, `BlockTerminalColorPalette`); a
        /// scheme without one falls back to [`Self::ansi`].
        block_ansi: [IjColor; 16],
    }
}

mod vcs;
pub use vcs::{VcsLogTokens, VcsTokens};

mod run;
pub use run::RunTokens;
mod debugger;
pub use debugger::DebuggerTokens;
mod code_insight;
pub use code_insight::CodeInsightTokens;
mod find;
pub use find::FindTokens;
mod plugins;
pub use plugins::PluginsTokens;
mod menu;
pub use menu::MenuTokens;
mod switcher;
pub use switcher::SwitcherTokens;
mod keymap;
pub use keymap::KeymapTokens;

/// Every token group of one theme at one density.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IjTokens {
    density: IjDensity,
    dark: bool,
    main_window: MainWindowTokens,
    main_toolbar: MainToolbarTokens,
    stripe_toolbar: StripeToolbarTokens,
    tool_window: ToolWindowTokens,
    editor_tabs: EditorTabsTokens,
    island: IslandTokens,
    status_bar: StatusBarTokens,
    list: RowTokens,
    tree: RowTokens,
    popup: PopupTokens,
    menu: MenuTokens,
    button: ButtonTokens,
    component: ComponentTokens,
    text: TextTokens,
    action_button: ActionButtonTokens,
    tooltip: TooltipTokens,
    separator: SeparatorTokens,
    scrollbar: ScrollbarTokens,
    notification: NotificationTokens,
    file_color: FileColorTokens,
    banner: BannerTokens,
    editor: EditorTokens,
    project_color: ProjectColorTokens,
    welcome: WelcomeTokens,
    code_editor: CodeEditorTokens,
    completion_popup: CompletionPopupTokens,
    documentation: DocumentationTokens,
    file_status: FileStatusTokens,
    search_everywhere: SearchEverywhereTokens,
    settings: SettingsTokens,
    terminal: TerminalTokens,
    vcs: VcsTokens,
    vcs_log: VcsLogTokens,
    run: RunTokens,
    debugger: DebuggerTokens,
    code_insight: CodeInsightTokens,
    find: FindTokens,
    plugins: PluginsTokens,
    switcher: SwitcherTokens,
    keymap: KeymapTokens,
}

macro_rules! group_readers {
    ($( $(#[$meta:meta])* $field:ident : $ty:ty ),* $(,)?) => {
        $(
            $(#[$meta])*
            pub fn $field(&self) -> &$ty {
                &self.$field
            }
        )*
    };
}

impl IjTokens {
    /// Reduce the space between tree levels while keeping the chevron width.
    pub(crate) fn shrink_tree_indents(&mut self) {
        self.tree.right_child_indent /= 2;
    }

    /// Resolves every token group of `theme` at `density`.
    ///
    /// `scheme` is the theme's editor color scheme; the scrollbar colors are
    /// scheme keys upstream. Without it they come from the theme alone.
    pub fn resolve(
        theme: &ResolvedTheme,
        scheme: Option<&EditorColorScheme>,
        density: IjDensity,
    ) -> Self {
        let source = Source {
            theme,
            scheme,
            density,
        };
        let tool_window = source.tool_window();
        let main_window = source.main_window();
        let main_toolbar = source.main_toolbar();
        let popup = source.popup();
        let list = source.list();
        let menu = source.menu(&popup, &list);
        Self {
            density,
            dark: theme.is_dark(),
            main_window,
            main_toolbar,
            stripe_toolbar: source.stripe_toolbar(&tool_window),
            tool_window,
            editor_tabs: source.editor_tabs(&main_toolbar),
            island: source.island(&main_window),
            status_bar: source.status_bar(),
            list,
            tree: source.tree(),
            popup,
            menu,
            button: source.button(),
            component: source.component(),
            text: source.text(),
            action_button: source.action_button(),
            tooltip: source.tooltip(),
            separator: source.separator_tokens(),
            scrollbar: source.scrollbar_tokens(),
            notification: source.notification(),
            file_color: source.file_color(),
            banner: source.banner(),
            editor: source.editor(),
            project_color: source.project_color(),
            welcome: source.welcome(),
            code_editor: source.code_editor(),
            completion_popup: source.completion_popup(),
            documentation: source.documentation(),
            file_status: source.file_status(),
            search_everywhere: source.search_everywhere(),
            settings: source.settings(),
            terminal: source.terminal(),
            vcs: source.vcs(),
            vcs_log: source.vcs_log(),
            run: source.run(),
            debugger: source.debugger(),
            code_insight: source.code_insight(),
            find: source.find(),
            plugins: source.plugins(),
            switcher: source.switcher(),
            keymap: source.keymap(),
        }
    }

    /// The density these tokens were resolved for.
    pub fn density(&self) -> IjDensity {
        self.density
    }

    /// Whether the theme is dark.
    pub fn is_dark(&self) -> bool {
        self.dark
    }

    group_readers! {
        /// The frame behind every island.
        main_window: MainWindowTokens,
        /// The window header.
        main_toolbar: MainToolbarTokens,
        /// The tool window stripes.
        stripe_toolbar: StripeToolbarTokens,
        /// Tool windows and their headers.
        tool_window: ToolWindowTokens,
        /// The editor tab strip.
        editor_tabs: EditorTabsTokens,
        /// Island geometry.
        island: IslandTokens,
        /// The status bar.
        status_bar: StatusBarTokens,
        /// List rows.
        list: RowTokens,
        /// Tree rows.
        tree: RowTokens,
        /// Popups.
        popup: PopupTokens,
        /// The main menu bar and popup menus.
        menu: MenuTokens,
        /// Push buttons.
        button: ButtonTokens,
        /// Shared control geometry and focus colors.
        component: ComponentTokens,
        /// Label and link text colors.
        text: TextTokens,
        /// Toolbar icon buttons.
        action_button: ActionButtonTokens,
        /// Tooltips.
        tooltip: TooltipTokens,
        /// Separators and borders.
        separator: SeparatorTokens,
        /// Scrollbars.
        scrollbar: ScrollbarTokens,
        /// Notifications.
        notification: NotificationTokens,
        /// The File Colors palette.
        file_color: FileColorTokens,
        /// Inline banners.
        banner: BannerTokens,
        /// The editor area.
        editor: EditorTokens,
        /// The project color: frame gradient and project avatar.
        project_color: ProjectColorTokens,
        /// The Welcome screen.
        welcome: WelcomeTokens,
        /// The code editor: gutter, inspection widget, editor defaults.
        code_editor: CodeEditorTokens,
        /// The code completion popup.
        completion_popup: CompletionPopupTokens,
        /// The documentation popup.
        documentation: DocumentationTokens,
        /// VCS file-status colors of tree and list text.
        file_status: FileStatusTokens,
        /// The Search Everywhere popup.
        search_everywhere: SearchEverywhereTokens,
        /// The Settings dialog.
        settings: SettingsTokens,
        /// The terminal and the console.
        terminal: TerminalTokens,
        /// The Commit tool window, the branch popup and the diff viewer.
        vcs: VcsTokens,
        /// The Git log.
        vcs_log: VcsLogTokens,
        /// The Run tool window, test results and run configurations.
        run: RunTokens,
        /// The Debug tool window and the debugger dialogs.
        debugger: DebuggerTokens,
        /// Editor hints, Parameter Info, Quick Definition and the Hierarchy
        /// tool window.
        code_insight: CodeInsightTokens,
        /// Find Usages, Show Usages, Find in Files and the Go to chooser.
        find: FindTokens,
        /// Settings › Plugins: the marketplace and installed plugins.
        plugins: PluginsTokens,
        /// Recent Files (`Switcher`).
        switcher: SwitcherTokens,
        /// Settings › Keymap and the Keyboard Shortcut dialog.
        keymap: KeymapTokens,
    }
}

impl Source<'_> {
    fn main_window(&self) -> MainWindowTokens {
        // "top,left,bottom,right,#color": a line border in `UITheme` syntax.
        let frame_border = match self.theme.value("Window.undecorated.border", self.density) {
            Some(crate::value::IjValue::Border(border)) => {
                border.color.map(|color| (border.insets.left, color))
            }
            _ => None,
        };
        MainWindowTokens {
            background: self.color(&["MainWindow.background"], self.panel_background()),
            frame_border_width: frame_border.map_or(0, |(width, _)| width),
            frame_border_color: frame_border.map_or(IjColor::TRANSPARENT, |(_, color)| color),
        }
    }

    fn main_toolbar(&self) -> MainToolbarTokens {
        let background = self.color(
            &["MainToolbar.background", "TitlePane.background"],
            self.panel_background(),
        );
        let hover = self.action_hover_background();
        let pressed = self.action_pressed_background();
        MainToolbarTokens {
            height: self.density.pick(40, 32),
            background,
            inactive_background: self.color(&["MainToolbar.inactiveBackground"], background),
            foreground: self.color(&["MainToolbar.foreground"], self.label_foreground()),
            border_color: self.color(&["MainToolbar.borderColor"], self.border()),
            separator_color: self.color(
                &["MainToolbar.separatorColor", "ToolBar.separatorColor"],
                self.separator(),
            ),
            button_size: self.size("MainToolbar.Button.size", IjSize::new(30, 30)),
            button_icon_size: self.int("MainToolbar.Button.iconSize", 20),
            button_arc: self.int("MainToolbar.Button.arc", 12),
            button_insets: self.insets("MainToolbar.Icon.insets", IjInsets::uniform(0)),
            product_icon_inset: 12,
            product_icon_size: 16,
            product_icon_gap: 16,
            placeholder_inset: 4,
            layout_gap: 10,
            dropdown_chevron_gap: 2,
            run_button_gap: self.int("RunWidget.toolbarBorderDirectionalGap", 2),
            run_toolbar_right_inset: 16,
            run_running_background: self.color(
                &["RunWidget.runningBackground"],
                IjColor::from_rgb_u32(0x599E5E),
            ),
            run_stop_background: self.color(
                &["RunWidget.stopBackground"],
                IjColor::from_rgb_u32(0xC94F4F),
            ),
            run_running_icon_color: self.color(
                &["RunWidget.runningIconColor"],
                IjColor::from_rgb_u32(0xFFFFFF),
            ),
            run_live_badge: self.color(
                &["IconBadge.successBackground"],
                self.pick(0x55A76A, 0x5FAD65),
            ),
            run_selector_margins: IjInsets::new(0, 10, 0, 6),
            button_hover_background: self.color(&["MainToolbar.Icon.hoverBackground"], hover),
            button_pressed_background: self.color(&["MainToolbar.Icon.pressedBackground"], pressed),
            dropdown_insets: self.insets(
                "MainToolbar.Dropdown.borderInsets",
                IjInsets::new(5, 10, 5, 6),
            ),
            dropdown_arc: self.int("MainToolbar.Dropdown.arc", 12),
            dropdown_icon_text_gap: 6,
            dropdown_max_width: self.int("MainToolbar.Dropdown.maxWidth", 0),
            dropdown_hover_background: self.color(
                &[
                    "MainToolbar.Dropdown.transparentHoverBackground",
                    "MainToolbar.Dropdown.hoverBackground",
                ],
                hover,
            ),
            dropdown_pressed_background: self
                .color(&["MainToolbar.Dropdown.pressedBackground"], pressed),
            font_size_offset: self.int("MainToolbar.fontSizeOffset", 0),
            window_button_size: self.size("TitlePane.Button.preferredSize", IjSize::new(47, 28)),
            window_close_disc_size: 18,
            window_close_disc_background: self.pick(0xC9CCD6, 0xF0F1F2),
            window_close_disc_foreground: self.pick(0xFFFFFF, 0x393B40),
            window_button_foreground: self.pick(0x6C707E, 0xCED0D6),
            window_button_hover_background: self.color(
                &["TitlePane.Button.hoverBackground"],
                // `ColorUtil.withAlpha(color, .1)` is alpha `(int)(.1 * 255)`.
                if self.theme.is_dark() {
                    IjColor::from_rgba(255, 255, 255, 25)
                } else {
                    IjColor::from_rgba(0, 0, 0, 25)
                },
            ),
        }
    }

    fn tool_window(&self) -> ToolWindowTokens {
        // JBUI `DefaultTabs.hoverBackground`: black at 10% (light) or 35%
        // (dark).
        let tabs_hover = self.color(
            &["DefaultTabs.hoverBackground"],
            IjColor::from_rgba(0, 0, 0, if self.theme.is_dark() { 89 } else { 25 }),
        );
        ToolWindowTokens {
            background: self.color(&["ToolWindow.background"], self.panel_background()),
            border_color: self.color(&["ToolWindow.borderColor"], self.border()),
            header_height: self.int("ToolWindow.Header.height", 41),
            header_background: self.color(
                &[
                    "ToolWindow.Header.background",
                    "ToolWindow.header.active.background",
                ],
                IjColor::from_rgb_u32(0xE2E6EC),
            ),
            header_inactive_background: self.color(
                &[
                    "ToolWindow.Header.inactiveBackground",
                    "ToolWindow.header.background",
                ],
                IjColor::from_rgb_u32(0xECECEC),
            ),
            header_border_color: self.color(&["ToolWindow.Header.borderColor"], self.tabs_border()),
            header_label_insets: self.insets(
                "ToolWindow.Header.labelLeftRightInsets",
                IjInsets::new(0, 12, 0, 16),
            ),
            header_toolbar_insets: self.insets(
                "ToolWindow.Header.toolbarLeftRightInsets",
                IjInsets::new(0, 12, 0, 8),
            ),
            header_font_size_offset: self.int("ToolWindow.Header.fontSizeOffset", 0),
            header_tab_insets: self.insets(
                "ToolWindow.HeaderTab.leftRightInsets",
                IjInsets::new(0, 12, 0, 12),
            ),
            header_tab_underline_height: self.int("ToolWindow.HeaderTab.underlineHeight", 3),
            header_tab_underline_arc: self.int("ToolWindow.HeaderTab.underlineArc", 4),
            header_tab_underline_color: self.color(
                &["ToolWindow.HeaderTab.underlineColor"],
                self.tabs_underline(),
            ),
            header_tab_inactive_underline_color: self.color(
                &["ToolWindow.HeaderTab.inactiveUnderlineColor"],
                self.tabs_inactive_underline(),
            ),
            header_tab_hover_background: self
                .color(&["ToolWindow.HeaderTab.hoverBackground"], tabs_hover),
            vertical_toolbar_insets: self
                .insets("ToolBar.verticalToolbarInsets", IjInsets::new(5, 7, 5, 7)),
            horizontal_toolbar_insets: self
                .insets("ToolBar.horizontalToolbarInsets", IjInsets::new(5, 7, 5, 7)),
            toolbar_button_insets: self
                .insets("Toolbar.Button.buttonInsets", IjInsets::new(1, 2, 1, 2)),
            toolbar_separator_width: 7,
            toolbar_separator_center: 3,
            toolbar_separator_height: 24,
            toolbar_separator_gap: 2,
            header_tab_close_gap: 7,
        }
    }

    fn stripe_toolbar(&self, tool_window: &ToolWindowTokens) -> StripeToolbarTokens {
        StripeToolbarTokens {
            background: self.color(&["ToolWindow.Stripe.background"], tool_window.background),
            border_color: self.color(&["ToolWindow.Stripe.borderColor"], self.border()),
            border_width: 1,
            top_border_width: 1,
            separator_height: 11,
            separator_inset: 3,
            separator_color: self.color(
                &["ToolWindow.Stripe.separatorColor"],
                self.pick(0xC9CCD6, 0x43454A),
            ),
            button_size: self.size("StripeToolbar.Button.size", IjSize::new(40, 40)),
            button_icon_size: self.int("StripeToolbar.Button.iconSize", 20),
            left_icon_padding: self.insets(
                "StripeToolbar.Button.leftStripeIcon.padding",
                IjInsets::uniform(5),
            ),
            right_icon_padding: self.insets(
                "StripeToolbar.Button.rightStripeIcon.padding",
                IjInsets::uniform(5),
            ),
            button_arc: self.int("Button.ToolWindow.arc", self.density.pick(12, 8)),
            button_foreground: self.color(
                &["ToolWindow.Button.foreground"],
                self.pick(0x5A5D6B, 0x9DA0A8),
            ),
            button_hover_background: self.action_hover_background(),
            button_pressed_background: self.action_pressed_background(),
            button_selected_background: self.color(
                &["ToolWindow.Button.selectedBackground"],
                IjColor::from_rgb_u32(0x3573F0),
            ),
            button_selected_foreground: self.color(
                &["ToolWindow.Button.selectedForeground"],
                IjColor::from_rgb_u32(0xFFFFFF),
            ),
        }
    }

    fn editor_tabs(&self, main_toolbar: &MainToolbarTokens) -> EditorTabsTokens {
        // JBUI `EditorTabs.tabInsets`: `insets(-7, 8)` in the New UI.
        let tab_insets = self.insets("EditorTabs.tabInsets", IjInsets::new(-7, 8, -7, 8));
        // JBUI `DefaultTabs.background`.
        let tabs_background =
            self.color(&["DefaultTabs.background"], self.pick(0xECECEC, 0x3C3F41));
        let border_color = self.color(&["EditorTabs.borderColor"], self.tabs_border());
        let tint = self.pick(0xE5EEFF, 0x343E51);
        EditorTabsTokens {
            // `SingleHeightTabs.UNSCALED_PREF_HEIGHT` is 28.
            height: 28 - tab_insets.vertical(),
            tab_insets,
            background: self.color(&["EditorTabs.background"], tabs_background),
            border_color,
            under_tabs_border_color: self.color(&["EditorTabs.underTabsBorderColor"], border_color),
            selected_foreground: self.color(
                &[
                    "EditorTabs.underlinedTabForeground",
                    "DefaultTabs.underlinedTabForeground",
                ],
                self.label_foreground(),
            ),
            selected_background: self.color(&["EditorTabs.underlinedTabBackground"], tint),
            selected_border_color: self.color(
                &["EditorTabs.underlinedBorderColor"],
                IjColor::from_rgb_u32(0x7F99C3),
            ),
            selected_inactive_background: self.color(
                &["EditorTabs.inactiveUnderlinedTabBackground"],
                IjColor::TRANSPARENT,
            ),
            selected_inactive_border_color: self.color(
                &["EditorTabs.inactiveUnderlinedTabBorderColor"],
                IjColor::from_rgb_u32(0x7F99C3).with_alpha(0x80),
            ),
            hover_background: self.color(&["EditorTabs.hoverBackground"], tint.with_alpha(0x80)),
            unselected_alpha: self.float("EditorTabs.unselectedAlpha", 1.0),
            unselected_blend: self.float("EditorTabs.unselectedBlend", 1.0),
            font_size_offset: self.int("EditorTabs.fontSizeOffset", 0),
            icon_text_gap: 4,
            content_insets: self.insets(
                "EditorTabs.tabContentActionsRightInsets",
                IjInsets::new(0, 4, 0, 6),
            ),
            close_button_gap: 3,
            under_tabs_border_width: 1,
            shape_height: self.density.pick(28, 24),
            shape_horizontal_offset: self.density.pick(4, 2),
            shape_arc: main_toolbar.button_arc,
            first_tab_offset: 3,
            underline_height: self.int("EditorTabs.underlineHeight", 3),
            underline_arc: self.int("EditorTabs.underlineArc", 4),
            underline_color: self.color(&["EditorTabs.underlineColor"], self.tabs_underline()),
            inactive_underline_color: self.color(
                &["EditorTabs.inactiveUnderlineColor"],
                self.tabs_inactive_underline(),
            ),
        }
    }

    fn island(&self, main_window: &MainWindowTokens) -> IslandTokens {
        IslandTokens {
            enabled: self.int("Islands", 0) == 1,
            arc: self.int("Island.arc", 20),
            border_width: self.int("Island.borderWidth", 6),
            border_arc_length: self.int("Island.borderArcLength", 14),
            border_line_width: 1,
            border_color: self.color(&["Island.borderColor"], main_window.background),
            inactive_alpha: self.float("Island.inactiveAlpha", 0.5),
            empty_gap: self.int("Islands.emptyGap", 4),
            tool_window_insets: self.insets("Island.ToolWindow.insets", IjInsets::uniform(3)),
            editor_insets: self.insets("Island.Editor.insets", IjInsets::uniform(2)),
        }
    }

    fn status_bar(&self) -> StatusBarTokens {
        let label = self.label_foreground();
        let widget_foreground = self.color(&["StatusBar.Widget.foreground"], label);
        StatusBarTokens {
            background: self.color(&["StatusBar.background"], self.panel_background()),
            border_color: self.color(&["StatusBar.borderColor"], IjColor::from_rgb_u32(0x919191)),
            top_border_width: self.int("StatusBar.topBorderWidth", 1),
            horizontal_padding: 10,
            widget_insets: self.insets("StatusBar.Widget.widgetInsets", IjInsets::new(6, 8, 6, 8)),
            min_content_height: 20,
            text_height: 18,
            breadcrumbs_gap: 4,
            widget_foreground,
            widget_hover_foreground: self.color(&["StatusBar.Widget.hoverForeground"], label),
            widget_hover_background: self.color(
                &["StatusBar.Widget.hoverBackground"],
                self.action_hover_background(),
            ),
            widget_pressed_background: self.color(
                &["StatusBar.Widget.pressedBackground"],
                self.action_pressed_background(),
            ),
            widget_hover_insets: self
                .insets("StatusBar.Widget.hoverInsets", IjInsets::new(3, 4, 1, 4)),
            widget_hover_arc: 4,
            breadcrumbs_foreground: self
                .color(&["StatusBar.Breadcrumbs.foreground"], widget_foreground),
            breadcrumbs_hover_background: self.color(
                &["StatusBar.Breadcrumbs.hoverBackground"],
                self.action_hover_background(),
            ),
            breadcrumbs_insets: self.insets(
                "StatusBar.Breadcrumbs.navBarInsets",
                IjInsets::new(3, 0, 4, 4),
            ),
            font_size_offset: self.int("StatusBar.fontSizeOffset", 0),
        }
    }

    /// JBUI `List` / `Tree`: the same key shape under two prefixes, with the
    /// shared `DEFAULT_RENDERER_*` defaults.
    fn rows(&self, prefix: &str, selection_arc: i32) -> RowTokens {
        let key = |name: &str| format!("{prefix}.{name}");
        let foreground = self.color(&[&key("foreground")], self.label_foreground());
        RowTokens {
            // "Linux doesn't support rowHeight now, use default value":
            // a value of 0 or less means the default 24.
            row_height: Some(self.int(&key("rowHeight"), 24))
                .filter(|height| *height > 0)
                .unwrap_or(24),
            background: self.color(&[&key("background")], self.pick(0xFFFFFF, 0x3C3F41)),
            foreground,
            selection_background: self.color(
                &[&key("selectionBackground")],
                self.pick(0x3875D6, 0x2F65CA),
            ),
            selection_foreground: self.color(
                &[&key("selectionForeground"), "Label.selectedForeground"],
                IjColor::from_rgb_u32(0xFFFFFF),
            ),
            selection_inactive_background: self.color(
                &[&key("selectionInactiveBackground")],
                self.pick(0xD4D4D4, 0x0D293E),
            ),
            selection_inactive_foreground: self
                .color(&[&key("selectionInactiveForeground")], foreground),
            hover_background: self.color(&[&key("hoverBackground")], self.pick(0xEDF5FC, 0x464A4D)),
            hover_inactive_background: self.color(
                &[&key("hoverInactiveBackground")],
                self.pick(0xF5F5F5, 0x464A4D),
            ),
            selection_arc,
            content_insets: self.insets(&key("border"), IjInsets::uniform(0)),
            left_child_indent: 0,
            right_child_indent: 0,
            renderer_padding: 3,
            icon_text_gap: 4,
            expand_control_gap: 2,
        }
    }

    fn list(&self) -> RowTokens {
        self.rows("List", self.int("Popup.Selection.arc", 8))
    }

    fn tree(&self) -> RowTokens {
        RowTokens {
            left_child_indent: self.int("Tree.leftChildIndent", 7),
            right_child_indent: self.int("Tree.rightChildIndent", 11),
            // `SimpleColoredComponent.doPaint`: the icon is at the left
            // `ipad` (2), and the text after the icon, `myIconTextGap` (2)
            // and the left border inset (1, which `doPaintText` adds to the
            // text only).
            renderer_padding: 2,
            icon_text_gap: 3,
            ..self.rows("Tree", self.int("Tree.Selection.arc", 8))
        }
    }

    fn popup(&self) -> PopupTokens {
        let list_background = self.color(&["List.background"], self.pick(0xFFFFFF, 0x3C3F41));
        PopupTokens {
            background: self.color(&["Popup.background"], list_background),
            border_color: self.color(
                &["Popup.borderColor", "Popup.Border.color"],
                IjColor::from_rgb_u32(0x808080),
            ),
            inactive_border_color: self.color(
                &["Popup.inactiveBorderColor"],
                IjColor::from_rgb_u32(0xAAAAAA),
            ),
            border_width: self.float("Popup.borderWidth", 1.0),
            corner_radius: self.int("PopupMenu.borderCornerRadius", 8),
            header_background: self.color(
                &["Popup.Header.activeBackground"],
                IjColor::from_rgb_u32(0xE6E6E6),
            ),
            header_inactive_background: self.color(
                &["Popup.Header.inactiveBackground"],
                IjColor::from_rgb_u32(0xEDEDED),
            ),
            header_foreground: self
                .color(&["Popup.Header.activeForeground"], self.label_foreground()),
            header_inactive_foreground: self.color(
                &["Popup.Header.inactiveForeground"],
                self.label_disabled_foreground(),
            ),
            header_insets: self.insets("Popup.Header.insets", IjInsets::new(12, 10, 10, 10)),
            // `Color.gray.brighter()` is (182, 182, 182).
            separator_color: self.color(&["Popup.separatorColor"], self.pick(0xB6B6B6, 0x515151)),
            separator_foreground: self.color(
                &["Popup.separatorForeground"],
                IjColor::from_rgb_u32(0x808080),
            ),
            separator_insets: self.insets("Popup.separatorInsets", IjInsets::new(4, 8, 4, 8)),
            selection_arc: self.int("Popup.Selection.arc", 8),
            selection_inset: self.int("Popup.Selection.leftRightInset", 8),
            selection_inner_insets: self
                .insets("Popup.Selection.innerInsets", IjInsets::new(0, 8, 0, 8)),
            icon_gap: self.int("ActionsList.icon.gap", 6),
            body_top_inset: self.int("Popup.Body.topInsetNoHeader", 8),
            body_bottom_inset: self.int("Popup.Body.bottomInsetNoAd", 8),
            advertiser_background: self.color(
                &[
                    "Popup.Advertiser.background",
                    "SearchEverywhere.Advertiser.background",
                ],
                IjColor::from_rgb_u32(0xF2F2F2),
            ),
            advertiser_foreground: self.color(
                &[
                    "Popup.Advertiser.foreground",
                    "SearchEverywhere.Advertiser.foreground",
                ],
                IjColor::from_rgb_u32(0x808080),
            ),
            advertiser_insets: self
                .insets("Popup.Advertiser.borderInsets", IjInsets::new(6, 20, 6, 20)),
            shadow_color: IjColor::from_rgba(0, 0, 0, 56),
            shadow_blur: 4,
            shadow_offset: 1,
        }
    }

    fn button(&self) -> ButtonTokens {
        // JBUI `Button`.
        let outline = IjColor::from_rgb_u32(0xBFBFBF);
        ButtonTokens {
            arc: self.int("Button.arc", 6),
            minimum_size: self.size("Button.minimumSize", IjSize::new(72, 24)),
            foreground: self.color(&["Button.foreground"], self.pick(0x000000, 0xDFE1E5)),
            background: self.color(
                &["Button.startBackground", "Button.darcula.startColor"],
                IjColor::from_rgb_u32(0x555A5C),
            ),
            border_color: self.color(
                &[
                    "Button.startBorderColor",
                    "Button.darcula.outlineStartColor",
                ],
                outline,
            ),
            disabled_foreground: self
                .color(&["Button.disabledText"], self.label_disabled_foreground()),
            disabled_border_color: self.color(
                &[
                    "Button.disabledBorderColor",
                    "Button.darcula.disabledOutlineColor",
                ],
                IjColor::from_rgb_u32(0xCFCFCF),
            ),
            default_foreground: self.color(
                &["Button.default.foreground"],
                IjColor::from_rgb_u32(0xFFFFFF),
            ),
            default_background: self.color(
                &[
                    "Button.default.startBackground",
                    "Button.darcula.defaultStartColor",
                ],
                IjColor::from_rgb_u32(0x384F6B),
            ),
            default_border_color: self.color(
                &[
                    "Button.default.startBorderColor",
                    "Button.darcula.outlineDefaultStartColor",
                ],
                outline,
            ),
            default_focus_color: self.color(
                &[
                    "Button.default.focusColor",
                    "Focus.defaultButtonBorderColor",
                ],
                self.focus_color(),
            ),
        }
    }

    /// `DarculaUIUtil.getOutlineColor`: `Component.borderColor`, then
    /// `Outline.color`, default `Gray.xBF`.
    fn component_border(&self) -> IjColor {
        self.color(
            &["Component.borderColor", "Outline.color"],
            IjColor::from_rgb_u32(0xBFBFBF),
        )
    }

    fn text_field_background(&self) -> IjColor {
        self.color(&["TextField.background"], self.pick(0xFFFFFF, 0x3C3F41))
    }

    /// JBUI `Focus.focusColor()`.
    fn focus_color(&self) -> IjColor {
        self.color(
            &["Component.focusColor", "Focus.borderColor"],
            IjColor::from_rgb_u32(0x8AB2EB),
        )
    }

    fn component(&self) -> ComponentTokens {
        ComponentTokens {
            arc: self.int("Component.arc", 5),
            focus_width: self.int("Component.focusWidth", 2),
            border_color: self.component_border(),
            disabled_border_color: self.color(
                &["Component.disabledBorderColor", "Outline.disabledColor"],
                IjColor::from_rgb_u32(0xCFCFCF),
            ),
            focused_border_color: self.color(
                &["Component.focusedBorderColor"],
                self.pick(0x87AFDA, 0x466D94),
            ),
            focus_color: self.focus_color(),
            error_focus_color: self.color(
                &["Component.errorFocusColor", "Focus.activeErrorBorderColor"],
                IjColor::from_rgb_u32(0xE53E4D),
            ),
            warning_focus_color: self.color(
                &[
                    "Component.warningFocusColor",
                    "Focus.activeWarningBorderColor",
                ],
                IjColor::from_rgb_u32(0xE2A53A),
            ),
            panel_background: self.panel_background(),
            text_field_background: self.text_field_background(),
            text_field_minimum_size: self.size("TextField.minimumSize", IjSize::new(49, 24)),
            text_field_margin: IjInsets::new(2, 9, 2, 6),
            text_field_icon_gap: 2,
        }
    }

    fn text(&self) -> TextTokens {
        let link = self.color(
            &["Link.activeForeground", "link.foreground"],
            IjColor::from_rgb_u32(0x589DF6),
        );
        TextTokens {
            label_font_height: 18,
            label_font_ascent: 14,
            foreground: self.label_foreground(),
            info_foreground: self.color(&["Label.infoForeground"], self.pick(0x787878, 0x8C8C8C)),
            disabled_foreground: self.label_disabled_foreground(),
            // `DarculaColors.RED` is (255, 100, 100).
            error_foreground: self.color(&["Label.errorForeground"], self.pick(0xC7222D, 0xFF6464)),
            warning_foreground: self
                .color(&["Label.warningForeground"], self.pick(0xA46704, 0xBA9752)),
            success_foreground: self
                .color(&["Label.successForeground"], self.pick(0x368746, 0x50A661)),
            link_foreground: link,
            link_hover_foreground: self
                .color(&["Link.hoverForeground", "link.hover.foreground"], link),
            search_match_background: self.color(
                &["SearchMatch.startBackground", "SearchMatch.startColor"],
                IjColor::from_rgb_u32(0xFFEAA2).with_alpha(0xB3),
            ),
            search_match_foreground: IjColor::from_rgb_u32(0x000000),
            status_text_line_gap: 2,
        }
    }

    fn action_button(&self) -> ActionButtonTokens {
        ActionButtonTokens {
            hover_background: self.action_hover_background(),
            hover_border_color: self.color(
                &["ActionButton.hoverBorderColor"],
                IjColor::from_rgb_u32(0xDFDFDF),
            ),
            pressed_background: self.action_pressed_background(),
            pressed_border_color: self.color(
                &["ActionButton.pressedBorderColor"],
                IjColor::from_rgb_u32(0xCFCFCF),
            ),
            focused_border_color: self.color(
                &["ActionButton.focusedBorderColor"],
                self.pick(0x62B8DE, 0x5EACD0),
            ),
            size: IjSize::new(22, 22),
            arc: self.int("Button.arc", 6),
            separator_color: self.color(&["ToolBar.separatorColor"], self.separator()),
            disabled_icon_color: self
                .theme
                .named_color("icon-disabled")
                .unwrap_or_else(|| self.pick(0xA8ADBD, 0x5A5D63)),
        }
    }

    fn tooltip(&self) -> TooltipTokens {
        let corner_radius = self.int("ToolTip.borderCornerRadius", 4);
        TooltipTokens {
            background: self.color(&["ToolTip.background"], self.pick(0xF2F2F2, 0x3C3F41)),
            foreground: self.color(&["ToolTip.foreground"], self.pick(0x000000, 0xBFBFBF)),
            border_color: self.color(&["ToolTip.borderColor"], self.pick(0xADADAD, 0x636569)),
            shortcut_foreground: self.color(
                &["ToolTip.shortcutForeground"],
                self.pick(0x787878, 0x999999),
            ),
            corner_radius,
            multiline_corner_radius: self.int("ToolTip.multilineBorderCornerRadius", corner_radius),
            insets: self.insets(
                "HelpTooltip.smallTextBorderInsets",
                IjInsets::new(8, 12, 9, 12),
            ),
        }
    }

    fn separator_tokens(&self) -> SeparatorTokens {
        let border_color = self.border();
        SeparatorTokens {
            color: self.separator(),
            border_color,
            contrast_border_color: self.color(
                &["Borders.ContrastBorderColor"],
                self.pick(0xC9C9C9, 0x323232),
            ),
        }
    }

    fn scrollbar_tokens(&self) -> ScrollbarTokens {
        ScrollbarTokens {
            thickness: 10,
            hovered_thickness: 14,
            background: self.scrollbar("ScrollBar.background", 0xFFF5_F5F5, 0xFF3F_4244),
            track_color: self.scrollbar("ScrollBar.trackColor", 0x0080_8080, 0x0080_8080),
            hover_track_color: self.scrollbar(
                "ScrollBar.hoverTrackColor",
                0x0080_8080,
                0x0080_8080,
            ),
            thumb_color: self.scrollbar("ScrollBar.thumbColor", 0x3373_7373, 0x47A6_A6A6),
            thumb_border_color: self.scrollbar(
                "ScrollBar.thumbBorderColor",
                0x3359_5959,
                0x4738_3838,
            ),
            hover_thumb_color: self.scrollbar(
                "ScrollBar.hoverThumbColor",
                0x4773_7373,
                0x59A6_A6A6,
            ),
            hover_thumb_border_color: self.scrollbar(
                "ScrollBar.hoverThumbBorderColor",
                0x4759_5959,
                0x5938_3838,
            ),
            transparent_thumb_color: self.scrollbar(
                "ScrollBar.Transparent.thumbColor",
                0x3373_7373,
                0x47A6_A6A6,
            ),
            transparent_hover_thumb_color: self.scrollbar(
                "ScrollBar.Transparent.hoverThumbColor",
                0x4773_7373,
                0x59A6_A6A6,
            ),
            transparent_hover_track_color: self.scrollbar(
                "ScrollBar.Transparent.hoverTrackColor",
                0x1A80_8080,
                0x1A80_8080,
            ),
        }
    }

    fn file_color(&self) -> FileColorTokens {
        FileColorTokens {
            yellow: self.color(&["FileColor.Yellow"], self.pick(0xFFFFE4, 0x494539)),
            green: self.color(&["FileColor.Green"], self.pick(0xEFFAE7, 0x3D4B40)),
            orange: self.color(&["FileColor.Orange"], self.pick(0xF6E9DC, 0x4F4038)),
            rose: self.color(&["FileColor.Rose"], self.pick(0xF2DCDA, 0x50383B)),
            violet: self.color(&["FileColor.Violet"], self.pick(0xE6E0F1, 0x433D4F)),
            blue: self.color(&["FileColor.Blue"], self.pick(0xEAF6FF, 0x3A4452)),
            gray: self.color(&["FileColor.Gray"], self.pick(0xF5F5F5, 0x3C3F41)),
        }
    }

    fn notification(&self) -> NotificationTokens {
        let foreground = self.color(&["Notification.foreground"], self.label_foreground());
        NotificationTokens {
            background: self.color(&["Notification.background"], self.pick(0xFFF8D1, 0x1D3857)),
            foreground,
            border_color: self.color(&["Notification.borderColor"], self.pick(0xB2B2B2, 0x565A5C)),
            link_foreground: self.color(
                &["Notification.linkForeground"],
                self.text().link_foreground,
            ),
            error_background: self.color(
                &["Notification.errorBackground"],
                self.pick(0xF5E6E7, 0x593D41),
            ),
            error_foreground: self.color(&["Notification.errorForeground"], foreground),
            error_border_color: self.color(
                &["Notification.errorBorderColor"],
                self.pick(0xE0A8A9, 0x73454B),
            ),
            tool_window_info_background: self.color(
                &["Notification.ToolWindow.informativeBackground"],
                self.pick(0xBAEEBA, 0x33412E),
            ),
            tool_window_info_border_color: self.color(
                &["Notification.ToolWindow.informativeBorderColor"],
                self.pick(0xA0BF9D, 0x85997A),
            ),
            tool_window_warning_background: self.color(
                &["Notification.ToolWindow.warningBackground"],
                self.pick(0xF9F78E, 0x5A5221),
            ),
            tool_window_warning_border_color: self.color(
                &["Notification.ToolWindow.warningBorderColor"],
                self.pick(0xBAB824, 0xA69F63),
            ),
            tool_window_error_background: self.color(
                &["Notification.ToolWindow.errorBackground"],
                self.pick(0xFFCCCC, 0x704745),
            ),
            tool_window_error_border_color: self.color(
                &["Notification.ToolWindow.errorBorderColor"],
                self.pick(0xD69696, 0x998A8A),
            ),
            corner_radius: self.int("Notification.arc", 12),
            new_background: self.color(
                &["NotificationsToolwindow.newNotification.background"],
                self.pick(0xE6EEF7, 0x45494A),
            ),
            hover_background: self.color(
                &[
                    "NotificationsToolwindow.Notification.hoverBackground",
                    "ToolWindow.background",
                ],
                self.pick(0xF7F8FA, 0x2B2D30),
            ),
            info_foreground: self.color(&["Label.infoForeground"], self.pick(0x808080, 0x8C8C8C)),
            group_top: 8,
            group_title_insets: IjInsets::new(0, 18, 0, 20),
            list_insets: IjInsets::new(0, 8, 0, 10),
            item_gap: 10,
            item_insets: IjInsets::new(10, 10, 10, 0),
            item_icon_gap: 7,
            item_text_gap: 8,
            action_gap: 16,
            time_right_inset: 10,
            badge_info: self.color(&["IconBadge.infoBackground"], self.pick(0x588CF3, 0x548AF7)),
            badge_error: self.color(
                &["IconBadge.errorBackground"],
                self.pick(0xE55765, 0xDB5C5C),
            ),
            badge_dot_x: self.float("IconBadge.dotX", 16.5),
            badge_dot_y: self.float("IconBadge.dotY", 3.5),
            badge_dot_radius: self.float("IconBadge.dotRadius", 3.5),
            badge_border: self.float("IconBadge.borderWidth", 1.5),
        }
    }

    fn banner(&self) -> BannerTokens {
        BannerTokens {
            arc: self.int("Banner.arc", 12),
            info_background: self.color(&["Banner.infoBackground"], self.pick(0xF5F8FE, 0x25324D)),
            info_border_color: self
                .color(&["Banner.infoBorderColor"], self.pick(0xC2D6FC, 0x35538F)),
            success_background: self
                .color(&["Banner.successBackground"], self.pick(0xF2FCF3, 0x253627)),
            success_border_color: self.color(
                &["Banner.successBorderColor"],
                self.pick(0xC5E5CC, 0x375239),
            ),
            warning_background: self
                .color(&["Banner.warningBackground"], self.pick(0xFFFAEB, 0x3D3223)),
            warning_border_color: self.color(
                &["Banner.warningBorderColor"],
                self.pick(0xFED277, 0x5E4D33),
            ),
            error_background: self
                .color(&["Banner.errorBackground"], self.pick(0xFFF7F7, 0x402929)),
            error_border_color: self
                .color(&["Banner.errorBorderColor"], self.pick(0xFAD4D8, 0x5E3838)),
        }
    }

    fn editor(&self) -> EditorTokens {
        let text_field = self.text_field_background();
        EditorTokens {
            background: self.color(&["Editor.background"], self.panel_background()),
            foreground: self.color(&["Editor.foreground"], self.label_foreground()),
            search_field_background: self.color(&["Editor.SearchField.background"], text_field),
            toolbar_border_color: self.color(&["Editor.Toolbar.borderColor"], self.border()),
            empty_text_font_size: 16,
            empty_text_line_spacing: 1.8,
            empty_text_height_ratio: 0.375,
            empty_text_foreground: self
                .color(&["Label.infoForeground"], self.pick(0x505050, 0xA0A0A0)),
            empty_text_shortcut_foreground: self
                .color(&["Shortcut.foreground"], self.pick(0x000000, 0xDFE1E5)),
            drop_area_background: self.color(
                &["DragAndDrop.areaBackground"],
                self.pick(0x3D7DCC, 0x404A57),
            ),
            drop_border_color: self
                .color(&["DragAndDrop.borderColor"], self.pick(0x2675BF, 0x2F65CA)),
        }
    }

    fn code_editor(&self) -> CodeEditorTokens {
        let context_help = self.color(&["Label.infoForeground"], self.pick(0x787878, 0x8C8C8C));
        CodeEditorTokens {
            font_size: EDITOR_FONT_SIZE,
            line_spacing: EDITOR_LINE_SPACING,
            right_margin_columns: 120,
            tab_size: 4,
            line_number_font_size_delta: -1,
            gutter_gap_after_line_numbers: self.int("Editor.Gutter.gapAfterLineNumbersWidth", 4),
            gutter_gap_after_icons: self.int("Editor.Gutter.gapAfterIconsWidth", 4),
            gutter_gap_between_areas: 5,
            gutter_empty_annotation_area_width: self
                .int("Editor.Gutter.emptyAnnotationAreaWidth", 4),
            gutter_gap_after_vcs_markers: self.int("Editor.Gutter.gapAfterVcsMarkersWidth", 4),
            gutter_line_number_min_width: 14,
            gutter_end_gap: 1,
            gutter_change_marker_width: 4,
            goto_line_field_width: 200,
            goto_line_label_gap: 8,
            indent_guide_shift: 2,
            gutter_separator_inset: 3,
            breakpoint_color: self.pick(0xE55765, 0xDB5C5C),
            fold_icon_size: 9,
            fold_icon_color: self.pick(0xA8ADBD, 0x6F737A),
            inspection_widget_font_size_delta: -2,
            inspection_widget_icon_text_gap: 1,
            inspection_widget_group_gap: 6,
            inspection_widget_side_indent: 5,
            inspection_widget_inset: 4,
            inspection_widget_foreground: self
                .scheme
                .and_then(|scheme| scheme.color("ActionButton.iconTextForeground"))
                .unwrap_or(context_help),
            caret_width: 2,
            caret_blink_period_ms: 500,
            tooltip_delay_ms: 500,
            daemon_delay_ms: 300,
            intention_bulb_border: 6,
        }
    }

    fn completion_popup(&self) -> CompletionPopupTokens {
        let list_foreground = self.color(&["List.foreground"], self.label_foreground());
        let link = self.color(
            &["Link.activeForeground", "link.foreground"],
            IjColor::from_rgb_u32(0x589DF6),
        );
        CompletionPopupTokens {
            background: self
                .scheme
                .and_then(|scheme| scheme.color("LOOKUP_COLOR"))
                .unwrap_or_else(|| {
                    // `JBColor(new Color(235, 244, 254), JBColor.background())`.
                    let default = if self.theme.is_dark() {
                        self.panel_background()
                    } else {
                        IjColor::from_rgb_u32(0xEBF4FE)
                    };
                    self.color(&["CompletionPopup.background"], default)
                }),
            foreground: self.color(&["CompletionPopup.foreground"], list_foreground),
            match_foreground: self.color(&["CompletionPopup.matchForeground"], link),
            grayed_foreground: self.color(&["Label.infoForeground"], self.pick(0x787878, 0x8C8C8C)),
            selection_background: self.color(
                &["CompletionPopup.selectionBackground"],
                self.pick(0xC5DFFC, 0x113A5C),
            ),
            selection_inactive_background: self.color(
                &["CompletionPopup.selectionInactiveBackground"],
                self.pick(0xE0E0E0, 0x515457),
            ),
            body_insets: self.insets("CompletionPopup.Body.insets", IjInsets::uniform(4)),
            selection_inner_insets: self
                .insets("CompletionPopup.selectionInnerInsets", IjInsets::uniform(2)),
            icon_inset: 6,
            icon_text_gap: 4,
            text_right_padding: 10,
            max_visible_rows: 11,
        }
    }

    fn documentation(&self) -> DocumentationTokens {
        let list_background = self.color(&["List.background"], self.pick(0xFFFFFF, 0x3C3F41));
        let popup_background = self.color(&["Popup.background"], list_background);
        DocumentationTokens {
            background: self
                .scheme
                .and_then(|scheme| scheme.color("DOCUMENTATION_COLOR"))
                .unwrap_or(popup_background),
            outer_padding: 14,
            inner_padding: 2,
            paragraph_space: 4,
            min_width: 300,
            max_width: 500,
            max_height: 500,
            grayed_foreground: self.color(
                &["ToolTip.grayedForeground", "Label.infoForeground"],
                self.pick(0x787878, 0x8C8C8C),
            ),
        }
    }

    /// `FileStatus` colors are editor scheme keys (`FILESTATUS_<id>`,
    /// `platform/core-api/src/com/intellij/openapi/vcs/FileStatusFactory`);
    /// the defaults are the Default and Darcula scheme values.
    fn file_status(&self) -> FileStatusTokens {
        let scheme = |key: &str, light: u32, dark: u32| {
            self.scheme
                .and_then(|scheme| scheme.color(key))
                .unwrap_or_else(|| self.pick(light, dark))
        };
        FileStatusTokens {
            added: scheme("FILESTATUS_ADDED", 0x0A7700, 0x629755),
            modified: scheme("FILESTATUS_MODIFIED", 0x0032A0, 0x6897BB),
            ignored: scheme("FILESTATUS_IDEA_FILESTATUS_IGNORED", 0x727238, 0x848504),
            unknown: scheme("FILESTATUS_UNKNOWN", 0x993300, 0xD1675A),
            errors_effect_color: self
                .scheme
                .and_then(|scheme| scheme.attributes("FILESTATUS_ERRORS"))
                .and_then(|attributes| attributes.effect_color())
                .unwrap_or_else(|| self.pick(0xFF0000, 0xBC3F3C)),
            // `EffectPainter.WAVE_UNDERSCORE` paints a 1px wave
            // (`platform/platform-api/src/com/intellij/ui/paint/EffectPainter.java`).
            wave_thickness: 1,
        }
    }

    fn project_color(&self) -> ProjectColorTokens {
        // `RecentProjectColorPalette.mainToolbarGradientStartColors` and
        // `ProjectIconPalette.gradients`: (light, dark) defaults.
        const GRADIENT: [(u32, u32); 9] = [
            (0xDB3D3C, 0xCE443C),
            (0xF57236, 0xE27237),
            (0x2BC8BB, 0x2DBCAD),
            (0x359AF2, 0x3895E1),
            (0x8379FB, 0x7B75E8),
            (0x7E54B5, 0x7854AD),
            (0xD63CC8, 0x8F4593),
            (0x954294, 0xC840B9),
            (0xE75371, 0xD75370),
        ];
        const AVATAR_END: [(u32, u32); 9] = [
            (0xFF8E42, 0xE77E41),
            (0xFCBA3F, 0xE8A83E),
            (0x36EBAE, 0x35D6A4),
            (0x57DBFF, 0x51C5EA),
            (0x85A8FF, 0x7D99EB),
            (0x9486FF, 0x897AE6),
            (0xF582B9, 0xB572E3),
            (0xC87DFF, 0xE074AE),
            (0xFF78B5, 0xE96FA3),
        ];
        let palette = |suffix: &str, defaults: &[(u32, u32); 9]| {
            std::array::from_fn(|ix| {
                let (light, dark) = defaults[ix];
                self.color(
                    &[&format!("RecentProject.Color{}.{suffix}", ix + 1)],
                    self.pick(light, dark),
                )
            })
        };
        ProjectColorTokens {
            gradient_width: self.int("RecentProject.MainToolbarGradient.width", 700),
            gradient_height: self.int("RecentProject.MainToolbarGradient.height", 200),
            gradient_default_offset: 150,
            gradient_blend: 0.85,
            gradient_starts: palette("MainToolbarGradientStart", &GRADIENT),
            // The avatar starts share the gradient defaults upstream.
            avatar_starts: palette("Avatar.Start", &GRADIENT),
            avatar_ends: palette("Avatar.End", &AVATAR_END),
            avatar_arc_ratio: 0.4,
            avatar_font_ratio: 13. / 20.,
            avatar_foreground: IjColor::from_rgb_u32(0xFFFFFF),
        }
    }

    fn welcome(&self) -> WelcomeTokens {
        let insets = |top, left, bottom, right| IjInsets {
            top,
            left,
            bottom,
            right,
        };
        WelcomeTokens {
            side_panel_background: self.color(
                &["WelcomeScreen.SidePanel.background"],
                self.pick(0xF2F2F2, 0x3C3F41),
            ),
            details_background: self.color(
                &["WelcomeScreen.Details.background"],
                self.pick(0xFFFFFF, 0x313335),
            ),
            separator_color: self.color(
                &["WelcomeScreen.separatorColor"],
                self.pick(0xECECEC, 0x484B4E),
            ),
            actions_background: self.color(
                &["WelcomeScreen.Projects.actions.background"],
                self.pick(0xDCEDFE, 0x3C5C86),
            ),
            actions_selection_border_color: self.color(
                &["WelcomeScreen.Projects.actions.selectionBorderColor"],
                IjColor::from_rgb_u32(0x3574F0),
            ),
            project_hover_background: self.color(
                &["List.Button.hoverBackground"],
                self.action_hover_background(),
            ),
            side_panel_width: 224,
            logo_size: 28,
            logo_insets: insets(29, 16, 27, 0),
            title_insets: insets(28, 10, 25, 10),
            version_font_size_offset: -2,
            nav_left_inset: 16,
            nav_item_vertical_inset: 8,
            content_insets: insets(13, 12, 13, 12),
            search_bottom_gap: 12,
            list_top_gap: 10,
            button_insets: self.insets("Button.margin", insets(2, 14, 2, 14)),
            toolbar_button_gap: 8,
            project_row_inset: 4,
            project_icon_size: 20,
            project_icon_insets: insets(6, 6, 0, 8),
            project_text_inset: 4,
            project_text_gap: 4,
            project_row_arc: 6,
            empty_title_insets: insets(105, 0, 21, 0),
            empty_title_font_size_offset: 13,
            empty_comment_gap: 7,
            empty_actions_gap: 27,
            large_button_size: 60,
            large_button_side_inset: 30,
            large_button_label_gap: 12,
            customize_insets: insets(23, 30, 20, 20),
            customize_header_font_size_offset: 3,
            dsl_row_gap: 6,
            dsl_group_gap: 20,
            dsl_label_gap: 6,
            frame_size: IjSize::new(800, 650),
            home_projects_weight: 416. / 1186.,
            home_button_height: 34,
            home_button_gap: 8,
            home_buttons_insets: insets(8, 20, 9, 21),
            home_button_arc: 12,
            home_button_padding: 12,
            home_button_icon_gap: 14,
            home_button_background: self.pick(0xF4F4F4, 0x292A2C),
            home_button_hover_background: self.action_hover_background(),
            home_separator_top_gap: 17,
            home_separator_color: self.separator(),
            home_search_height: 44,
            home_search_inset: 25,
            home_search_icon_gap: 9,
            home_list_top_gap: 16,
            home_project_inset: 22,
            home_avatar_size: 20,
            home_avatar_gap: 12,
            home_project_line_height: 20,
            home_project_gap: 8,
            home_branch_gap: 6,
            home_action_height: 48,
            home_action_gap: 17,
            home_action_padding: insets(0, 14, 0, 18),
            home_action_icon_gap: 12,
            home_action_arc: 12,
            home_footer_bottom_inset: 35,
            home_footer_gap: 36,
            home_footer_icon_gap: 6,
            home_actions_bottom_inset: 56,
        }
    }
}

token_group! {
    /// The Search Everywhere popup (`BigPopupUI`, `SePopupContentPane`,
    /// `SENewUIHeaderView`): JBUI `BigPopup`, `ComplexPopup` and the
    /// `TabbedPane` keys of its tab header.
    SearchEverywhereTokens {
        /// The popup's minimum width: the `search.everywhere.new.minimum.width`
        /// registry default, 700 (`SePopupContentPane.minWidth`).
        min_width: i32,
        /// JBUI `BigPopup.maxListHeight()`: 600.
        max_list_height: i32,
        /// `ComplexPopup.Header.background`, default the popup background.
        header_background: IjColor,
        /// `SearchEverywhere.Header.insets` (JBUI `BigPopup.headerBorder`),
        /// default the left and right of `ComplexPopup.Header.insets`
        /// (13,20,11,15).
        header_insets: IjInsets,
        /// The line under the header and the search field:
        /// `CustomFrameDecorations.separatorForeground()`, which is
        /// `Separator.separatorColor`, default `JBColor(0xCDCDCD, 0x515151)`.
        separator_color: IjColor,
        /// `TabbedPane.tabHeight`, default 32 (JBUI `TabbedPane.TAB_HEIGHT`).
        tab_height: i32,
        /// `TabbedPane.tabInsets`, default 0,12 (JBUI `BigPopup.tabInsets`).
        tab_insets: IjInsets,
        /// `TabbedPane.tabSelectionHeight`, default 3 (JBUI
        /// `TabbedPane.SELECTION_HEIGHT`): the underline of the selected tab.
        tab_selection_height: i32,
        /// `TabbedPane.tabSelectionArc`, default 0 (JBUI
        /// `TabbedPane.SELECTION_ARC`): the underline's corner arc.
        tab_selection_arc: i32,
        /// `TabbedPane.underlineColor`, then `TabbedPane.selectedColor`,
        /// default 0x4083C9 (JBUI `TabbedPane.ENABLED_SELECTED_COLOR`).
        tab_underline_color: IjColor,
        /// `TabbedPane.hoverColor`, default `Gray.xD9`.
        tab_hover_color: IjColor,
        /// `TabbedPane.foreground`, default the label foreground.
        tab_foreground: IjColor,
        /// `SearchEverywhere.Header.toolbarInsets`, default 2,18,2,9: around
        /// the header's right-hand toolbar.
        toolbar_insets: IjInsets,
        /// `ComplexPopup.TextField.borderInsets`, default 0,12: outside the
        /// search field's bottom line (`PopupUtil.createComplexPopupTextFieldBorder`).
        text_field_border_insets: IjInsets,
        /// `ComplexPopup.TextField.inputInsets`, default 6,2: inside the line.
        text_field_input_insets: IjInsets,
        /// `ExtendableSearchTextField.getPreferredSize`: at least 29 high.
        text_field_min_height: i32,
        /// `ExtendableTextComponent.Extension.getIconGap`: 5, between the
        /// magnifier and the text.
        text_field_icon_gap: i32,
        /// `SearchEverywhere.SearchField.infoForeground`, default gray: the
        /// hint at the end of the field.
        text_field_info_foreground: IjColor,
        /// `SearchEverywhere.List.separatorColor`, default `Gray.xDC`: the
        /// line between result groups.
        list_separator_color: IjColor,
        /// `SearchEverywhere.List.separatorForeground`, default the disabled
        /// label foreground (JBUI `BigPopup.listTitleLabelForeground`):
        /// group titles and the "more" row.
        list_title_foreground: IjColor,
        /// `SimpleTextAttributes.STYLE_SMALLER`, `UIUtil.FontSize.SMALL`: two
        /// points under the label font, for group titles and "more".
        list_title_font_size_offset: i32,
        /// The "more" row's `ipad`, `JBInsets.create(1, 7)`
        /// (`SEResultsListFactory.createMoreRenderer`).
        more_insets: IjInsets,
        /// `SearchEverywhereUI.MULTIPLE_CONTRIBUTORS_ELEMENTS_LIMIT`: 15 rows
        /// per group in a tab that mixes contributors.
        multiple_contributors_limit: i32,
        /// `SearchEverywhereUI.SINGLE_CONTRIBUTOR_ELEMENTS_LIMIT`: 30 rows in
        /// a tab with one contributor.
        single_contributor_limit: i32,
        /// The New UI header row (`SePopupHeaderPane`): `Header.insets`
        /// 2,4,0,9 around the 28px tab pills and the toolbar, 41 high in
        /// 2026.3, above its 1px line.
        header_height: i32,
        /// The header's left inset to the first pill: 7 inside the border.
        header_left_inset: i32,
        /// Above the header's centered content: `Header.insets` puts 2 above
        /// and none below, and Swing floors the centering in the 39px left;
        /// centering in 40 under 1 gives the same pixels.
        header_top_inset: i32,
        /// The header's right inset after the toolbar: 19, measured on the
        /// 2026.3.1 references.
        header_right_inset: i32,
        /// A tab pill's height (`SeTabsPane`): 28.
        tab_pill_height: i32,
        /// A tab pill's arc: 10.
        tab_pill_arc: i32,
        /// The text inset inside a pill's 1px line: 11.
        tab_pill_padding: i32,
        /// Between two pills: 3.
        tab_pill_gap: i32,
        /// `SearchEverywhere.Tab.selectedBackground`, default 0xDEDEDE (JBUI
        /// `BigPopup.selectedTabColor`).
        tab_selected_background: IjColor,
        /// `SearchEverywhere.Tab.selectedForeground`, default black.
        tab_selected_foreground: IjColor,
        /// The selected pill's line: the accent at a third, measured
        /// (0xA7C5FF, 0x2E4D89) in Islands.
        tab_selected_border: IjColor,
        /// Between the "Include non-project items" check box and the
        /// toolbar buttons, and between the buttons: 4.
        toolbar_gap: i32,
        /// The search field box's inset in the popup: 7 left and right, 5
        /// under the header line (`SeTextField` border).
        field_insets: IjInsets,
        /// The field box's height including its 2px focused line: 33.
        field_height: i32,
        /// The field's focused line: `Component.focusColor` drawn 2px wide
        /// (`DarculaTextBorder` focus).
        field_focus_color: IjColor,
        /// The focused line's width: `Component.focusWidth` 2.
        field_focus_width: i32,
        /// The field's arc: `Component.arc` 8 in Islands.
        field_arc: i32,
        /// The text inset inside the field box: 9 on each side.
        field_padding: i32,
        /// The field's fill: the popup background (the 2026.3 field does not
        /// paint `SearchEverywhere.SearchField.background`).
        field_background: IjColor,
        /// Above the first result row: 9.
        list_top_gap: i32,
        /// The results' background: `SearchEverywhere.List.settingsBackground`
        /// is for options; the list paints `List.background` of the popup.
        list_background: IjColor,
        /// A secondary text after an action name (its shortcut), in
        /// `UIUtil.FontSize.SMALL`: one point under the label font.
        shortcut_font_size_offset: i32,
        /// The footer (`SeAdvertiser`): `SearchEverywhere.Advertiser.background`,
        /// default `ComplexPopup.Header.background`.
        footer_background: IjColor,
        /// `SearchEverywhere.Advertiser.foreground`, default the info
        /// foreground.
        footer_foreground: IjColor,
        /// The footer's height: `Advertiser.borderInsets` 8,12,8,12 around a
        /// 16px line.
        footer_height: i32,
        /// The footer's horizontal text inset: 10.
        footer_padding: i32,
        /// The footer's inset after "Open In Right Split": 16, measured
        /// (the link panel's `BorderLayout(2, 0)` and its empty shortcut
        /// label).
        footer_right_padding: i32,
        /// The footer path's font (`ExtendedInfoComponent`: the label font
        /// scaled by `Popup.Advertiser.fontSizeOffset`): one point under
        /// the label font, measured.
        footer_font_size_offset: i32,
        /// The longest footer path: `StringUtil.shortenTextWithEllipsis(
        /// leftText, 80, 0)` keeps 77 characters and adds "...".
        footer_text_max_length: i32,
        /// A text result's gap between its icon and the line
        /// (`TextSearchListAgnosticRenderer`, a `ColoredListCellRenderer`:
        /// `SimpleColoredComponent.myIconTextGap` 2).
        text_icon_gap: i32,
        /// A text result's file and line end this much before the other
        /// rows' right column (the renderer's `ipad` and its
        /// `SelectablePanel`): 7, measured.
        text_trailing_inset: i32,
        /// A toggle action's switch stops 2 before the right column's end
        /// (`SeActionItemPresentationRenderer`: `JBUI.Borders.empty(0, 2)`).
        switch_right_inset: i32,
        /// The popup's height with results: the 2026.3 popup opens at
        /// 700×600 (`SePopupContentPane` preferred size).
        popup_height: i32,
    }
}

token_group! {
    /// The Settings dialog (`SettingsDialog`, `SettingsEditor`,
    /// `SettingsTreeView`, `ConfigurableEditor`) in a `DialogWrapper` of
    /// the `COMPACT` style.
    SettingsTokens {
        /// `SettingsDialog`: the root pane's minimum size, 900×700.
        dialog_size: IjSize,
        /// The dialog title bar: `CustomHeader` `HEADER_HEIGHT_NORMAL` 40,
        /// `HEADER_HEIGHT_COMPACT` 32 in compact mode.
        title_height: i32,
        /// `CustomHeader.H`: 12, the title bar's horizontal inset.
        title_inset: i32,
        /// `SidePanel.background`, default `JBColor(0xE6EBF0, 0x3E434C)`
        /// (`UIUtil.SIDE_PANEL_BACKGROUND`): behind the search field and the
        /// tree.
        side_panel_background: IjColor,
        /// `SettingsEditor`: `SPLITTER_PROPORTION_DEFAULT_VALUE`, 0.2 of the
        /// width for the tree.
        side_panel_proportion: f32,
        /// The tree's minimum width, which the splitter's
        /// `HONOR_THE_FIRST_MIN_SIZE` strategy keeps: the widest default
        /// node ("Build, Execution, Deployment") with its indent and the
        /// renderer's `empty(2, 10)` border, about 240.
        side_panel_min_width: i32,
        /// The search panel's `empty(7, 5, 6, 5)` (`SettingsEditor`).
        search_insets: IjInsets,
        /// The tree's `GradientViewport` top inset, 5 (`SettingsTreeView`).
        tree_top_inset: i32,
        /// The tree renderer's horizontal border, `empty(2, 10)`
        /// (`SettingsTreeView.MyRenderer`).
        tree_renderer_inset: i32,
        /// The banner's `empty(11, 6, 0, 10)` in the non-centered layout
        /// (`SettingsEditor.createHeaderPanel`).
        banner_insets: IjInsets,
        /// A breadcrumb's own horizontal padding: 10, which lines the first
        /// crumb up with the page content (`Breadcrumbs` crumb insets).
        crumb_inset: i32,
        /// The page content's `empty(11, 16, 16, 16)` (`ConfigurableEditor`).
        content_insets: IjInsets,
        /// `DialogWrapper.southPanelDivider`, then `OnePixelDivider.background`,
        /// default `JBColor.border()`: the line over the buttons.
        south_divider_color: IjColor,
        /// The south panel's `empty(8, 12)` in the `COMPACT` style
        /// (`DialogWrapper.createSouthPanel`).
        south_insets: IjInsets,
        /// `DialogWrapper.BASE_BUTTON_GAP`: 12 between button outlines.
        button_gap: i32,
        /// Kotlin UI DSL `SpacingConfiguration.verticalComponentGap`: 6.
        row_gap: i32,
        /// Kotlin UI DSL `verticalMediumGap`: 20, between groups.
        group_gap: i32,
        /// Kotlin UI DSL `horizontalSmallGap`: 6, after a row label.
        label_gap: i32,
        /// Kotlin UI DSL `horizontalDefaultGap`: 16, the indent of a group's
        /// rows under its title.
        group_indent: i32,
        /// The width of a combo box with `COLUMNS_SHORT` (18) columns of the
        /// label font: about 200.
        combo_width: i32,
        /// `Table.gridColor`, default `JBColor(0xF0F0F0, 0x2B2B2B)`: the
        /// keymap and plugins tables' row lines.
        grid_color: IjColor,
        /// `TableHeader.bottomSeparatorColor`, default the separator color.
        header_separator_color: IjColor,
        /// The tree side's width with the default proportion: the splitter's
        /// `HONOR_THE_FIRST_MIN_SIZE` keeps the tree at its preferred width,
        /// 256 in the 2026.3 dialog at Inter 13 (the line after it is at 256).
        side_panel_width: i32,
        /// The splitter and the south panel divider:
        /// `OnePixelDivider.background`, then the separator color.
        divider_color: IjColor,
        /// The search field's visible height: `TextField` preferred height 34
        /// less the 3px `DarculaTextBorder` focus insets on each side.
        search_field_height: i32,
        /// The focus ring room around text fields, combo boxes and buttons
        /// (`DarculaUIUtil.BW` 2 plus the 1px line): 3.
        control_outer_inset: i32,
        /// A settings tree row: the renderer's `empty(2, 10)` border, the
        /// label's `ipad(1, 0)` and a 19px line: 25.
        tree_row_height: i32,
        /// The tree's selection, `Tree.selectionBackground` (full width, not
        /// rounded, in `SettingsTreeView`).
        tree_selection_background: IjColor,
        /// `Tree.selectionInactiveBackground`.
        tree_selection_inactive_background: IjColor,
        /// Where the expand chevron starts: the renderer's left border 10
        /// plus the tree's 3px left inset.
        tree_chevron_inset: i32,
        /// Where a top-level node's text starts: 34.
        tree_text_inset: i32,
        /// `Tree.leftChildIndent` + `Tree.rightChildIndent` in the settings
        /// tree: 16 per level.
        tree_indent: i32,
        /// The project-level marker's distance from the tree's right edge:
        /// the renderer's right border 10 plus the scroll bar gutter 4.
        tree_marker_inset: i32,
        /// The project-level marker icon's size: `general/projectConfigurable`
        /// is drawn 9×9 (its file's size).
        tree_marker_size: i32,
        /// The banner row's height: 32 (`empty(11, 6, 0, 10)` around the
        /// breadcrumb and history toolbar, with the 21px toolbar).
        banner_height: i32,
        /// The breadcrumb's left edge, lined up with the page content: 16.
        banner_text_inset: i32,
        /// The history toolbar's right inset: 10 (`SettingsEditor` banner
        /// border).
        banner_toolbar_inset: i32,
        /// A page's top inset under the banner: `ConfigurableEditor` 11 plus
        /// the DSL panel's 1px top gap.
        page_top_inset: i32,
        /// A Kotlin UI DSL row holding a combo box or a text field: the 30px
        /// component plus its 1px visual padding.
        combo_row_height: i32,
        /// A combo box's visible height inside its focus room: 28.
        combo_height: i32,
        /// A non-editable combo box's fill: `ComboBox.nonEditableBackground`,
        /// then `ComboBox.background`, default the text field background.
        combo_background: IjColor,
        /// A Kotlin UI DSL row holding a text field: `TextField`'s preferred
        /// height 34, the 28px field inside the focus room (measured: such
        /// rows are 40 apart with `verticalComponentGap` 6 between them).
        text_field_row_height: i32,
        /// The selected radio button's dot: the expUI `radioSelected.svg`
        /// circle of radius 3, 6.
        radio_dot_size: i32,
        /// A row holding a check box: `CheckBox.iconSize` 18, the
        /// `CheckBox.borderInsets` 1 on each side and the 3px visual padding:
        /// 23.
        check_box_row_height: i32,
        /// The painted check box square inside its 18px icon: 16.
        check_box_size: i32,
        /// The check box square's arc: `CheckBox.arc`, default 4 (diameter).
        check_box_arc: i32,
        /// From the check box's left edge to its text: the DSL's
        /// `horizontalIndent` (icon 18, `textIconGap` 5, insets 1): 24.
        check_box_indent: i32,
        /// The unchecked box's fill: the icon palette's
        /// `Checkbox.Background.Default`, default the expUI `checkBox.svg`
        /// fill (white, 0x2B2D30).
        check_box_background: IjColor,
        /// The unchecked box's line, `Checkbox.Border.Default`, default
        /// (0xA8ADBD, 0x5A5D63).
        check_box_border_color: IjColor,
        /// The checked box's fill, `Checkbox.Background.Selected`, default
        /// 0x3574F0 (`checkBoxSelected.svg`).
        check_box_selected_background: IjColor,
        /// The check mark, `Checkbox.Foreground.Selected`, default white.
        check_box_selected_foreground: IjColor,
        /// `SpacingConfiguration.horizontalColumnsGap`: 60 between the two
        /// columns of a `twoColumnsRow`.
        columns_gap: i32,
        /// `SpacingConfiguration.verticalSmallGap` 8 less the 2px visual
        /// padding the rows already keep: the extra gap before the "Different
        /// tool window background" row.
        small_gap: i32,
        /// The gap above a comment (`ComponentPanelBuilder.computeCommentInsets`
        /// top 3 less the row's visual padding).
        comment_top_gap: i32,
        /// After a comment: `verticalCommentBottomGap` 2 plus the 2px visual
        /// padding of the next row.
        comment_bottom_gap: i32,
        /// A comment line: `UIUtil.FontSize.SMALL` text on a 16px line.
        comment_line_height: i32,
        /// Comments use `UIUtil.FontSize.SMALL`: one point under the label
        /// font in the New UI.
        comment_font_size_offset: i32,
        /// A group title row (`TitledSeparator`): 28.
        group_title_height: i32,
        /// Under a group title: `buttonGroupHeaderBottomGap` 2 plus 1.
        group_title_bottom_gap: i32,
        /// The gap between a group title's text and its line:
        /// `TitledSeparator.SEPARATOR_LEFT_INSET` 8.
        group_title_gap: i32,
        /// The help button's diameter: `HelpButton` 22 plus the 1px line.
        help_button_size: i32,
        /// The history toolbar's pinned button background
        /// (`ActionButton.pressedBackground`).
        pinned_background: IjColor,
        /// The Appearance page's combo boxes take their preferred widths
        /// (`AppearanceConfigurable`), measured in the 2026.3 dialog at
        /// Inter 13: Theme 193, Editor color scheme 194, the custom font 266,
        /// its size 86 and Main menu 233.
        theme_combo_width: i32,
        /// See [`Self::theme_combo_width`].
        scheme_combo_width: i32,
        /// See [`Self::theme_combo_width`].
        font_combo_width: i32,
        /// See [`Self::theme_combo_width`].
        size_combo_width: i32,
        /// See [`Self::theme_combo_width`].
        main_menu_combo_width: i32,
        /// The left column of the page's `twoColumnsRow`s, its widest cell
        /// ("Use project colors in main toolbar" with its check box): 277 at
        /// Inter 13 in 2026.3. The right column starts
        /// [`Self::columns_gap`] after it.
        two_columns_left_width: i32,
        /// Above the rows that follow the "UI Options" columns ("Main
        /// menu", "Background Image…"): `verticalSmallGap` 8 plus
        /// `verticalComponentGap` 6 plus the 1px visual padding.
        after_columns_gap: i32,
    }
}

impl Source<'_> {
    fn search_everywhere(&self) -> SearchEverywhereTokens {
        let popup_background = self.color(
            &["Popup.background"],
            self.color(&["List.background"], self.pick(0xFFFFFF, 0x3C3F41)),
        );
        let complex_header =
            self.insets("ComplexPopup.Header.insets", IjInsets::new(13, 20, 11, 15));
        SearchEverywhereTokens {
            min_width: 700,
            max_list_height: 600,
            header_background: self.color(&["ComplexPopup.Header.background"], popup_background),
            header_insets: self.insets(
                "SearchEverywhere.Header.insets",
                IjInsets::new(0, complex_header.left, 0, complex_header.right),
            ),
            separator_color: self.separator(),
            tab_height: self.int("TabbedPane.tabHeight", 32),
            tab_insets: self.insets("TabbedPane.tabInsets", IjInsets::new(0, 12, 0, 12)),
            tab_selection_height: self.int("TabbedPane.tabSelectionHeight", 3),
            tab_selection_arc: self.int("TabbedPane.tabSelectionArc", 0),
            tab_underline_color: self.color(
                &["TabbedPane.underlineColor", "TabbedPane.selectedColor"],
                IjColor::from_rgb_u32(0x4083C9),
            ),
            tab_hover_color: self
                .color(&["TabbedPane.hoverColor"], IjColor::from_rgb_u32(0xD9D9D9)),
            tab_foreground: self.color(&["TabbedPane.foreground"], self.label_foreground()),
            toolbar_insets: self.insets(
                "SearchEverywhere.Header.toolbarInsets",
                IjInsets::new(2, 18, 2, 9),
            ),
            text_field_border_insets: self.insets(
                "ComplexPopup.TextField.borderInsets",
                IjInsets::new(0, 12, 0, 12),
            ),
            text_field_input_insets: self.insets(
                "ComplexPopup.TextField.inputInsets",
                IjInsets::new(6, 2, 6, 2),
            ),
            text_field_min_height: 29,
            text_field_icon_gap: 5,
            text_field_info_foreground: self.color(
                &["SearchEverywhere.SearchField.infoForeground"],
                IjColor::from_rgb_u32(0x808080),
            ),
            list_separator_color: self.color(
                &["SearchEverywhere.List.separatorColor"],
                IjColor::from_rgb_u32(0xDCDCDC),
            ),
            list_title_foreground: self.color(
                &["SearchEverywhere.List.separatorForeground"],
                self.label_disabled_foreground(),
            ),
            list_title_font_size_offset: -2,
            more_insets: IjInsets::new(1, 7, 1, 7),
            multiple_contributors_limit: 15,
            single_contributor_limit: 30,
            header_height: 41,
            header_left_inset: 7,
            header_top_inset: 1,
            header_right_inset: 19,
            tab_pill_height: 28,
            tab_pill_arc: 10,
            tab_pill_padding: 11,
            tab_pill_gap: 3,
            tab_selected_background: self.color(
                &["SearchEverywhere.Tab.selectedBackground"],
                IjColor::from_rgb_u32(0xDEDEDE),
            ),
            tab_selected_foreground: self.color(
                &["SearchEverywhere.Tab.selectedForeground"],
                IjColor::from_rgb_u32(0x000000),
            ),
            tab_selected_border: self.pick(0xA7C5FF, 0x2E4D89),
            toolbar_gap: 4,
            field_insets: IjInsets::new(5, 7, 0, 7),
            field_height: 33,
            field_focus_color: self.focus_color(),
            field_focus_width: self.int("Component.focusWidth", 2),
            field_arc: self.int("Component.arc", 8),
            field_padding: 9,
            field_background: popup_background,
            list_top_gap: 9,
            list_background: popup_background,
            shortcut_font_size_offset: -1,
            footer_background: self.color(
                &[
                    "SearchEverywhere.Advertiser.background",
                    "ComplexPopup.Header.background",
                ],
                popup_background,
            ),
            footer_foreground: self.color(
                &[
                    "SearchEverywhere.Advertiser.foreground",
                    "Label.infoForeground",
                ],
                self.pick(0x787878, 0x8C8C8C),
            ),
            footer_height: 32,
            footer_padding: 10,
            footer_right_padding: 16,
            footer_font_size_offset: -1,
            footer_text_max_length: 80,
            text_icon_gap: 2,
            text_trailing_inset: 7,
            switch_right_inset: 2,
            popup_height: 600,
        }
    }

    fn settings(&self) -> SettingsTokens {
        let separator = self.separator();
        SettingsTokens {
            dialog_size: IjSize::new(900, 700),
            title_height: self.density.pick(40, 32),
            title_inset: 12,
            side_panel_background: self
                .color(&["SidePanel.background"], self.pick(0xE6EBF0, 0x3E434C)),
            side_panel_proportion: 0.2,
            side_panel_min_width: 240,
            search_insets: IjInsets::new(7, 5, 6, 5),
            tree_top_inset: 5,
            tree_renderer_inset: 10,
            banner_insets: IjInsets::new(11, 6, 0, 10),
            crumb_inset: 10,
            content_insets: IjInsets::new(11, 16, 16, 16),
            south_divider_color: self.color(
                &[
                    "DialogWrapper.southPanelDivider",
                    "OnePixelDivider.background",
                ],
                self.border(),
            ),
            south_insets: IjInsets::new(8, 12, 8, 12),
            button_gap: 12,
            row_gap: 6,
            group_gap: 20,
            label_gap: 6,
            group_indent: 16,
            combo_width: 200,
            grid_color: self.color(&["Table.gridColor"], self.pick(0xF0F0F0, 0x2B2B2B)),
            header_separator_color: self.color(&["TableHeader.bottomSeparatorColor"], separator),
            side_panel_width: 256,
            divider_color: self.color(&["OnePixelDivider.background"], separator),
            search_field_height: 28,
            control_outer_inset: 3,
            tree_row_height: 25,
            tree_selection_background: self.color(
                &["Tree.selectionBackground", "List.selectionBackground"],
                self.pick(0xD5E1FF, 0x2E436E),
            ),
            tree_selection_inactive_background: self.color(
                &[
                    "Tree.selectionInactiveBackground",
                    "List.selectionInactiveBackground",
                ],
                self.pick(0xDADADA, 0x393B40),
            ),
            tree_chevron_inset: 13,
            tree_text_inset: 34,
            tree_indent: 16,
            tree_marker_inset: 14,
            tree_marker_size: 9,
            banner_height: 32,
            banner_text_inset: 16,
            banner_toolbar_inset: 10,
            page_top_inset: 12,
            combo_row_height: 31,
            combo_height: 28,
            combo_background: self.color(
                &["ComboBox.nonEditableBackground", "ComboBox.background"],
                self.text_field_background(),
            ),
            check_box_row_height: 23,
            text_field_row_height: 34,
            radio_dot_size: 6,
            check_box_size: 16,
            check_box_arc: 6,
            check_box_indent: 24,
            check_box_background: self
                .icon_palette_color("Checkbox.Background.Default", self.pick(0xFFFFFF, 0x2B2D30)),
            check_box_border_color: self
                .icon_palette_color("Checkbox.Border.Default", self.pick(0xA8ADBD, 0x5A5D63)),
            check_box_selected_background: self.icon_palette_color(
                "Checkbox.Background.Selected",
                IjColor::from_rgb_u32(0x3574F0),
            ),
            check_box_selected_foreground: self.icon_palette_color(
                "Checkbox.Foreground.Selected",
                IjColor::from_rgb_u32(0xFFFFFF),
            ),
            columns_gap: 60,
            small_gap: 6,
            comment_top_gap: 3,
            comment_bottom_gap: 4,
            comment_line_height: 16,
            comment_font_size_offset: -1,
            group_title_height: 28,
            group_title_bottom_gap: 3,
            group_title_gap: 8,
            help_button_size: 23,
            pinned_background: self.color(
                &["ActionButton.pressedBackground"],
                self.pick(0xCFCFCF, 0x5C6164),
            ),
            theme_combo_width: 193,
            scheme_combo_width: 194,
            font_combo_width: 266,
            size_combo_width: 86,
            main_menu_combo_width: 233,
            two_columns_left_width: 277,
            after_columns_gap: 15,
        }
    }
}

impl Source<'_> {
    fn terminal(&self) -> TerminalTokens {
        let scheme_color = |key: &str| self.scheme.and_then(|scheme| scheme.color(key));
        let foreground_of = |key: &str| {
            self.scheme
                .and_then(|scheme| scheme.attributes(key))
                .and_then(|attributes| attributes.foreground())
        };
        // The defaults are the Default and Darcula schemes' values in
        // `platform/platform-resources/src/DefaultColorSchemesManager.xml`.
        let ansi_keys: [(&str, u32, u32); 16] = [
            ("CONSOLE_BLACK_OUTPUT", 0x000000, 0x000000),
            ("CONSOLE_RED_OUTPUT", 0xCE0505, 0xF0524F),
            ("CONSOLE_GREEN_OUTPUT", 0x3C7C3C, 0x5C962C),
            ("CONSOLE_YELLOW_OUTPUT", 0x9C8D00, 0xA68A0D),
            ("CONSOLE_BLUE_OUTPUT", 0x1414C8, 0x3993D4),
            ("CONSOLE_MAGENTA_OUTPUT", 0x8E108E, 0xA771BF),
            ("CONSOLE_CYAN_OUTPUT", 0x0E7C7C, 0x00A3A3),
            ("CONSOLE_GRAY_OUTPUT", 0x808080, 0x808080),
            ("CONSOLE_DARKGRAY_OUTPUT", 0x656565, 0x595959),
            ("CONSOLE_RED_BRIGHT_OUTPUT", 0xFF2D2D, 0xFF4050),
            ("CONSOLE_GREEN_BRIGHT_OUTPUT", 0x5CB85C, 0x4FC414),
            ("CONSOLE_YELLOW_BRIGHT_OUTPUT", 0xE0C300, 0xE5BF00),
            ("CONSOLE_BLUE_BRIGHT_OUTPUT", 0x5C5CFF, 0x1FB0FF),
            ("CONSOLE_MAGENTA_BRIGHT_OUTPUT", 0xFF40FF, 0xED7EED),
            ("CONSOLE_CYAN_BRIGHT_OUTPUT", 0x0ECFCF, 0x00E5E5),
            ("CONSOLE_WHITE_OUTPUT", 0xFFFFFF, 0xFFFFFF),
        ];
        let ansi = ansi_keys
            .map(|(key, light, dark)| foreground_of(key).unwrap_or(self.pick(light, dark)));
        let block_keys = [
            "BLOCK_TERMINAL_BLACK",
            "BLOCK_TERMINAL_RED",
            "BLOCK_TERMINAL_GREEN",
            "BLOCK_TERMINAL_YELLOW",
            "BLOCK_TERMINAL_BLUE",
            "BLOCK_TERMINAL_MAGENTA",
            "BLOCK_TERMINAL_CYAN",
            "BLOCK_TERMINAL_WHITE",
            "BLOCK_TERMINAL_BLACK_BRIGHT",
            "BLOCK_TERMINAL_RED_BRIGHT",
            "BLOCK_TERMINAL_GREEN_BRIGHT",
            "BLOCK_TERMINAL_YELLOW_BRIGHT",
            "BLOCK_TERMINAL_BLUE_BRIGHT",
            "BLOCK_TERMINAL_MAGENTA_BRIGHT",
            "BLOCK_TERMINAL_CYAN_BRIGHT",
            "BLOCK_TERMINAL_WHITE_BRIGHT",
        ];
        let foreground = foreground_of("CONSOLE_NORMAL_OUTPUT")
            .or_else(|| self.scheme.and_then(|scheme| scheme.default_foreground()))
            .unwrap_or(self.pick(0x000000, 0xBBBBBB));
        TerminalTokens {
            insets: IjInsets::new(6, 13, 6, 12),
            line_spacing: 1.0,
            font_size: EDITOR_FONT_SIZE,
            cursor_thickness: 2,
            scrollbar_thumb_width: 7,
            console_unwrapped_columns: 500,
            background: scheme_color("CONSOLE_BACKGROUND_KEY")
                .or_else(|| self.scheme.and_then(|scheme| scheme.default_background()))
                .unwrap_or(self.pick(0xFFFFFF, 0x2B2B2B)),
            foreground,
            error_output: foreground_of("CONSOLE_ERROR_OUTPUT")
                .unwrap_or(self.pick(0x7F0000, 0xFF6B68)),
            system_output: foreground_of("CONSOLE_SYSTEM_OUTPUT").unwrap_or(foreground),
            user_input: foreground_of("CONSOLE_USER_INPUT")
                .unwrap_or(self.pick(0x007F00, 0x7F7F00)),
            selection_background: scheme_color("SELECTION_BACKGROUND")
                .unwrap_or(self.pick(0xA6D2FF, 0x214283)),
            selection_foreground: scheme_color("SELECTION_FOREGROUND"),
            cursor: scheme_color("CARET_COLOR").unwrap_or(foreground),
            // `ScrollBar.Transparent.thumbColor` as `JBColor(0x33737373, 0x47A6A6A6)`.
            scrollbar_thumb: scheme_color("ScrollBar.Transparent.thumbColor")
                .unwrap_or(self.pick_argb(0x3373_7373, 0x47A6_A6A6)),
            ansi,
            block_ansi: std::array::from_fn(|index| {
                foreground_of(block_keys[index]).unwrap_or(ansi[index])
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loader::ThemeLoader;
    use crate::scheme::SchemeLoader;
    use crate::value::IjOs;

    fn hex(text: &str) -> IjColor {
        IjColor::parse_hex(text).unwrap()
    }

    fn tokens(id: &str, density: IjDensity) -> IjTokens {
        let theme = ThemeLoader::builtin_for(IjOs::Linux).load(id).unwrap();
        let scheme = theme
            .editor_scheme()
            .map(|name| SchemeLoader::builtin_for(IjOs::Linux).load(name).unwrap());
        IjTokens::resolve(&theme, scheme.as_ref(), density)
    }

    fn dark() -> IjTokens {
        tokens("Islands Dark", IjDensity::Default)
    }

    fn dark_compact() -> IjTokens {
        tokens("Islands Dark", IjDensity::Compact)
    }

    #[test]
    fn main_toolbar_follows_custom_header_and_the_theme() {
        let (default, compact) = (dark(), dark_compact());
        assert!(default.is_dark());
        assert_eq!(default.density(), IjDensity::Default);
        assert_eq!(default.main_window().background(), hex("#26282C"));

        let toolbar = default.main_toolbar();
        assert_eq!(toolbar.height(), 40);
        assert_eq!(toolbar.background(), hex("#26282C"));
        // Not in any theme file: the JBUI defaults.
        assert_eq!(toolbar.button_size(), IjSize::new(30, 30));
        assert_eq!(toolbar.button_icon_size(), 20);
        assert_eq!(toolbar.button_arc(), 12);
        assert_eq!(toolbar.button_insets(), IjInsets::new(6, 5, 4, 5));
        assert_eq!(toolbar.window_button_size(), IjSize::new(40, 40));
        // "MainToolbar.borderColor" is "transparent" (#191A1C00).
        assert_eq!(toolbar.border_color().alpha(), 0);

        let toolbar = compact.main_toolbar();
        assert_eq!(toolbar.height(), 32);
        assert_eq!(toolbar.button_size(), IjSize::new(26, 26));
        assert_eq!(toolbar.button_icon_size(), 16);
        assert_eq!(toolbar.button_arc(), 8);
        assert_eq!(toolbar.button_insets(), IjInsets::new(3, 4, 3, 4));
    }

    #[test]
    fn stripe_and_tool_window_tokens() {
        let (default, compact) = (dark(), dark_compact());
        let stripe = default.stripe_toolbar();
        assert_eq!(stripe.button_size(), IjSize::new(37, 40));
        assert_eq!(stripe.button_icon_size(), 20);
        assert_eq!(stripe.left_icon_padding(), IjInsets::new(5, 5, 5, 2));
        assert_eq!(stripe.button_arc(), 12);
        assert_eq!(stripe.background(), hex("#26282C"));
        assert_eq!(stripe.button_selected_background(), hex("#3871E1"));
        assert_eq!(stripe.button_selected_foreground(), hex("#FFFFFF"));
        assert_eq!(compact.stripe_toolbar().button_size(), IjSize::new(32, 32));
        assert_eq!(compact.stripe_toolbar().button_icon_size(), 16);
        assert_eq!(compact.stripe_toolbar().button_arc(), 8);

        let tool_window = default.tool_window();
        // Only "ToolWindow.Header.height.compact" is in the theme files.
        assert_eq!(tool_window.header_height(), 41);
        assert_eq!(compact.tool_window().header_height(), 31);
        assert_eq!(tool_window.background(), hex("#191A1C"));
        assert_eq!(tool_window.header_background(), hex("#191A1C"));
        assert_eq!(tool_window.header_border_color(), hex("#26282C"));
        assert_eq!(
            tool_window.header_label_insets(),
            IjInsets::new(0, 12, 0, 16)
        );
    }

    #[test]
    fn editor_tabs_height_comes_from_the_tab_insets() {
        let (default, compact) = (dark(), dark_compact());
        let tabs = default.editor_tabs();
        // "EditorTabs.tabInsets": "-6,8,-6,8" -> 28 + 6 + 6.
        assert_eq!(tabs.tab_insets(), IjInsets::new(-6, 8, -6, 8));
        assert_eq!(tabs.height(), 40);
        assert_eq!(tabs.shape_height(), 28);
        assert_eq!(tabs.shape_arc(), 12);
        assert_eq!(tabs.background(), hex("#191A1C"));
        assert_eq!(tabs.selected_background(), hex("#233558"));
        assert_eq!(tabs.selected_border_color(), hex("#2E4D89"));
        assert_eq!(tabs.selected_inactive_background(), hex("#26282C"));
        assert_eq!(tabs.underline_height(), 4);
        assert_eq!(tabs.underline_arc(), 4);
        assert_eq!(tabs.unselected_alpha(), 0.75);

        let tabs = compact.editor_tabs();
        // "EditorTabs.tabInsets.compact": "-2,6,-2,4" -> 28 + 2 + 2.
        assert_eq!(tabs.height(), 32);
        assert_eq!(tabs.shape_height(), 24);
        assert_eq!(tabs.shape_horizontal_offset(), 2);
        assert_eq!(tabs.underline_height(), 3);
    }

    #[test]
    fn island_and_status_bar_tokens() {
        let (default, compact) = (dark(), dark_compact());
        let island = default.island();
        assert!(island.enabled());
        assert_eq!(island.arc(), 20);
        assert_eq!(island.border_width(), 6);
        assert_eq!(island.border_arc_length(), 14);
        assert_eq!(island.border_color(), hex("#191A1C"));
        assert_eq!(island.inactive_alpha(), 0.56);
        assert_eq!(island.empty_gap(), 4);
        assert_eq!(island.tool_window_insets(), IjInsets::uniform(3));
        assert_eq!(island.editor_insets(), IjInsets::uniform(2));
        assert_eq!(compact.island().arc(), 16);
        assert_eq!(compact.island().border_width(), 4);

        let status_bar = default.status_bar();
        assert_eq!(status_bar.background(), hex("#26282C"));
        assert_eq!(status_bar.top_border_width(), 0);
        assert_eq!(status_bar.widget_insets(), IjInsets::new(6, 8, 6, 8));
        assert_eq!(status_bar.height(16), 28);
        // An icon-only bar never gets shorter than the 20px minimum.
        assert_eq!(status_bar.height(4), 20);
        let status_bar = compact.status_bar();
        assert_eq!(status_bar.widget_insets(), IjInsets::new(4, 8, 3, 8));
        assert_eq!(status_bar.height(16), 23);

        // The classic Darcula theme has no islands.
        assert!(!tokens("Darcula", IjDensity::Default).island().enabled());
    }

    #[test]
    fn rows_popups_and_controls() {
        let (default, compact) = (dark(), dark_compact());
        let list = default.list();
        assert_eq!(list.row_height(), 24);
        assert_eq!(compact.list().row_height(), 22);
        // Wildcards: "*.selectionBackground" and friends.
        assert_eq!(list.background(), hex("#191A1C"));
        assert_eq!(list.selection_background(), hex("#2A4371"));
        assert_eq!(list.selection_inactive_background(), hex("#33353B"));
        assert_eq!(list.hover_background(), hex("#FFFFFF10"));
        assert_eq!(list.content_insets(), IjInsets::new(4, 0, 4, 0));

        let tree = default.tree();
        assert_eq!(tree.row_height(), 24);
        assert_eq!(compact.tree().row_height(), 22);
        assert_eq!(tree.content_insets(), IjInsets::new(4, 12, 4, 12));
        assert_eq!(compact.tree().content_insets(), IjInsets::new(2, 8, 2, 8));
        assert_eq!(
            (tree.left_child_indent(), tree.right_child_indent()),
            (7, 11)
        );
        assert_eq!(tree.selection_arc(), 8);

        let popup = default.popup();
        assert_eq!(popup.background(), hex("#26282C"));
        assert_eq!(popup.border_color(), hex("#33353B"));
        assert_eq!(popup.corner_radius(), 8);
        assert_eq!(popup.header_insets(), IjInsets::new(12, 10, 10, 10));
        assert_eq!(compact.popup().header_insets(), IjInsets::new(8, 10, 8, 10));

        let button = default.button();
        assert_eq!(button.arc(), 8);
        assert_eq!(button.minimum_size(), IjSize::new(72, 28));
        assert_eq!(compact.button().minimum_size(), IjSize::new(72, 24));
        assert_eq!(button.default_background(), hex("#3871E1"));
        assert_eq!(button.default_foreground(), hex("#FFFFFF"));
        assert_eq!(button.border_color(), hex("#40434A"));

        let component = default.component();
        assert_eq!(component.arc(), 8);
        assert_eq!(compact.component().arc(), 6);
        assert_eq!(component.focus_width(), 2);
        assert_eq!(component.focus_color(), hex("#3871E1"));
        assert_eq!(component.border_color(), hex("#40434A"));

        assert_eq!(default.text().foreground(), hex("#D1D3D9"));
        assert_eq!(default.text().info_foreground(), hex("#73767C"));
        assert_eq!(default.tooltip().background(), hex("#33353B"));
        assert_eq!(default.tooltip().corner_radius(), 6);
        assert_eq!(default.separator().color(), hex("#33353B"));
        assert_eq!(default.notification().background(), hex("#33353B"));
        assert_eq!(default.banner().arc(), 12);
        assert_eq!(compact.banner().arc(), 8);
    }

    #[test]
    fn scrollbar_prefers_the_scheme_then_the_theme_then_the_default() {
        // The Darcula scheme, parent of Islands Dark, says
        // <option name="ScrollBar.thumbColor" value="a6a6a647"/>.
        assert_eq!(dark().scrollbar().thumb_color(), hex("#A6A6A647"));
        assert_eq!(dark().scrollbar().thickness(), 10);
        // The Default scheme, parent of Light, says "73737333".
        let light = tokens("Islands Light", IjDensity::Default);
        assert_eq!(light.scrollbar().thumb_color(), hex("#73737333"));

        // Without a scheme the theme key decides: "#80808059" in the dark
        // theme chain.
        let theme = ThemeLoader::builtin_for(IjOs::Linux)
            .load("Islands Dark")
            .unwrap();
        let no_scheme = IjTokens::resolve(&theme, None, IjDensity::Default);
        assert_eq!(no_scheme.scrollbar().thumb_color(), hex("#80808059"));

        // With neither, ScrollBarPainter's ARGB default 0x47A6A6A6.
        let bare = ThemeLoader::new(IjOs::Linux)
            .with_source("Darcula", r#"{"name": "Bare", "dark": true}"#)
            .load("Darcula")
            .unwrap();
        let bare = IjTokens::resolve(&bare, None, IjDensity::Default);
        assert_eq!(bare.scrollbar().thumb_color(), hex("#A6A6A647"));
    }

    #[test]
    fn islands_light_tokens() {
        let light = tokens("Islands Light", IjDensity::Default);
        assert!(!light.is_dark());
        // "main-window-bg" -> "layer-0-bg" -> "gray-150".
        assert_eq!(light.main_window().background(), hex("#E9EAEE"));
        // "*.background": "dialog-bg" -> "layer-1-bg" -> "gray-160".
        assert_eq!(light.list().background(), hex("#F7F8F9"));
        assert_eq!(light.component().panel_background(), hex("#F7F8F9"));
        assert_eq!(light.island().arc(), 20);
        assert_eq!(light.stripe_toolbar().button_size(), IjSize::new(37, 40));
        assert_eq!(light.editor_tabs().height(), 40);
        assert_eq!(light.main_toolbar().height(), 40);
    }

    #[test]
    fn defaults_apply_when_a_theme_defines_nothing() {
        let theme = ThemeLoader::new(IjOs::Linux)
            .with_source("Darcula", r#"{"name": "Bare", "dark": true}"#)
            .load("Darcula")
            .unwrap();
        let bare = IjTokens::resolve(&theme, None, IjDensity::Default);
        assert_eq!(bare.tool_window().header_height(), 41);
        assert_eq!(bare.stripe_toolbar().button_size(), IjSize::new(40, 40));
        // JBUI `EditorTabs.tabInsets`: insets(-7, 8) -> 28 + 14.
        assert_eq!(bare.editor_tabs().height(), 42);
        assert_eq!(bare.list().row_height(), 24);
        assert_eq!(bare.component().arc(), 5);
        assert_eq!(bare.button().arc(), 6);
        assert_eq!(bare.status_bar().top_border_width(), 1);
        // `JBColor(0x3875D6, 0x2F65CA)`, dark side.
        assert_eq!(bare.list().selection_background(), hex("#2F65CA"));
        // `putDefaultsIfAbsent` in UIThemeBean.kt.
        assert_eq!(bare.editor_tabs().underline_arc(), 4);
        assert_eq!(
            bare.stripe_toolbar().button_selected_background(),
            hex("#3573F0")
        );
        assert!(!bare.island().enabled());
    }
    #[test]
    fn code_editor_defaults() {
        let dark = dark().code_editor;
        assert_eq!(dark.font_size(), 13);
        assert_eq!(dark.right_margin_columns(), 120);
        assert_eq!(dark.gutter_gap_after_line_numbers(), 4);
        assert_eq!(dark.breakpoint_color(), hex("#DB5C5C"));
        // `editor.caret.width=2`: the New UI's thick caret.
        assert_eq!(dark.caret_width(), 2);
        assert_eq!(dark.caret_blink_period_ms(), 500);
        let islands_dark = tokens("Islands Dark", IjDensity::Default);
        // `IslandSchemeDark.xml` sets `LOOKUP_COLOR` and `DOCUMENTATION_COLOR`.
        assert_eq!(islands_dark.completion_popup().background(), hex("#27282B"));
        assert_eq!(islands_dark.documentation().background(), hex("#27282B"));
        assert_eq!(islands_dark.completion_popup().max_visible_rows(), 11);
        let light = tokens("Islands Light", IjDensity::Default).code_editor;
        assert_eq!(light.fold_icon_color(), hex("#A8ADBD"));
    }

    #[test]
    fn project_color_and_empty_editor_text() {
        let dark = dark();
        let colors = dark.project_color();
        assert_eq!(colors.gradient_width(), 600);
        assert_eq!(colors.gradient_height(), 300);
        assert_eq!(colors.gradient_starts()[0], hex("#664832"));
        assert_eq!(colors.avatar_starts()[0], hex("#E08855"));
        assert_eq!(colors.avatar_ends()[0], hex("#E9806F"));
        let editor = dark.editor();
        assert_eq!(editor.empty_text_font_size(), 16);
        assert_eq!(
            editor.empty_text_foreground(),
            dark.text().info_foreground()
        );
    }

    #[test]
    fn file_status_colors_come_from_the_scheme() {
        // The Islands Dark scheme overrides Darcula's file-status colors.
        let dark = *dark().file_status();
        assert_eq!(dark.ignored(), hex("#D69A6B"));
        assert_eq!(dark.modified(), hex("#70AEFF"));
        assert_eq!(dark.added(), hex("#73BD79"));
        // The New UI Light scheme overrides Default's ignored color.
        let light = *tokens("Islands Light", IjDensity::Default).file_status();
        assert_eq!(light.ignored(), hex("#8C4F00"));
    }
}
