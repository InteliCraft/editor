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
        /// `Toolbar.mainToolbarButtonInsets`).
        button_insets: IjInsets,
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
        /// The empty editor hints ("Search Everywhere Double Shift"):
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
    button: ButtonTokens,
    component: ComponentTokens,
    text: TextTokens,
    action_button: ActionButtonTokens,
    tooltip: TooltipTokens,
    separator: SeparatorTokens,
    scrollbar: ScrollbarTokens,
    notification: NotificationTokens,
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
            list: source.list(),
            tree: source.tree(),
            popup: source.popup(),
            button: source.button(),
            component: source.component(),
            text: source.text(),
            action_button: source.action_button(),
            tooltip: source.tooltip(),
            separator: source.separator_tokens(),
            scrollbar: source.scrollbar_tokens(),
            notification: source.notification(),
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
    }
}

impl Source<'_> {
    fn main_window(&self) -> MainWindowTokens {
        MainWindowTokens {
            background: self.color(&["MainWindow.background"], self.panel_background()),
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
        }
    }

    fn stripe_toolbar(&self, tool_window: &ToolWindowTokens) -> StripeToolbarTokens {
        StripeToolbarTokens {
            background: self.color(&["ToolWindow.Stripe.background"], tool_window.background),
            border_color: self.color(&["ToolWindow.Stripe.borderColor"], self.border()),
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
