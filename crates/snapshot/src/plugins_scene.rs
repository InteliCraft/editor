//! The `plugins-*` scenes: Settings › Plugins over a fixed marketplace
//! index, offline. Installed packages live in a scratch directory under the
//! system temp dir; nothing is fetched and no plugin runs.

use std::path::PathBuf;

use gpui_kit::{AnyView, App, AppContext as _, Entity, Window};
use plugin_host::marketplace::{Marketplace, MarketplaceConfig, MarketplaceIndex};
use plugin_host::{PluginHostConfig, PluginManager};
use settings::{SettingsDialog, SettingsPage};

const ICON: &str = r##"<svg width="40" height="40" viewBox="0 0 40 40" xmlns="http://www.w3.org/2000/svg"><rect x="4" y="4" width="32" height="32" rx="8" fill="#3574F0"/><path d="M13 20h14M20 13v14" stroke="#FFFFFF" stroke-width="3" stroke-linecap="round"/></svg>"##;

const README: &str = "# Rust Analyzer Bridge\n\nRuns **rust-analyzer** for Rust files and shows \
its diagnostics, completions and inlay hints in the editor.\n\n## Features\n\n- Go to \
definition and Find Usages\n- Inlay type hints\n- `cargo check` on save\n\n## Requirements\n\n\
Install the server with `rustup component add rust-analyzer`.\n";

fn index() -> MarketplaceIndex {
    // An attested release names the CI run that built it.
    let version = |version: &str, process: bool, attested: bool| {
        let mut release = serde_json::json!({
            "version": version, "api": "0.1",
            "url": format!("https://github.com/example/x/releases/download/v{version}/x.zip"),
            "download_url": format!("https://plugins.intelicraft.dev/v1/download/x/{version}"),
            "sha256": "00", "size": 1, "published": "2026-12-01T00:00:00Z",
            "prerelease": false, "attested": attested,
            "capabilities": {
                "process": process, "editor": "read",
                "fs": [{"root": "project", "access": "read"}],
            },
        });
        if attested {
            release["provenance"] = serde_json::json!({
                "repo": "example/x",
                "workflow": format!("example/x/.github/workflows/release.yml@refs/tags/v{version}"),
                "commit": "4b64dd3a03ec002258d6268d712fd93716d6ab57",
                "run_url": "https://github.com/example/x/actions/runs/1",
            });
        }
        release
    };
    let plugin = |id: &str,
                  name: &str,
                  description: &str,
                  rating: Option<(f64, u64)>,
                  installs: u64,
                  verified: bool,
                  tags: &[&str],
                  versions: Vec<serde_json::Value>| {
        let mut plugin = serde_json::json!({
            "id": id, "name": name, "description": description,
            "repo": format!("example/{id}"), "tags": tags, "verified": verified,
            "installs": installs, "updated": "2026-12-01T00:00:00Z",
            "readme": if id == "rust-analyzer-bridge" { README.to_owned() } else { format!("# {name}\n\n{description}") },
            "icon": if verified { Some(ICON) } else { None },
            "versions": versions,
        });
        if let Some((average, count)) = rating {
            plugin["rating"] = serde_json::json!({"average": average, "count": count});
        }
        plugin
    };
    let index = serde_json::json!({
        "schema": 2,
        "plugins": [
            plugin("rust-analyzer-bridge", "Rust Analyzer Bridge", "rust-analyzer for Rust files.",
                   Some((4.7, 212)), 18_400, true, &["language", "rust"],
                   vec![version("2.1.0", true, false), version("2.0.3", true, true)]),
            plugin("hello-toolwindow", "Hello Tool Window", "A sample tool window with a counter.",
                   Some((4.0, 9)), 1_250, false, &["demo"], vec![version("0.2.0", false, true), version("0.1.0", false, true)]),
            plugin("todo-highlighter", "TODO Highlighter", "Highlights TODO and FIXME comments.",
                   Some((3.4, 41)), 6_020, true, &["editor"], vec![version("1.4.2", false, true)]),
            plugin("toml-tools", "TOML Tools", "Formatting and validation for TOML files.",
                   Some((4.3, 18)), 3_310, false, &["language"], vec![version("0.9.1", false, true)]),
            plugin("git-blame-plus", "Git Blame Plus", "Inline blame with commit details.",
                   None, 420, false, &["vcs"], vec![version("0.3.0", true, false)]),
        ],
    });
    MarketplaceIndex::parse(&index.to_string()).expect("the scene's index parses")
}

/// A scratch plugins directory with `hello-toolwindow` 0.1.0 (an update is
/// in the index) and `todo-highlighter` 1.4.2 (disabled).
fn installed_plugins(with_rules: bool) -> (PathBuf, PathBuf) {
    let base = std::env::temp_dir().join(format!(
        "intelicraft-snapshot-plugins-{}{}",
        std::process::id(),
        if with_rules { "-rules" } else { "" }
    ));
    // One per process, so two renders never share a state file; removed
    // when this one ends.
    crate::scratch::remove_at_exit(base.clone());
    let plugins = base.join("plugins");
    for (id, name, version) in [
        ("hello-toolwindow", "Hello Tool Window", "0.1.0"),
        ("todo-highlighter", "TODO Highlighter", "1.4.2"),
    ] {
        let dir = plugins.join(id);
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(
            dir.join("plugin.toml"),
            format!(
                "id = \"{id}\"\nname = \"{name}\"\nversion = \"{version}\"\ncomponent = \"plugin.wasm\"\napi = \"0.1\"\n"
            ),
        );
        let _ = std::fs::write(dir.join("plugin.wasm"), b"");
    }
    let state = base.join("plugin-state.toml");
    let mut decisions = "[plugins.todo-highlighter]\nenabled = false\n".to_owned();
    if with_rules {
        let dir = plugins.join(RULED_ID);
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join("plugin.toml"), RULED_MANIFEST);
        let _ = std::fs::write(dir.join("plugin.wasm"), b"");
        decisions.push_str(RULED_STATE);
    }
    let _ = std::fs::write(&state, decisions);
    (plugins, state)
}

/// An installed plugin with process and download rules, for the
/// `plugin-permissions` scene.
const RULED_ID: &str = "rust-analyzer-bridge";

const RULED_MANIFEST: &str = r#"id = "rust-analyzer-bridge"
name = "Rust Analyzer Bridge"
version = "2.1.0"
description = "rust-analyzer for Rust files."
component = "plugin.wasm"
api = "0.3"

[[capabilities.process]]
command = "rust-analyzer"
args = ["--version"]

[[capabilities.process]]
command = "cargo"
args = ["metadata", "**"]

[[capabilities.process]]
command = "$data/rust-analyzer/*"

[[capabilities.download]]
host = "github.com"
path = "/rust-lang/rust-analyzer/releases/**"

[[capabilities.download]]
host = "release-assets.githubusercontent.com"
path = "/github-production-release-asset/**"
"#;

/// The user's answers: one program refused, one download not answered.
const RULED_STATE: &str = r#"
[[plugins.rust-analyzer-bridge.process]]
command = "rust-analyzer"
args = ["--version"]
grant = "granted"

[[plugins.rust-analyzer-bridge.process]]
command = "cargo"
args = ["metadata", "**"]
grant = "denied"

[[plugins.rust-analyzer-bridge.process]]
command = "$data/rust-analyzer/*"
args = ["**"]
grant = "granted"

[[plugins.rust-analyzer-bridge.download]]
host = "github.com"
path = "/rust-lang/rust-analyzer/releases/**"
grant = "granted"
"#;

fn dialog(selected: Option<&str>, window: &mut Window, cx: &mut App) -> Entity<SettingsDialog> {
    dialog_over(selected, false, window, cx)
}

fn dialog_over(
    selected: Option<&str>,
    with_rules: bool,
    window: &mut Window,
    cx: &mut App,
) -> Entity<SettingsDialog> {
    settings::init_with_path(None, cx);
    let (plugins_dir, state) = installed_plugins(with_rules);
    let config = PluginHostConfig::new()
        .with_plugins_dir(plugins_dir)
        .with_state_file(state);
    let manager = cx.new(|cx| {
        let mut manager = PluginManager::new(config, cx);
        // Listed, not started: no plugin runs in a scene.
        manager.discover(cx);
        manager
    });
    let marketplace = cx.new(|cx| {
        let mut marketplace = Marketplace::new(manager, MarketplaceConfig::new(), cx);
        marketplace.set_index(index(), cx);
        marketplace
    });
    settings::set_marketplace(marketplace, cx);
    let dialog = cx.new(|cx| SettingsDialog::new(SettingsPage::Plugins, window, cx));
    if let Some(page) = dialog.read(cx).plugins_page().cloned() {
        page.update(cx, |page, cx| {
            if let Some(id) = selected {
                page.select_plugin(id.into(), window, cx);
            }
        });
    }
    dialog
}

/// The unified page: Installed, then Marketplace sorted by rating, the
/// first installed plugin (with an update) selected.
pub fn build_marketplace(window: &mut Window, cx: &mut App) -> AnyView {
    dialog(Some("hello-toolwindow"), window, cx).into()
}

/// The disabled installed plugin selected: Enable instead of Disable.
pub fn build_installed(window: &mut Window, cx: &mut App) -> AnyView {
    dialog(Some("todo-highlighter"), window, cx).into()
}

/// A verified marketplace plugin's details: its rating and installs,
/// Install with the version selector, the README and capabilities, and the
/// unverified-build note of its newest release.
pub fn build_detail(window: &mut Window, cx: &mut App) -> AnyView {
    dialog(Some("rust-analyzer-bridge"), window, cx).into()
}

/// An installed plugin's Permissions tab: a check box per process and
/// download rule, one refused and one not answered yet.
pub fn build_permissions(window: &mut Window, cx: &mut App) -> AnyView {
    let dialog = dialog_over(Some(RULED_ID), true, window, cx);
    if let Some(page) = dialog.read(cx).plugins_page().cloned() {
        page.update(cx, |page, cx| page.show_permissions(cx));
    }
    dialog.into()
}
