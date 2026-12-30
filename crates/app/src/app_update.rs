//! The AppImage's updater in the running application: when it checks, how
//! it tells the user, and the installation at exit.
//!
//! Only a process that runs from an AppImage has one
//! ([`self_update::appimage`]); a native build or a Flatpak is updated by
//! whatever installed it. The logic is in the `self-update` crate and the
//! page in Settings › Updates.

use std::sync::OnceLock;
use std::time::Duration;

use actions::{ActionRegistry, ActionSpec};
use gpui_kit::{App, AppContext as _};
use self_update::{Config, Updater};

/// The action of the "Restart Now" link: installs the downloaded version,
/// starts it and quits.
pub const RESTART_TO_UPDATE: &str = "Intelicraft.RestartToUpdate";

/// AppImageLauncher takes a while to notice a new file; when it lists it,
/// our own menu entry goes.
const SECOND_MENU_LOOK: Duration = Duration::from_secs(60);
/// How long a ready version waits for a window to announce itself in:
/// this often, this far apart.
const WINDOW_WAITS: usize = 120;
const WINDOW_WAIT: Duration = Duration::from_millis(500);
/// How often to see whether the daily check is due.
const LOOK_AGAIN: Duration = Duration::from_secs(60 * 60);

/// The updater, for the end of `main`, where no `App` is left.
static UPDATER: OnceLock<Updater> = OnceLock::new();

/// Starts the updater when this process runs from an AppImage: writes the
/// menu entry, checks for a new version when the daily check is due, now
/// and every hour, and announces a version that is ready.
pub(crate) fn start(cx: &mut App) {
    let Some(file) = self_update::appimage() else {
        return;
    };
    let Some(config) = Config::for_user(file, env!("CARGO_PKG_VERSION")) else {
        return;
    };
    let config = config
        // Settings › HTTP Proxy, as the plugin marketplace uses it.
        .with_proxy(plugin_host::marketplace::proxy_url_for)
        // A restart opens what this process was asked to open.
        .with_start_args(std::env::args_os().skip(1));
    let updater = Updater::open(config);
    if UPDATER.set(updater.clone()).is_err() {
        return;
    }
    settings::set_app_updater(updater.clone(), cx);

    let registry = ActionRegistry::global_mut(cx);
    if registry.spec(RESTART_TO_UPDATE).is_none() {
        registry.register(
            ActionSpec::new(RESTART_TO_UPDATE, "Restart to Update")
                .with_description("Install the downloaded version of Intelicraft and restart"),
        );
    }
    registry.on_run(RESTART_TO_UPDATE, |_, cx| settings::restart_to_update(cx));

    announce_when_ready(&updater, cx);
    let timer = cx.background_executor().clone();
    let menu = updater.clone();
    let menu_timer = timer.clone();
    cx.background_spawn(async move {
        menu.sync_menu();
        menu_timer.timer(SECOND_MENU_LOOK).await;
        menu.sync_menu();
    })
    .detach();
    cx.background_spawn(async move {
        loop {
            updater.check_if_due();
            timer.timer(LOOK_AGAIN).await;
        }
    })
    .detach();
}

/// Shows a balloon each time a version becomes ready in this session.
fn announce_when_ready(updater: &Updater, cx: &mut App) {
    let (changed, changes) = async_channel::bounded::<()>(1);
    updater.on_change(move || {
        let _ = changed.try_send(());
    });
    let updater = updater.clone();
    // What was ready before this session is on the Updates page; it is
    // installed at exit without another word.
    let mut announced = updater.state().ready().map(str::to_owned);
    cx.spawn(async move |cx| {
        while changes.recv().await.is_ok() {
            let state = updater.state();
            // The record is settled once the check is over.
            if state.checking() || state.ready().map(str::to_owned) == announced {
                continue;
            }
            announced = state.ready().map(str::to_owned);
            let Some(ready) = &announced else {
                continue;
            };
            // The first check can be over before the first window is open.
            for _ in 0..WINDOW_WAITS {
                if cx.update(|cx| announce(ready, cx)) {
                    break;
                }
                cx.background_executor().timer(WINDOW_WAIT).await;
            }
        }
    })
    .detach();
}

/// Shows the balloon in the active window; `false` when no window is open.
fn announce(version: &str, cx: &mut App) -> bool {
    let Some(window) = cx
        .active_window()
        .or_else(|| cx.windows().into_iter().next())
    else {
        return false;
    };
    let content = format!("Intelicraft {version} is ready. It starts with the next launch.");
    window
        .update(cx, |_, window, cx| {
            workspace::notify(
                window,
                workspace::Notification::info("Intelicraft update", content)
                    .with_group(workspace::notification_group_ids::IDE_UPDATES)
                    .with_link("Restart Now", RESTART_TO_UPDATE)
                    // Stays until the user has seen it, unless Settings ›
                    // Notifications says otherwise for the group.
                    .sticky(true),
                cx,
            );
        })
        .is_ok()
}

/// Puts a downloaded version in place of the AppImage, so the next launch
/// starts it. For the end of `main`: the copy takes longer than a quit
/// handler may.
pub fn install_update_on_exit() {
    let Some(updater) = UPDATER.get() else {
        return;
    };
    if let Err(error) = updater.install_ready() {
        eprintln!("intelicraft: the update could not be installed: {error:#}");
    }
}
