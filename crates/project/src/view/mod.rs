//! [`ProjectView`]: the content of the Project tool window.

mod dialogs;
mod tree;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use actions::{ActionRegistry, GroupItem, RunAction};
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::prelude::*;
use gpui_kit::{
    Action as _, App, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable,
    IntoElement, MouseButton, SharedString, Subscription, Window, div,
};
use ij_assets::{IconKey, icons};
use ij_ui::{ActionButton, IjMenu, LazyTree, MenuItem, ToolWindowHeader, TreeEvent, TreeState};

pub use tree::{ProjectNode, ProjectTree, location_text};

use crate::project::Project;
use crate::vfs::Vfs;
use crate::watch::VfsEvent;

/// The GPUI key context of a focused Project view.
pub const KEY_CONTEXT: &str = "ProjectViewPane";

/// What a [`ProjectView`] asks its host to do.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ProjectViewEvent {
    /// Open the file in an editor: a double click or Enter on a file, or a
    /// file just created from the view.
    OpenFile(PathBuf),
    /// "Select Opened File" was clicked: the host should call
    /// [`ProjectView::select_in_project_view`] with the current editor's
    /// file.
    SelectOpenedFile,
    /// The header's Hide button was clicked.
    Hide,
}

/// The Project tool window: a header and a lazily loaded tree of the
/// project's files over its [`Vfs`].
///
/// - Folders list on expansion, off the main thread; the tree follows
///   [`VfsEvent`]s live, keeping expansion and selection.
/// - Double click or Enter on a file emits [`ProjectViewEvent::OpenFile`].
/// - Typing starts speed search; Ctrl/Shift click selects several nodes.
/// - The context menu and the IntelliJ action ids it dispatches
///   (`NewFile`, `NewDir`, `CopyPaths`, `RenameElement`, `$Delete`,
///   `RevealIn`, `ExpandAll`, `CollapseAll`, `SelectInProjectView`) are
///   handled by the view while it has focus, so keymap shortcuts apply.
pub struct ProjectView {
    project: Entity<Project>,
    vfs: Entity<Vfs>,
    tree: Entity<TreeState<ProjectTree>>,
    header_visible: bool,
    pending_reveal: Option<PathBuf>,
    expanding_all: bool,
    always_select_opened: bool,
    dialog: Option<dialogs::NameDialog>,
    before_rename: Option<BeforeRename>,
    _subscriptions: Vec<Subscription>,
}

/// Runs before the Project view renames a file from `from` to `to`; the
/// rename waits for the returned task. The host uses it to update
/// references first, as IntelliJ's rename refactoring of a file does
/// (`workspace/willRenameFiles` for a language server).
pub type BeforeRename =
    std::rc::Rc<dyn Fn(PathBuf, PathBuf, &mut Window, &mut App) -> gpui_kit::Task<()>>;

impl EventEmitter<ProjectViewEvent> for ProjectView {}

impl Focusable for ProjectView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.tree.read(cx).focus_handle().clone()
    }
}

impl ProjectView {
    /// A view of `project`, its root expanded and loading.
    pub fn new(project: Entity<Project>, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (vfs, roots, name) = {
            let project = project.read(cx);
            let roots: Vec<Arc<Path>> = project
                .roots()
                .iter()
                .map(|root| Arc::from(root.as_path()))
                .collect();
            (project.vfs().clone(), roots, project.name().clone())
        };
        let tree =
            cx.new(|cx| TreeState::new(ProjectTree::new(vfs.clone(), roots.clone(), name), cx));
        let subscriptions = vec![
            cx.subscribe(&tree, Self::on_tree_event),
            cx.subscribe(&vfs, Self::on_vfs_event),
            // VCS statuses color the file names.
            cx.observe_global::<crate::FileStatuses>(|this, cx| {
                this.tree.update(cx, |tree, cx| tree.refresh(cx));
            }),
            // Settings › File Colors.
            cx.observe_global::<crate::FileColors>(|this, cx| {
                this.tree.update(cx, |tree, cx| tree.refresh(cx));
            }),
            cx.observe(&project, |this, project, cx| {
                // A rename in the metadata changes the root label.
                let name = project.read(cx).name().clone();
                this.tree.update(cx, |tree, cx| {
                    tree.delegate_mut().set_name(name);
                    tree.refresh(cx);
                });
            }),
        ];
        let mut view = Self {
            project,
            vfs,
            tree,
            header_visible: true,
            pending_reveal: None,
            expanding_all: false,
            always_select_opened: false,
            dialog: None,
            before_rename: None,
            _subscriptions: subscriptions,
        };
        // Like `PsiDirectoryNode.shouldBeInitiallyExpanded`: roots start open.
        for root in roots {
            view.expand(&ProjectNode::Path(root), cx);
        }
        view
    }

    /// The project shown.
    pub fn project(&self) -> &Entity<Project> {
        &self.project
    }

    /// The tree's state: expansion, selection and speed search.
    pub fn tree(&self) -> &Entity<TreeState<ProjectTree>> {
        &self.tree
    }

    /// Hides the view's own header, for a host that draws the tool window
    /// header itself. Its buttons map to the action ids above.
    pub fn set_header_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.header_visible = visible;
        cx.notify();
    }

    /// The selected files and folders, in selection order.
    pub fn selected_paths(&self, cx: &App) -> Vec<PathBuf> {
        self.tree
            .read(cx)
            .selection()
            .iter()
            .filter_map(|node| node.as_path().map(Path::to_path_buf))
            .collect()
    }

    /// Expands `node`, listing its children.
    pub fn expand(&mut self, node: &ProjectNode, cx: &mut Context<Self>) {
        if let Some(path) = node.as_path() {
            self.vfs.update(cx, |vfs, cx| vfs.load(path, cx));
        }
        self.tree.update(cx, |tree, cx| tree.expand(node, cx));
    }

    /// Reveals `path`: expands its ancestors, listing them as needed, then
    /// selects and scrolls to it (`SelectInProjectViewImpl`).
    pub fn select_in_project_view(&mut self, path: impl Into<PathBuf>, cx: &mut Context<Self>) {
        self.pending_reveal = Some(path.into());
        self.continue_reveal(cx);
    }

    fn continue_reveal(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.pending_reveal.clone() else {
            return;
        };
        let Some(root) = self
            .project
            .read(cx)
            .roots()
            .iter()
            .find(|root| target.starts_with(root))
            .cloned()
        else {
            self.pending_reveal = None;
            return;
        };
        let mut ancestors: Vec<&Path> = target
            .ancestors()
            .skip(1)
            .take_while(|ancestor| ancestor.starts_with(&root))
            .collect();
        ancestors.reverse();
        for dir in ancestors {
            let node = ProjectNode::path(dir);
            if !self.tree.read(cx).is_expanded(&node) {
                self.expand(&node, cx);
            }
            if self.vfs.read(cx).entries(dir).is_none() {
                // Continue when the listing arrives.
                return;
            }
        }
        let exists = target == root || self.vfs.read(cx).entry(&target).is_some();
        if exists {
            self.pending_reveal = None;
            let node = ProjectNode::path(&target);
            self.tree.update(cx, |tree, cx| tree.select(&node, cx));
        }
    }

    /// Expands every folder except excluded ones, listing them as needed.
    pub fn expand_all(&mut self, cx: &mut Context<Self>) {
        self.expanding_all = true;
        self.continue_expand_all(cx);
    }

    fn continue_expand_all(&mut self, cx: &mut Context<Self>) {
        if !self.expanding_all {
            return;
        }
        let (to_expand, loading) = {
            let tree = self.tree.read(cx);
            let vfs = self.vfs.read(cx);
            let mut to_expand = Vec::new();
            let mut loading = false;
            for node in tree.visible_nodes() {
                let Some(path) = node.as_path() else {
                    continue;
                };
                if !tree.delegate().is_dir(path, cx) {
                    continue;
                }
                if tree.is_expanded(node) {
                    loading |= vfs.entries(path).is_none();
                } else if !vfs.entry(path).is_some_and(|entry| entry.is_excluded()) {
                    to_expand.push(node.clone());
                }
            }
            (to_expand, loading)
        };
        if to_expand.is_empty() && !loading {
            self.expanding_all = false;
        }
        for node in to_expand {
            self.expand(&node, cx);
        }
    }

    /// Collapses every folder below the roots (`CollapseAllAction`).
    pub fn collapse_all(&mut self, cx: &mut Context<Self>) {
        self.expanding_all = false;
        self.tree.update(cx, |tree, cx| {
            let expanded: Vec<ProjectNode> = tree
                .visible_nodes()
                .filter(|node| tree.is_expanded(node))
                .filter(|node| {
                    node.as_path()
                        .is_none_or(|path| !tree.delegate().is_root(path))
                })
                .cloned()
                .collect();
            for node in expanded.iter().rev() {
                tree.collapse(node, cx);
            }
        });
    }

    /// Shows or hides excluded folders ("Show Excluded Files").
    pub fn set_show_excluded(&mut self, show: bool, cx: &mut Context<Self>) {
        self.tree.update(cx, |tree, cx| {
            tree.delegate_mut().set_show_excluded(show);
            tree.refresh(cx);
        });
    }

    /// Whether excluded folders are shown.
    pub fn shows_excluded(&self, cx: &App) -> bool {
        self.tree.read(cx).delegate().shows_excluded()
    }

    /// Whether "Always Select Opened File" is on: the host should reveal
    /// the file of the active editor whenever it changes
    /// (`ProjectView.AutoscrollFromSource`).
    pub fn always_select_opened(&self) -> bool {
        self.always_select_opened
    }

    /// Turns "Always Select Opened File" on or off.
    pub fn set_always_select_opened(&mut self, on: bool, cx: &mut Context<Self>) {
        self.always_select_opened = on;
        cx.notify();
    }

    fn on_tree_event(
        &mut self,
        _: Entity<TreeState<ProjectTree>>,
        event: &TreeEvent<ProjectNode>,
        cx: &mut Context<Self>,
    ) {
        match event {
            TreeEvent::Activated(ProjectNode::Path(path)) => {
                cx.emit(ProjectViewEvent::OpenFile(path.to_path_buf()));
            }
            TreeEvent::Expanded(ProjectNode::Path(path)) => {
                self.vfs.update(cx, |vfs, cx| vfs.load(path, cx));
            }
            _ => {}
        }
    }

    fn on_vfs_event(&mut self, _: Entity<Vfs>, event: &VfsEvent, cx: &mut Context<Self>) {
        let mut reselect = None;
        {
            let selection = self.tree.read(cx).selection();
            match event {
                VfsEvent::Renamed { from, to } => {
                    if selection.iter().any(|node| node.as_path() == Some(from)) {
                        reselect = Some(ProjectNode::path(to));
                    }
                }
                VfsEvent::Removed(path) => {
                    let lost = selection
                        .iter()
                        .any(|node| node.as_path().is_some_and(|node| node.starts_with(path)));
                    if lost {
                        reselect = path.parent().map(ProjectNode::path);
                    }
                }
                _ => {}
            }
        }
        self.tree.update(cx, |tree, cx| {
            tree.refresh(cx);
            if let Some(node) = &reselect {
                tree.select(node, cx);
            }
        });
        self.continue_reveal(cx);
        self.continue_expand_all(cx);
    }

    /// The folder new entries go into: the selected folder, the selected
    /// file's folder, or the main root.
    fn target_dir(&self, cx: &App) -> PathBuf {
        let tree = self.tree.read(cx);
        let lead = tree.lead().or_else(|| tree.selection().last());
        match lead.and_then(ProjectNode::as_path) {
            Some(path) if tree.delegate().is_dir(path, cx) => path.to_path_buf(),
            Some(path) => path
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| self.project.read(cx).root().to_path_buf()),
            None => self.project.read(cx).root().to_path_buf(),
        }
    }

    /// Selected paths other than the project roots: what Rename and Delete
    /// act on.
    fn selected_entries(&self, cx: &App) -> Vec<PathBuf> {
        let tree = self.tree.read(cx);
        self.selected_paths(cx)
            .into_iter()
            .filter(|path| !tree.delegate().is_root(path))
            .collect()
    }

    /// Creates a file in `dir`, then reveals it and asks to open it.
    pub fn create_file(&mut self, dir: &Path, name: &str, cx: &mut Context<Self>) {
        self.create(dir.join(name), false, cx);
    }

    /// Creates a folder in `dir`, then reveals it.
    pub fn create_dir(&mut self, dir: &Path, name: &str, cx: &mut Context<Self>) {
        self.create(dir.join(name), true, cx);
    }

    fn create(&mut self, path: PathBuf, is_dir: bool, cx: &mut Context<Self>) {
        let task = self.vfs.update(cx, |vfs, cx| {
            if is_dir {
                vfs.create_dir(&path, cx)
            } else {
                vfs.create_file(&path, cx)
            }
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| match result {
                Ok(()) => {
                    this.select_in_project_view(path.clone(), cx);
                    if !is_dir {
                        cx.emit(ProjectViewEvent::OpenFile(path));
                    }
                }
                Err(error) => this.report(error, cx),
            })
            .ok();
        })
        .detach();
    }

    /// Sets what runs before a file is renamed from the view's Rename
    /// dialog.
    pub fn set_before_rename(
        &mut self,
        hook: impl Fn(PathBuf, PathBuf, &mut Window, &mut App) -> gpui_kit::Task<()> + 'static,
    ) {
        self.before_rename = Some(std::rc::Rc::new(hook));
    }

    /// Renames `path` to `new_name` as the Rename dialog does: the
    /// [`Self::set_before_rename`] hook first, then the rename.
    pub fn rename_with_refactoring(
        &mut self,
        path: &Path,
        new_name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(hook), Some(parent)) = (self.before_rename.clone(), path.parent()) else {
            self.rename(path, new_name, cx);
            return;
        };
        let to = parent.join(new_name);
        if to == path {
            return;
        }
        let before = hook(path.to_path_buf(), to, window, cx);
        let (path, new_name) = (path.to_path_buf(), new_name.to_owned());
        cx.spawn(async move |this, cx| {
            before.await;
            this.update(cx, |this, cx| this.rename(&path, &new_name, cx))
                .ok();
        })
        .detach();
    }

    /// Renames `path` to `new_name` in the same folder.
    pub fn rename(&mut self, path: &Path, new_name: &str, cx: &mut Context<Self>) {
        let Some(parent) = path.parent() else {
            return;
        };
        let to = parent.join(new_name);
        if to == path {
            return;
        }
        let task = self.vfs.update(cx, |vfs, cx| vfs.rename(path, &to, cx));
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| match result {
                Ok(()) => this.select_in_project_view(to, cx),
                Err(error) => this.report(error, cx),
            })
            .ok();
        })
        .detach();
    }

    /// Deletes `paths`, folders recursively.
    pub fn delete(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        let task = self.vfs.update(cx, |vfs, cx| vfs.remove(paths, cx));
        cx.spawn(async move |this, cx| {
            if let Err(error) = task.await {
                this.update(cx, |this, cx| this.report(error, cx)).ok();
            }
        })
        .detach();
    }

    /// Shows a failed file operation as an error notification.
    fn report(&mut self, error: anyhow::Error, cx: &mut Context<Self>) {
        let message: SharedString = format!("{error:#}").into();
        let Some(window) = cx.active_window() else {
            return;
        };
        window
            .update(cx, |_, window, cx| {
                window.push_notification(
                    gpui_kit::component::notification::Notification::error(message),
                    cx,
                );
            })
            .ok();
    }

    /// Copies the absolute paths of the selection, one per line
    /// (`CopyPaths`).
    pub fn copy_paths(&self, cx: &mut App) {
        let text = self
            .selected_paths(cx)
            .iter()
            .map(|path| path.display().to_string())
            .collect::<Vec<_>>()
            .join("\n");
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn on_run_action(&mut self, action: &RunAction, window: &mut Window, cx: &mut Context<Self>) {
        match action.id().as_str() {
            "NewFile" => self.open_new_dialog(false, window, cx),
            "NewDir" => self.open_new_dialog(true, window, cx),
            "RenameElement" => self.open_rename_dialog(window, cx),
            "$Delete" => self.open_delete_dialog(window, cx),
            "CopyPaths" => self.copy_paths(cx),
            "RevealIn" => {
                if let Some(path) = self.selected_paths(cx).first() {
                    cx.reveal_path(path);
                }
            }
            "ExpandAll" => self.expand_all(cx),
            "CollapseAll" => self.collapse_all(cx),
            "SelectInProjectView" => cx.emit(ProjectViewEvent::SelectOpenedFile),
            "ProjectView.ShowExcludedFiles" => {
                let show = !self.shows_excluded(cx);
                self.set_show_excluded(show, cx);
            }
            "ProjectView.AutoscrollFromSource" => {
                let on = !self.always_select_opened;
                self.set_always_select_opened(on, cx);
            }
            // The Project pane is the only one, and already shown.
            "ProjectView.SelectPane.Project" => {}
            _ => cx.propagate(),
        }
    }

    fn header(&self, active: bool, cx: &mut Context<Self>) -> ToolWindowHeader {
        let focus = self.tree.read(cx).focus_handle().clone();
        // A header button focuses the tree and then dispatches its action
        // there, as a click in a tool window activates it.
        let button = |id: &'static str, icon, action: &'static str| {
            let focus = focus.clone();
            ActionButton::new(id, icon)
                .action(action)
                .on_click(move |_, window, cx| window.focus(&focus, cx))
        };
        let title_focus = focus.clone();
        let options_focus = focus.clone();
        let show_excluded = self.shows_excluded(cx);
        let always_select_opened = self.always_select_opened;
        ToolWindowHeader::new("project-header", "Project")
            .title_menu(move |menu, _, _| Self::pane_menu(menu, title_focus.clone()))
            .active(active)
            .action(button(
                "project-select-opened",
                icons::general::LOCATE,
                "SelectInProjectView",
            ))
            .action(button(
                "project-expand-all",
                icons::general::EXPAND_ALL,
                "ExpandAll",
            ))
            .action(button(
                "project-collapse-all",
                icons::general::COLLAPSE_ALL,
                "CollapseAll",
            ))
            .options_menu(move |menu, _, _| {
                Self::options_menu(
                    menu,
                    options_focus.clone(),
                    show_excluded,
                    always_select_opened,
                )
            })
            .action(
                ActionButton::new("project-hide", icons::general::HIDE)
                    .tooltip("Hide")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(ProjectViewEvent::Hide))),
            )
    }

    /// The title dropdown: the Project view's panes (`ProjectViewImpl`'s
    /// pane selector). Only "Project" exists here.
    fn pane_menu(menu: PopupMenu, focus: FocusHandle) -> PopupMenu {
        let run = |id: &'static str| RunAction::new(id).boxed_clone();
        menu.action_context(focus)
            .menu_with_check("Project", true, run("ProjectView.SelectPane.Project"))
            .menu_with_check_and_disabled(
                "Project Files",
                false,
                run("ProjectView.SelectPane.ProjectFiles"),
                true,
            )
            .menu_with_check_and_disabled(
                "Open Files",
                false,
                run("ProjectView.SelectPane.OpenFiles"),
                true,
            )
    }

    /// The Options (⋮) menu of the header (`ProjectViewImpl` gear actions).
    fn options_menu(
        menu: PopupMenu,
        focus: FocusHandle,
        show_excluded: bool,
        always_select_opened: bool,
    ) -> PopupMenu {
        let run = |id: &'static str| RunAction::new(id).boxed_clone();
        menu.action_context(focus)
            .menu("Expand All", run("ExpandAll"))
            .menu("Collapse All", run("CollapseAll"))
            .separator()
            .menu_with_check(
                "Show Excluded Files",
                show_excluded,
                run("ProjectView.ShowExcludedFiles"),
            )
            .menu_with_check(
                "Always Select Opened File",
                always_select_opened,
                run("ProjectView.AutoscrollFromSource"),
            )
            .separator()
            .menu_with_disabled("Group Tabs…", run("ProjectView.GroupTabs"), true)
    }

    fn context_menu(menu: IjMenu, editable: bool, cx: &mut Context<IjMenu>) -> IjMenu {
        // The menu's own items, with plugin actions added to
        // `ProjectViewPopupMenu` merged in by their anchors.
        let own = vec![
            PopupEntry::New,
            PopupEntry::Separator,
            PopupEntry::Action("CopyPaths", "Copy Absolute Path", false),
            PopupEntry::Separator,
            PopupEntry::Action("RenameElement", "Rename…", !editable),
            PopupEntry::Separator,
            PopupEntry::Action("$Delete", "Delete…", !editable),
            PopupEntry::Separator,
            PopupEntry::OpenIn,
            PopupEntry::Separator,
            PopupEntry::Action("Synchronize", "Reload from Disk", false),
        ];
        let items = match cx.try_global::<ActionRegistry>() {
            Some(registry) => {
                registry.arrange_group(actions::PROJECT_VIEW_POPUP_MENU, own, |entry| match entry {
                    PopupEntry::Action(id, _, _) => Some(*id),
                    _ => None,
                })
            }
            None => own.into_iter().map(GroupItem::Own).collect(),
        };
        let mut menu = menu;
        for item in items {
            menu = match item {
                GroupItem::Own(PopupEntry::New) => {
                    menu.submenu("New", None, !editable, |menu, _, cx| {
                        menu.item(
                            MenuItem::run_action("NewFile", "File", cx)
                                .icon(IconKey::from_name("fileTypes/text")),
                        )
                        .item(
                            MenuItem::run_action("NewDir", "Directory", cx)
                                .icon(IconKey::from_name("nodes/folder")),
                        )
                    })
                }
                GroupItem::Own(PopupEntry::OpenIn) => {
                    menu.submenu("Open In", None, !editable, |menu, _, cx| {
                        menu.item(MenuItem::run_action("RevealIn", "Files", cx))
                            .item(MenuItem::run_action(
                                "Terminal.OpenInTerminal",
                                "Terminal",
                                cx,
                            ))
                    })
                }
                GroupItem::Own(PopupEntry::Separator) => menu.separator(),
                GroupItem::Own(PopupEntry::Action(id, text, disabled)) => menu.item(
                    MenuItem::run_action(id, text, cx)
                        .icon(popup_icon(id))
                        .disabled(disabled),
                ),
                GroupItem::Added(id) => {
                    let text = cx
                        .try_global::<ActionRegistry>()
                        .and_then(|registry| registry.spec(id.as_str()))
                        .map(|spec| spec.text().clone())
                        .unwrap_or_else(|| id.as_shared().clone());
                    menu.item(MenuItem::run_action(id.as_str(), text, cx))
                }
            };
        }
        menu
    }
}

/// The icon IntelliJ shows for a Project view context menu action.
fn popup_icon(id: &str) -> Option<IconKey> {
    IconKey::from_name(match id {
        "Synchronize" => "general/refresh",
        _ => return None,
    })
}

impl Render for ProjectView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self.tree.read(cx).focus_handle().clone();
        let active = focus.contains_focused(window, cx);
        let header = self.header_visible.then(|| self.header(active, cx));
        let view = cx.entity().downgrade();
        let menu_focus = focus.clone();
        div()
            .id("project-view")
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::on_run_action))
            .size_full()
            .flex()
            .flex_col()
            .children(header)
            .child(
                div()
                    .id("project-tree")
                    .flex_1()
                    .min_h_0()
                    .child(LazyTree::new(&self.tree))
                    .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                        let editable = view
                            .upgrade()
                            .is_some_and(|view| !view.read(cx).selected_entries(cx).is_empty());
                        // The menu acts on the tree, focused as the click
                        // selects a row.
                        menu_focus.focus(window, cx);
                        ij_ui::open_context_menu(event.position, window, cx, move |menu, _, cx| {
                            Self::context_menu(menu, editable, cx)
                        });
                    }),
            )
    }
}

/// An item of the Project view's own context menu.
#[derive(Clone, Copy)]
enum PopupEntry {
    /// The "New" submenu.
    New,
    /// The "Open In" submenu.
    OpenIn,
    Separator,
    /// An action: id, text, disabled.
    Action(&'static str, &'static str, bool),
}
