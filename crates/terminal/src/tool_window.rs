//! [`TerminalToolWindow`]: the Terminal tool window's content, with its
//! tabs in the header as in IntelliJ's reworked terminal
//! (`TerminalToolWindowFactory`, `TerminalToolWindowTabsManager`).

use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    IntoElement, Render, SharedString, Subscription, TestSupportExt as _, Window, div,
};
use ij_assets::{IjIcon, icons};
use ij_theme::{ActiveIjTheme as _, ij_px, ij_radius};
use ij_ui::ActionButton;

use crate::shell::TerminalOptions;
use crate::view::{TerminalEvent, TerminalHandle, TerminalView};

gpui_kit::actions!(
    terminal,
    [
        /// Opens a terminal tab (`Terminal.NewTab`).
        NewTab,
        /// Closes the selected terminal tab (`Terminal.CloseTab`).
        CloseTab,
    ]
);

/// The name of a tab until the user or the application renames it
/// (`TerminalOptionsProvider.tabName`).
pub const DEFAULT_TAB_NAME: &str = "Local";

/// What the [`TerminalToolWindow`] asks of its host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TerminalToolWindowEvent {
    /// Hide the tool window: its Hide button was clicked, or its last tab
    /// closed.
    Hide,
}

/// The title of a tab: the application's title (OSC 0/2) while a command is
/// running, otherwise the tab's own name. This is IntelliJ's default,
/// "Show application title: when command is running"
/// (`TerminalTitleUtils.buildSettingsAwareTitle`).
pub fn tab_title(name: &str, application_title: Option<&str>, command_running: bool) -> String {
    match application_title.map(str::trim) {
        Some(title) if command_running && !title.is_empty() => title.to_string(),
        _ => name.to_string(),
    }
}

/// `name`, or `name (2)`, `name (3)`, … when taken
/// (`TerminalTitleUtils.createDefaultTabName`).
pub fn unique_tab_name(name: &str, taken: &[SharedString]) -> String {
    let is_free = |candidate: &str| !taken.iter().any(|other| other.as_ref() == candidate);
    if is_free(name) {
        return name.to_string();
    }
    (2..)
        .map(|number| format!("{name} ({number})"))
        .find(|candidate| is_free(candidate))
        .unwrap_or_else(|| name.to_string())
}

struct Tab {
    id: u64,
    name: SharedString,
    view: TerminalHandle,
    _subscription: Subscription,
}

/// The Terminal tool window: a header with the tabs, New Tab, Options and
/// Hide, over the selected tab's terminal.
///
/// It starts without tabs and opens the first one when it is first shown,
/// so no shell runs before the user opens the tool window. A shell that
/// exits closes its tab; closing the last tab emits
/// [`TerminalToolWindowEvent::Hide`].
pub struct TerminalToolWindow {
    options: TerminalOptions,
    tabs: Vec<Tab>,
    active: Option<u64>,
    next_id: u64,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<TerminalToolWindowEvent> for TerminalToolWindow {}

impl Focusable for TerminalToolWindow {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TerminalToolWindow {
    /// A tool window whose tabs run `options`.
    pub fn new(options: TerminalOptions, window: &mut Window, cx: &mut Context<Self>) -> Self {
        crate::view::init(cx);
        let focus = cx.focus_handle();
        // Focus given to the tool window goes to its terminal.
        let forward = cx.on_focus(&focus, window, |this, window, cx| {
            this.focus_active(window, cx);
        });
        Self {
            options,
            tabs: Vec::new(),
            active: None,
            next_id: 0,
            focus,
            _subscriptions: vec![forward],
        }
    }

    /// The number of tabs.
    pub fn tab_count(&self) -> usize {
        self.tabs.len()
    }

    /// The titles of the tabs, as the header shows them.
    pub fn tab_titles(&self, cx: &App) -> Vec<SharedString> {
        self.tabs.iter().map(|tab| Self::title(tab, cx)).collect()
    }

    /// The position of the selected tab.
    pub fn active_tab(&self) -> Option<usize> {
        self.tabs.iter().position(|tab| Some(tab.id) == self.active)
    }

    /// The terminal of the selected tab.
    pub fn active_terminal(&self) -> Option<&Entity<TerminalView>> {
        self.active_tab().map(|ix| &self.tabs[ix].view)
    }

    /// The terminal of the tab at `index`.
    pub fn terminal(&self, index: usize) -> Option<&Entity<TerminalView>> {
        self.tabs.get(index).map(|tab| &tab.view)
    }

    fn title(tab: &Tab, cx: &App) -> SharedString {
        let view = tab.view.read(cx);
        tab_title(
            &tab.name,
            view.application_title().as_deref(),
            view.is_command_running(),
        )
        .into()
    }

    /// Opens a tab running the shell and selects it.
    pub fn new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<TerminalView> {
        let options = self.options.clone();
        let view = cx.new(|cx| TerminalView::new(options, window, cx));
        self.add_tab(view.clone(), window, cx);
        view
    }

    /// Opens a tab without a process, showing what is fed to it. For
    /// fixtures and previews.
    pub fn new_detached_tab(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TerminalView> {
        let view = cx.new(|cx| TerminalView::detached(window, cx));
        self.add_tab(view.clone(), window, cx);
        view
    }

    fn add_tab(&mut self, view: TerminalHandle, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.next_id;
        self.next_id += 1;
        let taken: Vec<SharedString> = self.tabs.iter().map(|tab| tab.name.clone()).collect();
        let subscription = cx.subscribe_in(
            &view,
            window,
            move |this, _, event: &TerminalEvent, window, cx| match event {
                TerminalEvent::TitleChanged => cx.notify(),
                // As IntelliJ: the tab of a shell that exited closes.
                TerminalEvent::Exited(_) | TerminalEvent::CloseRequested => {
                    this.close_tab_id(id, window, cx);
                }
                TerminalEvent::NewTabRequested => {
                    this.new_tab(window, cx);
                }
                _ => {}
            },
        );
        self.tabs.push(Tab {
            id,
            name: unique_tab_name(DEFAULT_TAB_NAME, &taken).into(),
            view,
            _subscription: subscription,
        });
        let had_focus = self.focus.contains_focused(window, cx);
        self.active = Some(id);
        if had_focus {
            self.focus_active(window, cx);
        }
        cx.notify();
    }

    /// Selects the tab at `index`.
    pub fn activate_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(index) else {
            return;
        };
        self.active = Some(tab.id);
        self.focus_active(window, cx);
        cx.notify();
    }

    /// Closes the tab at `index`, ending its shell.
    pub fn close_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.tabs.get(index).map(|tab| tab.id) {
            self.close_tab_id(id, window, cx);
        }
    }

    fn close_tab_id(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.tabs.iter().position(|tab| tab.id == id) else {
            return;
        };
        let had_focus = self.focus.contains_focused(window, cx);
        self.tabs.remove(index);
        if self.active == Some(id) {
            // The neighbor takes over: the next tab, else the previous.
            let neighbor = index.min(self.tabs.len().saturating_sub(1));
            self.active = self.tabs.get(neighbor).map(|tab| tab.id);
            if had_focus {
                self.focus_active(window, cx);
            }
        }
        if self.tabs.is_empty() {
            cx.emit(TerminalToolWindowEvent::Hide);
        }
        cx.notify();
    }

    fn focus_active(&self, window: &mut Window, cx: &mut App) {
        if let Some(view) = self.active_terminal() {
            let focus = view.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
        }
    }

    fn render_tab(&self, tab: &Tab, active: bool, cx: &mut Context<Self>) -> AnyElement {
        let tokens = *cx.ij_tokens().tool_window();
        let terminal = *cx.ij_tokens().terminal();
        let insets = tokens.header_tab_insets();
        let selected = Some(tab.id) == self.active;
        let underline = if active {
            tokens.header_tab_underline_color()
        } else {
            tokens.header_tab_inactive_underline_color()
        };
        let hover = tokens.header_tab_hover_background();
        let id = tab.id;
        let close_group = SharedString::from(format!("terminal-tab-close-{id}"));
        let close_size = ij_px(terminal.tab_close_size(), cx);
        div()
            .id(SharedString::from(format!("terminal-tab-{id}")))
            .test_support()
            .relative()
            .h_full()
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .gap(ij_px(terminal.tab_close_gap(), cx))
            .pl(ij_px(insets.left, cx))
            .pr(ij_px(insets.right, cx))
            .when(!selected, |this| this.hover(|style| style.bg(hover)))
            .on_click(cx.listener(move |this, _, window, cx| {
                if let Some(index) = this.tabs.iter().position(|tab| tab.id == id) {
                    this.activate_tab(index, window, cx);
                }
            }))
            .child(Self::title(tab, cx))
            .child(
                // `closeSmall`, and `closeSmallHovered` under the pointer.
                div()
                    .id(close_group.clone())
                    .test_support()
                    .group(close_group.clone())
                    .relative()
                    .flex_none()
                    .size(close_size)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.close_tab_id(id, window, cx);
                    }))
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .group_hover(close_group.clone(), |style| style.invisible())
                            .child(IjIcon::new(icons::general::CLOSE_SMALL)),
                    )
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .invisible()
                            .group_hover(close_group, |style| style.visible())
                            .child(IjIcon::new(icons::general::CLOSE_SMALL_HOVERED)),
                    ),
            )
            .when(selected, |this| {
                this.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .h(ij_px(tokens.header_tab_underline_height(), cx))
                        .rounded_t(ij_radius(tokens.header_tab_underline_arc(), cx))
                        .bg(underline),
                )
            })
            .into_any_element()
    }

    fn render_header(&self, active: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = *cx.ij_tokens().tool_window();
        let label = tokens.header_label_insets();
        let toolbar = tokens.header_toolbar_insets();
        let background = if active {
            tokens.header_background()
        } else {
            tokens.header_inactive_background()
        };
        let islands = cx.ij_tokens().island().enabled();
        let island_radius = ij_radius(cx.ij_tokens().island().arc(), cx);
        let font_size = ij_px(
            ij_theme::tokens::UI_FONT_SIZE + tokens.header_font_size_offset(),
            cx,
        );
        let tabs: Vec<AnyElement> = self
            .tabs
            .iter()
            .map(|tab| self.render_tab(tab, active, cx))
            .collect();
        let menu_focus = self.focus.clone();
        let options_focus = self.focus.clone();
        let has_tabs = !self.tabs.is_empty();
        div()
            .id("terminal-header")
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .w_full()
            .h(ij_px(tokens.header_height(), cx))
            .bg(background)
            .when(islands, |this| this.rounded_t(island_radius))
            .text_color(cx.ij_tokens().text().foreground())
            .text_size(font_size)
            .whitespace_nowrap()
            .child(
                div()
                    .flex_none()
                    .pl(ij_px(label.left, cx))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Terminal"),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .h_full()
                    .min_w_0()
                    .overflow_hidden()
                    .children(tabs),
            )
            .child(
                ActionButton::new("terminal-new-tab", icons::general::ADD)
                    .tooltip("New Tab")
                    .shortcut("Ctrl+Shift+T")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.new_tab(window, cx);
                        this.focus_active(window, cx);
                    })),
            )
            .child(
                ActionButton::new("terminal-new-tab-menu", icons::general::CHEVRON_DOWN)
                    .tooltip("New Predefined Session")
                    .popup_menu(move |menu, _, _| {
                        menu.action_context(menu_focus.clone())
                            .menu(DEFAULT_TAB_NAME, Box::new(NewTab))
                    }),
            )
            .child(div().flex_1().min_w_0())
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .flex_none()
                    .pl(ij_px(toolbar.left, cx))
                    .pr(ij_px(toolbar.right, cx))
                    .when(!active, |this| {
                        this.invisible()
                            .group_hover(ij_ui::TOOL_WINDOW_GROUP, |style| style.visible())
                    })
                    .child(
                        ActionButton::new("terminal-options", icons::general::MORE_VERTICAL)
                            .tooltip("Options")
                            .popup_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                                menu.action_context(options_focus.clone())
                                    .menu("New Tab", Box::new(NewTab))
                                    .menu_with_disabled("Close Tab", Box::new(CloseTab), !has_tabs)
                            }),
                    )
                    .child(
                        ActionButton::new("terminal-hide", icons::general::HIDE)
                            .tooltip("Hide")
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.emit(TerminalToolWindowEvent::Hide);
                            })),
                    ),
            )
    }
}

impl Render for TerminalToolWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Shown without tabs: open one, as `TerminalToolWindowFactory`
        // does when the tool window is first shown or shown empty.
        if self.tabs.is_empty() {
            let this = cx.entity();
            window.defer(cx, move |window, cx| {
                this.update(cx, |this, cx| {
                    if this.tabs.is_empty() {
                        let had_focus = this.focus.is_focused(window);
                        this.new_tab(window, cx);
                        if had_focus {
                            this.focus_active(window, cx);
                        }
                    }
                });
            });
        }
        let active = self.focus.contains_focused(window, cx);
        let background = cx.ij_tokens().terminal().background();
        div()
            .id("terminal-tool-window")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .on_action(cx.listener(|this, _: &NewTab, window, cx| {
                this.new_tab(window, cx);
                this.focus_active(window, cx);
            }))
            .on_action(cx.listener(|this, _: &CloseTab, window, cx| {
                if let Some(index) = this.active_tab() {
                    this.close_tab(index, window, cx);
                }
            }))
            .child(self.render_header(active, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .bg(background)
                    .children(self.active_terminal().cloned()),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_application_title_shows_while_a_command_runs() {
        assert_eq!(tab_title("Local", None, true), "Local");
        assert_eq!(tab_title("Local", Some("vim main.rs"), true), "vim main.rs");
        // Back at the prompt the tab has its own name again.
        assert_eq!(tab_title("Local", Some("vim main.rs"), false), "Local");
        assert_eq!(tab_title("Local (2)", Some("  "), true), "Local (2)");
    }

    #[test]
    fn tab_names_are_unique() {
        let taken = |names: &[&str]| -> Vec<SharedString> {
            names.iter().map(|name| SharedString::from(*name)).collect()
        };
        assert_eq!(unique_tab_name("Local", &[]), "Local");
        assert_eq!(unique_tab_name("Local", &taken(&["Local"])), "Local (2)");
        assert_eq!(
            unique_tab_name("Local", &taken(&["Local", "Local (2)"])),
            "Local (3)"
        );
        assert_eq!(unique_tab_name("Local", &taken(&["Local (2)"])), "Local");
    }
}
