//! The data in each plugin's `Store` and the host side of every imported
//! interface. All of it runs on the plugin's own thread.

use std::{
    collections::{BTreeSet, HashSet},
    path::{Component as PathComponent, Path, PathBuf},
    sync::Arc,
};

use gpui_kit::SharedString;
use wasmtime::{
    StoreLimits, StoreLimitsBuilder,
    component::{HasSelf, Linker, ResourceTable},
};
use wasmtime_wasi::{FsPerms, WasiCtx, WasiCtxBuilder, WasiCtxView, WasiView};

use super::{
    DeliveredEvent, Effect, HostLink, InstanceSpec, Request,
    fs::{EntryKind, FsScope},
    process,
    stdio::LogStream,
};
use crate::{
    manifest::{API_VERSION, EditorAccess, FsAccess, FsRootKind},
    model::{self, EditorEventKind, HostError, PluginMenu},
    schema::SettingsSchema,
    settings::SettingsStore,
    ui,
};

/// The current API, `intelicraft:plugin@0.2.0` (`/wit`).
pub(crate) mod wit {
    wasmtime::component::bindgen!({
        path: "../../wit",
        world: "plugin-world",
    });
}

/// API 0.2, frozen in `wit/0.2`, so components built against it keep
/// running. 0.3 only added types, so 0.2's `types` interface maps onto
/// 0.3's Rust types and each 0.2 import delegates to its 0.3 namesake.
pub(crate) mod wit02 {
    wasmtime::component::bindgen!({
        path: "wit/0.2",
        world: "plugin-world",
        with: {
            "intelicraft:plugin/types": super::wit::intelicraft::plugin::types,
        },
    });
}

/// API 0.1, frozen in `wit/0.1`, so components built against it keep
/// running. 0.2 only added types, so 0.1's `types` interface maps onto
/// 0.2's Rust types and each 0.1 import delegates to its 0.2 namesake.
pub(crate) mod wit01 {
    wasmtime::component::bindgen!({
        path: "wit/0.1",
        world: "plugin-world",
        with: {
            "intelicraft:plugin/types": super::wit::intelicraft::plugin::types,
        },
    });
}

use wit::intelicraft::plugin::{self as api, types as t};

/// Longest id a plugin may give an action, tool window, widget or server.
const MAX_ID_LEN: usize = 128;

pub(crate) fn add_to_linker(linker: &mut Linker<PluginState>) -> wasmtime::Result<()> {
    wit::PluginWorld::add_to_linker::<_, HasSelf<_>>(linker, |state| state)?;
    wit02::PluginWorld::add_to_linker::<_, HasSelf<_>>(linker, |state| state)?;
    wit01::PluginWorld::add_to_linker::<_, HasSelf<_>>(linker, |state| state)
}

pub(crate) struct PluginState {
    wasi: WasiCtx,
    table: ResourceTable,
    limits: StoreLimits,
    link: HostLink,
    plugin_id: SharedString,
    package_dir: PathBuf,
    fs: FsScope,
    editor: EditorAccess,
    process: bool,
    process_cwd: Option<PathBuf>,
    process_timeout: std::time::Duration,
    settings: Arc<SettingsStore>,
    schema: Arc<SettingsSchema>,
    subscriptions: BTreeSet<EditorEventKind>,
    menu_entries: HashSet<(String, PluginMenu)>,
    actions: HashSet<String>,
    tool_windows: HashSet<String>,
    status_widgets: HashSet<String>,
    lsp_servers: HashSet<String>,
}

impl PluginState {
    pub fn new(spec: InstanceSpec, link: HostLink) -> anyhow::Result<Self> {
        // Nothing is inherited from the IDE process: no environment, no
        // arguments, no stdin, no sockets. Only the granted roots are mounted.
        let mut wasi = WasiCtxBuilder::new();
        wasi.stdout(LogStream::new(link.clone(), model::LogLevel::Info))
            .stderr(LogStream::new(link.clone(), model::LogLevel::Warn))
            .allow_tcp(false)
            .allow_udp(false)
            .allow_ip_name_lookup(false);
        for root in &spec.roots {
            let perms = match root.access {
                FsAccess::Read => FsPerms::ReadOnly,
                FsAccess::ReadWrite => FsPerms::ReadWrite,
            };
            wasi.preopened_dir(&root.host_path, root.guest_path, perms)
                .map_err(|error| anyhow::anyhow!("cannot mount {:?}: {error}", root.host_path))?;
        }

        let limits = StoreLimitsBuilder::new()
            .memory_size(spec.limits.max_memory_bytes)
            .table_elements(spec.limits.max_table_elements)
            .instances(64)
            .memories(16)
            .tables(64)
            .build();

        Ok(Self {
            wasi: wasi.build(),
            table: ResourceTable::new(),
            limits,
            link,
            plugin_id: spec.plugin_id,
            package_dir: spec.package_dir,
            fs: FsScope::new(spec.roots),
            editor: spec.editor,
            process: spec.process,
            process_cwd: spec.process_cwd,
            process_timeout: spec.limits.process_timeout,
            settings: spec.settings,
            schema: spec.schema,
            subscriptions: BTreeSet::new(),
            menu_entries: HashSet::new(),
            actions: HashSet::new(),
            tool_windows: HashSet::new(),
            status_widgets: HashSet::new(),
            lsp_servers: HashSet::new(),
        })
    }

    pub fn limits(&mut self) -> &mut StoreLimits {
        &mut self.limits
    }

    fn require_editor(&self, needed: EditorAccess) -> Result<(), HostError> {
        if self.editor >= needed {
            return Ok(());
        }
        let level = if needed == EditorAccess::Write {
            "write"
        } else {
            "read"
        };
        Err(HostError::CapabilityDenied(format!(
            "the plugin was not granted `editor = \"{level}\"`"
        )))
    }

    /// Resolves a path relative to the plugin package to an existing file
    /// inside it.
    fn package_file(&self, relative: &str) -> Result<PathBuf, HostError> {
        let path = Path::new(relative);
        let stays_inside = !relative.is_empty()
            && path
                .components()
                .all(|c| matches!(c, PathComponent::Normal(_) | PathComponent::CurDir));
        if !stays_inside {
            return Err(HostError::InvalidArgument(format!(
                "`{relative}` is not a relative path inside the plugin package"
            )));
        }
        let full = self.package_dir.join(path);
        // Follow symlinks before deciding the file is the package's own.
        match full.canonicalize() {
            Ok(real) if real.is_file() && real.starts_with(&self.package_dir) => Ok(real),
            Ok(_) => Err(HostError::InvalidArgument(format!(
                "`{relative}` is not a file inside the plugin package"
            ))),
            Err(_) => Err(HostError::NotFound(relative.to_owned())),
        }
    }
}

impl WasiView for PluginState {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.wasi,
            table: &mut self.table,
        }
    }
}

/// Checks a plugin-chosen id and claims it in `taken`.
fn claim_id(taken: &mut HashSet<String>, what: &str, id: &str) -> Result<(), HostError> {
    if id.is_empty() || id.len() > MAX_ID_LEN {
        return Err(HostError::InvalidArgument(format!(
            "a {what} id must have 1 to {MAX_ID_LEN} bytes"
        )));
    }
    if !taken.insert(id.to_owned()) {
        return Err(HostError::InvalidArgument(format!(
            "the {what} `{id}` is already registered"
        )));
    }
    Ok(())
}

fn release_id(taken: &mut HashSet<String>, what: &str, id: &str) -> Result<(), HostError> {
    if taken.remove(id) {
        Ok(())
    } else {
        Err(HostError::NotFound(format!(
            "the {what} `{id}` is not registered"
        )))
    }
}

fn shared(text: String) -> SharedString {
    SharedString::from(text)
}

fn shared_opt(text: Option<String>) -> Option<SharedString> {
    text.map(SharedString::from)
}

fn shared_list(texts: Vec<String>) -> Vec<SharedString> {
    texts.into_iter().map(SharedString::from).collect()
}

fn to_wit<T>(result: Result<T, HostError>) -> Result<T, t::HostError> {
    result.map_err(|error| match error {
        HostError::CapabilityDenied(message) => t::HostError::CapabilityDenied(message),
        HostError::NotFound(message) => t::HostError::NotFound(message),
        HostError::InvalidArgument(message) => t::HostError::InvalidArgument(message),
        HostError::Failed(message) => t::HostError::Failed(message),
    })
}

fn position(position: t::Position) -> model::TextPosition {
    model::TextPosition::new(position.line, position.column)
}

fn range(range: t::Range) -> model::TextRange {
    model::TextRange::new(position(range.start), position(range.end))
}

fn range_to_wit(range: model::TextRange) -> t::Range {
    let position = |p: model::TextPosition| t::Position {
        line: p.line(),
        column: p.column(),
    };
    t::Range {
        start: position(range.start()),
        end: position(range.end()),
    }
}

pub(crate) fn editor_event_to_wit(event: DeliveredEvent) -> t::EditorEvent {
    let snapshot = |document, text| t::DocumentSnapshot { document, text };
    match event {
        DeliveredEvent::DocumentOpened { document, text } => {
            t::EditorEvent::DocumentOpened(snapshot(document, text))
        }
        DeliveredEvent::DocumentChanged { document, text } => {
            t::EditorEvent::DocumentChanged(snapshot(document, text))
        }
        DeliveredEvent::DocumentSaved { document, text } => {
            t::EditorEvent::DocumentSaved(snapshot(document, text))
        }
        DeliveredEvent::ActiveEditorChanged(document) => {
            t::EditorEvent::ActiveEditorChanged(document)
        }
    }
}

fn event_kind(kind: t::EditorEventKind) -> EditorEventKind {
    match kind {
        t::EditorEventKind::DocumentOpened => EditorEventKind::DocumentOpened,
        t::EditorEventKind::DocumentChanged => EditorEventKind::DocumentChanged,
        t::EditorEventKind::DocumentSaved => EditorEventKind::DocumentSaved,
        t::EditorEventKind::ActiveEditorChanged => EditorEventKind::ActiveEditorChanged,
    }
}

fn plugin_menu(menu: t::Menu) -> PluginMenu {
    match menu {
        t::Menu::ToolsMenu => PluginMenu::Tools,
        t::Menu::EditorPopupMenu => PluginMenu::EditorPopup,
        t::Menu::ProjectViewPopupMenu => PluginMenu::ProjectViewPopup,
    }
}

pub(crate) fn ui_event_to_wit(event: ui::UiEvent) -> t::UiEvent {
    match event {
        ui::UiEvent::Clicked => t::UiEvent::Clicked,
        ui::UiEvent::InputChanged(value) => t::UiEvent::InputChanged(value),
        ui::UiEvent::InputSubmitted(value) => t::UiEvent::InputSubmitted(value),
        ui::UiEvent::Selected(item) => t::UiEvent::Selected(item),
        ui::UiEvent::Activated(item) => t::UiEvent::Activated(item),
        ui::UiEvent::Expanded(item) => t::UiEvent::Expanded(item),
        ui::UiEvent::Collapsed(item) => t::UiEvent::Collapsed(item),
    }
}

fn ui_kind(kind: t::UiKind) -> ui::UiKind {
    match kind {
        t::UiKind::Column(layout) => ui::UiKind::Column {
            gap: layout.gap,
            padding: layout.padding,
        },
        t::UiKind::Row(layout) => ui::UiKind::Row {
            gap: layout.gap,
            padding: layout.padding,
        },
        t::UiKind::Text(text) => ui::UiKind::Text {
            text: shared(text.text),
            muted: text.muted,
            monospace: text.monospace,
        },
        t::UiKind::Label(text) => ui::UiKind::Label { text: shared(text) },
        t::UiKind::Button(button) => ui::UiKind::Button {
            label: shared(button.label),
            icon: shared_opt(button.icon),
            primary: button.primary,
            enabled: button.enabled,
        },
        t::UiKind::List(list) => ui::UiKind::List {
            items: list
                .items
                .into_iter()
                .map(|item| {
                    ui::UiListItem::new(item.id, item.text)
                        .with_icon(shared_opt(item.icon))
                        .with_secondary_text(shared_opt(item.secondary_text))
                })
                .collect(),
            selected: shared_opt(list.selected),
        },
        t::UiKind::Tree(tree) => ui::UiKind::Tree {
            items: tree
                .items
                .into_iter()
                .map(|item| {
                    ui::UiTreeItem::new(item.id, shared_opt(item.parent), item.text)
                        .with_icon(shared_opt(item.icon))
                        .with_expanded(item.expanded)
                })
                .collect(),
            selected: shared_opt(tree.selected),
        },
        t::UiKind::Input(input) => ui::UiKind::Input {
            value: shared(input.value),
            placeholder: shared_opt(input.placeholder),
            enabled: input.enabled,
        },
        t::UiKind::Separator => ui::UiKind::Separator,
        t::UiKind::Icon(icon) => ui::UiKind::Icon { icon: shared(icon) },
    }
}

/// The record passed to `activate`.
pub(crate) fn plugin_context(spec: &InstanceSpec) -> t::PluginContext {
    let fs_roots = spec
        .roots
        .iter()
        .map(|root| t::FsRoot {
            kind: match root.kind {
                FsRootKind::Project => t::FsRootKind::Project,
                FsRootKind::Plugin => t::FsRootKind::Plugin,
                FsRootKind::Data => t::FsRootKind::Data,
            },
            access: match root.access {
                FsAccess::Read => t::FsAccess::Read,
                FsAccess::ReadWrite => t::FsAccess::ReadWrite,
            },
            host_path: root.host_path.to_string_lossy().into_owned(),
            guest_path: root.guest_path.to_owned(),
        })
        .collect();
    t::PluginContext {
        plugin_id: spec.plugin_id.to_string(),
        plugin_version: spec.version.clone(),
        api_version: API_VERSION.to_string(),
        capabilities: t::Capabilities {
            fs_roots,
            editor: match spec.editor {
                EditorAccess::None => t::EditorAccess::None,
                EditorAccess::Read => t::EditorAccess::Read,
                EditorAccess::Write => t::EditorAccess::Write,
            },
            process: spec.process,
            network: false,
        },
    }
}

impl t::Host for PluginState {}

impl api::host_log::Host for PluginState {
    fn log(&mut self, level: t::LogLevel, message: String) {
        let level = match level {
            t::LogLevel::Trace => model::LogLevel::Trace,
            t::LogLevel::Debug => model::LogLevel::Debug,
            t::LogLevel::Info => model::LogLevel::Info,
            t::LogLevel::Warn => model::LogLevel::Warn,
            t::LogLevel::Error => model::LogLevel::Error,
        };
        self.link.effect(Effect::Log(level, message));
    }
}

impl api::actions::Host for PluginState {
    fn register(&mut self, spec: t::ActionSpec) -> Result<(), t::HostError> {
        to_wit((|| {
            if self.actions.contains(&spec.id) {
                return Err(HostError::InvalidArgument(format!(
                    "the action `{}` is already registered",
                    spec.id
                )));
            }
            if spec.id.is_empty() || spec.id.len() > MAX_ID_LEN || spec.text.trim().is_empty() {
                return Err(HostError::InvalidArgument(format!(
                    "an action needs text and an id of 1 to {MAX_ID_LEN} bytes"
                )));
            }
            let id = spec.id.clone();
            let mut action = actions::ActionSpec::new(spec.id, spec.text);
            if let Some(description) = spec.description {
                action = action.with_description(description);
            }
            if let Some(icon) = spec.icon {
                action = action.with_icon(icon);
            }
            for context in spec.contexts {
                action = action.enabled_in(context);
            }
            // The UI thread owns the registry and decides whether the id is
            // free there.
            self.link.request(|reply| Request::RegisterAction {
                spec: action,
                reply,
            })?;
            self.actions.insert(id);
            Ok(())
        })())
    }

    fn unregister(&mut self, id: String) -> Result<(), t::HostError> {
        to_wit(release_id(&mut self.actions, "action", &id).map(|()| {
            self.link.effect(Effect::ActionUnregistered(id));
        }))
    }

    fn run(&mut self, id: String) {
        self.link.effect(Effect::RunAction(id));
    }
}

impl api::notifications::Host for PluginState {
    fn show(&mut self, notification: t::Notification) {
        let kind = match notification.kind {
            t::NotificationKind::Information => model::NotificationKind::Information,
            t::NotificationKind::Warning => model::NotificationKind::Warning,
            t::NotificationKind::Error => model::NotificationKind::Error,
        };
        let mut shown = model::Notification::new(kind, notification.title, notification.body);
        for action in notification.actions {
            shown = shown.with_action(model::NotificationAction::new(
                action.label,
                action.action_id,
            ));
        }
        self.link.effect(Effect::Notify(shown));
    }
}

impl api::tool_windows::Host for PluginState {
    fn register(&mut self, spec: t::ToolWindowSpec) -> Result<(), t::HostError> {
        to_wit(
            claim_id(&mut self.tool_windows, "tool window", &spec.id).map(|()| {
                let anchor = match spec.anchor {
                    t::Anchor::Left => model::ToolWindowAnchor::Left,
                    t::Anchor::Right => model::ToolWindowAnchor::Right,
                    t::Anchor::Bottom => model::ToolWindowAnchor::Bottom,
                };
                self.link
                    .effect(Effect::ToolWindowRegistered(model::ToolWindow::new(
                        self.plugin_id.clone(),
                        spec.id,
                        spec.title,
                        spec.icon,
                        anchor,
                    )));
            }),
        )
    }

    fn set_content(&mut self, id: String, content: t::UiTree) -> Result<(), t::HostError> {
        to_wit((|| {
            if !self.tool_windows.contains(&id) {
                return Err(HostError::NotFound(format!(
                    "the tool window `{id}` is not registered"
                )));
            }
            let nodes = content
                .nodes
                .into_iter()
                .map(|node| ui::FlatUiNode::new(node.id, ui_kind(node.kind), node.children))
                .collect();
            let tree = ui::UiNode::from_flat(nodes, content.root)
                .map_err(|error| HostError::InvalidArgument(error.to_string()))?;
            self.link.effect(Effect::ToolWindowContent {
                id,
                content: Arc::new(tree),
            });
            Ok(())
        })())
    }

    fn unregister(&mut self, id: String) -> Result<(), t::HostError> {
        to_wit(
            release_id(&mut self.tool_windows, "tool window", &id).map(|()| {
                self.link.effect(Effect::ToolWindowUnregistered(id));
            }),
        )
    }
}

impl PluginState {
    fn status_widget(&self, widget: t::StatusWidget) -> model::StatusWidget {
        model::StatusWidget::new(self.plugin_id.clone(), widget.id, widget.text)
            .with_icon(shared_opt(widget.icon))
            .with_tooltip(shared_opt(widget.tooltip))
            .with_action_id(shared_opt(widget.action_id))
    }
}

impl api::status_bar::Host for PluginState {
    fn register(&mut self, widget: t::StatusWidget) -> Result<(), t::HostError> {
        to_wit(
            claim_id(&mut self.status_widgets, "status widget", &widget.id).map(|()| {
                self.link
                    .effect(Effect::StatusWidgetSet(self.status_widget(widget)));
            }),
        )
    }

    fn update(&mut self, widget: t::StatusWidget) -> Result<(), t::HostError> {
        if !self.status_widgets.contains(&widget.id) {
            return Err(t::HostError::NotFound(format!(
                "the status widget `{}` is not registered",
                widget.id
            )));
        }
        self.link
            .effect(Effect::StatusWidgetSet(self.status_widget(widget)));
        Ok(())
    }

    fn unregister(&mut self, id: String) -> Result<(), t::HostError> {
        to_wit(
            release_id(&mut self.status_widgets, "status widget", &id).map(|()| {
                self.link.effect(Effect::StatusWidgetRemoved(id));
            }),
        )
    }
}

impl api::editor::Host for PluginState {
    fn active_document(&mut self) -> Result<Option<String>, t::HostError> {
        to_wit(
            self.require_editor(EditorAccess::Read)
                .and_then(|()| self.link.request(|reply| Request::ActiveDocument { reply })),
        )
    }

    fn read_text(&mut self, document: String) -> Result<String, t::HostError> {
        to_wit(self.require_editor(EditorAccess::Read).and_then(|()| {
            self.link.request(|reply| Request::ReadText {
                document,
                range: None,
                reply,
            })
        }))
    }

    fn read_range(&mut self, document: String, within: t::Range) -> Result<String, t::HostError> {
        to_wit(self.require_editor(EditorAccess::Read).and_then(|()| {
            self.link.request(|reply| Request::ReadText {
                document,
                range: Some(range(within)),
                reply,
            })
        }))
    }

    fn selections(&mut self, document: String) -> Result<Vec<t::Range>, t::HostError> {
        to_wit(
            self.require_editor(EditorAccess::Read)
                .and_then(|()| {
                    self.link
                        .request(|reply| Request::Selections { document, reply })
                })
                .map(|ranges| ranges.into_iter().map(range_to_wit).collect()),
        )
    }

    fn apply_edits(
        &mut self,
        document: String,
        edits: Vec<t::TextEdit>,
    ) -> Result<(), t::HostError> {
        to_wit(self.require_editor(EditorAccess::Write).and_then(|()| {
            let edits = edits
                .into_iter()
                .map(|edit| model::TextEdit::new(range(edit.range), edit.new_text))
                .collect();
            self.link.request(|reply| Request::ApplyEdits {
                document,
                edits,
                reply,
            })
        }))
    }

    fn open_file(&mut self, document: String, at: Option<t::Position>) -> Result<(), t::HostError> {
        to_wit(self.require_editor(EditorAccess::Write).and_then(|()| {
            self.link.request(|reply| Request::OpenFile {
                document,
                position: at.map(position),
                reply,
            })
        }))
    }
}

impl api::fs::Host for PluginState {
    fn read(&mut self, path: String) -> Result<Vec<u8>, t::HostError> {
        to_wit(self.link.untimed(|| self.fs.read(&path)))
    }

    fn read_text(&mut self, path: String) -> Result<String, t::HostError> {
        to_wit(self.link.untimed(|| self.fs.read_text(&path)))
    }

    fn list(&mut self, path: String) -> Result<Vec<t::DirEntry>, t::HostError> {
        to_wit(self.link.untimed(|| self.fs.list(&path)).map(|entries| {
            entries
                .into_iter()
                .map(|(name, kind)| t::DirEntry {
                    name,
                    kind: match kind {
                        EntryKind::File => t::FileKind::File,
                        EntryKind::Directory => t::FileKind::Directory,
                        EntryKind::Other => t::FileKind::Other,
                    },
                })
                .collect()
        }))
    }
}

impl api::language::Host for PluginState {
    fn register_lsp_server(&mut self, config: t::LspServerConfig) -> Result<(), t::HostError> {
        to_wit((|| {
            if config.command.trim().is_empty() || config.language_id.is_empty() {
                return Err(HostError::InvalidArgument(
                    "a language server needs a command and a language id".into(),
                ));
            }
            let options = config
                .initialization_options
                .map(|json| serde_json::from_str(&json))
                .transpose()
                .map_err(|error| {
                    HostError::InvalidArgument(format!(
                        "initialization-options is not JSON: {error}"
                    ))
                })?;
            claim_id(&mut self.lsp_servers, "language server", &config.id)?;
            self.link.effect(Effect::LspServer(
                model::LspServerConfig::new(
                    self.plugin_id.clone(),
                    config.id,
                    config.language_id,
                    config.command,
                )
                .with_file_globs(shared_list(config.file_globs))
                .with_args(shared_list(config.args))
                .with_initialization_options(options),
            ));
            Ok(())
        })())
    }

    fn register_grammar(&mut self, grammar: t::GrammarSpec) -> Result<(), t::HostError> {
        to_wit((|| {
            if grammar.language_id.is_empty() {
                return Err(HostError::InvalidArgument(
                    "a grammar needs a language id".into(),
                ));
            }
            let grammar_path = self.package_file(&grammar.grammar_path)?;
            let highlights_path = grammar
                .highlights_path
                .map(|path| self.package_file(&path))
                .transpose()?;
            self.link.effect(Effect::Grammar(model::Grammar::new(
                self.plugin_id.clone(),
                grammar.language_id,
                shared_list(grammar.file_globs),
                grammar_path,
                highlights_path,
            )));
            Ok(())
        })())
    }

    fn register_color_scheme(
        &mut self,
        fragment: t::ColorSchemeFragment,
    ) -> Result<(), t::HostError> {
        if fragment.language_id.is_empty() {
            return Err(t::HostError::InvalidArgument(
                "a color scheme fragment needs a language id".into(),
            ));
        }
        let mappings = fragment
            .mappings
            .into_iter()
            .map(|mapping| model::SchemeMapping::new(mapping.capture, mapping.attributes_key))
            .collect();
        self.link
            .effect(Effect::ColorScheme(model::ColorSchemeFragment::new(
                self.plugin_id.clone(),
                fragment.language_id,
                mappings,
            )));
        Ok(())
    }

    fn register_queries(&mut self, queries: t::QuerySet) -> Result<(), t::HostError> {
        to_wit((|| {
            if queries.language_id.is_empty() {
                return Err(HostError::InvalidArgument(
                    "a query set needs a language id".into(),
                ));
            }
            let mut files = model::QueryFiles::default();
            for (name, path) in [
                ("brackets.scm", queries.brackets_path),
                ("indents.scm", queries.indents_path),
                ("outline.scm", queries.outline_path),
                ("injections.scm", queries.injections_path),
                ("folds.scm", queries.folds_path),
            ] {
                if let Some(path) = path {
                    files.set(name, self.package_file(&path)?);
                }
            }
            if files.is_empty() {
                return Err(HostError::InvalidArgument(
                    "the query set names no query file".into(),
                ));
            }
            let queries =
                model::LanguageQueries::new(self.plugin_id.clone(), queries.language_id, files);
            // The UI thread knows which grammars exist.
            self.link
                .request(|reply| Request::RegisterQueries { queries, reply })
        })())
    }
}

impl api::downloads::Host for PluginState {
    fn start(&mut self, _request: t::DownloadRequest) -> Result<u64, t::HostError> {
        // Milestone 5 item 3 fills this in.
        Err(t::HostError::Failed(
            "downloads are not available yet".into(),
        ))
    }

    fn cancel(&mut self, _id: u64) {}
}

impl api::settings::Host for PluginState {
    fn get(&mut self, key: String) -> Option<String> {
        self.settings
            .get(&key)
            .or_else(|| {
                self.schema
                    .field(&key)
                    .map(|field| field.default_value().clone())
            })
            .map(|value| value.to_string())
    }

    fn set(&mut self, key: String, value: String) -> Result<(), t::HostError> {
        let value = serde_json::from_str(&value)
            .map_err(|error| t::HostError::InvalidArgument(format!("not JSON: {error}")))?;
        if let Some(field) = self.schema.field(&key) {
            field.check(&value).map_err(t::HostError::InvalidArgument)?;
        }
        if self.settings.set(&key, value) {
            self.link.effect(Effect::SettingChanged(key));
        }
        Ok(())
    }

    fn remove(&mut self, key: String) {
        if self.settings.remove(&key) {
            self.link.effect(Effect::SettingChanged(key));
        }
    }

    fn keys(&mut self) -> Vec<String> {
        self.settings.keys()
    }
}

impl api::process::Host for PluginState {
    fn spawn(&mut self, spec: t::ProcessSpec) -> Result<t::ProcessOutput, t::HostError> {
        if !self.process {
            return Err(t::HostError::CapabilityDenied(
                "the plugin was not granted the `process` capability".into(),
            ));
        }
        let cwd = spec
            .cwd
            .map(PathBuf::from)
            .or_else(|| self.process_cwd.clone());
        let timeout = self.process_timeout;
        to_wit(
            self.link
                .untimed(|| {
                    process::run(
                        &spec.command,
                        &spec.args,
                        cwd.as_deref(),
                        spec.stdin,
                        timeout,
                    )
                })
                .map(|output| t::ProcessOutput {
                    exit_code: output.exit_code,
                    stdout: output.stdout,
                    stderr: output.stderr,
                }),
        )
    }
}

impl api::events::Host for PluginState {
    fn subscribe(&mut self, kinds: Vec<t::EditorEventKind>) -> Result<(), t::HostError> {
        let kinds: Vec<EditorEventKind> = kinds.into_iter().map(event_kind).collect();
        if kinds.iter().any(|kind| kind.carries_text()) {
            to_wit(self.require_editor(EditorAccess::Read))?;
        }
        let before = self.subscriptions.len();
        self.subscriptions.extend(kinds);
        if self.subscriptions.len() != before {
            self.link
                .effect(Effect::Subscriptions(self.subscriptions.clone()));
        }
        Ok(())
    }

    fn unsubscribe(&mut self, kinds: Vec<t::EditorEventKind>) {
        let before = self.subscriptions.len();
        for kind in kinds {
            self.subscriptions.remove(&event_kind(kind));
        }
        if self.subscriptions.len() != before {
            self.link
                .effect(Effect::Subscriptions(self.subscriptions.clone()));
        }
    }
}

impl api::menus::Host for PluginState {
    fn add_action(
        &mut self,
        action_id: String,
        placement: t::MenuPlacement,
    ) -> Result<(), t::HostError> {
        if !self.actions.contains(&action_id) {
            return Err(t::HostError::NotFound(format!(
                "the plugin registered no action `{action_id}`"
            )));
        }
        let anchor = match placement.anchor {
            t::MenuAnchor::First => actions::GroupAnchor::First,
            t::MenuAnchor::Last => actions::GroupAnchor::Last,
            t::MenuAnchor::Before(id) => actions::GroupAnchor::Before(id.into()),
            t::MenuAnchor::After(id) => actions::GroupAnchor::After(id.into()),
        };
        let menu = plugin_menu(placement.menu);
        self.menu_entries.insert((action_id.clone(), menu));
        self.link.effect(Effect::MenuAdded {
            action_id,
            menu,
            anchor,
        });
        Ok(())
    }

    fn remove_action(&mut self, action_id: String, menu: t::Menu) -> Result<(), t::HostError> {
        let menu = plugin_menu(menu);
        if !self.menu_entries.remove(&(action_id.clone(), menu)) {
            return Err(t::HostError::NotFound(format!(
                "the action `{action_id}` is not in that menu"
            )));
        }
        self.link.effect(Effect::MenuRemoved { action_id, menu });
        Ok(())
    }
}

/// Implements an import of an older API version by calling its 0.3
/// namesake: the signatures are the same, over the same Rust types.
macro_rules! delegate {
    ($version:ident, $interface:ident { $(fn $name:ident($($arg:ident: $ty:ty),*) $(-> $ret:ty)?;)* }) => {
        impl $version::intelicraft::plugin::$interface::Host for PluginState {
            $(fn $name(&mut self, $($arg: $ty),*) $(-> $ret)? {
                <Self as api::$interface::Host>::$name(self, $($arg),*)
            })*
        }
    };
}

/// Implements the import for both 0.1 and 0.2.
macro_rules! delegate_old {
    ($($body:tt)*) => {
        delegate!(wit01, $($body)*);
        delegate!(wit02, $($body)*);
    };
}

delegate_old!(host_log {
    fn log(level: t::LogLevel, message: String);
});
delegate_old!(actions {
    fn register(spec: t::ActionSpec) -> Result<(), t::HostError>;
    fn unregister(id: String) -> Result<(), t::HostError>;
    fn run(id: String);
});
delegate_old!(notifications {
    fn show(notification: t::Notification);
});
delegate_old!(tool_windows {
    fn register(spec: t::ToolWindowSpec) -> Result<(), t::HostError>;
    fn set_content(id: String, content: t::UiTree) -> Result<(), t::HostError>;
    fn unregister(id: String) -> Result<(), t::HostError>;
});
delegate_old!(status_bar {
    fn register(widget: t::StatusWidget) -> Result<(), t::HostError>;
    fn update(widget: t::StatusWidget) -> Result<(), t::HostError>;
    fn unregister(id: String) -> Result<(), t::HostError>;
});
delegate_old!(editor {
    fn active_document() -> Result<Option<String>, t::HostError>;
    fn read_text(document: String) -> Result<String, t::HostError>;
    fn read_range(document: String, within: t::Range) -> Result<String, t::HostError>;
    fn selections(document: String) -> Result<Vec<t::Range>, t::HostError>;
    fn apply_edits(document: String, edits: Vec<t::TextEdit>) -> Result<(), t::HostError>;
    fn open_file(document: String, at: Option<t::Position>) -> Result<(), t::HostError>;
});
delegate_old!(fs {
    fn read(path: String) -> Result<Vec<u8>, t::HostError>;
    fn read_text(path: String) -> Result<String, t::HostError>;
    fn list(path: String) -> Result<Vec<t::DirEntry>, t::HostError>;
});
delegate_old!(language {
    fn register_lsp_server(config: t::LspServerConfig) -> Result<(), t::HostError>;
    fn register_grammar(grammar: t::GrammarSpec) -> Result<(), t::HostError>;
    fn register_color_scheme(fragment: t::ColorSchemeFragment) -> Result<(), t::HostError>;
});
delegate_old!(settings {
    fn get(key: String) -> Option<String>;
    fn set(key: String, value: String) -> Result<(), t::HostError>;
    fn remove(key: String);
    fn keys() -> Vec<String>;
});
delegate_old!(process {
    fn spawn(spec: t::ProcessSpec) -> Result<t::ProcessOutput, t::HostError>;
});
delegate!(wit02, events {
    fn subscribe(kinds: Vec<t::EditorEventKind>) -> Result<(), t::HostError>;
    fn unsubscribe(kinds: Vec<t::EditorEventKind>);
});
delegate!(wit02, menus {
    fn add_action(action_id: String, placement: t::MenuPlacement) -> Result<(), t::HostError>;
    fn remove_action(action_id: String, menu: t::Menu) -> Result<(), t::HostError>;
});
