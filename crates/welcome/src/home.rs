//! [`HomeActions`]: what the Home frame's editor island shows
//! (`WelcomeRightTabContentProvider`): the quick actions in the middle, and
//! Plugins, the theme and the keymap along the bottom.

use actions::{ActionRegistry, ActiveKeymap};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, ElementId, EventEmitter, FocusHandle, Focusable, IntoElement,
    SharedString, Window, div,
};
use ij_assets::{IconKey, IjIcon, icons};
use ij_theme::{ActiveIjTheme as _, ij_px};

use crate::widgets::QuickAction;
use crate::{KEYMAP_ACTION, PLUGINS_ACTION};

/// What the quick actions ask the Home frame to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HomeRequest {
    /// "New Markdown File": ask where, create it, open it.
    NewMarkdownFile,
    /// "Open File": ask which file, open it.
    OpenFile,
}

/// The editor island of the Home frame.
pub struct HomeActions {
    focus: FocusHandle,
}

impl EventEmitter<HomeRequest> for HomeActions {}

impl Focusable for HomeActions {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// The name IntelliJ shows for a keymap: `Default for KDE` is "KDE",
/// `$default` is "Windows".
fn keymap_display_name(name: &str) -> SharedString {
    match name {
        "$default" => "Windows".into(),
        name => name
            .strip_prefix("Default for ")
            .unwrap_or(name)
            .to_owned()
            .into(),
    }
}

impl HomeActions {
    /// The island's content.
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
        }
    }

    /// Plugins: the Settings page through [`PLUGINS_ACTION`] when a feature
    /// handles it, else the [`crate::WelcomePluginsSlot`] in a dialog.
    fn show_plugins(window: &mut Window, cx: &mut App) {
        let handled = cx
            .try_global::<ActionRegistry>()
            .is_some_and(|registry| registry.has_handler(PLUGINS_ACTION));
        if handled {
            actions::run_action(PLUGINS_ACTION, window, cx);
            return;
        }
        crate::open_plugins_dialog(window, cx);
    }

    /// A bottom row entry: an icon, its text and, for a choice, the arrow.
    fn footer_content(icon: IconKey, text: SharedString, dropdown: bool, cx: &App) -> AnyElement {
        let welcome = *cx.ij_tokens().welcome();
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(ij_px(welcome.home_footer_icon_gap(), cx))
            .whitespace_nowrap()
            .text_color(cx.ij_tokens().text().foreground())
            .child(IjIcon::new(icon))
            .child(text)
            .when(dropdown, |this| {
                this.child(IjIcon::new(icons::general::CHEVRON_DOWN))
            })
            .into_any_element()
    }

    fn footer_button(id: impl Into<ElementId>, content: AnyElement) -> Button {
        Button::new(id).ghost().child(content)
    }

    fn render_footer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let welcome = *cx.ij_tokens().welcome();
        let theme = cx.ij_theme().id().to_owned();
        let theme_icon = if cx.ij_tokens().is_dark() {
            icons::meet_new_ui::DARK_THEME
        } else {
            icons::meet_new_ui::LIGHT_THEME
        };
        let keymap = ActiveKeymap::get(cx)
            .map(|keymap| keymap_display_name(keymap.name()))
            .unwrap_or_else(|| "None".into());
        let row_height = welcome.home_project_line_height() + welcome.home_branch_gap();
        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(ij_px(
                welcome.home_footer_bottom_inset() - row_height / 2,
                cx,
            ))
            .h(ij_px(row_height, cx))
            .flex()
            .flex_row()
            .items_center()
            .justify_center()
            .gap(ij_px(welcome.home_footer_gap(), cx) / 2.)
            .child(
                Self::footer_button(
                    "welcome-plugins",
                    Self::footer_content(icons::nodes::PLUGIN, "Plugins".into(), false, cx),
                )
                .on_click(|_, window, cx| Self::show_plugins(window, cx)),
            )
            .child(
                Self::footer_button(
                    "welcome-theme",
                    Self::footer_content(theme_icon, format!("Theme: {theme}").into(), true, cx),
                )
                .dropdown_menu(move |menu, _, cx| {
                    // The built-in themes, then the plugins'.
                    let ids: Vec<SharedString> = ij_theme::themes(cx)
                        .iter()
                        .map(|theme| SharedString::from(theme.id().to_owned()))
                        .collect();
                    let active = cx.ij_theme().id().to_owned();
                    ids.into_iter().fold(menu, |menu, id| {
                        let checked = id.as_ref() == active;
                        menu.item(PopupMenuItem::new(id.clone()).checked(checked).on_click(
                            move |_, _, cx| {
                                // Saved as the Appearance setting when the
                                // application installed the hook.
                                crate::WelcomeThemeChooser::choose(&id, cx);
                            },
                        ))
                    })
                }),
            )
            .child(
                Self::footer_button(
                    "welcome-keymap",
                    Self::footer_content(
                        icons::general::KEYBOARD,
                        format!("Keymap: {keymap}").into(),
                        true,
                        cx,
                    ),
                )
                .on_click(|_, window, cx| {
                    actions::run_action(KEYMAP_ACTION, window, cx);
                }),
            )
    }
}

impl Render for HomeActions {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let welcome = *cx.ij_tokens().welcome();
        div()
            .id("home-actions")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            // The actions center in the room above the bottom row.
            .pb(ij_px(welcome.home_actions_bottom_inset(), cx))
            .text_color(cx.ij_tokens().text().foreground())
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(ij_px(welcome.home_action_gap(), cx))
                    .child(
                        QuickAction::new(
                            "welcome-new-markdown-file",
                            icons::file_types::MARKDOWN,
                            "New Markdown File",
                        )
                        .on_click(cx.listener(|_, _, _, cx| {
                            cx.emit(HomeRequest::NewMarkdownFile);
                        })),
                    )
                    .child(
                        QuickAction::new("welcome-open-file", icons::nodes::FOLDER, "Open File")
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.emit(HomeRequest::OpenFile);
                            })),
                    )
                    .child(
                        // There is no terminal yet.
                        QuickAction::new(
                            "welcome-open-terminal",
                            icons::file_types::SHELL,
                            "Open Terminal",
                        )
                        .disabled(true),
                    ),
            )
            .child(self.render_footer(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::keymap_display_name;

    #[test]
    fn keymaps_read_as_in_intellij() {
        assert_eq!(keymap_display_name("Default for KDE"), "KDE");
        assert_eq!(keymap_display_name("$default"), "Windows");
        assert_eq!(keymap_display_name("Emacs"), "Emacs");
    }
}
