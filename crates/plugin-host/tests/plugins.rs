//! End-to-end tests against real components: the sample plugins in
//! `/plugins`, built for `wasm32-wasip2` on first use.
//!
//! When that target is not installed the tests print how to install it and
//! pass without running.

use std::{
    path::{Path, PathBuf},
    process::Command,
    rc::Rc,
    sync::OnceLock,
    time::Duration,
};

use actions::ActionRegistry;
use actions::{EDITOR_POPUP_MENU, GroupAnchor, GroupItem, PROJECT_VIEW_POPUP_MENU, TOOLS_MENU};
use futures::{FutureExt as _, StreamExt as _, channel::mpsc::UnboundedReceiver};
use gpui_kit::{AppContext as _, Entity, TestAppContext};
use plugin_host::{
    DOCUMENT_CHANGE_DEBOUNCE, EditorEvent, InMemoryEditorHost, NotificationKind, PluginError,
    PluginEvent, PluginHostConfig, PluginManager, PluginStatus, RecordingLanguageHost,
    SandboxLimits, ToolWindowAnchor, UiEvent, UiKind,
};
use serde_json::json;

const WASM_TARGET: &str = "wasm32-wasip2";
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
                // Flags meant for the host build must not leak into the wasm one.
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

/// Lays out `<plugins_dir>/<name>/` from a sample plugin the way `cargo
/// xtask install-plugins` does (its component as `plugin.wasm`, the
/// grammars its manifest declares, its `queries` directory), passing its
/// manifest through `edit_manifest`. `None` when the wasm target is
/// missing, or a declared grammar cannot be built here.
fn install(
    name: &str,
    plugins_dir: &Path,
    edit_manifest: impl FnOnce(String) -> String,
) -> Option<PathBuf> {
    let components = built_components()?;
    let component = components.join(format!("{}.wasm", name.replace('-', "_")));
    let include: Vec<String> = ["queries"]
        .into_iter()
        .filter(|dir| plugins_workspace().join(name).join(dir).is_dir())
        .map(str::to_owned)
        .collect();
    let package = plugins_dir.join(name);
    plugin_pack::testing::sample_package(name, Some(&component), &include)?
        .write_dir(&package)
        .unwrap();
    let manifest = std::fs::read_to_string(package.join("plugin.toml")).unwrap();
    std::fs::write(package.join("plugin.toml"), edit_manifest(manifest)).unwrap();
    Some(package)
}

struct Harness {
    manager: Entity<PluginManager>,
    events: UnboundedReceiver<PluginEvent>,
    editor: Rc<InMemoryEditorHost>,
    language: Rc<RecordingLanguageHost>,
    plugins_dir: PathBuf,
    _tmp: tempfile::TempDir,
}

impl Harness {
    /// Installs the named sample plugins and discovers them; `None` when the
    /// wasm target is missing.
    fn new(
        plugins: &[&str],
        configure: impl FnOnce(PluginHostConfig) -> PluginHostConfig,
        cx: &mut TestAppContext,
    ) -> Option<Self> {
        // Plugin threads are real threads: the test must be allowed to wait
        // for them instead of treating an idle executor as a deadlock.
        cx.executor().allow_parking();
        // `<tmp>/project/hello.txt` is granted; `<tmp>/secret.txt` is outside.
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let project = base.join("project");
        let plugins_dir = base.join("plugins");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::create_dir_all(&plugins_dir).unwrap();
        std::fs::write(project.join("hello.txt"), "hello from the project").unwrap();
        std::fs::write(base.join("secret.txt"), "secret").unwrap();
        for name in plugins {
            install(name, &plugins_dir, |manifest| manifest)?;
        }

        let config = configure(
            PluginHostConfig::new()
                .with_plugins_dir(&plugins_dir)
                .with_project_root(&project),
        );
        let editor = Rc::new(InMemoryEditorHost::new());
        let language = Rc::new(RecordingLanguageHost::new());
        cx.update(actions::init);
        let manager = cx.new(|cx| {
            let mut manager = PluginManager::new(config, cx);
            manager.set_editor_host(editor.clone());
            manager.set_language_host(language.clone());
            manager.discover(cx);
            manager
        });
        let events = cx.events(&manager);
        Some(Self {
            manager,
            events,
            editor,
            language,
            plugins_dir,
            _tmp: tmp,
        })
    }

    /// Waits for the first event `pick` accepts, discarding earlier ones.
    async fn wait_for<T>(
        &mut self,
        what: &str,
        mut pick: impl FnMut(&PluginEvent) -> Option<T>,
    ) -> T {
        let (expired, mut timeout) = futures::channel::oneshot::channel::<()>();
        std::thread::spawn(move || {
            std::thread::sleep(EVENT_TIMEOUT);
            let _ = expired.send(());
        });
        loop {
            let event = futures::select_biased! {
                event = self.events.next().fuse() => event.expect("the manager was dropped"),
                _ = (&mut timeout).fuse() => panic!("timed out waiting for {what}"),
            };
            if let Some(found) = pick(&event) {
                return found;
            }
        }
    }

    async fn wait_for_status(
        &mut self,
        plugin: &str,
        wanted: impl Fn(&PluginStatus) -> bool,
    ) -> PluginStatus {
        self.wait_for(&format!("a status of {plugin}"), |event| match event {
            PluginEvent::StatusChanged { plugin_id, status } if plugin_id == plugin => {
                if wanted(status) {
                    return Some(status.clone());
                }
                if let PluginStatus::Failed(reason) = status {
                    panic!("{plugin} failed unexpectedly: {reason}");
                }
                None
            }
            _ => None,
        })
        .await
    }

    async fn enable(&mut self, plugin: &str, cx: &mut TestAppContext) {
        self.manager
            .update(cx, |manager, cx| manager.enable(plugin, cx))
            .unwrap();
        self.wait_for_status(plugin, |status| *status == PluginStatus::Active)
            .await;
    }

    /// Enables a plugin that is expected to end up failed; returns why.
    async fn enable_failing(&mut self, plugin: &str, cx: &mut TestAppContext) -> String {
        self.manager
            .update(cx, |manager, cx| manager.enable(plugin, cx))
            .unwrap();
        self.failure(plugin).await
    }

    async fn failure(&mut self, plugin: &str) -> String {
        match self
            .wait_for_status(plugin, |status| matches!(status, PluginStatus::Failed(_)))
            .await
        {
            PluginStatus::Failed(reason) => reason.to_string(),
            other => unreachable!("{other:?}"),
        }
    }

    /// Runs a probe action and returns the outcome the probe reports.
    async fn probe(&mut self, action: &str, cx: &mut TestAppContext) -> String {
        let sent = self.manager.read_with(cx, |manager, _| {
            manager.run_plugin_action("test-probe", action)
        });
        assert!(sent, "the probe is not running");
        self.notification(action).await
    }

    /// The body of the next notification titled `title`.
    async fn notification(&mut self, title: &str) -> String {
        self.wait_for(
            &format!("the notification `{title}`"),
            |event| match event {
                PluginEvent::NotificationRequested { notification, .. }
                    if notification.title() == title =>
                {
                    Some(notification.body().to_string())
                }
                _ => None,
            },
        )
        .await
    }

    fn status(&self, plugin: &str, cx: &mut TestAppContext) -> PluginStatus {
        self.manager.read_with(cx, |manager, _| {
            manager.plugin(plugin).unwrap().status().clone()
        })
    }
}

fn text_of(content: &plugin_host::UiNode, node: &str) -> String {
    match content
        .find(node)
        .unwrap_or_else(|| panic!("no node `{node}`"))
        .kind()
    {
        UiKind::Text { text, .. } => text.to_string(),
        other => panic!("`{node}` is not text: {other:?}"),
    }
}

#[gpui_kit::test]
async fn hello_toolwindow_registers_runs_and_updates(cx: &mut TestAppContext) {
    let Some(mut h) = Harness::new(&["hello-toolwindow"], |config| config, cx) else {
        return;
    };
    h.manager.read_with(cx, |manager, _| {
        let info = manager.plugin("hello-toolwindow").unwrap();
        assert_eq!(info.status(), &PluginStatus::Disabled);
        assert_eq!(info.manifest().name(), "Hello Tool Window");
        assert!(manager.discovery_errors().is_empty());
    });
    assert!(cx.update(|cx| {
        ActionRegistry::global(cx)
            .spec("hello-toolwindow.greet")
            .is_none()
    }));

    h.enable("hello-toolwindow", cx).await;

    // Activation registered the action, the tool window and the widget.
    cx.update(|cx| {
        let registry = ActionRegistry::global(cx);
        let spec = registry
            .spec("hello-toolwindow.greet")
            .expect("action registered");
        assert_eq!(spec.text(), "Hello: Greet");
        assert!(registry.has_handler("hello-toolwindow.greet"));
    });
    h.manager.read_with(cx, |manager, _| {
        assert_eq!(
            manager
                .action_owner("hello-toolwindow.greet")
                .map(|id| id.as_ref()),
            Some("hello-toolwindow")
        );
        let tool_window = manager.tool_window("hello-toolwindow", "hello").unwrap();
        assert_eq!(tool_window.title(), "Hello");
        assert_eq!(tool_window.anchor(), ToolWindowAnchor::Right);
        assert_eq!(tool_window.key(), "hello-toolwindow/hello");
        let content = tool_window
            .content()
            .expect("content set during activation");
        assert_eq!(text_of(content, "count"), "Clicked 0 times");
        assert!(matches!(
            content.find("increment").unwrap().kind(),
            UiKind::Button { label, primary: true, enabled: true, .. } if label == "Increment"
        ));
        let widget = manager.status_widgets().next().unwrap();
        assert_eq!(widget.text(), "Hello: 0");
        assert_eq!(
            widget.action_id().map(|id| id.as_ref()),
            Some("hello-toolwindow.greet")
        );
    });

    // Running the action through the registry, as a key binding or Find
    // Action would, reaches the plugin and comes back as a notification.
    let window = cx.add_empty_window();
    assert!(window.update(|window, cx| actions::run_action("hello-toolwindow.greet", window, cx)));
    let notification = h
        .wait_for("the greeting", |event| match event {
            PluginEvent::NotificationRequested {
                plugin_id,
                notification,
            } => {
                assert_eq!(plugin_id, "hello-toolwindow");
                Some(notification.clone())
            }
            _ => None,
        })
        .await;
    assert_eq!(notification.kind(), NotificationKind::Information);
    assert_eq!(notification.title(), "Hello");
    assert_eq!(notification.body(), "Greetings! The counter is at 0.");
    assert_eq!(notification.actions()[0].label(), "Greet again");
    assert_eq!(
        notification.actions()[0].action_id(),
        "hello-toolwindow.greet"
    );

    // UI events update the tool window content.
    for expected in ["Clicked 1 times", "Clicked 2 times"] {
        let sent = h.manager.read_with(cx, |manager, _| {
            manager.dispatch_ui_event("hello-toolwindow", "hello", "increment", UiEvent::Clicked)
        });
        assert!(sent);
        let content = h
            .wait_for("new tool window content", |event| match event {
                PluginEvent::ToolWindowContentChanged {
                    tool_window_id,
                    content,
                    ..
                } => {
                    assert_eq!(tool_window_id, "hello");
                    Some(content.clone())
                }
                _ => None,
            })
            .await;
        assert_eq!(text_of(&content, "count"), expected);
    }
    h.wait_for("the widget update", |event| match event {
        PluginEvent::StatusWidgetChanged { widget } if widget.text() == "Hello: 2" => Some(()),
        _ => None,
    })
    .await;
    h.manager.read_with(cx, |manager, _| {
        let content = manager
            .tool_window("hello-toolwindow", "hello")
            .unwrap()
            .content()
            .unwrap();
        assert_eq!(text_of(content, "count"), "Clicked 2 times");
    });

    // Disabling removes every contribution.
    h.manager
        .update(cx, |manager, cx| manager.disable("hello-toolwindow", cx))
        .unwrap();
    h.wait_for("the tool window removal", |event| {
        matches!(event, PluginEvent::ToolWindowUnregistered { .. }).then_some(())
    })
    .await;
    assert_eq!(h.status("hello-toolwindow", cx), PluginStatus::Disabled);
    cx.update(|cx| {
        let registry = ActionRegistry::global(cx);
        assert!(registry.spec("hello-toolwindow.greet").is_none());
        assert!(!registry.has_handler("hello-toolwindow.greet"));
    });
    h.manager.read_with(cx, |manager, _| {
        assert_eq!(manager.tool_windows().count(), 0);
        assert_eq!(manager.status_widgets().count(), 0);
        assert!(!manager.run_plugin_action("hello-toolwindow", "hello-toolwindow.greet"));
    });

    // And it can be enabled again, starting from a fresh instance.
    h.enable("hello-toolwindow", cx).await;
    h.manager.read_with(cx, |manager, _| {
        let content = manager
            .tool_window("hello-toolwindow", "hello")
            .unwrap()
            .content()
            .unwrap();
        assert_eq!(text_of(content, "count"), "Clicked 0 times");
    });
}

#[gpui_kit::test]
async fn lang_rust_registers_rust_analyzer(cx: &mut TestAppContext) {
    let Some(mut h) = Harness::new(&["lang-rust"], |config| config, cx) else {
        return;
    };
    h.enable("lang-rust", cx).await;

    let servers = h.language.lsp_servers();
    assert_eq!(servers.len(), 1);
    assert_eq!(servers[0].plugin_id(), "lang-rust");
    assert_eq!(servers[0].id(), "rust-analyzer");
    assert_eq!(servers[0].language_id(), "rust");
    assert_eq!(servers[0].command(), "rust-analyzer");
    assert_eq!(servers[0].file_globs(), ["*.rs"]);
    assert!(servers[0].args().is_empty());
    h.manager.read_with(cx, |manager, _| {
        assert_eq!(manager.lsp_servers().count(), 1)
    });

    h.manager
        .update(cx, |manager, cx| manager.unload("lang-rust", cx))
        .unwrap();
    assert!(h.language.lsp_servers().is_empty());
    h.manager.read_with(cx, |manager, _| {
        assert!(manager.plugin("lang-rust").is_none());
        assert_eq!(manager.lsp_servers().count(), 0);
    });
}

#[gpui_kit::test]
async fn capabilities_confine_the_filesystem_process_and_editor(cx: &mut TestAppContext) {
    let Some(mut h) = Harness::new(&["test-probe"], |config| config, cx) else {
        return;
    };
    h.manager
        .update(cx, |manager, cx| manager.enable("test-probe", cx))
        .unwrap();
    // Standard output is captured into the log, not inherited.
    h.wait_for("the captured stdout line", |event| match event {
        PluginEvent::Log { message, level, .. } if message == "probe activated" => {
            assert_eq!(*level, plugin_host::LogLevel::Info);
            Some(())
        }
        _ => None,
    })
    .await;
    h.wait_for_status("test-probe", |status| *status == PluginStatus::Active)
        .await;

    // The granted project root is readable, through the host API and WASI.
    assert_eq!(
        h.probe("probe.fs-inside", cx).await,
        "ok: hello from the project"
    );
    assert_eq!(
        h.probe("probe.wasi-inside", cx).await,
        "ok: hello from the project"
    );

    // Anything else is not: an absolute path elsewhere, `..` out of the root.
    let outside = h.probe("probe.fs-outside", cx).await;
    assert!(outside.contains("CapabilityDenied"), "{outside}");
    let escape = h.probe("probe.fs-escape", cx).await;
    assert!(escape.contains("CapabilityDenied"), "{escape}");
    let wasi = h.probe("probe.wasi-outside", cx).await;
    assert!(wasi.starts_with("error: "), "{wasi}");

    // No environment or arguments leak in.
    assert_eq!(h.probe("probe.env", cx).await, "vars=0 args=0");

    // `process` was neither requested nor granted.
    let process = h.probe("probe.process", cx).await;
    assert!(process.contains("CapabilityDenied"), "{process}");

    // The manifest asks for `editor = "read"`: reading works, editing does not.
    h.editor
        .open_document("file:///project/main.rs", "fn main() {}");
    assert_eq!(h.probe("probe.editor", cx).await, "ok: fn main() {}");
    let write = h.probe("probe.editor-write", cx).await;
    assert!(write.contains("CapabilityDenied"), "{write}");
    assert_eq!(
        h.editor.text("file:///project/main.rs").unwrap(),
        "fn main() {}"
    );

    assert_eq!(h.status("test-probe", cx), PluginStatus::Active);
}

#[gpui_kit::test]
async fn ungranted_roots_and_editor_are_denied(cx: &mut TestAppContext) {
    // Same probe, but its manifest requests nothing.
    let Some(mut h) = Harness::new(&[], |config| config, cx) else {
        return;
    };
    // Skips, like the other tests, when the probe plugin is not built.
    let Some(_) = install("test-probe", &h.plugins_dir, |manifest| {
        manifest.split("[capabilities]").next().unwrap().to_owned()
    }) else {
        return;
    };
    h.manager.update(cx, |manager, cx| manager.discover(cx));
    h.enable("test-probe", cx).await;

    let inside = h.probe("probe.fs-inside", cx).await;
    assert!(inside.contains("CapabilityDenied"), "{inside}");
    let wasi = h.probe("probe.wasi-inside", cx).await;
    assert!(wasi.starts_with("error: "), "{wasi}");
    h.editor
        .open_document("file:///project/main.rs", "fn main() {}");
    let editor = h.probe("probe.editor", cx).await;
    assert!(editor.contains("CapabilityDenied"), "{editor}");
}

#[cfg(unix)]
#[gpui_kit::test]
async fn process_needs_both_the_request_and_the_grant(cx: &mut TestAppContext) {
    let requesting =
        |manifest: String| manifest.replace("[capabilities]", "[capabilities]\nprocess = true");

    // Requested but not granted by the user.
    let Some(mut h) = Harness::new(&[], |config| config, cx) else {
        return;
    };
    // Skips, like the other tests, when the probe plugin is not built.
    let Some(_) = install("test-probe", &h.plugins_dir, requesting) else {
        return;
    };
    h.manager.update(cx, |manager, cx| manager.discover(cx));
    h.enable("test-probe", cx).await;
    let denied = h.probe("probe.process", cx).await;
    assert!(denied.contains("CapabilityDenied"), "{denied}");

    // Granting takes effect on the next activation.
    h.manager
        .update(cx, |manager, cx| {
            manager.set_process_granted("test-probe", true);
            manager.reload("test-probe", cx)
        })
        .unwrap();
    h.wait_for_status("test-probe", |status| *status == PluginStatus::Active)
        .await;
    assert_eq!(h.probe("probe.process", cx).await, "ok: hi\n");
}

#[gpui_kit::test]
async fn a_runaway_call_is_interrupted_and_the_plugin_disabled(cx: &mut TestAppContext) {
    let limits = SandboxLimits::default().with_call_timeout(Duration::from_millis(300));
    let Some(mut h) = Harness::new(
        &["test-probe", "hello-toolwindow"],
        |config| config.with_limits(limits),
        cx,
    ) else {
        return;
    };
    h.enable("test-probe", cx).await;
    h.enable("hello-toolwindow", cx).await;
    assert!(cx.update(|cx| ActionRegistry::global(cx).spec("probe.spin").is_some()));

    let started = std::time::Instant::now();
    assert!(h.manager.read_with(cx, |manager, _| {
        manager.run_plugin_action("test-probe", "probe.spin")
    }));
    let reason = h.failure("test-probe").await;
    assert!(
        reason.contains("on-action") && reason.contains("interrupted"),
        "{reason}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(30),
        "the deadline did not fire promptly"
    );

    // The plugin is disabled and its contributions are gone...
    assert!(matches!(
        h.status("test-probe", cx),
        PluginStatus::Failed(_)
    ));
    cx.update(|cx| {
        let registry = ActionRegistry::global(cx);
        assert!(registry.spec("probe.spin").is_none());
        assert!(!registry.has_handler("probe.spin"));
    });
    assert!(!h.manager.read_with(cx, |manager, _| {
        manager.run_plugin_action("test-probe", "probe.spin")
    }));

    // ...while the IDE and other plugins carry on.
    assert_eq!(h.status("hello-toolwindow", cx), PluginStatus::Active);
    h.manager.read_with(cx, |manager, _| {
        assert!(manager.dispatch_ui_event(
            "hello-toolwindow",
            "hello",
            "increment",
            UiEvent::Clicked
        ));
    });
    h.wait_for("content from the healthy plugin", |event| {
        matches!(event, PluginEvent::ToolWindowContentChanged { .. }).then_some(())
    })
    .await;

    // The failed plugin can be started again.
    h.enable("test-probe", cx).await;
    assert_eq!(h.probe("probe.env", cx).await, "vars=0 args=0");
}

#[gpui_kit::test]
async fn traps_and_memory_exhaustion_disable_the_plugin(cx: &mut TestAppContext) {
    let limits = SandboxLimits::default().with_max_memory_bytes(48 << 20);
    let Some(mut h) = Harness::new(&["test-probe"], |config| config.with_limits(limits), cx) else {
        return;
    };

    h.enable("test-probe", cx).await;
    assert!(h.manager.read_with(cx, |manager, _| {
        manager.run_plugin_action("test-probe", "probe.panic")
    }));
    let reason = h.failure("test-probe").await;
    assert!(
        reason.contains("on-action") && reason.contains("trapped"),
        "{reason}"
    );

    // Allocating past the memory cap fails inside the sandbox.
    h.enable("test-probe", cx).await;
    assert!(h.manager.read_with(cx, |manager, _| {
        manager.run_plugin_action("test-probe", "probe.memory")
    }));
    let reason = h.failure("test-probe").await;
    assert!(reason.contains("trapped"), "{reason}");
    assert!(cx.update(|cx| ActionRegistry::global(cx).spec("probe.memory").is_none()));
}

#[gpui_kit::test]
async fn settings_round_trip_and_activation_errors(cx: &mut TestAppContext) {
    let Some(mut h) = Harness::new(&["test-probe"], |config| config, cx) else {
        return;
    };
    h.enable("test-probe", cx).await;

    // The plugin writes its own settings; the host sees them.
    assert_eq!(h.probe("probe.settings", cx).await, "ok: 1");
    assert_eq!(h.probe("probe.settings", cx).await, "ok: 2");
    h.manager.read_with(cx, |manager, _| {
        assert_eq!(manager.setting("test-probe", "count"), Some(json!(2)));
        assert_eq!(manager.setting_keys("test-probe"), ["count"]);
    });

    // The host changes a setting; the plugin is told.
    h.manager
        .update(cx, |manager, cx| {
            manager.set_setting("test-probe", "count", Some(json!(40)), cx)
        })
        .unwrap();
    assert_eq!(h.notification("settings-changed").await, "count=40");
    assert_eq!(h.probe("probe.settings", cx).await, "ok: 41");
    h.manager
        .update(cx, |manager, cx| {
            manager.set_setting("test-probe", "count", None, cx)
        })
        .unwrap();
    assert_eq!(h.notification("settings-changed").await, "count=<removed>");

    // An `activate` that returns an error leaves the plugin failed, with the
    // plugin's message, and registers nothing.
    h.manager.update(cx, |manager, cx| {
        manager.disable("test-probe", cx).unwrap();
        manager
            .set_setting("test-probe", "fail-activation", Some(json!(true)), cx)
            .unwrap();
    });
    let reason = h.enable_failing("test-probe", cx).await;
    assert_eq!(reason, "activation failed: activation refused by setting");
    assert!(cx.update(|cx| ActionRegistry::global(cx).spec("probe.spin").is_none()));
}

#[gpui_kit::test]
async fn an_action_id_taken_by_the_ide_fails_activation(cx: &mut TestAppContext) {
    let Some(mut h) = Harness::new(&["hello-toolwindow"], |config| config, cx) else {
        return;
    };
    cx.update(|cx| {
        ActionRegistry::global_mut(cx).register(actions::ActionSpec::new(
            "hello-toolwindow.greet",
            "Built-in",
        ));
    });
    let reason = h.enable_failing("hello-toolwindow", cx).await;
    assert!(reason.contains("already taken"), "{reason}");
    // The IDE's own action is untouched.
    cx.update(|cx| {
        let registry = ActionRegistry::global(cx);
        assert_eq!(
            registry.spec("hello-toolwindow.greet").unwrap().text(),
            "Built-in"
        );
    });
}

#[gpui_kit::test]
async fn discovery_reports_broken_packages(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let tmp = tempfile::tempdir().unwrap();
    let plugins_dir = tmp.path().join("plugins");
    let package = |name: &str, manifest: &str, with_component: bool| {
        let dir = plugins_dir.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("plugin.toml"), manifest).unwrap();
        if with_component {
            std::fs::write(dir.join("plugin.wasm"), b"not a component").unwrap();
        }
    };
    let manifest = |id: &str| {
        format!(
            "id = \"{id}\"\nname = \"N\"\nversion = \"1.0.0\"\ncomponent = \"plugin.wasm\"\napi = \"0.1\"\n"
        )
    };
    package("a-good", &manifest("good"), true);
    package("b-duplicate", &manifest("good"), true);
    package(
        "c-network",
        &format!("{}[capabilities]\nnetwork = true\n", manifest("net")),
        true,
    );
    package("d-no-component", &manifest("empty"), false);
    package(
        "e-future-api",
        &manifest("future").replace("0.1", "9.0"),
        true,
    );
    std::fs::create_dir_all(plugins_dir.join("not-a-plugin")).unwrap();

    cx.update(actions::init);
    let manager = cx.new(|cx| {
        let mut manager =
            PluginManager::new(PluginHostConfig::new().with_plugins_dir(&plugins_dir), cx);
        manager.discover(cx);
        manager
    });
    let mut events = cx.events(&manager);

    manager.read_with(cx, |manager, _| {
        let ids: Vec<_> = manager
            .plugins()
            .map(|plugin| plugin.id().to_owned())
            .collect();
        assert_eq!(ids, ["good"]);
        let errors: Vec<_> = manager
            .discovery_errors()
            .iter()
            .map(|error| {
                let dir = error
                    .dir()
                    .file_name()
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .to_owned();
                (dir, error.error().to_string())
            })
            .collect();
        assert_eq!(errors.len(), 4, "{errors:?}");
        assert!(
            errors[0].0 == "b-duplicate" && errors[0].1.contains("already provided"),
            "{errors:?}"
        );
        assert!(
            errors[1].0 == "c-network" && errors[1].1.contains("network"),
            "{errors:?}"
        );
        assert!(
            errors[2].0 == "d-no-component" && errors[2].1.contains("does not exist"),
            "{errors:?}"
        );
        assert!(
            errors[3].0 == "e-future-api" && errors[3].1.contains("API 9.0.0"),
            "{errors:?}"
        );
    });

    manager.update(cx, |manager, cx| {
        assert_eq!(
            manager.enable("missing", cx),
            Err(PluginError::UnknownPlugin("missing".into()))
        );
        assert_eq!(
            manager.disable("missing", cx),
            Err(PluginError::UnknownPlugin("missing".into()))
        );
        // A file that is not a component fails on the plugin thread, not here.
        manager.enable("good", cx).unwrap();
        assert_eq!(
            manager.plugin("good").unwrap().status(),
            &PluginStatus::Loading
        );
    });
    let reason = loop {
        match events.next().await.unwrap() {
            PluginEvent::StatusChanged {
                status: PluginStatus::Failed(reason),
                ..
            } => break reason,
            _ => continue,
        }
    };
    assert!(reason.contains("cannot load the component"), "{reason}");
}

#[gpui_kit::test]
async fn api_0_1_components_still_load_and_work(cx: &mut TestAppContext) {
    // compat-v01 is built from the frozen 0.1 WIT, not the SDK.
    let Some(mut h) = Harness::new(&["compat-v01"], |config| config, cx) else {
        return;
    };
    h.manager.read_with(cx, |manager, _| {
        let manifest = manager.plugin("compat-v01").unwrap().manifest().clone();
        assert_eq!(manifest.api(), &semver::Version::new(0, 1, 0));
    });
    h.manager
        .update(cx, |manager, cx| manager.enable("compat-v01", cx))
        .unwrap();
    // `activate` receives the host's API version.
    assert_eq!(h.notification("compat.activated").await, "0.3.0");
    h.wait_for_status("compat-v01", |status| *status == PluginStatus::Active)
        .await;

    // Imports (actions, settings, notifications) and exports work.
    assert!(
        cx.add_empty_window()
            .update(|window, cx| actions::run_action("compat.ping", window, cx))
    );
    assert_eq!(h.notification("compat.ping").await, "pong 1 true");
    h.manager.read_with(cx, |manager, _| {
        assert_eq!(manager.setting("compat-v01", "count"), Some(json!(1)));
    });
    h.manager
        .update(cx, |manager, cx| {
            manager.set_setting("compat-v01", "count", Some(json!(5)), cx)
        })
        .unwrap();
    assert_eq!(h.notification("settings-changed").await, "count=5");
    assert!(cx.update(|cx| actions::ActionRegistry::global(cx).has_handler("compat.ping")));

    // Editor events never reach it: it cannot subscribe, and the host does
    // not call an export it lacks.
    h.editor.open_document("file:///project/a.txt", "a");
    h.manager.update(cx, |manager, cx| {
        manager.editor_event(
            EditorEvent::DocumentOpened("file:///project/a.txt".into()),
            cx,
        )
    });
    assert!(
        cx.add_empty_window()
            .update(|window, cx| actions::run_action("compat.ping", window, cx))
    );
    assert_eq!(h.notification("compat.ping").await, "pong 6 true");
    assert_eq!(h.status("compat-v01", cx), PluginStatus::Active);
}

#[gpui_kit::test]
async fn api_0_2_components_still_load_and_get_events(cx: &mut TestAppContext) {
    // compat-v02 is built from the frozen 0.2 WIT, not the SDK.
    let Some(mut h) = Harness::new(&["compat-v02"], |config| config, cx) else {
        return;
    };
    h.manager.read_with(cx, |manager, _| {
        let manifest = manager.plugin("compat-v02").unwrap().manifest().clone();
        assert_eq!(manifest.api(), &semver::Version::new(0, 2, 0));
    });
    h.manager
        .update(cx, |manager, cx| manager.enable("compat-v02", cx))
        .unwrap();
    assert_eq!(h.notification("compat2.activated").await, "0.3.0");
    h.wait_for_status("compat-v02", |status| *status == PluginStatus::Active)
        .await;

    assert!(
        cx.add_empty_window()
            .update(|window, cx| actions::run_action("compat2.ping", window, cx))
    );
    assert_eq!(h.notification("compat2.ping").await, "pong");

    // The 0.2 `events` import and `on-event` export still work.
    h.manager.update(cx, |manager, cx| {
        manager.editor_event(
            EditorEvent::ActiveEditorChanged(Some("file:///project/a.txt".into())),
            cx,
        )
    });
    assert_eq!(
        h.notification("compat2.active").await,
        "file:///project/a.txt"
    );
    assert_eq!(h.status("compat-v02", cx), PluginStatus::Active);
}

#[gpui_kit::test]
async fn settings_schema_defaults_validation_and_round_trip(cx: &mut TestAppContext) {
    let Some(mut h) = Harness::new(&["test-probe"], |config| config, cx) else {
        return;
    };
    h.manager.read_with(cx, |manager, _| {
        let with_settings: Vec<_> = manager
            .plugins_with_settings()
            .map(|info| info.id())
            .collect();
        assert_eq!(with_settings, ["test-probe"]);
        let schema = manager
            .plugin("test-probe")
            .unwrap()
            .manifest()
            .settings()
            .clone();
        let keys: Vec<_> = schema.fields().iter().map(|field| field.key()).collect();
        assert_eq!(keys, ["mode", "limit"]);
        assert_eq!(manager.setting("test-probe", "mode"), None);
        assert_eq!(
            manager.setting_value("test-probe", "mode"),
            Some(json!("calm"))
        );
        assert_eq!(manager.setting_value("test-probe", "limit"), Some(json!(3)));
    });
    h.enable("test-probe", cx).await;

    // The plugin reads the declared defaults; nothing is stored yet.
    assert_eq!(
        h.probe("probe.schema", cx).await,
        "mode=\"calm\" limit=3 keys="
    );

    // Values from Settings are checked against the schema, stored, and
    // reported through `on-settings-changed`.
    h.manager.update(cx, |manager, cx| {
        assert!(matches!(
            manager.set_setting("test-probe", "mode", Some(json!("other")), cx),
            Err(PluginError::InvalidSetting(_))
        ));
        assert!(matches!(
            manager.set_setting("test-probe", "limit", Some(json!(11)), cx),
            Err(PluginError::InvalidSetting(_))
        ));
        assert!(matches!(
            manager.set_setting("test-probe", "limit", Some(json!("3")), cx),
            Err(PluginError::InvalidSetting(_))
        ));
        manager
            .set_setting("test-probe", "mode", Some(json!("wild")), cx)
            .unwrap();
    });
    assert_eq!(h.notification("settings-changed").await, "mode=\"wild\"");
    h.manager
        .update(cx, |manager, cx| {
            manager.set_setting("test-probe", "limit", Some(json!(7)), cx)
        })
        .unwrap();
    assert_eq!(h.notification("settings-changed").await, "limit=7");
    assert_eq!(
        h.probe("probe.schema", cx).await,
        "mode=\"wild\" limit=7 keys=limit,mode"
    );

    // The plugin's own writes are checked too.
    let bad = h.probe("probe.schema-bad", cx).await;
    assert!(bad.starts_with("error:") && bad.contains("range"), "{bad}");

    // Removing a value brings the default back.
    h.manager
        .update(cx, |manager, cx| {
            manager.set_setting("test-probe", "limit", None, cx)
        })
        .unwrap();
    assert_eq!(h.notification("settings-changed").await, "limit=<removed>");
    assert_eq!(
        h.probe("probe.schema", cx).await,
        "mode=\"wild\" limit=3 keys=mode"
    );
}

#[gpui_kit::test]
async fn editor_events_reach_subscribed_plugins(cx: &mut TestAppContext) {
    let Some(mut h) = Harness::new(&["test-probe"], |config| config, cx) else {
        return;
    };
    h.enable("test-probe", cx).await;
    let doc = "file:///project/main.rs";
    h.editor.open_document(doc, "fn main() {}");

    // Before subscribing, nothing is delivered: the first event the probe
    // reports below is the save that follows the subscription.
    h.manager.update(cx, |manager, cx| {
        manager.editor_event(EditorEvent::DocumentOpened(doc.into()), cx);
        manager.editor_event(EditorEvent::ActiveEditorChanged(Some(doc.into())), cx);
    });
    assert_eq!(h.probe("probe.subscribe", cx).await, "ok: ");
    h.manager.update(cx, |manager, cx| {
        manager.editor_event(EditorEvent::DocumentSaved(doc.into()), cx)
    });
    assert_eq!(
        h.notification("event").await,
        format!("saved {doc} fn main() {{}}")
    );

    h.manager.update(cx, |manager, cx| {
        manager.editor_event(EditorEvent::DocumentOpened(doc.into()), cx)
    });
    assert_eq!(
        h.notification("event").await,
        format!("opened {doc} fn main() {{}}")
    );

    // Changes are debounced: three edits, one event with the final text.
    for text in ["fn main() { 1 }", "fn main() { 12 }", "fn main() { 123 }"] {
        h.editor.open_document(doc, text);
        h.manager.update(cx, |manager, cx| {
            manager.editor_event(EditorEvent::DocumentChanged(doc.into()), cx)
        });
    }
    cx.executor().advance_clock(DOCUMENT_CHANGE_DEBOUNCE);
    assert_eq!(
        h.notification("event").await,
        format!("changed {doc} fn main() {{ 123 }}")
    );
    h.manager.update(cx, |manager, cx| {
        manager.editor_event(EditorEvent::ActiveEditorChanged(None), cx)
    });
    assert_eq!(h.notification("event").await, "active ");

    // A save delivers a pending change first.
    h.editor.open_document(doc, "fn main() { 4 }");
    h.manager.update(cx, |manager, cx| {
        manager.editor_event(EditorEvent::DocumentChanged(doc.into()), cx);
        manager.editor_event(EditorEvent::DocumentSaved(doc.into()), cx);
    });
    assert_eq!(
        h.notification("event").await,
        format!("changed {doc} fn main() {{ 4 }}")
    );
    assert_eq!(
        h.notification("event").await,
        format!("saved {doc} fn main() {{ 4 }}")
    );

    // After unsubscribing, events stop again.
    assert_eq!(h.probe("probe.unsubscribe", cx).await, "ok: ");
    h.manager.update(cx, |manager, cx| {
        manager.editor_event(EditorEvent::DocumentSaved(doc.into()), cx);
    });
    assert_eq!(h.probe("probe.subscribe-active", cx).await, "ok: ");
    h.manager.update(cx, |manager, cx| {
        manager.editor_event(EditorEvent::DocumentSaved(doc.into()), cx);
        manager.editor_event(EditorEvent::ActiveEditorChanged(Some(doc.into())), cx);
    });
    assert_eq!(h.notification("event").await, format!("active {doc}"));
}

#[gpui_kit::test]
async fn document_events_need_editor_read_access(cx: &mut TestAppContext) {
    let Some(mut h) = Harness::new(&[], |config| config, cx) else {
        return;
    };
    let Some(_) = install("test-probe", &h.plugins_dir, |manifest| {
        manifest.replace("editor = \"read\"", "editor = \"none\"")
    }) else {
        return;
    };
    h.manager.update(cx, |manager, cx| manager.discover(cx));
    h.enable("test-probe", cx).await;
    let doc = "file:///project/main.rs";
    h.editor.open_document(doc, "secret text");

    let denied = h.probe("probe.subscribe", cx).await;
    assert!(denied.contains("editor"), "{denied}");
    assert_eq!(h.probe("probe.subscribe-active", cx).await, "ok: ");
    h.manager.update(cx, |manager, cx| {
        manager.editor_event(EditorEvent::DocumentOpened(doc.into()), cx);
        manager.editor_event(EditorEvent::DocumentSaved(doc.into()), cx);
        manager.editor_event(EditorEvent::ActiveEditorChanged(Some(doc.into())), cx);
    });
    assert_eq!(h.notification("event").await, format!("active {doc}"));
}

#[gpui_kit::test]
async fn menu_contributions_reach_the_action_groups(cx: &mut TestAppContext) {
    let Some(mut h) = Harness::new(&["test-probe"], |config| config, cx) else {
        return;
    };
    h.enable("test-probe", cx).await;
    // The probe reports after its host calls, so the menus are filled when
    // its notification arrives.
    assert_eq!(h.probe("probe.menu", cx).await, "ok: ");
    cx.update(|cx| {
        let registry = actions::ActionRegistry::global(cx);
        assert_eq!(
            registry.group_additions(TOOLS_MENU),
            [(
                "probe.env".into(),
                GroupAnchor::After("SaveFileAsTemplate".into())
            )]
        );
        assert_eq!(
            registry.group_additions(EDITOR_POPUP_MENU),
            [("probe.settings".into(), GroupAnchor::First)]
        );
        assert_eq!(registry.group_additions(PROJECT_VIEW_POPUP_MENU).len(), 1);
        let tools = registry.arrange_group(
            TOOLS_MENU,
            vec!["SaveFileAsTemplate", "IdeScriptingConsole"],
            |id| Some(*id),
        );
        assert_eq!(
            tools,
            [
                GroupItem::Own("SaveFileAsTemplate"),
                GroupItem::Added("probe.env".into()),
                GroupItem::Own("IdeScriptingConsole"),
            ]
        );
    });

    // Only the plugin's own actions can be added.
    let foreign = h.probe("probe.menu-foreign", cx).await;
    assert!(foreign.contains("no action"), "{foreign}");

    assert_eq!(h.probe("probe.unmenu", cx).await, "ok: ");
    assert!(cx.update(|cx| {
        actions::ActionRegistry::global(cx)
            .group_additions(TOOLS_MENU)
            .is_empty()
    }));

    // Stopping the plugin takes its entries out of every menu.
    h.manager
        .update(cx, |manager, cx| manager.disable("test-probe", cx))
        .unwrap();
    cx.update(|cx| {
        let registry = actions::ActionRegistry::global(cx);
        assert!(registry.group_additions(EDITOR_POPUP_MENU).is_empty());
        assert!(registry.group_additions(PROJECT_VIEW_POPUP_MENU).is_empty());
    });
}

/// A component registering the grammar its manifest declares, built into
/// `grammars/xml.wasm` when the package was laid out.
#[gpui_kit::test]
async fn a_component_registers_its_wasm_grammar(cx: &mut TestAppContext) {
    let Some(mut h) = Harness::new(&["queries-probe"], |config| config, cx) else {
        return;
    };
    h.enable("queries-probe", cx).await;
    let grammars = h.language.grammars();
    assert_eq!(grammars.len(), 1);
    let grammar = &grammars[0];
    assert_eq!(grammar.language_id(), "xml");
    assert!(grammar.file_globs().iter().any(|glob| glob == "*.xml"));
    // Paths are resolved inside the installed package.
    let package = h.plugins_dir.join("queries-probe");
    assert_eq!(grammar.grammar_path(), package.join("grammars/xml.wasm"));
    assert_eq!(
        grammar.highlights_path(),
        Some(package.join("queries/highlights.scm").as_path())
    );
    assert!(
        std::fs::read(grammar.grammar_path())
            .unwrap()
            .starts_with(b"\0asm")
    );
}

#[gpui_kit::test]
async fn a_component_registers_queries_for_its_grammar(cx: &mut TestAppContext) {
    let Some(mut h) = Harness::new(&["queries-probe"], |config| config, cx) else {
        return;
    };
    h.enable("queries-probe", cx).await;
    let queries = h.language.queries();
    assert_eq!(queries.len(), 1);
    let package = h.plugins_dir.join("queries-probe");
    let files = queries[0].files();
    assert_eq!(queries[0].language_id(), "xml");
    assert_eq!(
        files.outline(),
        Some(package.join("queries/outline.scm").as_path())
    );
    assert!(files.brackets().is_some() && files.folds().is_some() && files.indents().is_some());
    assert_eq!(files.highlights(), None);

    h.manager
        .update(cx, |manager, cx| manager.disable("queries-probe", cx))
        .unwrap();
    assert!(h.language.queries().is_empty());
}

#[gpui_kit::test]
async fn register_queries_validates_its_arguments(cx: &mut TestAppContext) {
    let Some(mut h) = Harness::new(&["test-probe"], |config| config, cx) else {
        return;
    };
    h.enable("test-probe", cx).await;
    let outcome = h.probe("probe.queries", cx).await;
    let outcomes: Vec<&str> = outcome.split(" | ").collect();
    assert_eq!(outcomes.len(), 5, "{outcome}");
    assert!(outcomes[0].contains("language id"), "{outcome}");
    assert!(outcomes[1].contains("names no query file"), "{outcome}");
    assert!(
        outcomes[2].contains("not a relative path inside the plugin package"),
        "{outcome}"
    );
    // The paths are fine, but no grammar of these languages is registered.
    assert!(
        outcomes[3].contains("no grammar of the language `probe`"),
        "{outcome}"
    );
    assert!(outcomes[4].contains("`nowhere`"), "{outcome}");
    assert!(h.language.queries().is_empty());
}

// Process rules, and the downloads the host makes for a plugin.

const PROCESS_RULES: &str = "\n[[capabilities.process]]\ncommand = \"echo\"\nargs = [\"hi\", \"**\"]\n\n\
     [[capabilities.process]]\ncommand = \"$data/bin/*\"\nargs = []\n";
const DOWNLOAD_RULES: &str =
    "\n[[capabilities.download]]\nhost = \"127.0.0.1\"\npath = \"/ok/**\"\n";

/// A harness running the probe with `rules` appended to its manifest and a
/// data directory; `None` when the probe cannot be built.
async fn probe_with_rules(
    rules: &str,
    data: &Path,
    configure: impl FnOnce(PluginHostConfig) -> PluginHostConfig,
    cx: &mut TestAppContext,
) -> Option<Harness> {
    let mut h = Harness::new(&[], |config| configure(config.with_data_dir(data)), cx)?;
    install("test-probe", &h.plugins_dir, |manifest| {
        format!("{manifest}{rules}")
    })?;
    h.manager.update(cx, |manager, cx| manager.discover(cx));
    h.enable("test-probe", cx).await;
    Some(h)
}

impl Harness {
    fn set(&self, key: &str, value: &str, cx: &mut TestAppContext) {
        self.manager
            .update(cx, |manager, cx| {
                manager.set_setting("test-probe", key, Some(json!(value)), cx)
            })
            .unwrap();
    }

    async fn spawn(&mut self, command: &str, cx: &mut TestAppContext) -> String {
        self.set("spawn", command, cx);
        self.probe("probe.spawn", cx).await
    }
}

#[cfg(unix)]
#[gpui_kit::test]
async fn process_rules_confine_commands_and_arguments(cx: &mut TestAppContext) {
    use plugin_host::{CapabilityRule, PermissionGrant};
    use std::os::unix::fs::PermissionsExt as _;

    let data = tempfile::tempdir().unwrap();
    let Some(mut h) = probe_with_rules(
        PROCESS_RULES,
        data.path(),
        |config| config.with_process_granted("test-probe"),
        cx,
    )
    .await
    else {
        return;
    };
    // A program in the plugin's data directory, and the same one outside.
    let data_dir = data.path().canonicalize().unwrap().join("test-probe");
    let script = |path: &Path| {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "#!/bin/sh\necho from-data\n").unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    script(&data_dir.join("bin/tool"));
    let outside = data.path().canonicalize().unwrap().join("outside-tool");
    script(&outside);

    assert_eq!(h.spawn("echo\nhi", cx).await, "ok: hi\n");
    assert_eq!(h.spawn("echo\nhi\nthere", cx).await, "ok: hi there\n");
    // The command is allowed, these arguments are not.
    let denied = h.spawn("echo\nbye", cx).await;
    assert!(
        denied.contains("CapabilityDenied") && denied.contains("`echo`"),
        "{denied}"
    );
    // A command no rule names.
    let denied = h.spawn("ls", cx).await;
    assert!(
        denied.contains("CapabilityDenied") && denied.contains("`ls`"),
        "{denied}"
    );
    // `$data/<glob>`: by the `$data/` spelling and by the host path.
    assert_eq!(h.spawn("$data/bin/tool", cx).await, "ok: from-data\n");
    assert_eq!(
        h.spawn(&data_dir.join("bin/tool").to_string_lossy(), cx)
            .await,
        "ok: from-data\n"
    );
    let denied = h.spawn("$data/bin/tool\nextra", cx).await;
    assert!(denied.contains("CapabilityDenied"), "{denied}");
    let denied = h.spawn("$data/bin/../../outside-tool", cx).await;
    assert!(denied.contains("CapabilityDenied"), "{denied}");
    let denied = h.spawn(&outside.to_string_lossy(), cx).await;
    assert!(denied.contains("CapabilityDenied"), "{denied}");

    // Revoking a rule stops the next spawn, without a restart.
    let echo = h.manager.read_with(cx, |manager, _| {
        let permissions = manager.permissions("test-probe");
        assert_eq!(permissions.len(), 2);
        assert!(
            permissions
                .iter()
                .all(|(_, grant)| *grant == Some(PermissionGrant::Granted))
        );
        permissions[0].0.clone()
    });
    assert!(matches!(&echo, CapabilityRule::Process(rule) if rule.command() == "echo"));
    h.manager
        .update(cx, |manager, cx| {
            manager.set_permissions("test-probe", &[(echo, PermissionGrant::Denied)], cx)
        })
        .unwrap();
    assert_eq!(h.status("test-probe", cx), PluginStatus::Active);
    let denied = h.spawn("echo\nhi", cx).await;
    assert!(denied.contains("CapabilityDenied"), "{denied}");
    // The other rule still stands.
    assert_eq!(h.spawn("$data/bin/tool", cx).await, "ok: from-data\n");
}

#[gpui_kit::test]
async fn a_download_is_made_by_the_host_and_reported_to_the_plugin(cx: &mut TestAppContext) {
    use plugin_host::testing::{FixtureServer, sha256_hex};

    let data = tempfile::tempdir().unwrap();
    let Some(mut h) = probe_with_rules(
        DOWNLOAD_RULES,
        data.path(),
        |config| config.with_downloads_granted("test-probe"),
        cx,
    )
    .await
    else {
        return;
    };
    let server = FixtureServer::start();
    let payload = b"#!/bin/sh\necho served\n";
    server.serve("/ok/tool", payload.as_slice(), None);
    server.serve("/elsewhere/tool", payload.as_slice(), None);

    // A URL no granted rule covers is refused when the plugin asks.
    h.set("download-dest", "bin/tool", cx);
    h.set("download-url", &server.url("/elsewhere/tool"), cx);
    let denied = h.probe("probe.download", cx).await;
    assert!(denied.contains("CapabilityDenied"), "{denied}");
    h.set("download-url", "https://example.com/../x y", cx);
    let invalid = h.probe("probe.download", cx).await;
    assert!(invalid.starts_with("error:"), "{invalid}");
    h.set("download-url", &server.url("/ok/tool"), cx);
    h.set("download-dest", "../escape", cx);
    let invalid = h.probe("probe.download", cx).await;
    assert!(invalid.contains("InvalidArgument"), "{invalid}");
    assert!(server.requests().is_empty());

    // A bad hash fails the download; the plugin hears why.
    h.set("download-dest", "bin/tool", cx);
    h.set("download-sha256", &sha256_hex(b"other bytes"), cx);
    assert_eq!(h.probe("probe.download", cx).await, "ok: started");
    let outcome = h.notification("download-finished").await;
    assert!(
        outcome.starts_with("error:") && outcome.contains("SHA-256"),
        "{outcome}"
    );

    // The real thing: the plugin gets the host path of the file.
    h.set("download-sha256", &sha256_hex(payload), cx);
    assert_eq!(h.probe("probe.download", cx).await, "ok: started");
    let outcome = h.notification("download-finished").await;
    let expected = data
        .path()
        .canonicalize()
        .unwrap()
        .join("test-probe/bin/tool");
    assert_eq!(outcome, format!("ok: {}", expected.display()));
    assert_eq!(std::fs::read(&expected).unwrap(), payload);
    h.manager
        .read_with(cx, |manager, _| assert_eq!(manager.downloads().count(), 0));

    // What it downloaded may be a language server's command; a file
    // elsewhere may not.
    h.set("lsp-command", &expected.to_string_lossy(), cx);
    assert_eq!(h.probe("probe.lsp", cx).await, "ok: ");
    h.set("lsp-command", "$data/bin/tool", cx);
    assert_eq!(h.probe("probe.lsp", cx).await, "ok: ");
    h.set("lsp-command", "probe-language-server", cx);
    assert_eq!(h.probe("probe.lsp", cx).await, "ok: ");
    h.set("lsp-command", "/bin/sh", cx);
    let denied = h.probe("probe.lsp", cx).await;
    assert!(denied.contains("CapabilityDenied"), "{denied}");
    let commands: Vec<String> = h
        .language
        .lsp_servers()
        .iter()
        .map(|server| server.command().to_string())
        .collect();
    let path = expected.to_string_lossy().into_owned();
    assert_eq!(commands, [&path, &path, "probe-language-server"]);

    // A download cancelled by the plugin ends as an error.
    assert_eq!(h.probe("probe.download-cancel", cx).await, "ok: cancelled");
    let outcome = h.notification("download-finished").await;
    assert!(outcome.contains("cancelled"), "{outcome}");
}

#[gpui_kit::test]
async fn downloads_need_the_grant_and_stop_with_the_plugin(cx: &mut TestAppContext) {
    use std::io::{Read as _, Write as _};

    let data = tempfile::tempdir().unwrap();
    let Some(mut h) = probe_with_rules(DOWNLOAD_RULES, data.path(), |config| config, cx).await
    else {
        return;
    };
    // A server that sends a large file a few bytes at a time, and tells
    // when the client hangs up.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (hung_up, client_gone) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let mut request = [0u8; 4096];
        let _ = stream.read(&mut request);
        let _ = stream.write_all(
            b"HTTP/1.1 200 OK\r\nContent-Length: 100000000\r\nConnection: close\r\n\r\n",
        );
        while stream.write_all(&[0u8; 256]).is_ok() {
            std::thread::sleep(Duration::from_millis(5));
        }
        let _ = hung_up.send(());
    });
    h.set(
        "download-url",
        &format!("http://127.0.0.1:{port}/ok/big"),
        cx,
    );
    h.set("download-dest", "big", cx);

    // Requested in the manifest but not granted by the user.
    let denied = h.probe("probe.download", cx).await;
    assert!(denied.contains("CapabilityDenied"), "{denied}");

    // Granting restarts the plugin with the rule.
    let rule = h.manager.read_with(cx, |manager, _| {
        assert!(manager.needs_permission("test-probe"));
        manager.permissions("test-probe")[0].0.clone()
    });
    h.manager
        .update(cx, |manager, cx| {
            manager.set_permissions(
                "test-probe",
                &[(rule, plugin_host::PermissionGrant::Granted)],
                cx,
            )
        })
        .unwrap();
    h.wait_for_status("test-probe", |status| *status == PluginStatus::Active)
        .await;
    assert_eq!(h.probe("probe.download", cx).await, "ok: started");

    // It shows as a running download, with its title and progress.
    let manager = h.manager.clone();
    h.wait_for("progress of the download", |event| match event {
        PluginEvent::DownloadsChanged { .. } => Some(()),
        _ => None,
    })
    .await;
    cx.run_until_parked();
    manager.read_with(cx, |manager, _| {
        let downloads: Vec<_> = manager.downloads().collect();
        assert_eq!(downloads.len(), 1);
        assert_eq!(downloads[0].plugin_id(), "test-probe");
        assert_eq!(downloads[0].title(), "Downloading the probe file");
    });

    // Unloading the plugin cancels it: the host hangs up.
    h.manager
        .update(cx, |manager, cx| manager.unload("test-probe", cx))
        .unwrap();
    h.manager
        .read_with(cx, |manager, _| assert_eq!(manager.downloads().count(), 0));
    client_gone
        .recv_timeout(EVENT_TIMEOUT)
        .expect("the download was not cancelled");
    assert!(!data.path().join("test-probe/big").exists());
}
