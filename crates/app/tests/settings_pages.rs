//! The Settings pages backed by features: applying a page's settings
//! reaches the feature, in the composed application.

use std::path::{Path, PathBuf};

use gpui_kit::component::WindowExt as _;
use gpui_kit::{AnyWindowHandle, App, AppContext as _, Entity, TestAppContext, Window};
use intelicraft::{AppOptions, Intelicraft, Storage};
use lang_lsp::LspServerConfig;
use project::ProjectNode;
use settings::{NotificationDisplay, SettingsStore, UserSettings};
use workspace::Workspace;

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    state: PathBuf,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let root = base.join("sample");
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::create_dir_all(root.join("tests")).unwrap();
    std::fs::write(root.join("Cargo.toml"), "[package]\nname = \"sample\"\n").unwrap();
    std::fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();
    std::fs::write(root.join("tests/it.rs"), "#[test]\nfn it() {}\n").unwrap();
    Fixture {
        state: base.join("state"),
        root,
        _dir: dir,
    }
}

fn start(cx: &mut TestAppContext, options: AppOptions) {
    cx.executor().allow_parking();
    cx.update(|cx| {
        intelicraft::init_foundation(cx).unwrap();
        intelicraft::init(options, cx);
    });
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

/// Applies `change` to the settings in effect, as OK does.
fn apply(cx: &mut TestAppContext, change: impl FnOnce(&mut UserSettings)) {
    cx.update(|cx| {
        let mut settings = SettingsStore::global(cx).settings().clone();
        change(&mut settings);
        settings::apply_settings(settings, cx).unwrap();
    });
    cx.run_until_parked();
}

fn open_file(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    workspace: &Entity<Workspace>,
    path: &Path,
) {
    win(cx, window, |window, cx| {
        intelicraft::open_file(workspace, path, window, cx);
    });
    cx.run_until_parked();
}

#[gpui_kit::test]
async fn editor_commit_and_debugger_settings_reach_their_features(cx: &mut TestAppContext) {
    let fixture = fixture();
    start(
        cx,
        AppOptions::in_memory().with_storage(Storage::Dir(fixture.state.clone())),
    );
    let adapter = fixture.root.join("adapters/codelldb");
    std::fs::create_dir_all(&adapter).unwrap();
    apply(cx, |settings| {
        settings.editor_general.strip_trailing_spaces = settings::StripTrailingSpaces::All;
        settings.editor_general.smart_home = false;
        settings.editor.font_size = 17.0;
        settings.commit.subject_line_length = 50;
        settings.commit.limit_body_line = false;
        settings.debugger.codelldb_path = adapter.display().to_string();
        settings.color_scheme.scheme = "Darcula".into();
    });
    cx.update(|cx| {
        let options = editor::EditorOptions::get(cx);
        assert_eq!(
            options.strip_trailing_spaces,
            editor::StripTrailingSpaces::All
        );
        assert!(!options.smart_home);
        assert_eq!(options.font_size, 17.0);
        let rules = vcs::CommitMessageRules::get(cx);
        assert_eq!(rules.subject_limit, Some(50));
        assert_eq!(rules.body_limit, None);
        assert_eq!(
            debugger::tool_locator(cx).locate("codelldb"),
            Some(adapter.clone())
        );
        assert_eq!(
            ij_theme::ActiveIjTheme::ij_theme(cx).scheme().name(),
            "Darcula"
        );
    });
    apply(cx, |settings| settings.debugger.codelldb_path.clear());
    cx.update(|cx| {
        assert_ne!(
            debugger::tool_locator(cx).locate("codelldb"),
            Some(adapter.clone())
        );
    });
}

fn start_with_rust_plugin(cx: &mut TestAppContext, fixture: &Fixture) {
    start(
        cx,
        AppOptions::in_memory()
            .with_storage(Storage::Dir(fixture.state.clone()))
            .with_language_servers(vec![]),
    );
    let languages = cx.read(|cx| Intelicraft::language_servers(cx).unwrap());
    languages.update(cx, |languages, cx| {
        languages.register_server(
            LspServerConfig::new("rust-analyzer", "intelicraft-no-such-language-server"),
            Some(("lang-rust".into(), "rust".into())),
            cx,
        );
    });
}

#[gpui_kit::test]
async fn a_disabled_language_server_is_not_started(cx: &mut TestAppContext) {
    let fixture = fixture();
    start_with_rust_plugin(cx, &fixture);
    apply(cx, |settings| {
        settings
            .language_servers
            .servers
            .insert("rust-analyzer".into(), {
                let mut server = settings::LanguageServerSetting::default();
                server.enabled = false;
                server
            });
    });
    let (window, workspace) = open(cx, &fixture.root).await;
    open_file(cx, window, &workspace, &fixture.root.join("src/main.rs"));
    win(cx, window, |window, cx| {
        assert!(
            window.notifications(cx).is_empty(),
            "a disabled server is not even looked for"
        );
    });
    let languages = cx.read(|cx| Intelicraft::language_servers(cx).unwrap());
    cx.read(|cx| {
        assert!(!languages.read(cx).is_enabled("rust-analyzer"));
        let key = lang_lsp::ServerKey::new("rust-analyzer", &fixture.root);
        assert!(languages.read(cx).manager().read(cx).status(&key).is_none());
    });

    // Enabled with another executable: that one is what starts.
    apply(cx, |settings| {
        settings
            .language_servers
            .servers
            .insert("rust-analyzer".into(), {
                let mut server = settings::LanguageServerSetting::default();
                server.path = "/opt/ra/rust-analyzer".into();
                server
            });
    });
    cx.read(|cx| {
        assert!(languages.read(cx).is_enabled("rust-analyzer"));
        assert_eq!(
            languages.read(cx).command_of("rust-analyzer"),
            Some(Path::new("/opt/ra/rust-analyzer"))
        );
    });
}

#[gpui_kit::test]
async fn a_no_popup_group_shows_no_balloon(cx: &mut TestAppContext) {
    let fixture = fixture();
    start_with_rust_plugin(cx, &fixture);
    let groups = cx.read(workspace::notification_groups);
    assert!(
        groups
            .iter()
            .any(|group| group.id() == workspace::notification_group_ids::LANGUAGE_SERVERS),
        "{groups:?}"
    );
    apply(cx, |settings| {
        settings.notifications.groups.insert(
            workspace::notification_group_ids::LANGUAGE_SERVERS.into(),
            NotificationDisplay::None,
        );
    });
    let (window, workspace) = open(cx, &fixture.root).await;
    open_file(cx, window, &workspace, &fixture.root.join("src/main.rs"));
    win(cx, window, |window, cx| {
        assert!(window.notifications(cx).is_empty(), "no balloon");
    });
    cx.read(|cx| {
        let center = workspace.read(cx).notifications().read(cx);
        assert_eq!(
            center.entries().len(),
            1,
            "kept in the Notifications tool window"
        );
        assert_eq!(center.unread_count(), 0, "as read");
    });
}

#[gpui_kit::test]
async fn file_colors_paint_the_project_view_and_tabs(cx: &mut TestAppContext) {
    let fixture = fixture();
    start(
        cx,
        AppOptions::in_memory().with_storage(Storage::Dir(fixture.state.clone())),
    );
    let (window, workspace) = open(cx, &fixture.root).await;
    let session = cx.read(|cx| Intelicraft::session(window, cx).unwrap());
    let view = cx.read(|cx| session.read(cx).project_view().clone());
    let tests = fixture.root.join("tests");
    let main = fixture.root.join("src/main.rs");
    let background = |cx: &mut TestAppContext, path: &Path| {
        cx.read(|cx| {
            let tree = view.read(cx).tree().read(cx);
            tree.node(&ProjectNode::path(path))
                .and_then(|node| node.background_color())
        })
    };
    // The predefined Tests scope is empty: a Cargo package's `tests` is no
    // test root in IntelliJ IDEA Community.
    assert_eq!(background(cx, &tests), None);

    apply(cx, |settings| {
        settings.file_colors.rules = vec![settings::FileColorRule::new(
            "src/**",
            settings::FileColor::Blue,
        )];
    });
    let blue = cx.read(|cx| project::FileColorName::Blue.color(cx));
    assert_eq!(background(cx, &tests), None);
    open_file(cx, window, &workspace, &main);
    let tab = cx.read(|cx| {
        let item = workspace.read(cx).active_item(cx).unwrap();
        item.tab_background(cx)
    });
    assert_eq!(tab, Some(blue));

    apply(cx, |settings| {
        settings.file_colors.use_in_editor_tabs = false
    });
    let tab = cx.read(|cx| {
        workspace
            .read(cx)
            .active_item(cx)
            .unwrap()
            .tab_background(cx)
    });
    assert_eq!(tab, None);
}
