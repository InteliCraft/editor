//! The built-in contributors: actions, files, recent files, classes,
//! symbols and text.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use actions::{ActionId, ActionRegistry, ActiveKeymap, RunAction, display_shortcut};
use gpui_kit::{App, KeyContext, SharedString, Window};
use ij_assets::{IconKey, icons};
use lang_api::lsp_types::{Location, SymbolKind};
use lang_api::{SymbolIndex, SymbolQuery, uri_to_path};

use crate::contributor::{SearchContributor, SearchFuture};
use crate::item::{SearchItem, SearchQuery, SearchTab, SearchTarget};
use crate::matcher::{match_name, match_path, matching_degree};

/// Group order in the All tab, as IntelliJ lists them.
mod order {
    pub const RECENT_FILES: i32 = 0;
    pub const CLASSES: i32 = 10;
    pub const FILES: i32 = 20;
    pub const SYMBOLS: i32 = 30;
    pub const ACTIONS: i32 = 40;
    pub const TEXT: i32 = 50;
}

/// Sorts by score, then shorter and alphabetical names, and keeps `limit`.
fn rank(mut items: Vec<SearchItem>, limit: usize) -> Vec<SearchItem> {
    items.sort_by(|a, b| {
        b.score()
            .cmp(&a.score())
            .then_with(|| a.name().len().cmp(&b.name().len()))
            .then_with(|| a.name().cmp(b.name()))
    });
    items.truncate(limit);
    items
}

/// Orders actions as `GotoActionModel.MatchedValue.compareWeights` does:
/// the matching degree, then enabled before disabled, then the text
/// alphabetically (ignoring a trailing ellipsis and case), then the shorter
/// text; keeps `limit`.
fn rank_actions(mut items: Vec<SearchItem>, limit: usize) -> Vec<SearchItem> {
    fn key(item: &SearchItem) -> String {
        item.name()
            .trim_end_matches("...")
            .trim_end_matches('…')
            .to_lowercase()
    }
    items.sort_by(|a, b| {
        b.weight()
            .cmp(&a.weight())
            .then_with(|| b.score().cmp(&a.score()))
            .then_with(|| key(a).cmp(&key(b)))
            .then_with(|| a.name().len().cmp(&b.name().len()))
    });
    items.truncate(limit);
    items
}

// MARK: Actions

/// What Find Action knows about one action, captured on the UI thread.
struct ActionRow {
    id: ActionId,
    /// The spec's text, which the pattern is matched against (IntelliJ's
    /// template presentation).
    text: SharedString,
    /// The text shown now (the updated presentation).
    shown: SharedString,
    description: Option<SharedString>,
    icon: Option<IconKey>,
    shortcut: Option<SharedString>,
    /// The main menu groups, joined as IntelliJ's `GroupMapping` shows them.
    group: Option<SharedString>,
    /// The state of a toggle action.
    toggle: Option<bool>,
    enabled: bool,
}

/// Find Action: fuzzy matching over the [`ActionRegistry`] specs, with each
/// action's first shortcut from the [`ActiveKeymap`]. Enter runs the action.
///
/// Actions are enabled when they have a handler or the view that had focus
/// when the popup opened handles them ([`SearchQuery::contexts`]); the
/// others are disabled and only listed when "Include disabled actions" is
/// checked. A chosen action runs in that view.
#[derive(Default)]
pub struct ActionsContributor;

impl ActionsContributor {
    /// The contributor.
    pub fn new() -> Self {
        Self
    }

    fn snapshot(contexts: &[KeyContext], cx: &App) -> Vec<ActionRow> {
        let Some(registry) = cx.try_global::<ActionRegistry>() else {
            return Vec::new();
        };
        let keymap = ActiveKeymap::get(cx);
        registry
            .specs()
            .map(|spec| {
                let id = spec.id().as_str();
                ActionRow {
                    id: spec.id().clone(),
                    text: spec.text().clone(),
                    shown: registry
                        .text_state(id)
                        .map_or_else(|| spec.text().clone(), |text| text(cx)),
                    description: spec.description().cloned(),
                    icon: spec.icon().and_then(|name| IconKey::from_name(name)),
                    shortcut: keymap
                        .and_then(|keymap| keymap.shortcuts(id).first())
                        .map(|shortcut| display_shortcut(shortcut).into()),
                    group: registry
                        .group_path(id)
                        .filter(|path| !path.is_empty())
                        .map(|path| path.join(" | ").into()),
                    toggle: registry.toggle_state(id).map(|state| state(cx)),
                    enabled: registry.is_enabled(id, contexts),
                }
            })
            .collect()
    }
}

impl SearchContributor for ActionsContributor {
    fn id(&self) -> SharedString {
        "actions".into()
    }

    fn title(&self) -> SharedString {
        "Actions".into()
    }

    fn tab(&self) -> SearchTab {
        SearchTab::Actions
    }

    fn order(&self) -> i32 {
        order::ACTIONS
    }

    fn search(&self, query: &SearchQuery, cx: &App) -> SearchFuture {
        let rows = Self::snapshot(query.contexts(), cx);
        let query = query.clone();
        Box::pin(async move {
            let pattern = query.text();
            if pattern.is_empty() {
                return Vec::new();
            }
            let mut items = Vec::new();
            for row in rows {
                if query.is_cancelled() {
                    return Vec::new();
                }
                if !row.enabled && !query.is_everywhere() {
                    continue;
                }
                // `calcElementWeight`: the matching degree of the spec's
                // text. A description match weighs 0, under every name
                // match.
                let (weight, matches) = match match_name(pattern, &row.text) {
                    Some(found) => {
                        let degree = matching_degree(pattern, &row.text, found.positions());
                        // The highlight marks the text shown.
                        let shown = match_name(pattern, &row.shown)
                            .map(|found| found.into_parts().1)
                            .unwrap_or_default();
                        (degree.max(0), shown)
                    }
                    None => match row
                        .description
                        .as_deref()
                        .and_then(|description| match_name(pattern, description))
                    {
                        Some(_) => (0, Vec::new()),
                        None => continue,
                    },
                };
                let mut item = SearchItem::new(
                    row.id.as_shared().clone(),
                    row.shown.clone(),
                    SearchTarget::Action(row.id.clone()),
                )
                .with_icon(row.icon)
                .with_name_matches(matches)
                .with_score(if row.enabled { 0 } else { -1 })
                .with_weight(weight);
                if let Some(shortcut) = row.shortcut {
                    item = item.with_trailing(shortcut);
                }
                if let Some(group) = row.group {
                    item = item.with_location(group);
                }
                if let Some(on) = row.toggle {
                    item = item.with_switch(on);
                }
                items.push(item);
            }
            rank_actions(items, query.limit())
        })
    }

    fn activate(&self, item: &SearchItem, window: &mut Window, cx: &mut App) {
        if let SearchTarget::Action(id) = item.target() {
            // The popup gave focus back to the view it opened over: an
            // action that view handles goes to its listener, as from the
            // main menu.
            let in_view = cx.try_global::<ActionRegistry>().is_some_and(|registry| {
                registry.is_handled_in_view(id.as_str(), &window.context_stack())
            });
            if in_view {
                window.dispatch_action(Box::new(RunAction::new(id.clone())), cx);
            } else {
                actions::run_action(id.as_str(), window, cx);
            }
        }
    }
}

// MARK: Files

/// A file that Go to File and Recent Files can show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileEntry {
    path: PathBuf,
    name: SharedString,
    directory: SharedString,
    icon: Option<IconKey>,
    in_project: bool,
}

impl FileEntry {
    /// A project file at `path`, shown with `directory` (project-relative,
    /// for example `crates/workspace/src`) after its name.
    pub fn new(path: impl Into<PathBuf>, directory: impl Into<SharedString>) -> Self {
        let path = path.into();
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        Self {
            path,
            name: name.into(),
            directory: directory.into(),
            icon: None,
            in_project: true,
        }
    }

    /// The file type icon.
    pub fn with_icon(mut self, icon: IconKey) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Marks a library or SDK file, shown only with "Include non-project
    /// items".
    pub fn outside_project(mut self) -> Self {
        self.in_project = false;
        self
    }

    /// The absolute path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The file name.
    pub fn name(&self) -> &SharedString {
        &self.name
    }

    /// The directory shown after the name.
    pub fn directory(&self) -> &SharedString {
        &self.directory
    }

    /// The file type icon, if any.
    pub fn icon(&self) -> Option<IconKey> {
        self.icon
    }

    /// Whether the file belongs to the project.
    pub fn is_in_project(&self) -> bool {
        self.in_project
    }

    /// The project folder's name: the path above [`Self::directory`].
    pub fn project_name(&self) -> Option<SharedString> {
        let depth = Path::new(self.directory.as_ref()).components().count();
        self.path
            .ancestors()
            .nth(depth + 1)
            .and_then(Path::file_name)
            .map(|name| name.to_string_lossy().into_owned().into())
    }

    /// The path relative to the project: the directory, then the name.
    fn relative_path(&self) -> String {
        if self.directory.is_empty() {
            self.name.to_string()
        } else {
            format!("{}/{}", self.directory, self.name)
        }
    }

    fn item(&self) -> SearchItem {
        let item = SearchItem::new(
            self.path.to_string_lossy().into_owned(),
            self.name.clone(),
            SearchTarget::File(self.path.clone()),
        )
        .with_icon(Some(self.icon.unwrap_or(icons::file_types::TEXT)))
        .with_location(self.directory.clone());
        // IntelliJ names the module the file is in at the right edge.
        match self.project_name().filter(|_| self.in_project) {
            Some(project) => item
                .with_trailing(project)
                .with_trailing_icon(icons::nodes::MODULE),
            None => item,
        }
    }
}

/// The project's files, as the application knows them: the seam between
/// Search Everywhere and the project model.
pub trait FileProvider: 'static {
    /// Every file to search, cheap to clone: the snapshot moves to a
    /// background thread.
    fn files(&self, cx: &App) -> Arc<[FileEntry]>;

    /// Recently opened files, most recent first.
    fn recent_files(&self, cx: &App) -> Vec<FileEntry>;

    /// The files open in editors, the selected one first. The text search
    /// reads them before the other files, as IntelliJ's
    /// `FindInProjectTask` does. None by default.
    fn open_files(&self, cx: &App) -> Vec<PathBuf> {
        let _ = cx;
        Vec::new()
    }

    /// Opens `path` in an editor.
    fn open(&self, path: &Path, window: &mut Window, cx: &mut App);

    /// Opens `path` at the 0-based `line`. By default it opens the file.
    fn open_at_line(&self, path: &Path, line: u32, window: &mut Window, cx: &mut App) {
        let _ = line;
        self.open(path, window, cx);
    }

    /// The recent files with unsaved changes, for Recent Files' "Show
    /// edited only". None by default.
    fn edited_files(&self, cx: &App) -> Vec<FileEntry> {
        let _ = cx;
        Vec::new()
    }

    /// The tool windows Recent Files lists beside the files. None by
    /// default.
    fn tool_windows(&self, cx: &App) -> Vec<ToolWindowEntry> {
        let _ = cx;
        Vec::new()
    }
}

/// A tool window Recent Files can activate: its title, icon and the
/// action that activates it (`ActivateProjectToolWindow`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolWindowEntry {
    title: SharedString,
    icon: IconKey,
    action: actions::ActionId,
}

impl ToolWindowEntry {
    /// The tool window `title`, activated by the action `action`.
    pub fn new(
        title: impl Into<SharedString>,
        icon: IconKey,
        action: impl Into<actions::ActionId>,
    ) -> Self {
        Self {
            title: title.into(),
            icon,
            action: action.into(),
        }
    }

    /// The title.
    pub fn title(&self) -> &SharedString {
        &self.title
    }

    /// The stripe icon.
    pub fn icon(&self) -> IconKey {
        self.icon
    }

    /// The action that activates it.
    pub fn action(&self) -> &actions::ActionId {
        &self.action
    }
}

/// Go to File: IntelliJ-style matching of file names, and of directories
/// when the pattern has a `/`.
pub struct FilesContributor {
    provider: Rc<dyn FileProvider>,
}

impl FilesContributor {
    /// Files from `provider`.
    pub fn new(provider: Rc<dyn FileProvider>) -> Self {
        Self { provider }
    }
}

impl SearchContributor for FilesContributor {
    fn id(&self) -> SharedString {
        "files".into()
    }

    fn title(&self) -> SharedString {
        "Files".into()
    }

    fn tab(&self) -> SearchTab {
        SearchTab::Files
    }

    fn order(&self) -> i32 {
        order::FILES
    }

    fn search(&self, query: &SearchQuery, cx: &App) -> SearchFuture {
        let files = self.provider.files(cx);
        let query = query.clone();
        Box::pin(async move {
            let pattern = query.text();
            if pattern.is_empty() {
                return Vec::new();
            }
            let mut items = Vec::new();
            for file in files.iter() {
                if query.is_cancelled() {
                    return Vec::new();
                }
                if !file.in_project && !query.is_everywhere() {
                    continue;
                }
                if let Some(found) = match_path(pattern, &file.directory, &file.name) {
                    let file_pattern = pattern.rsplit('/').next().unwrap_or(pattern);
                    let weight = matching_degree(file_pattern, &file.name, found.positions());
                    let (score, matches) = found.into_parts();
                    items.push(
                        file.item()
                            .with_name_matches(matches)
                            .with_score(score)
                            .with_weight(weight),
                    );
                }
            }
            rank(items, query.limit())
        })
    }

    fn activate(&self, item: &SearchItem, window: &mut Window, cx: &mut App) {
        if let SearchTarget::File(path) = item.target() {
            self.provider.open(path, window, cx);
        }
    }
}

/// Recent Files: shown in the All and Files tabs while the pattern is
/// empty, as IntelliJ's `RecentFilesSEContributor` does.
pub struct RecentFilesContributor {
    provider: Rc<dyn FileProvider>,
}

impl RecentFilesContributor {
    /// Recent files from `provider`.
    pub fn new(provider: Rc<dyn FileProvider>) -> Self {
        Self { provider }
    }
}

impl SearchContributor for RecentFilesContributor {
    fn id(&self) -> SharedString {
        "recent-files".into()
    }

    fn title(&self) -> SharedString {
        "Recent Files".into()
    }

    fn tab(&self) -> SearchTab {
        SearchTab::Files
    }

    fn order(&self) -> i32 {
        order::RECENT_FILES
    }

    fn search(&self, query: &SearchQuery, cx: &App) -> SearchFuture {
        let recent = if query.text().is_empty() {
            self.provider.recent_files(cx)
        } else {
            Vec::new()
        };
        let limit = query.limit();
        Box::pin(async move {
            recent
                .iter()
                .take(limit)
                .map(FileEntry::item)
                .collect::<Vec<_>>()
        })
    }

    fn activate(&self, item: &SearchItem, window: &mut Window, cx: &mut App) {
        if let SearchTarget::File(path) = item.target() {
            self.provider.open(path, window, cx);
        }
    }
}

// MARK: Symbols

/// Opens a symbol's location in an editor.
pub type SymbolNavigator = Rc<dyn Fn(&Location, &mut Window, &mut App)>;

/// Which symbols a [`SymbolsContributor`] finds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SymbolScope {
    Classes,
    All,
}

/// Go to Class and Go to Symbol over a [`SymbolIndex`].
pub struct SymbolsContributor {
    scope: SymbolScope,
    index: Arc<dyn SymbolIndex>,
    navigate: SymbolNavigator,
}

impl SymbolsContributor {
    /// Classes, structs, interfaces and enums (the Classes tab).
    pub fn classes(index: Arc<dyn SymbolIndex>, navigate: SymbolNavigator) -> Self {
        Self {
            scope: SymbolScope::Classes,
            index,
            navigate,
        }
    }

    /// Every symbol (the Symbols tab).
    pub fn symbols(index: Arc<dyn SymbolIndex>, navigate: SymbolNavigator) -> Self {
        Self {
            scope: SymbolScope::All,
            index,
            navigate,
        }
    }
}

/// The node icon of a symbol kind.
pub fn symbol_icon(kind: SymbolKind) -> IconKey {
    match kind {
        SymbolKind::CLASS | SymbolKind::STRUCT => icons::nodes::CLASS,
        SymbolKind::INTERFACE => icons::nodes::INTERFACE,
        SymbolKind::ENUM => icons::nodes::ENUM,
        SymbolKind::METHOD | SymbolKind::CONSTRUCTOR => icons::nodes::METHOD,
        SymbolKind::FUNCTION | SymbolKind::OPERATOR => icons::nodes::FUNCTION,
        SymbolKind::FIELD | SymbolKind::ENUM_MEMBER | SymbolKind::PROPERTY => icons::nodes::FIELD,
        SymbolKind::CONSTANT => icons::nodes::CONSTANT,
        SymbolKind::VARIABLE => icons::nodes::VARIABLE,
        SymbolKind::MODULE | SymbolKind::NAMESPACE | SymbolKind::PACKAGE => icons::nodes::PACKAGE,
        SymbolKind::TYPE_PARAMETER => icons::nodes::TYPE,
        _ => icons::nodes::UNKNOWN,
    }
}

impl SearchContributor for SymbolsContributor {
    fn id(&self) -> SharedString {
        match self.scope {
            SymbolScope::Classes => "classes".into(),
            SymbolScope::All => "symbols".into(),
        }
    }

    fn title(&self) -> SharedString {
        match self.scope {
            SymbolScope::Classes => "Classes".into(),
            SymbolScope::All => "Symbols".into(),
        }
    }

    fn tab(&self) -> SearchTab {
        match self.scope {
            SymbolScope::Classes => SearchTab::Classes,
            SymbolScope::All => SearchTab::Symbols,
        }
    }

    fn order(&self) -> i32 {
        match self.scope {
            SymbolScope::Classes => order::CLASSES,
            SymbolScope::All => order::SYMBOLS,
        }
    }

    fn search(&self, query: &SearchQuery, _: &App) -> SearchFuture {
        let index = self.index.clone();
        let scope = self.scope;
        let query = query.clone();
        Box::pin(async move {
            let pattern = query.text();
            if pattern.is_empty() || query.is_cancelled() {
                return Vec::new();
            }
            let request = match scope {
                SymbolScope::Classes => SymbolQuery::classes(pattern),
                SymbolScope::All => SymbolQuery::new(pattern),
            }
            .limit(query.limit() * 2);
            let mut items = Vec::new();
            for found in index.search_symbols(&request) {
                let symbol = found.item();
                // Re-rank with the camel-hump matcher, which is stricter than
                // the index's subsequence match.
                let Some(matched) = match_name(pattern, symbol.name()) else {
                    continue;
                };
                let location = symbol.location();
                let file = uri_to_path(&location.uri)
                    .and_then(|path| path.file_name().map(|n| n.to_string_lossy().into_owned()));
                let id = format!(
                    "{}:{}:{}",
                    location.uri.as_str(),
                    location.range.start.line,
                    symbol.name()
                );
                let weight = matching_degree(pattern, symbol.name(), matched.positions());
                let (score, matches) = matched.into_parts();
                let mut item = SearchItem::new(
                    id,
                    symbol.name().clone(),
                    SearchTarget::Symbol(location.clone()),
                )
                .with_icon(Some(symbol_icon(symbol.kind())))
                .with_name_matches(matches)
                .with_score(score)
                .with_weight(weight);
                if let Some(container) = symbol.container() {
                    item = item.with_location(container.clone());
                }
                if let Some(file) = file {
                    item = item.with_trailing(file);
                }
                items.push(item);
            }
            rank(items, query.limit())
        })
    }

    fn activate(&self, item: &SearchItem, window: &mut Window, cx: &mut App) {
        if let SearchTarget::Symbol(location) = item.target() {
            (self.navigate)(location, window, cx);
        }
    }
}

// MARK: Text

/// The longest file the text search reads, as IntelliJ skips large files in
/// Find in Files by default.
const TEXT_SEARCH_MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;

/// Text: the lines of the project's files that contain the pattern,
/// ignoring case (`TextSearchContributor`): the open files' first, then
/// the others (see [`FileProvider::open_files`]). Each row shows the line
/// and its file and line number; Enter opens the file at the line.
pub struct TextContributor {
    provider: Rc<dyn FileProvider>,
}

impl TextContributor {
    /// Text in the files of `provider`.
    pub fn new(provider: Rc<dyn FileProvider>) -> Self {
        Self { provider }
    }
}

/// The lines of `file` that contain `pattern` (lowercase), as text items.
fn text_lines(
    file: &FileEntry,
    pattern: &str,
    names: &std::collections::HashMap<&str, usize>,
) -> Vec<SearchItem> {
    let too_big = std::fs::metadata(&file.path)
        .map(|meta| meta.len() > TEXT_SEARCH_MAX_FILE_BYTES)
        .unwrap_or(true);
    if too_big {
        return Vec::new();
    }
    let Ok(text) = std::fs::read_to_string(&file.path) else {
        return Vec::new();
    };
    let shown = if names.get(file.name.as_ref()).copied().unwrap_or(0) > 1 {
        file.relative_path()
    } else {
        file.name.to_string()
    };
    text.lines()
        .enumerate()
        .filter(|(_, content)| content.to_lowercase().contains(pattern))
        .map(|(line, content)| {
            let line = line as u32;
            let content = content.replace('\t', "    ");
            SearchItem::new(
                format!("{}:{line}", file.path.display()),
                content.trim_end().to_owned(),
                SearchTarget::Line(file.path.clone(), line),
            )
            .with_icon(Some(icons::nodes::TEXT_AREA))
            .with_trailing(format!("{shown} {}", line + 1))
        })
        .collect()
}

impl SearchContributor for TextContributor {
    fn id(&self) -> SharedString {
        "text".into()
    }

    fn title(&self) -> SharedString {
        "Text".into()
    }

    fn tab(&self) -> SearchTab {
        SearchTab::Text
    }

    fn order(&self) -> i32 {
        order::TEXT
    }

    fn search(&self, query: &SearchQuery, cx: &App) -> SearchFuture {
        let files = self.provider.files(cx);
        let open = self.provider.open_files(cx);
        let query = query.clone();
        Box::pin(async move {
            let pattern = query.text().to_lowercase();
            if pattern.is_empty() {
                return Vec::new();
            }
            // A file name shows alone unless another file has the same name.
            let mut names: std::collections::HashMap<&str, usize> = Default::default();
            for file in files.iter() {
                *names.entry(file.name.as_ref()).or_default() += 1;
            }
            let searched: Vec<&FileEntry> = files
                .iter()
                .filter(|file| file.in_project || query.is_everywhere())
                .collect();
            // `FindInProjectTask` scans the open files first, each on its own
            // worker, so their lines arrive interleaved: one line of each in
            // turn here. The other files follow in project order.
            let (mut first, rest): (Vec<&FileEntry>, Vec<&FileEntry>) = searched
                .into_iter()
                .partition(|file| open.contains(&file.path));
            first.sort_by_key(|file| open.iter().position(|path| *path == file.path));
            let mut items = Vec::new();
            let mut lines: Vec<std::vec::IntoIter<SearchItem>> = Vec::new();
            for file in first {
                if query.is_cancelled() {
                    return Vec::new();
                }
                lines.push(text_lines(file, &pattern, &names).into_iter());
            }
            'open: loop {
                let mut any = false;
                for file in &mut lines {
                    if let Some(item) = file.next() {
                        any = true;
                        items.push(item);
                        if items.len() >= query.limit() {
                            break 'open;
                        }
                    }
                }
                if !any {
                    break;
                }
            }
            for file in rest {
                if items.len() >= query.limit() {
                    break;
                }
                if query.is_cancelled() {
                    return Vec::new();
                }
                let room = query.limit() - items.len();
                items.extend(text_lines(file, &pattern, &names).into_iter().take(room));
            }
            items
        })
    }

    fn activate(&self, item: &SearchItem, window: &mut Window, cx: &mut App) {
        if let SearchTarget::Line(path, line) = item.target() {
            self.provider.open_at_line(path, *line, window, cx);
        }
    }
}
