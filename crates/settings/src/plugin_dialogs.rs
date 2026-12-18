//! The Plugins page's dialogs: the permission prompt a plugin's
//! capabilities raise, and Manage Plugin Repositories.

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::dialog::DialogEntrance;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, Entity, FocusHandle, Focusable, IntoElement, Render, SharedString,
    TestSupportExt as _, Window, div,
};
use ij_theme::{ActiveIjTheme as _, ij_px, ij_px_f};
use ij_ui::PushButton;
use plugin_host::marketplace::{
    DEFAULT_INDEX_URL, Marketplace, MarketplaceClient, MarketplaceEvent,
};
use plugin_host::{EditorAccess, FsAccess, FsRootKind, PermissionRequest, RequestedCapabilities};

/// One line per capability, as the prompt and the detail pane list them.
pub fn capability_lines(capabilities: &RequestedCapabilities) -> Vec<SharedString> {
    let mut lines: Vec<SharedString> = Vec::new();
    if capabilities.wants_process() {
        lines.push("Run programs on this computer".into());
    }
    for request in capabilities.fs() {
        let line = match (request.root(), request.access()) {
            (FsRootKind::Project, FsAccess::Read) => "Read the files of the open project",
            (FsRootKind::Project, FsAccess::ReadWrite) => {
                "Read and change the files of the open project"
            }
            (FsRootKind::Data, FsAccess::Read) => "Read its own data folder",
            (FsRootKind::Data, FsAccess::ReadWrite) => "Keep files in its own data folder",
            (FsRootKind::Plugin, _) => continue,
        };
        lines.push(line.into());
    }
    match capabilities.editor() {
        EditorAccess::None => {}
        EditorAccess::Read => lines.push("Read open documents".into()),
        EditorAccess::Write => lines.push("Read and edit open documents".into()),
    }
    lines
}

/// Opens the permission prompt for `request` whenever `marketplace` raises
/// one, over the active window. Call once at startup.
pub fn install_permission_prompts(marketplace: &Entity<Marketplace>, cx: &mut App) {
    cx.subscribe(marketplace, |marketplace, event: &MarketplaceEvent, cx| {
        let MarketplaceEvent::PermissionRequested(request) = event else {
            return;
        };
        let Some(window) = cx
            .active_window()
            .or_else(|| cx.windows().into_iter().next())
        else {
            log::warn!(
                "no window to ask about the permissions of {}",
                request.plugin_id()
            );
            return;
        };
        let request = request.clone();
        let _ = window.update(cx, |_, window, cx| {
            open_permission_dialog(request, marketplace, window, cx);
        });
    })
    .detach();
}

/// The prompt: what the plugin asks for, Deny and Allow.
pub struct PermissionDialog {
    request: PermissionRequest,
    marketplace: Entity<Marketplace>,
    focus: FocusHandle,
}

impl PermissionDialog {
    fn new(request: PermissionRequest, marketplace: Entity<Marketplace>, cx: &mut App) -> Self {
        Self {
            request,
            marketplace,
            focus: cx.focus_handle(),
        }
    }

    /// The request shown.
    pub fn request(&self) -> &PermissionRequest {
        &self.request
    }

    /// The dialog's title.
    pub fn title(&self) -> SharedString {
        let name = self.request.plugin_name();
        if self.request.capabilities().wants_process() {
            format!("Allow \u{201c}{name}\u{201d} to Run Programs?").into()
        } else {
            format!("\u{201c}{name}\u{201d} Asks for More Access").into()
        }
    }

    /// Answers and closes the dialog.
    pub fn answer(&mut self, allow: bool, window: &mut Window, cx: &mut Context<Self>) {
        let request = self.request.clone();
        self.marketplace.update(cx, |marketplace, cx| {
            marketplace.resolve_permission(&request, allow, cx)
        });
        window.close_dialog(cx);
    }
}

impl Focusable for PermissionDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for PermissionDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = *cx.ij_tokens().settings();
        let plugins = *cx.ij_tokens().plugins();
        let text = *cx.ij_tokens().text();
        let name = self.request.plugin_name().clone();
        let intro = if self.request.is_update() {
            format!("The new version of {name} asks for:")
        } else {
            format!("{name} asks for:")
        };
        let wants_process = self.request.capabilities().wants_process();
        let note = if wants_process {
            "Programs run with your permissions, outside the plugin sandbox. \
             Deny to keep the plugin running without them."
        } else {
            "Deny to disable the plugin."
        };
        let allow = cx.entity().downgrade();
        let deny = allow.clone();
        div()
            .id("plugin-permission-dialog")
            .test_support()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .w(ij_px(plugins.dialog_width(), cx))
            .gap(ij_px(settings.row_gap(), cx))
            .text_color(text.foreground())
            .child(div().child(intro))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .pl(ij_px(settings.group_indent(), cx))
                    .children(
                        capability_lines(self.request.capabilities())
                            .into_iter()
                            .map(|line| {
                                div().child(SharedString::from(format!("\u{2022} {line}")))
                            }),
                    ),
            )
            .child(div().text_color(text.info_foreground()).child(note))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(ij_px(settings.button_gap(), cx))
                    .pt(ij_px(settings.row_gap(), cx))
                    .child(PushButton::new("plugin-permission-deny", "Deny").on_click(
                        move |_, window, cx| {
                            deny.update(cx, |this, cx| this.answer(false, window, cx))
                                .ok();
                        },
                    ))
                    .child(
                        PushButton::new("plugin-permission-allow", "Allow")
                            .default_button(true)
                            .on_click(move |_, window, cx| {
                                allow
                                    .update(cx, |this, cx| this.answer(true, window, cx))
                                    .ok();
                            }),
                    ),
            )
    }
}

/// Opens the permission prompt for `request` over `window`.
pub fn open_permission_dialog(
    request: PermissionRequest,
    marketplace: Entity<Marketplace>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<PermissionDialog> {
    let view = cx.new(|cx| PermissionDialog::new(request, marketplace, cx));
    let title = view.read(cx).title();
    let content = view.clone();
    let focus = std::cell::Cell::new(true);
    open_ij_dialog(
        title,
        window,
        cx,
        move |window, cx| {
            if focus.replace(false) {
                let focus = content.read(cx).focus.clone();
                focus.focus(window, cx);
            }
            content.clone()
        },
        {
            let confirm = view.downgrade();
            move |window, cx| {
                confirm
                    .update(cx, |this, cx| this.answer(true, window, cx))
                    .ok();
            }
        },
    );
    view
}

/// Manage Plugin Repositories: the marketplace index URL.
pub struct RepositoryDialog {
    url: Entity<InputState>,
    marketplace: Entity<Marketplace>,
    error: Option<SharedString>,
}

impl RepositoryDialog {
    fn new(marketplace: Entity<Marketplace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let current = marketplace.read(cx).index_url(cx);
        let url = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            input.set_value(current, window, cx);
            input
        });
        Self {
            url,
            marketplace,
            error: None,
        }
    }

    /// The URL field.
    pub fn url_input(&self) -> &Entity<InputState> {
        &self.url
    }

    /// Saves the URL and reloads the marketplace, or shows why it cannot.
    pub fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let url = self.url.read(cx).value().trim().to_owned();
        if let Err(error) = MarketplaceClient::new(url.clone()).check_url(&url) {
            self.error = Some(error.to_string().into());
            cx.notify();
            return;
        }
        self.marketplace.update(cx, |marketplace, cx| {
            marketplace.set_index_url(Some(url), cx)
        });
        window.close_dialog(cx);
    }

    fn reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.url.update(cx, |input, cx| {
            input.set_value(DEFAULT_INDEX_URL, window, cx)
        });
        self.error = None;
        cx.notify();
    }
}

impl Focusable for RepositoryDialog {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.url.read(cx).focus_handle(cx)
    }
}

impl Render for RepositoryDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = *cx.ij_tokens().settings();
        let plugins = *cx.ij_tokens().plugins();
        let text = *cx.ij_tokens().text();
        let confirm = cx.entity().downgrade();
        let reset = confirm.clone();
        div()
            .flex()
            .flex_col()
            .gap(ij_px(settings.row_gap(), cx))
            .text_color(text.foreground())
            .child(div().child("Plugin repository index URL:"))
            .child(
                div()
                    .w(ij_px(plugins.url_field_width(), cx))
                    .child(Input::new(&self.url)),
            )
            .when_some(self.error.clone(), |this, error| {
                this.child(div().text_color(text.error_foreground()).child(error))
            })
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(ij_px(settings.button_gap(), cx))
                    .pt(ij_px(settings.row_gap(), cx))
                    .child(
                        PushButton::new("plugin-repository-reset", "Reset to Default").on_click(
                            move |_, window, cx| {
                                reset.update(cx, |this, cx| this.reset(window, cx)).ok();
                            },
                        ),
                    )
                    .child(div().flex_1())
                    .child(
                        PushButton::new("plugin-repository-cancel", "Cancel")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        PushButton::new("plugin-repository-ok", "OK")
                            .default_button(true)
                            .on_click(move |_, window, cx| {
                                confirm.update(cx, |this, cx| this.confirm(window, cx)).ok();
                            }),
                    ),
            )
    }
}

/// Opens Manage Plugin Repositories over `window`.
pub fn open_repository_dialog(
    marketplace: Entity<Marketplace>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<RepositoryDialog> {
    let view = cx.new(|cx| RepositoryDialog::new(marketplace, window, cx));
    let content = view.clone();
    let focus = std::cell::Cell::new(true);
    open_ij_dialog(
        "Plugin Repositories".into(),
        window,
        cx,
        move |window, cx| {
            if focus.replace(false) {
                let input = content.read(cx).url.clone();
                input.update(cx, |input, cx| input.focus(window, cx));
            }
            content.clone()
        },
        {
            let confirm = view.downgrade();
            move |window, cx| {
                confirm.update(cx, |this, cx| this.confirm(window, cx)).ok();
            }
        },
    );
    view
}

/// Opens a dialog styled like IntelliJ's, whose Enter runs `on_ok`.
fn open_ij_dialog<V: Render + 'static>(
    title: SharedString,
    window: &mut Window,
    cx: &mut App,
    content: impl Fn(&mut Window, &mut App) -> Entity<V> + 'static,
    on_ok: impl Fn(&mut Window, &mut App) + 'static,
) {
    let popup = *cx.ij_tokens().popup();
    let on_ok = std::rc::Rc::new(on_ok);
    window.open_dialog(cx, move |dialog, window, cx| {
        let body = content(window, cx);
        let on_ok = on_ok.clone();
        dialog
            .title(title.clone())
            // Enter confirms, as the dialog's default button does; the
            // handler closes the dialog itself when it succeeds.
            .on_ok(move |_, window, cx| {
                on_ok(window, cx);
                false
            })
            .centered()
            .entrance(DialogEntrance::None)
            .bg(popup.background())
            .border(ij_px_f(popup.border_width(), cx))
            .border_color(popup.border_color())
            .rounded(ij_px(popup.corner_radius(), cx))
            .child(body)
    });
}
