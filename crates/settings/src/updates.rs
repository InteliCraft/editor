//! Appearance & Behavior › System Settings › Updates: the application's
//! own updates above the plugins'.
//!
//! Only an AppImage updates itself; the application registers its
//! [`self_update::Updater`] with [`set_app_updater`], and the page then
//! shows the two check boxes (pending until Apply, like every setting), the
//! state of the updater, and its commands. Any other build says where its
//! updates come from.

use std::time::{SystemTime, UNIX_EPOCH};

use gpui_kit::component::WindowExt as _;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, FontWeight, Global, TestSupportExt as _, div};
use ij_theme::{ActiveIjTheme as _, IjColor, ij_px};
use self_update::{UpdateState, Updater};

use crate::dialog::SettingsDialog;
use crate::widgets::{CheckBox, PushButton, comment, line};

/// The updater of the running AppImage.
struct AppUpdater(Updater);

impl Global for AppUpdater {}

/// Shows `updater` on Settings › Updates, and redraws the windows when its
/// state changes. Without it the page says that Intelicraft is updated by
/// whatever installed it.
pub fn set_app_updater(updater: Updater, cx: &mut App) {
    // A change may come from any thread; one pending wake-up is enough.
    let (changed, changes) = async_channel::bounded::<()>(1);
    updater.on_change(move || {
        let _ = changed.try_send(());
    });
    cx.spawn(async move |cx| {
        while changes.recv().await.is_ok() {
            cx.update(|cx| cx.refresh_windows());
        }
    })
    .detach();
    cx.set_global(AppUpdater(updater));
}

/// The updater registered with [`set_app_updater`].
pub fn app_updater(cx: &App) -> Option<Updater> {
    cx.try_global::<AppUpdater>()
        .map(|updater| updater.0.clone())
}

/// Looks for a newer Intelicraft now, also for a version the user went
/// back from, and downloads it.
pub fn check_for_app_update(cx: &mut App) {
    let Some(updater) = app_updater(cx) else {
        return;
    };
    cx.background_spawn(async move { updater.check(true) })
        .detach();
}

/// Installs the downloaded version, starts it and quits. When that fails
/// the application keeps running, and the page shows why.
pub fn restart_to_update(cx: &mut App) {
    switch(Updater::restart_to_update, cx);
}

fn switch(replace: fn(&Updater) -> anyhow::Result<()>, cx: &mut App) {
    let Some(updater) = app_updater(cx) else {
        return;
    };
    cx.spawn(async move |cx| {
        let switched = cx.background_spawn(async move { replace(&updater) }).await;
        if switched.is_ok() {
            cx.update(|cx| cx.quit());
        }
    })
    .detach();
}

/// The two check boxes as edited, until Apply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PendingUpdates {
    automatic: bool,
    in_menu: bool,
}

impl PendingUpdates {
    fn of(state: &UpdateState) -> Self {
        Self {
            automatic: state.automatic(),
            in_menu: state.in_menu(),
        }
    }

    /// What is in effect, when Intelicraft updates itself.
    pub(crate) fn current(cx: &App) -> Option<Self> {
        app_updater(cx).map(|updater| Self::of(&updater.state()))
    }
}

/// `seconds` ago, in words.
fn ago(seconds: u64) -> String {
    let plural = |count: u64, unit: &str| match count {
        1 => format!("1 {unit} ago"),
        count => format!("{count} {unit}s ago"),
    };
    match seconds {
        0..60 => "just now".to_owned(),
        60..3600 => plural(seconds / 60, "minute"),
        3600..86_400 => plural(seconds / 3600, "hour"),
        _ => plural(seconds / 86_400, "day"),
    }
}

/// The line under the buttons, and whether it reports a problem.
fn status(state: &UpdateState, now: u64) -> (String, bool) {
    if let Some(percent) = state.downloading() {
        return (format!("Downloading the new version: {percent}%"), false);
    }
    if state.checking() {
        return ("Checking for updates…".to_owned(), false);
    }
    if let Some(problem) = state.problem() {
        return (format!("{problem}."), true);
    }
    if let Some(ready) = state.ready() {
        return (
            format!("Intelicraft {ready} is ready. It starts with the next launch."),
            false,
        );
    }
    if !state.checks_enabled() {
        return (
            "INTELICRAFT_NO_UPDATES is set: this session does not look for updates.".to_owned(),
            false,
        );
    }
    let text = match state.checked() {
        Some(checked) => format!("Last checked: {}", ago(now.saturating_sub(checked))),
        None => "Last checked: never".to_owned(),
    };
    (text, false)
}

impl SettingsDialog {
    pub(crate) fn updates_modified(&self, cx: &App) -> bool {
        self.pending_updates.is_some() && self.pending_updates != PendingUpdates::current(cx)
    }

    /// Gives the updater the two check boxes.
    pub(crate) fn apply_updates(&mut self, cx: &mut Context<Self>) {
        let (Some(pending), Some(updater)) = (self.pending_updates, app_updater(cx)) else {
            return;
        };
        let state = updater.state();
        if pending.automatic != state.automatic() {
            updater.set_automatic(pending.automatic);
        }
        if pending.in_menu != state.in_menu() {
            updater.set_in_menu(pending.in_menu);
        }
    }

    /// The "Intelicraft" group of the Updates page.
    pub(crate) fn render_app_updates(&self, cx: &mut Context<Self>) -> AnyElement {
        let tokens = *cx.ij_tokens().settings();
        let text = *cx.ij_tokens().text();
        let rows = div()
            .flex()
            .flex_col()
            .gap(ij_px(tokens.row_gap(), cx))
            .child(div().font_weight(FontWeight::MEDIUM).child("Intelicraft"));
        let indented = || {
            div()
                .flex()
                .flex_col()
                .pl(ij_px(tokens.check_box_indent(), cx))
        };
        // Labelled, so tests and screen readers find the lines.
        let labelled = |id: &'static str, text: String| {
            indented()
                .id(id)
                .test_support()
                .aria_label(text.clone())
                .child(text)
        };
        let version = labelled(
            "settings-app-version",
            format!("Current version: Intelicraft {}", env!("CARGO_PKG_VERSION")),
        );
        let (Some(updater), Some(pending)) = (app_updater(cx), self.pending_updates) else {
            let source = match process::sandbox() {
                process::Sandbox::Flatpak => {
                    "Updates come from Flatpak: run flatpak update, or use your software center."
                }
                process::Sandbox::None => {
                    "Updates come from how Intelicraft was installed, such as your package manager."
                }
            };
            return rows
                .child(version)
                .child(
                    labelled("settings-app-update-source", source.to_owned())
                        .text_color(text.info_foreground()),
                )
                .into_any_element();
        };
        let state = updater.state();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |time| time.as_secs());
        let (status, is_problem) = status(&state, now);
        let status_color: IjColor = if is_problem {
            text.error_foreground()
        } else {
            text.info_foreground()
        };
        let busy = state.checking();
        let mut buttons = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(ij_px(tokens.label_gap(), cx))
            .child(
                PushButton::new("settings-app-check-updates", "Check Now")
                    .disabled(busy || !state.checks_enabled())
                    .on_click(|_, _, cx| check_for_app_update(cx)),
            );
        if state.ready().is_some() {
            buttons = buttons.child(
                PushButton::new("settings-app-restart-to-update", "Restart to Update")
                    .disabled(busy)
                    .on_click(|_, _, cx| restart_to_update(cx)),
            );
        }
        if let Some(previous) = state.previous() {
            let (previous, current) = (previous.to_owned(), state.version().to_owned());
            buttons = buttons.child(
                PushButton::new("settings-app-go-back", format!("Go Back to {previous}…"))
                    .disabled(busy)
                    .on_click(move |_, window, cx| {
                        let (previous, current) = (previous.clone(), current.clone());
                        window.open_alert_dialog(cx, move |alert, _, _| {
                            alert
                                .title(format!("Go back to Intelicraft {previous}?"))
                                .description(format!(
                                    "Intelicraft restarts as version {previous}. Version {current} \
                                 is installed again only when you check for updates yourself."
                                ))
                                .show_cancel(true)
                                .ok_text("Go Back")
                                .on_ok(|_, _, cx| {
                                    switch(Updater::go_back, cx);
                                    true
                                })
                        });
                    }),
            );
        }
        rows.child(version)
            .child(
                indented()
                    .child(line(
                        CheckBox::new("settings-app-update-automatic")
                            .label("Check for updates automatically")
                            .checked(pending.automatic)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                if let Some(pending) = &mut this.pending_updates {
                                    pending.automatic = *checked;
                                }
                                cx.notify();
                            })),
                    ))
                    .child(comment(
                        &["At startup and every 24 hours; a new version is downloaded and starts with the next launch"],
                        cx,
                    )),
            )
            .child(
                indented()
                    .child(line(
                        CheckBox::new("settings-app-in-menu")
                            .label("Show in the app menu")
                            .checked(pending.in_menu)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                if let Some(pending) = &mut this.pending_updates {
                                    pending.in_menu = *checked;
                                }
                                cx.notify();
                            })),
                    ))
                    .child(comment(
                        &["Lists this AppImage among the desktop's applications"],
                        cx,
                    )),
            )
            .child(indented().child(buttons))
            .child(
                labelled("settings-app-update-status", status).text_color(status_color),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_status_line_tells_the_most_pressing_thing() {
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().join("state");
        std::fs::create_dir_all(&folder).unwrap();
        let open = |state: &str, checks: bool| {
            std::fs::write(folder.join("new.AppImage"), "").unwrap();
            std::fs::write(folder.join("state.json"), state).unwrap();
            let config = self_update::Config::new(home.path().join("app"), &folder, "1.0.0");
            let config = if checks {
                config
            } else {
                config.without_checks()
            };
            Updater::open(config).state()
        };
        assert_eq!(
            status(&open("{}", true), 1000),
            ("Last checked: never".to_owned(), false)
        );
        assert_eq!(
            status(&open(r#"{"checked": 400}"#, true), 1000),
            ("Last checked: 10 minutes ago".to_owned(), false)
        );
        assert_eq!(
            status(&open(r#"{"checked": 400, "ready": "1.1.0"}"#, true), 1000).0,
            "Intelicraft 1.1.0 is ready. It starts with the next launch."
        );
        assert!(
            status(&open("{}", false), 1000)
                .0
                .starts_with("INTELICRAFT_NO_UPDATES is set")
        );
        // A failed switch is a problem, shown instead of what is ready.
        std::fs::write(folder.join("new.AppImage"), "").unwrap();
        std::fs::write(folder.join("state.json"), r#"{"ready": "1.1.0"}"#).unwrap();
        let updater = Updater::open(self_update::Config::new(
            home.path().join("app"),
            &folder,
            "1.0.0",
        ));
        assert!(updater.restart_to_update().is_err());
        let (text, is_problem) = status(&updater.state(), 1000);
        assert!(
            is_problem && text.ends_with('.') && !text.ends_with(".."),
            "{text}"
        );
    }

    #[test]
    fn times_are_told_in_the_largest_whole_unit() {
        assert_eq!(ago(0), "just now");
        assert_eq!(ago(59), "just now");
        assert_eq!(ago(60), "1 minute ago");
        assert_eq!(ago(59 * 60), "59 minutes ago");
        assert_eq!(ago(3600), "1 hour ago");
        assert_eq!(ago(23 * 3600 + 59), "23 hours ago");
        assert_eq!(ago(86_400), "1 day ago");
        assert_eq!(ago(3 * 86_400), "3 days ago");
    }
}
