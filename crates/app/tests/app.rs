//! Integration tests of the composed application: real project windows over
//! a temporary project, driven by keys.

use std::path::{Path, PathBuf};
use std::time::Duration;

use futures::{FutureExt as _, StreamExt as _};
use gpui_kit::component::WindowExt as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, App, AppContext as _, Entity, TestAppContext, Window};
use intelicraft::{AppOptions, FileTab, Intelicraft, PROJECT_TOOL_WINDOW, Storage};
use lang_lsp::LspServerConfig;
use plugin_host::{PluginEvent, PluginHostConfig, PluginStatus};
use project::{ProjectNode, RecentProjects};
use workspace::Workspace;

struct Fixture {
    _dir: tempfile::TempDir,
    /// The project folder.
    root: PathBuf,
    /// Where the application keeps its state.
    state: PathBuf,
}

const MAIN_RS: &str = "fn main() {\n    println!(\"hello\");\n}\n";

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let root = base.join("sample");
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("Cargo.toml"), "[package]\nname = \"sample\"\n").unwrap();
    std::fs::write(root.join("src/main.rs"), MAIN_RS).unwrap();
    std::fs::write(
        root.join("src/lib.rs"),
        "pub fn answer() -> u32 {\n    42\n}\n",
    )
    .unwrap();
    Fixture {
        state: base.join("state"),
        root,
        _dir: dir,
    }
}

/// The application without plugins or language servers, its state in the
/// fixture.
fn options(fixture: &Fixture) -> AppOptions {
    AppOptions::in_memory().with_storage(Storage::Dir(fixture.state.clone()))
}

fn start(cx: &mut TestAppContext, options: AppOptions) {
    // The file watcher and plugin threads wake the executor.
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

/// The files open in editor tabs, in tab order.
fn open_files(cx: &mut TestAppContext, workspace: &Entity<Workspace>) -> Vec<PathBuf> {
    cx.read(|cx| {
        workspace
            .read(cx)
            .items(cx)
            .iter()
            .filter_map(|(_, item)| FileTab::of(item.as_ref()))
            .map(|tab| tab.read(cx).path().to_path_buf())
            .collect()
    })
}

fn active_tab(cx: &mut TestAppContext, workspace: &Entity<Workspace>) -> Entity<FileTab> {
    cx.read(|cx| {
        let item = workspace.read(cx).active_item(cx).expect("an active tab");
        FileTab::of(item.as_ref()).expect("the active tab is a file")
    })
}

/// Selects `path` in the Project view and presses Enter on it.
fn open_from_tree(cx: &mut TestAppContext, window: AnyWindowHandle, path: &Path) {
    let session = cx.read(|cx| Intelicraft::session(window, cx).expect("a project session"));
    let view = cx.read(|cx| session.read(cx).project_view().clone());
    view.update(cx, |view, cx| view.select_in_project_view(path, cx));
    cx.run_until_parked();
    let node = ProjectNode::path(path);
    win(cx, window, |window, cx| {
        let tree = view.read(cx).tree().clone();
        tree.update(cx, |tree, cx| tree.select(&node, cx));
        let focus = tree.read(cx).focus_handle().clone();
        window.focus(&focus, cx);
        window.render_frame(cx);
        window.press("enter", cx);
    });
    cx.run_until_parked();
}

#[gpui_kit::test]
async fn opening_a_project_shows_its_tree(cx: &mut TestAppContext) {
    let fixture = fixture();
    start(cx, options(&fixture));
    let (window, workspace) = open(cx, &fixture.root).await;

    let session = cx.read(|cx| Intelicraft::session(window, cx).expect("a project session"));
    let shown: Vec<PathBuf> = cx.read(|cx| {
        let view = session.read(cx).project_view().read(cx);
        view.tree()
            .read(cx)
            .visible_nodes()
            .filter_map(|node| node.as_path().map(Path::to_path_buf))
            .collect()
    });
    assert_eq!(
        shown,
        [
            fixture.root.clone(),
            fixture.root.join("src"),
            fixture.root.join("Cargo.toml")
        ]
    );
    cx.read(|cx| {
        let workspace = workspace.read(cx);
        assert_eq!(workspace.project().name(), "sample");
        let tool_windows = workspace.tool_windows().read(cx);
        assert!(tool_windows.is_visible(PROJECT_TOOL_WINDOW));
        let project = tool_windows.descriptor(PROJECT_TOOL_WINDOW).unwrap();
        assert!(
            project.has_own_header(),
            "the Project view draws the header"
        );
        assert_eq!(
            RecentProjects::global(cx).projects()[0].path(),
            fixture.root
        );
    });
    // One header: the Project view's, with its actions.
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("project-select-opened").is_some());
        assert!(window.try_find("project-hide").is_some());
        assert!(window.try_find("tool-window-hide-Project").is_none());
        assert!(window.try_find("tool-window-options-Project").is_none());
    });
}

#[gpui_kit::test]
async fn enter_on_a_file_opens_an_editor_tab(cx: &mut TestAppContext) {
    let fixture = fixture();
    start(cx, options(&fixture));
    let (window, workspace) = open(cx, &fixture.root).await;
    let main = fixture.root.join("src/main.rs");

    open_from_tree(cx, window, &main);
    assert_eq!(open_files(cx, &workspace), std::slice::from_ref(&main));
    let tab = active_tab(cx, &workspace);
    cx.read(|cx| {
        let item = workspace.read(cx).active_item(cx).unwrap();
        assert_eq!(item.tab_title(cx), "main.rs");
        assert_eq!(item.breadcrumbs(cx)[..3], ["sample", "src", "main.rs"]);
        let editor = tab.read(cx).editor().read(cx);
        assert_eq!(editor.editor_state().read(cx).text().to_string(), MAIN_RS);
        assert_eq!(editor.language().unwrap().id().as_str(), "rust");
    });

    // Opening the same file again activates its tab.
    open_from_tree(cx, window, &fixture.root.join("src/lib.rs"));
    open_from_tree(cx, window, &main);
    assert_eq!(open_files(cx, &workspace).len(), 2);
    assert_eq!(active_tab(cx, &workspace), tab);
}

#[gpui_kit::test]
async fn typing_marks_the_tab_modified_and_ctrl_s_saves(cx: &mut TestAppContext) {
    let fixture = fixture();
    start(cx, options(&fixture));
    let (window, workspace) = open(cx, &fixture.root).await;
    let main = fixture.root.join("src/main.rs");
    open_from_tree(cx, window, &main);
    let modified = |cx: &mut TestAppContext| {
        cx.read(|cx| workspace.read(cx).active_item(cx).unwrap().is_modified(cx))
    };
    let position = |cx: &mut TestAppContext| {
        cx.read(|cx| {
            let status_bar = workspace.read(cx).status_bar().read(cx);
            let widget = status_bar.text_widget(workspace::widget_ids::POSITION);
            widget.unwrap().read(cx).current_text().cloned().unwrap()
        })
    };
    assert!(!modified(cx));
    assert_eq!(position(cx), "1:1");

    win(cx, window, |window, cx| {
        window.render_frame(cx);
        assert!(workspace.read(cx).is_editor_area_focused(window, cx));
        window.input("// greet", cx);
    });
    cx.run_until_parked();
    assert!(modified(cx));
    assert_eq!(position(cx), "1:9", "the status bar follows the caret");
    assert_eq!(std::fs::read_to_string(&main).unwrap(), MAIN_RS);

    win(cx, window, |window, cx| window.press("ctrl-s", cx));
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(&main).unwrap(),
        format!("// greet{MAIN_RS}")
    );
    assert!(!modified(cx));
}

#[gpui_kit::test]
async fn reopening_a_project_restores_its_tabs(cx: &mut TestAppContext) {
    let fixture = fixture();
    start(cx, options(&fixture));
    let main = fixture.root.join("src/main.rs");
    let lib = fixture.root.join("src/lib.rs");
    {
        let (window, workspace) = open(cx, &fixture.root).await;
        open_from_tree(cx, window, &main);
        open_from_tree(cx, window, &lib);
        win(cx, window, |window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.tool_windows().clone().update(cx, |manager, cx| {
                    manager.show("Run", window, cx);
                });
            });
            workspace.read(cx).save_layout(cx).unwrap();
            window.remove_window();
        });
    }
    cx.run_until_parked();
    // A file that disappeared meanwhile does not come back as a tab.
    std::fs::remove_file(&lib).unwrap();

    let (window, workspace) = open(cx, &fixture.root).await;
    assert_eq!(open_files(cx, &workspace), [main]);
    cx.read(|cx| {
        assert!(Intelicraft::session(window, cx).is_some());
        let tool_windows = workspace.read(cx).tool_windows().read(cx);
        assert!(tool_windows.is_visible("Run"));
        assert!(tool_windows.is_visible(PROJECT_TOOL_WINDOW));
    });
    let tab = active_tab(cx, &workspace);
    cx.read(|cx| {
        let text = tab
            .read(cx)
            .editor()
            .read(cx)
            .editor_state()
            .read(cx)
            .text();
        assert_eq!(text.to_string(), MAIN_RS);
    });
}

#[gpui_kit::test]
async fn built_in_highlighting_does_not_require_language_server_plugins(cx: &mut TestAppContext) {
    let fixture = fixture();
    let builtin = intelicraft::builtin_servers();
    assert!(builtin.is_empty());
    let cases = [
        ("main.rs", "rust"),
        ("main.ts", "typescript"),
        ("main.mts", "typescript"),
        ("main.cts", "typescript"),
        ("main.js", "javascript"),
        ("main.jsx", "javascript"),
        ("main.tsx", "tsx"),
    ];
    for (name, _) in &cases[1..] {
        std::fs::write(fixture.root.join("src").join(name), "const answer = 42;").unwrap();
    }
    start(cx, options(&fixture).with_language_servers(builtin));
    let (window, workspace) = open(cx, &fixture.root).await;
    for (name, grammar) in cases {
        open_from_tree(cx, window, &fixture.root.join("src").join(name));
        let tab = active_tab(cx, &workspace);
        cx.read(|cx| {
            let editor = tab.read(cx).editor().read(cx);
            let languages = Intelicraft::language_servers(cx).unwrap();
            let languages = languages.read(cx);
            assert_eq!(editor.editor_state().read(cx).language_name(), grammar);
            assert!(editor.language().unwrap().lsp_server_ids().is_empty());
            assert!(languages.servers().is_empty());
            assert!(languages.server_for(editor).is_none());
            assert!(editor.language_service().is_none());
        });
    }
    win(cx, window, |window, cx| {
        assert!(window.notifications(cx).is_empty())
    });
}

#[gpui_kit::test]
async fn a_missing_language_server_shows_one_warning(cx: &mut TestAppContext) {
    let fixture = fixture();
    start(cx, options(&fixture).with_language_servers(vec![]));
    let languages = cx.read(|cx| Intelicraft::language_servers(cx).unwrap());
    languages.update(cx, |languages, cx| {
        languages.register_server(
            LspServerConfig::new("rust-analyzer", "intelicraft-no-such-language-server"),
            Some(("lang-rust".into(), "rust".into())),
            cx,
        );
    });
    let (window, workspace) = open(cx, &fixture.root).await;

    open_from_tree(cx, window, &fixture.root.join("src/main.rs"));
    open_from_tree(cx, window, &fixture.root.join("src/lib.rs"));
    assert_eq!(open_files(cx, &workspace).len(), 2);
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.notifications(cx).len(),
            1,
            "one balloon for the server, not one per file"
        );
    });
    // Cargo.toml has no language server: nothing more to report.
    open_from_tree(cx, window, &fixture.root.join("Cargo.toml"));
    win(cx, window, |window, cx| {
        assert_eq!(window.notifications(cx).len(), 1);
    });
}

/// The sample plugin's component, when the plugins workspace was built for
/// `wasm32-wasip2`.
fn hello_toolwindow() -> Option<(PathBuf, PathBuf)> {
    let plugins = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins");
    let component = plugins.join("target/wasm32-wasip2/release/hello_toolwindow.wasm");
    let manifest = plugins.join("hello-toolwindow/plugin.toml");
    (component.is_file() && manifest.is_file()).then_some((component, manifest))
}

#[gpui_kit::test]
async fn the_sample_plugin_adds_a_stripe_button(cx: &mut TestAppContext) {
    let Some((component, manifest)) = hello_toolwindow() else {
        eprintln!(
            "SKIPPED: build the sample plugins first: \
             cargo build --release --target wasm32-wasip2 --manifest-path plugins/Cargo.toml"
        );
        return;
    };
    let fixture = fixture();
    let package = fixture.state.join("plugins/hello-toolwindow");
    std::fs::create_dir_all(&package).unwrap();
    std::fs::copy(manifest, package.join("plugin.toml")).unwrap();
    std::fs::copy(component, package.join("plugin.wasm")).unwrap();
    let plugins = PluginHostConfig::new().with_plugins_dir(fixture.state.join("plugins"));
    start(cx, options(&fixture).with_plugins(plugins));
    let manager = cx.read(|cx| Intelicraft::plugins(cx).unwrap().manager().clone());
    let mut events = cx.events(&manager);
    let (window, workspace) = open(cx, &fixture.root).await;

    // The plugin compiles and activates on its own thread.
    let (expired, mut timeout) = futures::channel::oneshot::channel::<()>();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(120));
        let _ = expired.send(());
    });
    loop {
        cx.run_until_parked();
        let found = win(cx, window, |window, cx| {
            window.render_frame(cx);
            window.try_find("stripe-hello-toolwindow/hello").is_some()
        });
        if found {
            break;
        }
        futures::select_biased! {
            event = events.next().fuse() => {
                if let Some(PluginEvent::StatusChanged { status: PluginStatus::Failed(reason), .. }) = event {
                    panic!("the plugin failed: {reason}");
                }
            }
            _ = (&mut timeout).fuse() => panic!("timed out waiting for the plugin's stripe button"),
        }
    }
    cx.read(|cx| {
        let tool_windows = workspace.read(cx).tool_windows().read(cx);
        let hello = tool_windows.descriptor("hello-toolwindow/hello").unwrap();
        assert_eq!(hello.title(), "Hello");
        // The built-in tool windows are still there, the Project view open.
        assert!(tool_windows.is_visible(PROJECT_TOOL_WINDOW));
    });
}

#[gpui_kit::test]
async fn go_to_file_finds_project_files_and_opens_them(cx: &mut TestAppContext) {
    let fixture = fixture();
    start(cx, options(&fixture));
    let (window, workspace) = open(cx, &fixture.root).await;

    // Ctrl+Shift+N in IntelliJ's keymap.
    win(cx, window, |window, cx| {
        window.press("ctrl-shift-n", cx);
    });
    cx.run_until_parked();
    win(cx, window, |window, cx| {
        assert!(
            search::search_everywhere_in(window, cx).is_some(),
            "Go to File opens"
        );
        window.render_frame(cx);
        window.input("lib", cx);
    });
    cx.executor().advance_clock(search::REBUILD_DELAY * 4);
    cx.run_until_parked();

    let results = win(cx, window, |window, cx| {
        let view = search::search_everywhere_in(window, cx).expect("still open");
        view.read(cx).results()
    });
    let names: Vec<_> = results
        .iter()
        .flat_map(|(_, names)| names.clone())
        .collect();
    assert!(
        names.iter().any(|name| name == "lib.rs"),
        "results: {results:?}"
    );

    win(cx, window, |window, cx| window.press("enter", cx));
    cx.run_until_parked();
    assert_eq!(
        open_files(cx, &workspace),
        [fixture.root.join("src/lib.rs")]
    );
}

#[gpui_kit::test]
async fn ctrl_alt_s_opens_settings(cx: &mut TestAppContext) {
    let fixture = fixture();
    start(cx, options(&fixture));
    let (window, _) = open(cx, &fixture.root).await;
    win(cx, window, |window, cx| window.press("ctrl-alt-s", cx));
    cx.run_until_parked();
    assert!(win(cx, window, |window, cx| window.has_active_dialog(cx)));
}

#[gpui_kit::test]
async fn alt_7_and_alt_6_open_structure_and_problems_for_the_active_editor(
    cx: &mut TestAppContext,
) {
    let fixture = fixture();
    start(cx, options(&fixture));
    let (window, workspace) = open(cx, &fixture.root).await;
    open_from_tree(cx, window, &fixture.root.join("src/main.rs"));
    let tab = active_tab(cx, &workspace);
    let editor = cx.read(|cx| tab.read(cx).editor().clone());
    let session = cx.read(|cx| Intelicraft::session(window, cx).expect("a project session"));
    let manager = cx.read(|cx| workspace.read(cx).tool_windows().clone());

    win(cx, window, |window, cx| window.press("alt-7", cx));
    cx.run_until_parked();
    win(cx, window, |window, cx| {
        assert!(
            manager
                .read(cx)
                .is_active(code_views::STRUCTURE_TOOL_WINDOW, window, cx)
        );
    });
    cx.read(|cx| {
        let structure = session.read(cx).structure_view().read(cx);
        assert_eq!(structure.editor(), Some(editor.clone()));
    });

    win(cx, window, |window, cx| window.press("alt-6", cx));
    cx.run_until_parked();
    win(cx, window, |window, cx| {
        assert!(
            manager
                .read(cx)
                .is_active(code_views::PROBLEMS_TOOL_WINDOW, window, cx)
        );
    });
    cx.read(|cx| {
        let problems = session.read(cx).problems_view().read(cx);
        assert_eq!(problems.editor(), Some(editor.clone()));
        assert_eq!(
            problems.empty_text(cx).as_deref(),
            Some("No problems in main.rs")
        );
    });
}

#[gpui_kit::test]
async fn ctrl_g_goes_to_a_line_and_column(cx: &mut TestAppContext) {
    use gpui_kit::component::WindowExt as _;

    let fixture = fixture();
    start(cx, options(&fixture));
    let (window, workspace) = open(cx, &fixture.root).await;
    open_from_tree(cx, window, &fixture.root.join("src/main.rs"));
    let position = |cx: &mut TestAppContext| {
        cx.read(|cx| {
            let status_bar = workspace.read(cx).status_bar().read(cx);
            let widget = status_bar.text_widget(workspace::widget_ids::POSITION);
            widget.unwrap().read(cx).current_text().cloned().unwrap()
        })
    };

    // Ctrl+G opens Go to Line:Column with the caret's position selected;
    // typing replaces it and Enter moves the caret.
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        window.press("ctrl-g", cx);
    });
    cx.run_until_parked();
    win(cx, window, |window, cx| {
        assert!(window.has_active_dialog(cx), "Go to Line opened");
        window.render_frame(cx);
        window.input("2:5", cx);
        window.press("enter", cx);
    });
    cx.run_until_parked();
    win(cx, window, |window, cx| {
        assert!(!window.has_active_dialog(cx), "the dialog closed");
    });
    assert_eq!(position(cx), "2:5");
}

#[gpui_kit::test]
async fn a_file_changed_on_disk_reloads_its_editor(cx: &mut TestAppContext) {
    let fixture = fixture();
    start(cx, options(&fixture));
    let (window, workspace) = open(cx, &fixture.root).await;
    let main = fixture.root.join("src/main.rs");
    open_from_tree(cx, window, &main);
    let editor = active_tab(cx, &workspace);
    let editor = cx.read(|cx| editor.read(cx).editor().clone());
    let text = |cx: &mut TestAppContext| {
        cx.read(|cx| editor.read(cx).editor_state().read(cx).text().to_string())
    };
    assert_eq!(text(cx), MAIN_RS);

    // As Git rewrites it when unshelving.
    let changed = format!("{MAIN_RS}// a local change\n");
    std::fs::write(&main, &changed).unwrap();
    let vfs = cx.read(|cx| {
        let session = Intelicraft::session(window, cx).unwrap();
        session.read(cx).project().read(cx).vfs().clone()
    });
    vfs.update(cx, |vfs, cx| {
        vfs.apply_changes(vec![project::VfsEvent::Changed(main.clone())], cx)
    });
    cx.run_until_parked();
    assert_eq!(text(cx), changed);
    assert!(!cx.read(|cx| editor.read(cx).is_dirty()));
}

#[gpui_kit::test]
async fn an_open_file_is_watched_without_the_project_view(cx: &mut TestAppContext) {
    let fixture = fixture();
    start(cx, options(&fixture));
    let (window, workspace) = open(cx, &fixture.root).await;
    let src = fixture.root.join("src");
    let vfs = cx.read(|cx| {
        let session = Intelicraft::session(window, cx).unwrap();
        session.read(cx).project().read(cx).vfs().clone()
    });
    assert!(cx.read(|cx| vfs.read(cx).entries(&src).is_none()));

    // As the debugger or Go to File open it, with `src` never expanded.
    win(cx, window, |window, cx| {
        intelicraft::open_file(&workspace, &src.join("main.rs"), window, cx);
    });
    cx.run_until_parked();
    assert!(
        cx.read(|cx| vfs.read(cx).entries(&src).is_some()),
        "the open file's folder is listed, and so watched"
    );
}

#[gpui_kit::test]
async fn a_jump_to_another_file_opens_it_and_back_returns(cx: &mut TestAppContext) {
    let fixture = fixture();
    start(cx, options(&fixture));
    let (window, workspace) = open(cx, &fixture.root).await;
    let main = fixture.root.join("src/main.rs");
    let lib = fixture.root.join("src/lib.rs");
    open_from_tree(cx, window, &main);
    let place = |cx: &mut TestAppContext| {
        let tab = active_tab(cx, &workspace);
        cx.read(|cx| tab.read(cx).editor().read(cx).place(cx).unwrap())
    };
    let from = place(cx);
    assert_eq!(from.path, main);

    // As Ctrl+click on `answer` does through the engine's showDocument hook.
    let target = editor::Place {
        path: lib.clone(),
        position: lsp_types::Position::new(0, 7),
    };
    win(cx, window, |window, cx| {
        editor::navigate(Some(from.clone()), &target, window, cx);
    });
    cx.run_until_parked();
    assert_eq!(place(cx), target, "lib.rs opened at `answer`");

    // Back (Ctrl+Alt+Left) returns to main.rs; Forward goes to lib.rs again.
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        window.press("ctrl-alt-left", cx);
    });
    cx.run_until_parked();
    assert_eq!(place(cx), from);
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        window.press("ctrl-alt-right", cx);
    });
    cx.run_until_parked();
    assert_eq!(place(cx), target);
}

#[gpui_kit::test]
async fn about_opens_the_intelicraft_about_dialog(cx: &mut TestAppContext) {
    let fixture = fixture();
    start(cx, options(&fixture));
    let (window, _) = open(cx, &fixture.root).await;
    win(cx, window, |window, cx| {
        assert!(actions::run_action("About", window, cx));
    });
    cx.run_until_parked();
    win(cx, window, |window, cx| {
        assert!(window.has_active_dialog(cx), "About opened");
    });
    let text = intelicraft::about_text();
    assert!(text.starts_with("Intelicraft "), "{text}");
    assert!(!text.contains("JetBrains"), "{text}");
}

#[gpui_kit::test]
async fn the_app_menu_commands_are_enabled(cx: &mut TestAppContext) {
    let fixture = fixture();
    start(cx, options(&fixture));
    let (window, _) = open(cx, &fixture.root).await;
    win(cx, window, |window, cx| {
        for id in [
            "Exit",
            "CloseProject",
            "NewProject",
            "Synchronize",
            "About",
            "Help.KeymapReference",
            "NextTab",
            "PreviousTab",
            "UnsplitAll",
            "Git.Pull",
            "Git.Branches",
            "CompileDirty",
            "CompileProject",
            "ChooseDebugConfiguration",
            "ToggleZenMode",
            "ToggleFullScreen",
            "ShowNavBar",
            "ShowProjectStructureSettings",
            "InvalidateCaches",
            "HelpTopics",
            "ShowTips",
            "GotoTest",
            "FileStructurePopup",
            "InspectCode",
        ] {
            assert!(actions::is_action_enabled(id, window, cx), "{id}");
        }
    });
}

#[gpui_kit::test]
async fn reload_all_from_disk_takes_an_external_change(cx: &mut TestAppContext) {
    let fixture = fixture();
    start(cx, options(&fixture));
    let (window, workspace) = open(cx, &fixture.root).await;
    let main = fixture.root.join("src/main.rs");
    win(cx, window, |window, cx| {
        intelicraft::open_file(&workspace, &main, window, cx);
    });
    cx.run_until_parked();
    let editor = active_tab(cx, &workspace).read_with(cx, |tab, _| tab.editor().clone());
    std::fs::write(&main, "fn main() {}\n").unwrap();
    win(cx, window, |window, cx| {
        assert!(actions::run_action("Synchronize", window, cx));
    });
    cx.run_until_parked();
    let text = cx.read(|cx| editor.read(cx).editor_state().read(cx).text().to_string());
    assert_eq!(text, "fn main() {}\n", "the editor reloaded the file");
}

#[gpui_kit::test]
async fn lifecycle_closing_a_dirty_tab_saves_first(cx: &mut TestAppContext) {
    let fixture = fixture();
    start(cx, options(&fixture));
    let (window, workspace) = open(cx, &fixture.root).await;
    let main = fixture.root.join("src/main.rs");
    open_from_tree(cx, window, &main);
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        window.input("// retained ", cx);
    });
    cx.run_until_parked();
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        window.click("close", cx);
    });
    cx.run_until_parked();
    assert!(open_files(cx, &workspace).is_empty());
    assert_eq!(
        std::fs::read_to_string(main).unwrap(),
        format!("// retained {MAIN_RS}")
    );
}

#[gpui_kit::test]
async fn lifecycle_failed_close_save_keeps_the_tab(cx: &mut TestAppContext) {
    let fixture = fixture();
    start(cx, options(&fixture));
    let (window, workspace) = open(cx, &fixture.root).await;
    let main = fixture.root.join("src/main.rs");
    open_from_tree(cx, window, &main);
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        window.input("keep", cx);
    });
    cx.run_until_parked();
    // Make the temporary save path unwritable even to a privileged user.
    std::fs::create_dir(main.with_file_name(".main.rs.intelicraft-save")).unwrap();
    win(cx, window, |window, cx| {
        assert!(actions::run_action("CloseContent", window, cx));
    });
    cx.run_until_parked();
    assert_eq!(open_files(cx, &workspace), [main]);
    assert!(cx.read(|cx| workspace.read(cx).active_item(cx).unwrap().is_modified(cx)));
    win(cx, window, |window, cx| {
        assert!(actions::run_action("CloseProject", window, cx));
    });
    cx.run_until_parked();
    win(cx, window, |_, cx| {
        assert!(workspace.read(cx).has_unsaved_changes(cx))
    });
}

#[gpui_kit::test]
async fn lifecycle_native_close_saves_first(cx: &mut TestAppContext) {
    let fixture = fixture();
    start(cx, options(&fixture));
    let (window, _) = open(cx, &fixture.root).await;
    let main = fixture.root.join("src/main.rs");
    open_from_tree(cx, window, &main);
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        window.input("saved", cx);
    });
    cx.run_until_parked();
    let mut visual = gpui_kit::VisualTestContext::from_window(window, cx);
    assert!(!visual.simulate_close(), "wait for the pending save");
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(main).unwrap(),
        format!("saved{MAIN_RS}")
    );
    assert!(!cx.read(|cx| cx.windows().contains(&window)));
}

#[gpui_kit::test]
async fn lifecycle_split_preserves_edits_and_saves_once(cx: &mut TestAppContext) {
    let fixture = fixture();
    start(cx, options(&fixture));
    let (window, workspace) = open(cx, &fixture.root).await;
    let main = fixture.root.join("src/main.rs");
    open_from_tree(cx, window, &main);
    let left = active_tab(cx, &workspace);
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        window.input("first", cx);
    });
    cx.run_until_parked();
    win(cx, window, |window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.split(workspace::SplitDirection::Right, window, cx);
        });
    });
    cx.run_until_parked();
    let right = active_tab(cx, &workspace);
    assert_ne!(left, right);
    let text = |tab: &Entity<FileTab>, cx: &mut TestAppContext| {
        cx.read(|cx| {
            tab.read(cx)
                .editor()
                .read(cx)
                .editor_state()
                .read(cx)
                .text()
                .to_string()
        })
    };
    assert_eq!(text(&right, cx), format!("first{MAIN_RS}"));
    for (tab, prefix) in [(&right, "右"), (&left, "left")] {
        win(cx, window, |window, cx| {
            let editor = tab.read(cx).editor().clone();
            let state = editor.read(cx).editor_state().clone();
            state.update(cx, |state, cx| {
                state.set_selected_range(0..0, cx);
                state.insert(prefix, window, cx);
            });
        });
        cx.run_until_parked();
        assert_eq!(text(&left, cx), text(&right, cx));
    }
    let expected = format!("left右first{MAIN_RS}");
    assert_eq!(text(&left, cx), expected);
    win(cx, window, |_, cx| intelicraft::save_all(&workspace, cx));
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(main).unwrap(), expected);
    cx.read(|cx| {
        for (_, item) in workspace.read(cx).items(cx) {
            assert!(!item.is_modified(cx));
        }
    });
}

#[gpui_kit::test]
async fn lifecycle_renaming_a_file_or_parent_tracks_unsaved_tab(cx: &mut TestAppContext) {
    let fixture = fixture();
    start(cx, options(&fixture));
    let (window, workspace) = open(cx, &fixture.root).await;
    let main = fixture.root.join("src/main.rs");
    open_from_tree(cx, window, &main);
    let tab = active_tab(cx, &workspace);
    let view = cx.read(|cx| {
        Intelicraft::session(window, cx)
            .unwrap()
            .read(cx)
            .project_view()
            .clone()
    });
    win(cx, window, |window, cx| {
        window.render_frame(cx);
        window.input("keep", cx);
    });
    cx.run_until_parked();
    view.update(cx, |view, cx| view.rename(&main, "new.txt", cx));
    cx.run_until_parked();
    assert_eq!(
        open_files(cx, &workspace),
        [fixture.root.join("src/new.txt")]
    );
    view.update(cx, |view, cx| {
        view.rename(&fixture.root.join("src"), "renamed", cx)
    });
    cx.run_until_parked();
    let renamed = fixture.root.join("renamed/new.txt");
    assert_eq!(open_files(cx, &workspace), std::slice::from_ref(&renamed));
    assert_eq!(active_tab(cx, &workspace), tab);
    cx.read(|cx| {
        let item = workspace.read(cx).active_item(cx).unwrap();
        assert!(item.is_modified(cx));
        assert_eq!(item.tab_title(cx), "new.txt");
        assert_eq!(item.breadcrumbs(cx)[..3], ["sample", "renamed", "new.txt"]);
        assert_eq!(
            item.persisted_state(cx).unwrap().data()["path"],
            renamed.to_str().unwrap()
        );
        assert_eq!(
            tab.read(cx).editor().read(cx).path(),
            Some(renamed.as_path())
        );
    });
    win(cx, window, |_, cx| intelicraft::save_all(&workspace, cx));
    cx.run_until_parked();
    assert!(!main.exists());
    assert!(!fixture.root.join("renamed/main.rs").exists());
    assert_eq!(
        std::fs::read_to_string(renamed).unwrap(),
        format!("keep{MAIN_RS}")
    );
}

#[gpui_kit::test]
async fn go_to_test_round_trips_between_source_and_test(cx: &mut TestAppContext) {
    let fixture = fixture();
    let source = fixture.root.join("src/lib.rs");
    let test = fixture.root.join("tests/lib.rs");
    std::fs::create_dir_all(test.parent().unwrap()).unwrap();
    std::fs::write(&test, "#[test] fn works() {}\n").unwrap();
    start(cx, options(&fixture));
    let (window, workspace) = open(cx, &fixture.root).await;
    open_from_tree(cx, window, &source);
    for expected in [test, source] {
        win(cx, window, |window, cx| {
            assert!(actions::run_action("GotoTest", window, cx));
        });
        cx.run_until_parked();
        let tab = active_tab(cx, &workspace);
        cx.read(|cx| assert_eq!(tab.read(cx).path(), expected));
    }
}

#[gpui_kit::test]
async fn view_menu_preferences_are_saved(cx: &mut TestAppContext) {
    let fixture = fixture();
    start(cx, options(&fixture));
    let (window, _) = open(cx, &fixture.root).await;
    win(cx, window, |window, cx| {
        assert_eq!(actions::toggle_state("ShowNavBar", cx), Some(true));
        assert!(actions::run_action("ShowNavBar", window, cx));
        assert!(actions::run_action("QuickChangeLookAndFeel", window, cx));
    });
    cx.run_until_parked();
    cx.read(|cx| {
        assert_eq!(actions::toggle_state("ShowNavBar", cx), Some(false));
        let store = settings::SettingsStore::global(cx);
        let reloaded = settings::SettingsStore::load(store.path().map(Path::to_path_buf));
        assert_eq!(store.settings().appearance, reloaded.settings().appearance);
        assert!(!store.settings().appearance.sync_with_os);
    });
}
