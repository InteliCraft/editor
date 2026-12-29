//! End-to-end tests of the real sample plugin packages in the composed
//! application: `lang-xml` packed as `cargo xtask plugin-pack` packs it,
//! installed from that zip and highlighting an editor tab, and
//! `hello-toolwindow` installed from a marketplace through Settings ›
//! Plugins.
//!
//! The sample components are built for `wasm32-wasip2` on first use
//! (`cargo build --release --target wasm32-wasip2 --manifest-path
//! plugins/Cargo.toml`, as `cargo xtask install-plugins` does). When that
//! target is not installed the tests print how to install it and pass
//! without running. The grammar `lang-xml` declares is built from source
//! on first use and cached in `.cache/` (see `plugin_pack::testing`).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use futures::{FutureExt as _, StreamExt as _};
use gpui_kit::component::WindowExt as _;
use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{AnyWindowHandle, App, AppContext as _, Entity, TestAppContext, Window};
use intelicraft::{AppOptions, Intelicraft, Storage};
use lang_api::{LanguageId, LanguageRegistry};
use plugin_host::marketplace::{MarketplaceConfig, ProxySetting};
use plugin_host::testing::{FixtureServer, IndexPlugin, index_json, sha256_hex, zip_bytes};
use plugin_host::{PluginEvent, PluginHostConfig, PluginManager, PluginStatus};
use workspace::Workspace;

const WASM_TARGET: &str = "wasm32-wasip2";
/// Real-time limit on waiting for a plugin to load and contribute.
const TIMEOUT: Duration = Duration::from_secs(120);

const LAYOUT_XML: &str =
    "<?xml version=\"1.0\"?>\n<layout id=\"main\">\n  <button text=\"OK\"/>\n</layout>\n";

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
                .args(["build", "--release", "--target", WASM_TARGET])
                .arg("--manifest-path")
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

/// The files of the sample package `name`, as `cargo xtask plugin-pack`
/// packs them: its `plugin.toml`, its component as `plugin.wasm`, and the
/// files its manifest declares.
fn package_files(name: &str, components: &Path) -> Vec<(String, Vec<u8>)> {
    let component = components.join(format!("{}.wasm", name.replace('-', "_")));
    plugin_pack::testing::sample_package(name, Some(&component), &[])
        .expect("the package has no grammar to build")
        .files()
        .map(|(name, path)| (name.to_owned(), std::fs::read(path).unwrap()))
        .collect()
}

struct Fixture {
    _dir: tempfile::TempDir,
    /// The project folder.
    root: PathBuf,
    /// Where the application keeps its state.
    state: PathBuf,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let root = base.join("sample");
    std::fs::create_dir_all(root.join("res")).unwrap();
    std::fs::write(root.join("res/layout.xml"), LAYOUT_XML).unwrap();
    Fixture {
        state: base.join("state"),
        root,
        _dir: dir,
    }
}

/// Plugins from (and installed into) the fixture's own directories.
fn plugin_config(fixture: &Fixture) -> PluginHostConfig {
    PluginHostConfig::new()
        .with_plugins_dir(fixture.state.join("plugins"))
        .with_state_file(fixture.state.join("plugin-state.toml"))
        .with_data_dir(fixture.state.join("plugin-data"))
        .with_settings_dir(fixture.state.join("plugin-settings"))
}

fn start(cx: &mut TestAppContext, options: AppOptions) -> Entity<PluginManager> {
    // The file watcher and plugin threads wake the executor.
    cx.executor().allow_parking();
    cx.update(|cx| {
        intelicraft::init_foundation(cx).unwrap();
        intelicraft::init(options, cx);
    });
    cx.read(|cx| Intelicraft::plugins(cx).unwrap().manager().clone())
}

async fn open(cx: &mut TestAppContext, root: &Path) -> (AnyWindowHandle, Entity<Workspace>) {
    let opened = cx.update(|cx| intelicraft::open_project(root, cx));
    let opened = opened.await.expect("open the project window");
    cx.run_until_parked();
    opened
}

fn win<R>(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    f: impl FnOnce(&mut Window, &mut App) -> R,
) -> R {
    cx.update_window(window, |_, window, cx| f(window, cx))
        .unwrap()
}

/// Waits until `done` holds in `window`, waking on the plugin manager's
/// events and every few milliseconds of real time (plugins load on their
/// own threads); panics when a plugin fails or after [`TIMEOUT`].
async fn wait_until(
    cx: &mut TestAppContext,
    manager: &Entity<PluginManager>,
    window: AnyWindowHandle,
    what: &str,
    mut done: impl FnMut(&mut Window, &mut App) -> bool,
) {
    let mut events = cx.events(manager);
    let deadline = Instant::now() + TIMEOUT;
    loop {
        cx.run_until_parked();
        if win(cx, window, |window, cx| {
            window.render_frame(cx);
            done(window, cx)
        }) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        let (tick, mut ticked) = futures::channel::oneshot::channel::<()>();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            let _ = tick.send(());
        });
        futures::select_biased! {
            event = events.next().fuse() => {
                if let Some(PluginEvent::StatusChanged { status: PluginStatus::Failed(reason), .. }) = event {
                    panic!("a plugin failed: {reason}");
                }
            }
            _ = (&mut ticked).fuse() => {}
        }
    }
}

#[gpui_kit::test]
async fn the_packed_lang_xml_plugin_highlights_an_xml_file(cx: &mut TestAppContext) {
    // The zip `cargo xtask plugin-pack plugins/lang-xml` writes: a manifest
    // without code, its queries, and the grammar built from its repository.
    let Some(package) = plugin_pack::testing::sample_package("lang-xml", None, &[]) else {
        return;
    };
    let fixture = fixture();
    let zip = package.write_zip(&fixture.state.join("downloads")).unwrap();
    // An empty registry, served locally: the install is from disk.
    let server = FixtureServer::start();
    server.serve("/index.json", index_json(&[]), None);
    let options = AppOptions::in_memory()
        .with_storage(Storage::Dir(fixture.state.clone()))
        .with_plugins(plugin_config(&fixture))
        .with_marketplace(
            MarketplaceConfig::new()
                .with_index_url(server.url("/index.json"))
                // The fixture index is unsigned; signing is tested in plugin-host.
                .with_trusted_keys([])
                .with_proxy(ProxySetting::Direct),
        );
    let manager = start(cx, options);
    let (window, workspace) = open(cx, &fixture.root).await;

    // The file is open before the plugin is installed.
    let path = fixture.root.join("res/layout.xml");
    let tab = win(cx, window, |window, cx| {
        intelicraft::open_file(&workspace, &path, window, cx)
    });
    cx.run_until_parked();
    let editor = cx.read(|cx| tab.read(cx).editor().clone());
    assert!(!editor::is_wasm_grammar("xml"));
    assert!(cx.read(|cx| editor.read(cx).highlight_captures().is_empty()));

    // Install Plugin from Disk…: unpacked, loaded and enabled at once.
    let marketplace = cx.read(|cx| {
        Intelicraft::plugins(cx)
            .unwrap()
            .marketplace()
            .cloned()
            .expect("the marketplace")
    });
    marketplace.update(cx, |marketplace, cx| marketplace.install_from_disk(zip, cx));

    // The manifest declares the language on the packed grammar; the
    // application compiles it, and the open tab takes it.
    wait_until(cx, &manager, window, "the XML grammar", |_, cx| {
        editor::is_wasm_grammar("xml")
            && LanguageRegistry::try_global(cx)
                .and_then(|registry| registry.get(&LanguageId::new("xml")))
                .is_some_and(|language| language.grammar_name().is_some())
    })
    .await;
    wait_until(cx, &manager, window, "the highlighted XML", |_, cx| {
        !editor.read(cx).highlight_captures().is_empty()
    })
    .await;

    let captures: Vec<(String, String)> = cx.read(|cx| {
        editor
            .read(cx)
            .highlight_captures()
            .into_iter()
            .map(|(range, name)| (LAYOUT_XML[range].to_owned(), name.to_string()))
            .collect()
    });
    let has = |text: &str, name: &str| {
        captures
            .iter()
            .any(|(capture, capture_name)| capture == text && capture_name == name)
    };
    assert!(has("layout", "tag"), "{captures:?}");
    assert!(has("button", "tag"), "{captures:?}");
    assert!(has("id", "property"), "{captures:?}");
    assert!(has("text", "property"), "{captures:?}");
    cx.read(|cx| {
        let language = editor
            .read(cx)
            .language()
            .map(|language| language.id().clone());
        assert_eq!(language, Some(LanguageId::new("xml")));
    });

    // The queries of its `languages/xml` directory: the outline that
    // fills Structure.
    let outline: Vec<String> = cx.read(|cx| {
        let symbols = editor.read(cx).outline_symbols(cx).unwrap_or_default();
        let children = symbols.first().and_then(|root| root.children.clone());
        symbols
            .iter()
            .chain(children.iter().flatten())
            .map(|symbol| symbol.name.clone())
            .collect()
    });
    assert_eq!(outline.first().map(String::as_str), Some("layout"));
    assert!(outline.iter().any(|name| name == "button"), "{outline:?}");

    // Disabling the plugin takes its grammar away: the tab is plain text.
    manager
        .update(cx, |manager, cx| manager.disable("lang-xml", cx))
        .unwrap();
    wait_until(cx, &manager, window, "the plain text", |_, cx| {
        editor.read(cx).highlight_captures().is_empty()
    })
    .await;
    assert!(!editor::is_wasm_grammar("xml"));
    assert!(cx.read(|cx| editor.read(cx).outline_symbols(cx).is_none()));
}

#[gpui_kit::test]
async fn installing_from_the_marketplace_adds_the_plugin_to_the_window(cx: &mut TestAppContext) {
    let Some(components) = built_components() else {
        return;
    };
    const ID: &str = "hello-toolwindow";
    // The registry and the release download, served locally.
    let server = FixtureServer::start();
    let files = package_files(ID, components);
    let files: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
        .collect();
    let zip = zip_bytes(&files);
    let release = format!("/releases/{ID}-0.2.0.zip");
    server.serve(&release, zip.clone(), None);
    server.serve(
        "/index.json",
        index_json(&[IndexPlugin {
            id: ID,
            stars: 7,
            downloads: 100,
            rating: None,
            tags: &["demo"],
            versions: vec![(
                "0.2.0".into(),
                server.url(&release),
                sha256_hex(&zip),
                zip.len() as u64,
                "{}".into(),
                false,
            )],
        }]),
        None,
    );

    let fixture = fixture();
    let options = AppOptions::in_memory()
        .with_storage(Storage::Dir(fixture.state.clone()))
        .with_plugins(plugin_config(&fixture))
        .with_marketplace(
            MarketplaceConfig::new()
                .with_index_url(server.url("/index.json"))
                // The fixture index is unsigned; signing is tested in plugin-host.
                .with_trusted_keys([])
                .with_proxy(ProxySetting::Direct),
        );
    let manager = start(cx, options);
    let (window, workspace) = open(cx, &fixture.root).await;
    assert!(
        cx.read(|cx| manager.read(cx).plugin(ID).is_none()),
        "not installed yet"
    );

    // Settings › Plugins lists it in the Marketplace section.
    win(cx, window, |window, cx| {
        window.dispatch_action(
            Box::new(actions::RunAction::new(settings::SHOW_PLUGINS)),
            cx,
        );
    });
    cx.run_until_parked();
    wait_until(cx, &manager, window, "the marketplace row", |window, _| {
        window.try_find("plugins-section-marketplace").is_some()
            && window.try_find(format!("plugin-row-{ID}")).is_some()
    })
    .await;

    // Install, then OK.
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        window.click(format!("plugin-install-{ID}"), cx);
    });
    cx.run_until_parked();
    assert_eq!(
        cx.read(|cx| manager
            .read(cx)
            .plugin(ID)
            .map(|info| info.manifest().version().to_string())),
        Some("0.2.0".into())
    );
    assert!(
        fixture
            .state
            .join("plugins")
            .join(ID)
            .join("plugin.wasm")
            .is_file()
    );
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        window.click("settings-ok", cx);
    });
    cx.run_until_parked();

    // Without a restart, its stripe button appears in the project window.
    wait_until(
        cx,
        &manager,
        window,
        "the plugin's stripe button",
        |window, _| window.try_find(format!("stripe-{ID}/hello")).is_some(),
    )
    .await;
    cx.read(|cx| {
        let tool_windows = workspace.read(cx).tool_windows().read(cx);
        let hello = tool_windows.descriptor(&format!("{ID}/hello")).unwrap();
        assert_eq!(hello.title(), "Hello");
    });

    // Its action is in the main menu's Tools menu, enabled.
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        window.click("main-menu", cx);
        let tools = window.find_by_label("Tools").bounds().center();
        window.pointer_move(tools, None, cx);
    });
    cx.run_until_parked();
    let greet = win(cx, window, |window, cx| {
        window.render_frame(cx);
        window.find_by_label("Hello: Greet")
    });
    assert_ne!(
        greet.disabled(),
        Some(true),
        "the plugin's action is enabled"
    );

    // Choosing it runs the plugin, which shows its notification.
    let before = win(cx, window, |window, cx| window.notifications(cx).len());
    win(cx, window, |window, cx| {
        let item = window.find_by_label("Hello: Greet").bounds().center();
        window.pointer_move(item, None, cx);
        window.pointer_down(item, gpui_kit::MouseButton::Left, cx);
        window.pointer_up(item, gpui_kit::MouseButton::Left, cx);
    });
    wait_until(
        cx,
        &manager,
        window,
        "the plugin's notification",
        |window, cx| window.notifications(cx).len() > before,
    )
    .await;
}

/// Copies the directory `from` into `to`, recursively.
fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        let target = to.join(path.file_name().unwrap());
        if path.is_dir() {
            copy_dir(&path, &target);
        } else {
            std::fs::copy(&path, &target).unwrap();
        }
    }
}

/// A plugin without code declaring a language on the sample XML grammar.
const XMLISH_MANIFEST: &str = r#"
id = "lang-xmlish"
name = "XMLish"
version = "0.1.0"
license = "MIT OR Apache-2.0"
api = "0.3"

[grammars.xml]
repository = "https://github.com/tree-sitter-grammars/tree-sitter-xml"
rev = "0123456789abcdef0123456789abcdef01234567"
path = "xml"

[[languages]]
id = "xmlish"
name = "XMLish"
grammar = "xml"
files = ["*.xmlish"]
queries = "queries"
block-comment = ["<!--", "-->"]
indent = "  "
"#;

#[gpui_kit::test]
async fn plugins_without_code_add_languages_themes_and_schemes(cx: &mut TestAppContext) {
    let fixture = fixture();
    let plugins = fixture.state.join("plugins");
    copy_dir(
        &plugins_workspace().join("theme-dusk"),
        &plugins.join("theme-dusk"),
    );
    let xmlish = plugins.join("lang-xmlish");
    let Some(grammar) = plugin_pack::testing::xml_grammar() else {
        return;
    };
    let queries = plugin_pack::testing::xml_queries();
    std::fs::create_dir_all(xmlish.join("grammars")).unwrap();
    std::fs::create_dir_all(xmlish.join("queries")).unwrap();
    std::fs::write(xmlish.join("plugin.toml"), XMLISH_MANIFEST).unwrap();
    std::fs::copy(grammar.wasm(), xmlish.join("grammars/xml.wasm")).unwrap();
    for query in ["highlights.scm", "outline.scm"] {
        std::fs::copy(queries.join(query), xmlish.join("queries").join(query)).unwrap();
    }
    let source = "<layout>\n  <button text=\"OK\"/>\n</layout>\n";
    std::fs::write(fixture.root.join("res/main.xmlish"), source).unwrap();

    let options = AppOptions::in_memory()
        .with_storage(Storage::Dir(fixture.state.clone()))
        .with_plugins(plugin_config(&fixture));
    let manager = start(cx, options);
    let (window, workspace) = open(cx, &fixture.root).await;
    wait_until(cx, &manager, window, "both plugins", |_, cx| {
        let manager = manager.read(cx);
        ["theme-dusk", "lang-xmlish"].iter().all(|id| {
            manager
                .plugin(id)
                .is_some_and(|plugin| *plugin.status() == PluginStatus::Active)
        })
    })
    .await;

    // The language: its globs, comments, indent and grammar.
    cx.read(|cx| {
        let registry = LanguageRegistry::try_global(cx).unwrap();
        let language = registry
            .for_path(Path::new("main.xmlish"))
            .expect("the declared glob claims the file");
        assert_eq!(language.id(), &LanguageId::new("xmlish"));
        assert_eq!(
            language
                .block_comment_tokens()
                .map(|(open, close)| (open.to_string(), close.to_string())),
            Some(("<!--".to_owned(), "-->".to_owned()))
        );
        assert_eq!(
            language.indent_unit_text().map(|unit| unit.as_ref()),
            Some("  ")
        );
    });
    let path = fixture.root.join("res/main.xmlish");
    let tab = win(cx, window, |window, cx| {
        intelicraft::open_file(&workspace, &path, window, cx)
    });
    let editor = cx.read(|cx| tab.read(cx).editor().clone());
    wait_until(cx, &manager, window, "the highlighted file", |_, cx| {
        editor
            .read(cx)
            .highlight_captures()
            .iter()
            .any(|(range, name)| &source[range.clone()] == "button" && name == "tag")
    })
    .await;
    // Its outline query gives the symbols.
    let symbols = cx.read(|cx| editor.read(cx).outline_symbols(cx)).unwrap();
    assert_eq!(symbols[0].name, "layout");

    // The theme and its scheme can be chosen in Settings and apply.
    cx.update(|cx| {
        let ids: Vec<String> = ij_theme::themes(cx)
            .iter()
            .map(|theme| theme.id().to_owned())
            .collect();
        assert!(ids.iter().any(|id| id == "Dusk"), "{ids:?}");
        assert!(
            ij_theme::editor_scheme_names(cx)
                .iter()
                .any(|name| name == "Dusk")
        );
        let mut settings = settings::SettingsStore::global(cx).settings().clone();
        settings.appearance.theme = "Dusk".into();
        settings::apply_settings(settings, cx).unwrap();
        let theme = ij_theme::ActiveIjTheme::ij_theme(cx);
        assert_eq!(theme.id(), "Dusk");
        assert_eq!(theme.scheme().name(), "Dusk");

        let mut settings = settings::SettingsStore::global(cx).settings().clone();
        settings.appearance.theme = "Islands Light".into();
        settings.color_scheme.scheme = "Dusk".into();
        settings::apply_settings(settings, cx).unwrap();
        let theme = ij_theme::ActiveIjTheme::ij_theme(cx);
        assert_eq!(theme.id(), "Islands Light");
        assert_eq!(theme.scheme().name(), "Dusk", "the plugin's .icls applies");
        settings::apply_settings(
            {
                let mut settings = settings::SettingsStore::global(cx).settings().clone();
                settings.appearance.theme = "Dusk".into();
                settings
            },
            cx,
        )
        .unwrap();
    });

    // Disabling the plugins takes everything back: the default theme and
    // the theme's own scheme, and the file is plain text.
    manager
        .update(cx, |manager, cx| {
            manager.disable("theme-dusk", cx)?;
            manager.disable("lang-xmlish", cx)
        })
        .unwrap();
    cx.run_until_parked();
    cx.read(|cx| {
        let theme = ij_theme::ActiveIjTheme::ij_theme(cx);
        assert_eq!(theme.id(), "Islands Dark");
        assert_ne!(theme.scheme().name(), "Dusk");
        assert!(
            ij_theme::themes(cx)
                .iter()
                .all(|theme| theme.id() != "Dusk")
        );
        assert!(
            LanguageRegistry::try_global(cx)
                .unwrap()
                .get(&LanguageId::new("xmlish"))
                .is_none()
        );
    });
    wait_until(cx, &manager, window, "the plain text", |_, cx| {
        editor.read(cx).highlight_captures().is_empty()
    })
    .await;
}

/// A plugin without code declaring the language `shared-lang` on the
/// bundled JSON grammar, under its own name.
fn shared_language_plugin(plugins: &Path, id: &str, name: &str) {
    let package = plugins.join(id);
    std::fs::create_dir_all(&package).unwrap();
    std::fs::write(
        package.join("plugin.toml"),
        format!(
            "id = \"{id}\"\nname = \"{name}\"\nversion = \"0.1.0\"\napi = \"0.3\"\n\n\
             [[languages]]\nid = \"shared-lang\"\nname = \"{name}\"\ngrammar = \"json\"\n\
             files = [\"*.shared\"]\n"
        ),
    )
    .unwrap();
}

#[gpui_kit::test]
async fn the_first_plugin_keeps_a_language_two_plugins_declare(cx: &mut TestAppContext) {
    let fixture = fixture();
    let plugins = fixture.state.join("plugins");
    shared_language_plugin(&plugins, "shared-first", "First");
    shared_language_plugin(&plugins, "shared-second", "Second");
    std::fs::write(
        fixture.state.join("plugin-state.toml"),
        "[plugins.shared-second]\nenabled = false\n",
    )
    .unwrap();
    let options = AppOptions::in_memory()
        .with_storage(Storage::Dir(fixture.state.clone()))
        .with_plugins(plugin_config(&fixture));
    let manager = start(cx, options);
    let (window, _workspace) = open(cx, &fixture.root).await;
    wait_until(cx, &manager, window, "the first plugin", |_, cx| {
        manager
            .read(cx)
            .plugin("shared-first")
            .is_some_and(|plugin| *plugin.status() == PluginStatus::Active)
    })
    .await;
    let language_name = |cx: &mut TestAppContext| {
        cx.read(|cx| {
            LanguageRegistry::try_global(cx)
                .and_then(|registry| registry.get(&LanguageId::new("shared-lang")))
                .map(|language| language.name().to_string())
        })
    };
    assert_eq!(language_name(cx).as_deref(), Some("First"));

    // The second plugin fails with a message naming the first, and the
    // language stays the first one's.
    let error = manager
        .update(cx, |manager, cx| manager.enable("shared-second", cx))
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("`shared-lang` is already provided by the plugin `shared-first`"),
        "{error}"
    );
    cx.read(|cx| {
        let status = manager
            .read(cx)
            .plugin("shared-second")
            .unwrap()
            .status()
            .clone();
        assert!(
            matches!(&status, PluginStatus::Failed(reason) if reason.contains("shared-first")),
            "{status:?}"
        );
    });
    assert_eq!(language_name(cx).as_deref(), Some("First"));

    // Once the first is gone the id is free again.
    manager
        .update(cx, |manager, cx| manager.disable("shared-first", cx))
        .unwrap();
    assert_eq!(language_name(cx), None);
    manager
        .update(cx, |manager, cx| manager.enable("shared-second", cx))
        .unwrap();
    assert_eq!(language_name(cx).as_deref(), Some("Second"));
}
