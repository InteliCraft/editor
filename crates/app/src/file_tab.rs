//! [`FileTab`]: a [`FileEditor`] as a workspace editor tab.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use editor::{FileEditor, FileEditorEvent, LoadState};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, Entity, FocusHandle, Focusable, IntoElement, Render, SharedString, Subscription,
    Task, Window, div,
};
use ij_assets::IconKey;
use ij_theme::ActiveIjTheme as _;
use plugin_host::{EditorEvent, Notification, NotificationKind};
use workspace::{EditorItem, EditorItemRegistry, EditorItemState, EditorItemView};

use crate::Intelicraft;

/// The [`EditorItemState::kind`] of a [`FileTab`]; its data is
/// `{ "path": "<absolute path>" }`.
pub const FILE_KIND: &str = "file";

/// The project a tab's file is shown in: what the breadcrumbs start from
/// and which language server root the editor attaches to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabProject {
    name: SharedString,
    root: PathBuf,
}

impl TabProject {
    /// The project called `name` at `root`.
    pub fn new(name: impl Into<SharedString>, root: impl Into<PathBuf>) -> Self {
        Self {
            name: name.into(),
            root: root.into(),
        }
    }

    /// The display name.
    pub fn name(&self) -> &SharedString {
        &self.name
    }

    /// The root directory.
    pub fn root(&self) -> &Path {
        &self.root
    }
}

/// One file open in an editor tab.
///
/// The tab owns the [`FileEditor`] and adapts it to the workspace: the file
/// name and file type icon on the tab, the modified marker, the status bar
/// path, and the persisted path that reopens the tab in the next session.
/// Once the file has loaded, the editor is attached to the language server
/// of its language.
pub struct FileTab {
    editor: Entity<FileEditor>,
    path: PathBuf,
    project: TabProject,
    _subscriptions: Vec<Subscription>,
}

impl FileTab {
    /// A tab for the file at `path`, which loads in the background.
    pub fn open(
        path: impl Into<PathBuf>,
        project: TabProject,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let path = path.into();
        let editor = cx.new(|cx| FileEditor::open_tab(path.clone(), window, cx));
        editor::track_open_editor(&editor, cx);
        let subscription = cx.subscribe_in(&editor, window, Self::on_editor_event);
        let mut subscriptions = vec![subscription];
        if let Some(plugins) = Intelicraft::plugins(cx)
            && let Some(market) = plugins.marketplace()
        {
            subscriptions.push(
                cx.subscribe_in(market, window, |this, _, event, window, cx| {
                    if matches!(
                        event,
                        plugin_host::marketplace::MarketplaceEvent::IndexLoaded
                    ) {
                        crate::recommendations::for_tab(this, this.project.root(), window, cx);
                    }
                }),
            );
        }
        // The title follows the file's VCS status.
        let statuses = cx.observe_global::<project::FileStatuses>(|_, cx| cx.notify());
        subscriptions.push(statuses);
        Self {
            editor,
            path,
            project,
            _subscriptions: subscriptions,
        }
    }

    /// A tab for `path` in the project of `window`, as an editor item.
    pub fn item(path: &Path, window: &mut Window, cx: &mut App) -> Rc<dyn EditorItem> {
        let project = Intelicraft::project_of(window, cx).unwrap_or_else(|| {
            let root = path.parent().unwrap_or(path);
            let name = root
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            TabProject::new(name, root)
        });
        let path = path.to_path_buf();
        Rc::new(cx.new(|cx| Self::open(path, project, window, cx)))
    }

    /// The tab behind an editor item, when the item is a file.
    pub fn of(item: &dyn EditorItem) -> Option<Entity<Self>> {
        item.view().downcast().ok()
    }

    /// The editor.
    pub fn editor(&self) -> &Entity<FileEditor> {
        &self.editor
    }

    /// The file.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Follow a file or parent directory rename without losing unsaved edits.
    pub(crate) fn follow_rename(
        &mut self,
        from: &Path,
        to: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Ok(suffix) = self.path.strip_prefix(from) else {
            return false;
        };
        self.path = if suffix.as_os_str().is_empty() {
            to.to_owned()
        } else {
            to.join(suffix)
        };
        self.editor.update(cx, |editor, cx| {
            editor.follow_rename(self.path.clone(), window, cx);
        });
        cx.notify();
        true
    }

    /// Registers the builder that reopens file tabs from a saved layout.
    pub(crate) fn register(cx: &mut App) {
        EditorItemRegistry::register(cx, FILE_KIND, |state, window, cx| {
            let path = state.data().get("path")?.as_str()?;
            Some(Self::item(Path::new(path), window, cx))
        });
    }

    fn on_editor_event(
        &mut self,
        _: &Entity<FileEditor>,
        event: &FileEditorEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            FileEditorEvent::Loaded => {
                self.tell_plugins(EditorEvent::DocumentOpened, cx);
                crate::recommendations::for_tab(self, self.project.root(), window, cx);
                let editor = self.editor.clone();
                let root = self.project.root.clone();
                if let Some(languages) = Intelicraft::language_servers(cx) {
                    languages.update(cx, |languages, cx| languages.attach(&editor, &root, cx));
                }
                cx.notify();
            }
            FileEditorEvent::SaveFailed { message } => {
                let title = format!("Cannot save {}", self.editor.read(cx).title());
                let notification =
                    Notification::new(NotificationKind::Error, title, message.clone());
                let key = SharedString::from(format!("save-failed-{}", self.path.display()));
                let balloon = plugin_ui::plugin_balloon(key, &notification, cx);
                let record = plugin_ui::plugin_notification_record(&notification)
                    .with_group(workspace::notification_group_ids::FILE_SAVING);
                workspace::notify_with_balloon(window, record, balloon, cx);
            }
            FileEditorEvent::LoadFailed { .. } | FileEditorEvent::DirtyChanged { .. } => {
                cx.notify()
            }
            FileEditorEvent::Edited => self.tell_plugins(EditorEvent::DocumentChanged, cx),
            FileEditorEvent::Saved => self.tell_plugins(EditorEvent::DocumentSaved, cx),
            _ => {}
        }
    }

    /// Reports an event about this tab's document to the plugins.
    fn tell_plugins(&self, event: fn(String) -> EditorEvent, cx: &mut Context<Self>) {
        let (Some(plugins), Some(document)) = (
            Intelicraft::plugins(cx),
            plugin_ui::document_uri(&self.path),
        ) else {
            return;
        };
        plugins
            .manager()
            .update(cx, |manager, cx| manager.editor_event(event(document), cx));
    }
}

impl Focusable for FileTab {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.editor.read(cx).focus_handle(cx)
    }
}

impl EditorItemView for FileTab {
    fn tab_title(&self, cx: &App) -> SharedString {
        self.editor.read(cx).title()
    }

    fn tab_icon(&self, _: &App) -> Option<IconKey> {
        let name = self.path.file_name()?.to_string_lossy();
        Some(project::file_icon(&name))
    }

    fn is_modified(&self, cx: &App) -> bool {
        self.editor.read(cx).is_dirty()
    }

    fn save_before_close(&self, cx: &mut App) -> Task<bool> {
        let save = self.editor.update(cx, |editor, cx| editor.save(cx));
        cx.spawn(async move |_| save.await.is_ok())
    }

    fn tab_title_color(&self, cx: &App) -> Option<gpui_kit::Hsla> {
        use ij_theme::ActiveIjTheme as _;
        let status = project::FileStatuses::status(&self.path, cx)?;
        let color = status.text_style().foreground(cx.ij_tokens())?;
        Some(color.into())
    }

    fn tab_background(&self, cx: &App) -> Option<gpui_kit::Hsla> {
        project::FileColors::color_of(
            &self.path,
            Some(&self.project.root),
            project::FileColorPlace::EditorTab,
            cx,
        )
    }

    fn breadcrumbs(&self, cx: &App) -> Vec<SharedString> {
        let mut crumbs = vec![self.project.name.clone()];
        let relative = self
            .path
            .strip_prefix(&self.project.root)
            .unwrap_or(&self.path);
        crumbs.extend(
            relative
                .components()
                .map(|part| SharedString::from(part.as_os_str().to_string_lossy().into_owned())),
        );
        crumbs.extend(
            self.editor
                .read(cx)
                .breadcrumbs(cx)
                .into_iter()
                .map(|crumb| crumb.label().clone()),
        );
        crumbs
    }

    fn duplicate(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<Self>> {
        let (path, project) = (self.path.clone(), self.project.clone());
        Some(cx.new(|cx| Self::open(path, project, window, cx)))
    }

    fn persisted_state(&self, _: &App) -> Option<EditorItemState> {
        Some(EditorItemState::new(
            FILE_KIND,
            serde_json::json!({ "path": self.path }),
        ))
    }
}

impl Render for FileTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let failure = match self.editor.read(cx).load_state() {
            LoadState::Failed(message) => Some(message.clone()),
            _ => None,
        };
        div().id("file-tab").size_full().map(|this| match failure {
            // A file that cannot be shown as text says why, in the
            // editor's place.
            Some(message) => this
                .flex()
                .items_center()
                .justify_center()
                .text_color(cx.ij_tokens().text().info_foreground())
                .child(message),
            None => this.child(self.editor.clone()),
        })
    }
}
