//! UI integration tests of the Search Everywhere popup.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use actions::{ActionRegistry, ActionSpec, KeymapLibrary, LINUX_DEFAULT_KEYMAP, install_keymap};
use futures::channel::oneshot;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, IntoElement, Render, SharedString,
    Styled as _, TestAppContext, Window, WindowBounds, WindowOptions, div, px, size,
};
use search::{
    CancelFlag, REBUILD_DELAY, SearchContributor, SearchEverywhere, SearchFuture, SearchItem,
    SearchQuery, SearchTab, SearchTarget,
};

struct Blank;

impl Render for Blank {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full()
    }
}

fn setup(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        ij_assets::init(cx).unwrap();
        ij_theme::init(cx);
        actions::init(cx);
        ij_ui::init(cx);
        let keymap = KeymapLibrary::bundled()
            .unwrap()
            .resolve(LINUX_DEFAULT_KEYMAP)
            .unwrap();
        install_keymap(&keymap, cx);
        search::init(cx);
    });
}

async fn open_window(cx: &mut TestAppContext) -> AnyWindowHandle {
    let (handle, _) = cx
        .update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Default::default(),
                        size(px(1280.), px(800.)),
                    ))),
                    ..Default::default()
                },
                cx,
                |_, cx| cx.new(|_| Blank),
            )
        })
        .await
        .expect("open test window");
    handle
}

fn win<R>(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    f: impl FnOnce(&mut Window, &mut App) -> R,
) -> R {
    cx.update_window(handle, |_, window, cx| f(window, cx))
        .unwrap()
}

fn popup(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
) -> Option<gpui_kit::Entity<SearchEverywhere>> {
    win(cx, handle, |window, cx| {
        search::search_everywhere_in(window, cx)
    })
}

/// Lets the debounce expire and the background search finish.
fn settle(cx: &mut TestAppContext) {
    cx.run_until_parked();
    cx.executor().advance_clock(REBUILD_DELAY);
    cx.run_until_parked();
}

#[gpui_kit::test]
async fn tab_and_shift_tab_switch_tabs(cx: &mut TestAppContext) {
    setup(cx);
    let handle = open_window(cx).await;
    win(cx, handle, |window, cx| {
        search::open_search_everywhere(window, cx);
        window.render_frame(cx);
    });
    let view = popup(cx, handle).expect("popup is open");
    assert_eq!(cx.read(|cx| view.read(cx).tab()), SearchTab::All);

    // Only All and the tabs that have a contributor: Actions.
    win(cx, handle, |window, cx| window.press("tab", cx));
    assert_eq!(cx.read(|cx| view.read(cx).tab()), SearchTab::Actions);
    win(cx, handle, |window, cx| window.press("tab", cx));
    assert_eq!(cx.read(|cx| view.read(cx).tab()), SearchTab::All);
    win(cx, handle, |window, cx| window.press("shift-tab", cx));
    assert_eq!(cx.read(|cx| view.read(cx).tab()), SearchTab::Actions);

    // A click on a tab selects it too.
    win(cx, handle, |window, cx| {
        window.render_frame(cx);
        window.click("se-tab-all", cx);
    });
    assert_eq!(cx.read(|cx| view.read(cx).tab()), SearchTab::All);
}

#[gpui_kit::test]
async fn typing_filters_actions_and_enter_runs_the_handler(cx: &mut TestAppContext) {
    setup(cx);
    let ran = Rc::new(Cell::new(0));
    cx.update(|cx| {
        let registry = ActionRegistry::global_mut(cx);
        registry.register(ActionSpec::new("ReformatCode", "Reformat Code"));
        registry.register(ActionSpec::new("RenameElement", "Rename…"));
        let ran = ran.clone();
        registry.on_run("ReformatCode", move |_, _| ran.set(ran.get() + 1));
        registry.on_run("RenameElement", |_, _| {});
    });
    let handle = open_window(cx).await;
    win(cx, handle, |window, cx| {
        search::open_search_tab(SearchTab::Actions, window, cx);
        window.render_frame(cx);
        window.input("refcod", cx);
    });
    settle(cx);
    let view = popup(cx, handle).expect("popup is open");
    let results = cx.read(|cx| view.read(cx).results());
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].0, "actions");
    assert_eq!(results[0].1, [SharedString::from("Reformat Code")]);
    assert_eq!(
        cx.read(|cx| view.read(cx).selected_name()).as_deref(),
        Some("Reformat Code")
    );

    win(cx, handle, |window, cx| window.press("enter", cx));
    cx.run_until_parked();
    assert_eq!(ran.get(), 1);
    assert!(popup(cx, handle).is_none(), "Enter closes the popup");
    // Reopening keeps the last pattern.
    assert_eq!(cx.read(search::last_query), "refcod");
}

/// A focusable view that handles `RunAction` in its own listener, as the
/// file editor does.
struct HandlingView {
    focus: gpui_kit::FocusHandle,
    ran: Rc<RefCell<Vec<String>>>,
}

impl Render for HandlingView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use gpui_kit::InteractiveElement as _;
        div()
            .key_context("HandlingView")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, action: &actions::RunAction, _, cx| {
                if action.id().as_str() == "FindUsages" {
                    this.ran.borrow_mut().push(action.id().to_string());
                } else {
                    cx.propagate();
                }
            }))
            .size_full()
    }
}

#[gpui_kit::test]
async fn find_action_lists_and_runs_actions_the_focused_view_handles(cx: &mut TestAppContext) {
    setup(cx);
    cx.update(|cx| {
        let registry = ActionRegistry::global_mut(cx);
        registry.register(ActionSpec::new("FindUsages", "Find Usages"));
        registry.handle_in_view("HandlingView", ["FindUsages"]);
    });
    let ran = Rc::new(RefCell::new(Vec::new()));
    let (handle, view) = {
        let ran = ran.clone();
        cx.update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, move |_, cx| {
                cx.new(|cx| HandlingView {
                    focus: cx.focus_handle(),
                    ran,
                })
            })
        })
        .await
        .expect("open test window")
    };
    win(cx, handle, |window, cx| {
        window.render_frame(cx);
        view.read(cx).focus.clone().focus(window, cx);
        window.render_frame(cx);
    });

    // Not listed with focus elsewhere.
    let rows = cx
        .update(|cx| {
            search::ActionsContributor::new().search(&SearchQuery::new("find usages", 5), cx)
        })
        .await;
    assert!(rows.iter().all(|item| item.name() != "Find Usages"));

    win(cx, handle, |window, cx| {
        search::open_search_tab(SearchTab::Actions, window, cx);
        window.render_frame(cx);
        window.input("find usages", cx);
    });
    settle(cx);
    let popup_view = popup(cx, handle).expect("popup is open");
    assert_eq!(
        cx.read(|cx| popup_view.read(cx).selected_name()).as_deref(),
        Some("Find Usages")
    );
    win(cx, handle, |window, cx| window.press("enter", cx));
    cx.run_until_parked();
    assert_eq!(*ran.borrow(), ["FindUsages"]);
}

#[gpui_kit::test]
async fn find_action_shows_the_shortcut(cx: &mut TestAppContext) {
    setup(cx);
    let handle = open_window(cx).await;
    // `search::init` registered the GotoAction spec and handler.
    let rows = cx
        .update(|cx| {
            let contributor = search::ActionsContributor::new();
            contributor.search(&SearchQuery::new("find action", 5), cx)
        })
        .await;
    let item = rows
        .iter()
        .find(|item| item.name() == "Find Action…")
        .expect("Find Action is found");
    assert_eq!(item.trailing().map(|s| s.as_ref()), Some("Ctrl+Shift+A"));
    let _ = handle;
}

#[gpui_kit::test]
async fn escape_closes_and_arrows_move_the_selection(cx: &mut TestAppContext) {
    setup(cx);
    cx.update(|cx| {
        let registry = ActionRegistry::global_mut(cx);
        for (id, text) in [
            ("A1", "Split Right"),
            ("A2", "Split Down"),
            ("A3", "Split and Move"),
        ] {
            registry.register(ActionSpec::new(id, text));
            registry.on_run(id, |_, _| {});
        }
    });
    let handle = open_window(cx).await;
    win(cx, handle, |window, cx| {
        search::open_search_tab(SearchTab::Actions, window, cx);
        window.render_frame(cx);
        window.input("split", cx);
    });
    settle(cx);
    let view = popup(cx, handle).expect("popup is open");
    let first = cx.read(|cx| view.read(cx).selected_name());
    win(cx, handle, |window, cx| window.press("down", cx));
    let second = cx.read(|cx| view.read(cx).selected_name());
    assert_ne!(first, second);
    win(cx, handle, |window, cx| window.press("up", cx));
    assert_eq!(cx.read(|cx| view.read(cx).selected_name()), first);

    win(cx, handle, |window, cx| window.press("escape", cx));
    cx.run_until_parked();
    assert!(popup(cx, handle).is_none());
    assert!(!win(cx, handle, |window, cx| {
        use gpui_kit::component::WindowExt as _;
        window.has_active_dialog(cx)
    }));
}

/// A search waiting for the test: its pattern, flag and release.
type Pending = Rc<RefCell<Vec<(String, CancelFlag, oneshot::Sender<()>)>>>;

/// A contributor whose searches finish only when the test says so.
struct Gated {
    pending: Pending,
}

impl SearchContributor for Gated {
    fn id(&self) -> SharedString {
        "gated".into()
    }

    fn title(&self) -> SharedString {
        "Gated".into()
    }

    fn tab(&self) -> SearchTab {
        SearchTab::Symbols
    }

    fn search(&self, query: &SearchQuery, _: &App) -> SearchFuture {
        let (sender, receiver) = oneshot::channel();
        let text = query.text().to_owned();
        self.pending
            .borrow_mut()
            .push((text.clone(), query.cancel_flag().clone(), sender));
        Box::pin(async move {
            if receiver.await.is_err() {
                return Vec::new();
            }
            vec![SearchItem::new(
                text.clone(),
                format!("result for {text}"),
                SearchTarget::Custom(text.into()),
            )]
        })
    }

    fn activate(&self, _: &SearchItem, _: &mut Window, _: &mut App) {}
}

#[gpui_kit::test]
async fn a_keystroke_cancels_the_running_search(cx: &mut TestAppContext) {
    setup(cx);
    let pending = Rc::new(RefCell::new(Vec::new()));
    cx.update(|cx| {
        search::register_contributor(
            Rc::new(Gated {
                pending: pending.clone(),
            }),
            cx,
        );
    });
    let handle = open_window(cx).await;
    win(cx, handle, |window, cx| {
        search::open_search_with_query(SearchTab::Symbols, "", window, cx);
        window.render_frame(cx);
    });
    cx.run_until_parked();
    pending.borrow_mut().clear();

    win(cx, handle, |window, cx| window.input("a", cx));
    settle(cx);
    win(cx, handle, |window, cx| window.input("b", cx));
    // Before the debounce expires, the first search is already cancelled.
    {
        let pending = pending.borrow();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].0, "a");
        assert!(pending[0].1.is_cancelled());
    }
    settle(cx);
    let (stale, current) = {
        let mut pending = pending.borrow_mut();
        assert_eq!(pending.len(), 2);
        let current = pending.pop().unwrap();
        let stale = pending.pop().unwrap();
        (stale, current)
    };
    assert_eq!(current.0, "ab");
    assert!(!current.1.is_cancelled());
    // The stale search's task was dropped with its receiver.
    assert!(stale.2.send(()).is_err());
    current.2.send(()).unwrap();
    cx.run_until_parked();

    let view = popup(cx, handle).expect("popup is open");
    let results = cx.read(|cx| view.read(cx).results());
    assert_eq!(
        results,
        [(
            SharedString::from("gated"),
            vec![SharedString::from("result for ab")]
        )]
    );
    assert_eq!(
        cx.read(|cx| view.read(cx).searched_text().cloned())
            .as_deref(),
        Some("ab")
    );
}

/// A project of two files under the system temp folder.
struct TempProject {
    root: std::path::PathBuf,
}

impl TempProject {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir()
            .join(format!("intelicraft-search-test-{}", std::process::id()))
            .join(name);
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(
            root.join("src/store.rs"),
            "struct Store;\n\nfn store() {}\n",
        )
        .unwrap();
        std::fs::write(root.join("README.md"), "# A key-value STORE\n").unwrap();
        Self { root }
    }
}

impl Drop for TempProject {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.root).ok();
    }
}

impl search::FileProvider for TempProject {
    fn files(&self, _: &App) -> std::sync::Arc<[search::FileEntry]> {
        vec![
            search::FileEntry::new(self.root.join("README.md"), ""),
            search::FileEntry::new(self.root.join("src/store.rs"), "src"),
        ]
        .into()
    }

    fn recent_files(&self, _: &App) -> Vec<search::FileEntry> {
        Vec::new()
    }

    fn open(&self, _: &std::path::Path, _: &mut Window, _: &mut App) {}
}

#[gpui_kit::test]
async fn text_and_files_show_in_one_list_with_the_project(cx: &mut TestAppContext) {
    setup(cx);
    let project = Rc::new(TempProject::new("inventory"));
    cx.update(|cx| search::set_file_provider(project.clone(), cx));
    let handle = open_window(cx).await;
    win(cx, handle, |window, cx| {
        search::open_search_with_query(SearchTab::All, "store", window, cx);
    });
    settle(cx);
    let view = popup(cx, handle).expect("popup is open");
    let results = cx.read(|cx| view.read(cx).results());
    let files = results.iter().find(|(id, _)| id == "files").expect("files");
    assert_eq!(files.1, [SharedString::from("store.rs")]);
    let text = results.iter().find(|(id, _)| id == "text").expect("text");
    // Every line with the pattern, ignoring case, in file order.
    assert_eq!(
        text.1,
        [
            SharedString::from("# A key-value STORE"),
            SharedString::from("struct Store;"),
            SharedString::from("fn store() {}"),
        ]
    );
    // The project's name for a file, from its path and directory.
    let entry = search::FileEntry::new(project.root.join("src/store.rs"), "src");
    assert_eq!(entry.project_name().as_deref(), Some("inventory"));
    // The selected file's path is in the footer.
    win(cx, handle, |window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("se-open-in-right-split").is_some());
    });
}

/// A project whose two files are open, `b.rs` selected.
struct OpenFiles {
    root: std::path::PathBuf,
}

impl OpenFiles {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir()
            .join(format!("intelicraft-search-test-{}", std::process::id()))
            .join(name);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.rs"), "store a1\nstore a2\nstore a3\n").unwrap();
        std::fs::write(root.join("b.rs"), "store b1\nstore b2\n").unwrap();
        std::fs::write(root.join("c.rs"), "store c1\n").unwrap();
        Self { root }
    }
}

impl Drop for OpenFiles {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.root).ok();
    }
}

impl search::FileProvider for OpenFiles {
    fn files(&self, _: &App) -> std::sync::Arc<[search::FileEntry]> {
        ["a.rs", "b.rs", "c.rs"]
            .map(|name| search::FileEntry::new(self.root.join(name), ""))
            .to_vec()
            .into()
    }

    fn recent_files(&self, _: &App) -> Vec<search::FileEntry> {
        Vec::new()
    }

    fn open_files(&self, _: &App) -> Vec<std::path::PathBuf> {
        vec![self.root.join("b.rs"), self.root.join("a.rs")]
    }

    fn open(&self, _: &std::path::Path, _: &mut Window, _: &mut App) {}
}

#[gpui_kit::test]
async fn text_reads_the_open_files_first_one_line_of_each_in_turn(cx: &mut TestAppContext) {
    setup(cx);
    let project = Rc::new(OpenFiles::new("open-files"));
    cx.update(|cx| search::set_file_provider(project.clone(), cx));
    let handle = open_window(cx).await;
    win(cx, handle, |window, cx| {
        search::open_search_with_query(SearchTab::Text, "store", window, cx);
    });
    settle(cx);
    let view = popup(cx, handle).expect("popup is open");
    assert_eq!(
        cx.read(|cx| view.read(cx).rows()),
        [
            "store b1", "store a1", "store b2", "store a2", "store a3", "store c1"
        ]
        .map(SharedString::from)
    );
}

#[gpui_kit::test]
async fn the_all_tab_mixes_files_actions_and_text_by_weight(cx: &mut TestAppContext) {
    setup(cx);
    let scroll = Rc::new(Cell::new(true));
    cx.update(|cx| {
        let registry = ActionRegistry::global_mut(cx);
        for (id, text, path) in [
            (
                "RestoreDefaultLayout",
                "Restore Current Layout",
                ["Window", "Tool Window Layouts"],
            ),
            (
                "StartStopMacroRecording",
                "Start/Stop Macro Recording",
                ["Edit", "Macros"],
            ),
            (
                "ToggleScroll",
                "Scroll to Results During Typing",
                ["Edit", "Find"],
            ),
        ] {
            registry.register(ActionSpec::new(id, text));
            registry.set_group_path(id, path);
            registry.on_run(id, |_, _| {});
        }
        // The spec's text is matched; the updated text is shown.
        registry.on_update_text("StartStopMacroRecording", |_| {
            "Start Macro Recording".into()
        });
        let state = scroll.clone();
        registry.on_toggle_state("ToggleScroll", move |_| state.get());
        let state = scroll.clone();
        registry.on_run("ToggleScroll", move |_, _| state.set(!state.get()));
    });
    let project = Rc::new(TempProject::new("mixed"));
    cx.update(|cx| search::set_file_provider(project.clone(), cx));
    let handle = open_window(cx).await;
    win(cx, handle, |window, cx| {
        search::open_search_with_query(SearchTab::All, "store", window, cx);
    });
    settle(cx);
    let view = popup(cx, handle).expect("popup is open");
    // The file (a word-start match from the name's start), the actions by
    // their matching degree, ties alphabetically, then what weighs nothing:
    // an action its description matches ("Show The files Opened REcently"),
    // before the text, as the actions provider outranks the text one.
    assert_eq!(
        cx.read(|cx| view.read(cx).rows()),
        [
            "store.rs",
            "Edit | Find: Scroll to Results During Typing",
            "Start Macro Recording",
            "Restore Current Layout",
            "Recent Files",
            "# A key-value STORE",
            "struct Store;",
            "fn store() {}",
        ]
        .map(SharedString::from)
    );

    // Enter on a toggle action flips it in place: the popup stays.
    win(cx, handle, |window, cx| {
        window.render_frame(cx);
        window.press("down", cx);
        window.press("enter", cx);
    });
    settle(cx);
    assert!(!scroll.get());
    assert!(popup(cx, handle).is_some(), "the popup stays open");
}
