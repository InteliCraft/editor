//! End-to-end tests of the bridge with the real `hello-toolwindow` sample
//! plugin in a real workspace window.
//!
//! The plugin is built for `wasm32-wasip2` on first use. When that target
//! is not installed the tests print how to install it and pass without
//! running.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::Duration;

use futures::channel::mpsc::UnboundedReceiver;
use futures::{FutureExt as _, StreamExt as _};
use gpui_kit::component::WindowExt as _;
use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, Entity, TestAppContext, Window, WindowBounds,
    WindowOptions, px, size,
};
use plugin_host::{PluginEvent, PluginHostConfig, PluginManager, PluginStatus};
use plugin_ui::{PluginUiBridge, node_element_id, status_widget_element_id};
use workspace::{ProjectInfo, Workspace};

const WASM_TARGET: &str = "wasm32-wasip2";
const PLUGIN: &str = "hello-toolwindow";
const TOOL_WINDOW: &str = "hello-toolwindow/hello";
const WIDGET: &str = "hello-toolwindow/counter";
/// Real-time limit on waiting for one event from a plugin thread.
const EVENT_TIMEOUT: Duration = Duration::from_secs(120);

fn plugins_workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins")
}

/// Builds the sample plugins once and returns the directory holding their
/// components, or `None` when the wasm target is not installed.
fn built_components() -> Option<&'static Path> {
    static BUILT: OnceLock<Option<PathBuf>> = OnceLock::new();
    BUILT
        .get_or_init(|| {
            let libdir = Command::new("rustc")
                .args(["--print", "target-libdir", "--target", WASM_TARGET])
                .output()
                .ok()
                .map(|output| PathBuf::from(String::from_utf8_lossy(&output.stdout).trim()));
            if !libdir.is_some_and(|dir| dir.is_dir()) {
                eprintln!(
                    "SKIPPED: the {WASM_TARGET} target is not installed; \
                     run `rustup target add {WASM_TARGET}` to run the plugin tests"
                );
                return None;
            }
            let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
            let status = Command::new(cargo)
                .args([
                    "build",
                    "--release",
                    "--target",
                    WASM_TARGET,
                    "--manifest-path",
                ])
                .arg(plugins_workspace().join("Cargo.toml"))
                .env_remove("RUSTFLAGS")
                .env_remove("CARGO_ENCODED_RUSTFLAGS")
                .env_remove("CARGO_TARGET_DIR")
                .env_remove("CARGO_BUILD_TARGET")
                .status()
                .expect("cannot run cargo");
            assert!(status.success(), "building the sample plugins failed");
            Some(
                plugins_workspace()
                    .join("target")
                    .join(WASM_TARGET)
                    .join("release"),
            )
        })
        .as_deref()
}

/// Lays out `<plugins_dir>/hello-toolwindow/{plugin.toml, plugin.wasm}`.
fn install(plugins_dir: &Path) -> Option<()> {
    let components = built_components()?;
    let package = plugins_dir.join(PLUGIN);
    std::fs::create_dir_all(&package).unwrap();
    std::fs::copy(
        plugins_workspace().join(PLUGIN).join("plugin.toml"),
        package.join("plugin.toml"),
    )
    .unwrap();
    std::fs::copy(
        components.join(format!("{}.wasm", PLUGIN.replace('-', "_"))),
        package.join("plugin.wasm"),
    )
    .unwrap();
    Some(())
}

struct Harness {
    manager: Entity<PluginManager>,
    bridge: Entity<PluginUiBridge>,
    window: AnyWindowHandle,
    workspace: Entity<Workspace>,
    events: UnboundedReceiver<PluginEvent>,
    _tmp: tempfile::TempDir,
}

impl Harness {
    async fn new(cx: &mut TestAppContext) -> Option<Self> {
        // Plugin threads are real threads: let the test wait for them.
        cx.executor().allow_parking();
        let tmp = tempfile::tempdir().unwrap();
        let plugins_dir = tmp.path().join("plugins");
        install(&plugins_dir)?;
        cx.update(|cx| {
            gpui_kit::init(cx);
            ij_assets::init(cx).unwrap();
            ij_theme::init(cx);
            actions::init(cx);
            ij_ui::init(cx);
            workspace::init(cx);
        });
        let config = PluginHostConfig::new().with_plugins_dir(&plugins_dir);
        let manager = cx.new(|cx| {
            let mut manager = PluginManager::new(config, cx);
            manager.discover(cx);
            manager
        });
        let events = cx.events(&manager);
        let bridge = cx.new(|cx| PluginUiBridge::new(manager.clone(), cx));
        let project = tmp.path().join("project");
        let (window, workspace) = cx
            .update(|cx| {
                let bridge = bridge.clone();
                gpui_kit::open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            Default::default(),
                            size(px(1280.), px(800.)),
                        ))),
                        ..Default::default()
                    },
                    cx,
                    move |window, cx| {
                        let workspace = cx.new(|cx| {
                            Workspace::new(ProjectInfo::new("sample", project), None, window, cx)
                        });
                        bridge.update(cx, |bridge, cx| {
                            bridge.attach_workspace(&workspace, window, cx)
                        });
                        workspace
                    },
                )
            })
            .await
            .expect("open the workspace window");
        Some(Self {
            manager,
            bridge,
            window,
            workspace,
            events,
            _tmp: tmp,
        })
    }

    fn update<R>(&self, cx: &mut TestAppContext, f: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        cx.update_window(self.window, |_, window, cx| f(window, cx))
            .unwrap()
    }

    /// Waits, event by event, until `done` holds after a fresh frame.
    async fn wait_until(
        &mut self,
        what: &str,
        cx: &mut TestAppContext,
        mut done: impl FnMut(&mut Window, &mut App) -> bool,
    ) {
        let (expired, mut timeout) = futures::channel::oneshot::channel::<()>();
        std::thread::spawn(move || {
            std::thread::sleep(EVENT_TIMEOUT);
            let _ = expired.send(());
        });
        loop {
            cx.run_until_parked();
            let finished = self.update(cx, |window, cx| {
                window.render_frame(cx);
                done(window, cx)
            });
            if finished {
                return;
            }
            futures::select_biased! {
                event = self.events.next().fuse() => {
                    if let Some(PluginEvent::StatusChanged { status: PluginStatus::Failed(reason), .. }) = event {
                        panic!("the plugin failed while waiting for {what}: {reason}");
                    }
                }
                _ = (&mut timeout).fuse() => panic!("timed out waiting for {what}"),
            }
        }
    }
}

fn hover_label(window: &mut Window, label: &str, cx: &mut App) {
    let at = window.find_by_label(label).bounds().center();
    window.pointer_move(at, None, cx);
}

/// Clicks the centre of the element labelled `label`, such as a menu item.
fn click_label(window: &mut Window, label: &str, cx: &mut App) {
    let at = window.find_by_label(label).bounds().center();
    window.pointer_move(at, None, cx);
    window.pointer_down(at, gpui_kit::MouseButton::Left, cx);
    window.pointer_up(at, gpui_kit::MouseButton::Left, cx);
}

fn has_stripe(window: &mut Window) -> bool {
    window.try_find(format!("stripe-{TOOL_WINDOW}")).is_some()
}

fn count_label(window: &mut Window) -> Option<String> {
    window
        .try_find(node_element_id(TOOL_WINDOW, "count"))
        .and_then(|count| count.label().map(str::to_owned))
}

#[gpui_kit::test]
async fn hello_toolwindow_round_trips_through_the_workspace(cx: &mut TestAppContext) {
    let Some(mut h) = Harness::new(cx).await else {
        return;
    };
    h.update(cx, |window, cx| {
        window.render_frame(cx);
        assert!(!has_stripe(window));
    });

    // Activation adds the stripe button, the tool window and the widget.
    h.manager
        .update(cx, |manager, cx| manager.enable(PLUGIN, cx))
        .unwrap();
    h.wait_until("the stripe button", cx, |window, cx| {
        has_stripe(window)
            && window.try_find(status_widget_element_id(WIDGET)).is_some()
            && cx.has_global::<actions::ActionRegistry>()
            && actions::ActionRegistry::global(cx).has_handler("hello-toolwindow.greet")
    })
    .await;
    let workspace = h.workspace.clone();
    cx.read(|cx| {
        let tool_windows = workspace.read(cx).tool_windows().read(cx);
        let descriptor = tool_windows.descriptor(TOOL_WINDOW).expect("registered");
        assert_eq!(descriptor.title(), "Hello");
        assert_eq!(descriptor.anchor(), workspace::ToolWindowAnchor::Right);
        assert_eq!(descriptor.icon(), ij_assets::icons::toolwindows::MESSAGES);
        assert!(workspace.read(cx).status_bar().read(cx).contains(WIDGET));
    });
    let bridge = h.bridge.clone();
    let handle = h.window;
    cx.read(|cx| {
        let widget = bridge.read(cx).status_widget_view(handle, WIDGET).unwrap();
        assert_eq!(widget.read(cx).widget().text(), "Hello: 0");
    });
    h.update(cx, |window, cx| {
        window.click(format!("stripe-{TOOL_WINDOW}"), cx);
    });
    h.wait_until("the tool window content", cx, |window, _| {
        count_label(window).as_deref() == Some("Clicked 0 times")
    })
    .await;

    // A click goes to the plugin, whose new content comes back.
    h.update(cx, |window, cx| {
        window.click(node_element_id(TOOL_WINDOW, "increment"), cx);
    });
    h.wait_until("the incremented count", cx, |window, _| {
        count_label(window).as_deref() == Some("Clicked 1 times")
    })
    .await;
    h.wait_until("the widget update", cx, |_, cx| {
        bridge
            .read(cx)
            .status_widget_view(handle, WIDGET)
            .is_some_and(|view| view.read(cx).widget().text() == "Hello: 1")
    })
    .await;

    // The greet action shows a balloon; the plugin put it in the main
    // menu's Tools menu, after the built-in items.
    h.update(cx, |window, cx| {
        assert_eq!(window.notifications(cx).len(), 0);
        window.render_frame(cx);
        window.click("main-menu", cx);
        window.render_frame(cx);
        hover_label(window, "Tools", cx);
    });
    cx.run_until_parked();
    h.update(cx, |window, cx| {
        window.render_frame(cx);
        assert!(window.try_find_by_label("IDE Scripting Console").is_none());
        let builtin = window
            .find_by_label("Save File as Template…")
            .bounds()
            .origin
            .y;
        let greet = window.find_by_label("Hello: Greet").bounds().origin.y;
        assert!(
            greet > builtin,
            "anchor `last` puts it after the built-in items"
        );
        click_label(window, "Hello: Greet", cx);
    });
    h.wait_until("the greeting balloon", cx, |window, cx| {
        window.notifications(cx).len() == 1
    })
    .await;

    // Disabling the plugin takes its contributions away.
    h.manager
        .update(cx, |manager, cx| manager.disable(PLUGIN, cx))
        .unwrap();
    h.wait_until("the removal", cx, |window, cx| {
        !has_stripe(window)
            && window.try_find(status_widget_element_id(WIDGET)).is_none()
            && !workspace.read(cx).status_bar().read(cx).contains(WIDGET)
    })
    .await;
    cx.read(|cx| {
        let tool_windows = workspace.read(cx).tool_windows().read(cx);
        assert!(tool_windows.descriptor(TOOL_WINDOW).is_none());
        assert!(
            bridge
                .read(cx)
                .tool_window_view(handle, TOOL_WINDOW)
                .is_none()
        );
    });
}
