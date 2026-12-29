//! Settings › Plugins: IntelliJ 2026.3's unified Plugins page
//! (`UnifiedPluginsPageView`). The banner carries the search field, its
//! filter menu and the gear menu ([`PluginsHeader`]); the page is one list
//! of collapsible sections, Installed then Marketplace, beside the selected
//! plugin's details ([`PluginsPage`]).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::base::Button as BaseButton;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::text::{TextView, TextViewStyle};
use gpui_kit::component::{IndexPath, ThemeMode};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, ElementId, Entity, FocusHandle, Focusable, FontWeight, Image,
    ImageFormat, ImageSource, IntoElement, PathPromptOptions, Render, RenderOnce, ScrollHandle,
    SharedString, Subscription, TestSupportExt as _, Window, div, img,
};
use ij_assets::{IconSize, IjIcon, icons};
use ij_theme::{ActiveIjTheme as _, IjColor, ij_px, ij_px_f, ij_radius};
use ij_ui::{ActionButton, CheckBox, LinkLabel, OnOffButton, PushButton, SearchField};
use plugin_host::marketplace::{
    Marketplace, MarketplaceIndex, MarketplacePlugin, MarketplaceProvenance, MarketplaceRating,
    MarketplaceVersion, Operation, SearchQuery, SortBy,
};
use plugin_host::{
    CapabilityRule, PermissionGrant, PermissionRequest, PluginManager, PluginStatus,
};
use semver::Version;

use crate::plugin_dialogs::{
    capability_lines, open_permission_dialog, open_repository_dialog, rule_groups, rule_id,
    rule_label, rule_row,
};
use crate::plugin_rating::{RatingStars, rating_text};
use crate::plugins::slot;
use crate::widgets::ui_font;

/// A section of the plugin list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PluginSection {
    /// The plugins on this machine: downloaded and in development.
    Installed,
    /// The repository's plugins that are not installed.
    Marketplace,
}

impl PluginSection {
    fn title(self) -> &'static str {
        match self {
            Self::Installed => "Installed",
            Self::Marketplace => "Marketplace",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Installed => "plugins-section-installed",
            Self::Marketplace => "plugins-section-marketplace",
        }
    }
}

/// The detail pane's tabs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum DetailTab {
    #[default]
    Overview,
    WhatsNew,
    /// The process and download rules of an installed plugin.
    Permissions,
}

/// What a list row's trailing control does.
#[derive(Clone, Debug, PartialEq, Eq)]
enum RowControl {
    Install,
    Update,
    Installed,
    Busy(&'static str),
    Enabled(bool),
    None,
}

/// One plugin row.
#[derive(Clone, Debug)]
struct Row {
    id: SharedString,
    name: SharedString,
    verified: bool,
    rating: Option<MarketplaceRating>,
    installs: Option<u64>,
    version: Option<SharedString>,
    vendor: Option<SharedString>,
    dimmed: bool,
    control: RowControl,
}

/// A titled group of rows.
struct Section {
    kind: PluginSection,
    rows: Vec<Row>,
    update_all: bool,
}

/// The Plugins page.
pub struct PluginsPage {
    manager: Entity<PluginManager>,
    marketplace: Option<Entity<Marketplace>>,
    /// The sections the user expanded or collapsed; the others follow
    /// their default.
    expanded: HashMap<PluginSection, bool>,
    detail_tab: DetailTab,
    search: Entity<InputState>,
    selected: Option<SharedString>,
    versions: Option<Entity<SelectState<Vec<SharedString>>>>,
    show_prereleases: bool,
    enable_errors: HashMap<SharedString, SharedString>,
    /// Answers changed on the Permissions tab and not applied yet.
    pending_permissions: HashMap<(SharedString, CapabilityRule), PermissionGrant>,
    icons: HashMap<SharedString, Arc<Image>>,
    icons_of: Option<Arc<MarketplaceIndex>>,
    list_scroll: ScrollHandle,
    detail_scroll: ScrollHandle,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl PluginsPage {
    /// The page over the registered manager and marketplace; `None` when
    /// none is registered.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Option<Self> {
        let slot = slot(cx)?;
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search all plugins"));
        let mut subscriptions = vec![
            cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
                if let InputEvent::Change = event {
                    cx.notify();
                }
            }),
            cx.observe(&slot.manager, |_, _, cx| cx.notify()),
        ];
        if let Some(marketplace) = &slot.marketplace {
            subscriptions.push(cx.observe(marketplace, |_, _, cx| cx.notify()));
            let needs_index = {
                let marketplace = marketplace.read(cx);
                marketplace.index().is_none() && !marketplace.is_loading()
            };
            if needs_index {
                marketplace.update(cx, |marketplace, cx| marketplace.refresh(cx));
            }
        }
        Some(Self {
            manager: slot.manager,
            marketplace: slot.marketplace,
            expanded: HashMap::new(),
            detail_tab: DetailTab::default(),
            search,
            selected: None,
            versions: None,
            show_prereleases: false,
            enable_errors: HashMap::new(),
            pending_permissions: HashMap::new(),
            icons: HashMap::new(),
            icons_of: None,
            list_scroll: ScrollHandle::new(),
            detail_scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        })
    }

    /// Whether `section` shows all its rows; a collapsed one shows the
    /// first few. Installed starts collapsed, Marketplace expanded.
    pub fn is_expanded(&self, section: PluginSection) -> bool {
        self.expanded
            .get(&section)
            .copied()
            .unwrap_or(section == PluginSection::Marketplace)
    }

    /// Expands or collapses `section` (Show more / Show less).
    pub fn set_expanded(&mut self, section: PluginSection, expanded: bool, cx: &mut Context<Self>) {
        self.expanded.insert(section, expanded);
        cx.notify();
    }

    /// The search field.
    pub fn search_input(&self) -> &Entity<InputState> {
        &self.search
    }

    /// The plugin whose details are shown.
    pub fn selected(&self) -> Option<&SharedString> {
        self.selected.as_ref()
    }

    /// Shows a plugin's details.
    pub fn select_plugin(&mut self, id: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected.as_ref() != Some(&id) {
            self.selected = Some(id);
            self.show_prereleases = false;
            self.detail_tab = DetailTab::Overview;
            self.detail_scroll.set_offset(Default::default());
            self.rebuild_versions(window, cx);
        }
        cx.notify();
    }

    /// The ids the list shows, top to bottom, collapsed sections
    /// included in full.
    pub fn visible_ids(&self, cx: &App) -> Vec<SharedString> {
        self.sections(cx)
            .into_iter()
            .flat_map(|section| section.rows.into_iter().map(|row| row.id))
            .collect()
    }

    /// The ids of `section`, top to bottom.
    pub fn section_ids(&self, section: PluginSection, cx: &App) -> Vec<SharedString> {
        self.sections(cx)
            .into_iter()
            .filter(|candidate| candidate.kind == section)
            .flat_map(|section| section.rows.into_iter().map(|row| row.id))
            .collect()
    }

    /// Installs a `.zip` or package directory (Install Plugin from Disk…).
    pub fn install_from_disk(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if let Some(marketplace) = &self.marketplace {
            marketplace.update(cx, |marketplace, cx| {
                marketplace.install_from_disk(path, cx)
            });
        }
    }

    /// Installs (or updates) a plugin from the marketplace: the version the
    /// detail pane's selector shows when it is that plugin's, else the
    /// newest stable one.
    pub fn install(&mut self, id: &SharedString, cx: &mut Context<Self>) {
        let Some(marketplace) = self.marketplace.clone() else {
            return;
        };
        let version = (self.selected.as_ref() == Some(id))
            .then(|| self.chosen_version(cx))
            .flatten();
        marketplace.update(cx, |marketplace, cx| {
            if let Err(error) = marketplace.install(id, version.as_ref(), cx) {
                log::warn!("cannot install {id}: {error}");
            }
        });
    }

    /// The rules of an installed plugin as the Permissions tab shows them:
    /// the user's answer, with the edits not applied yet.
    pub fn permissions(
        &self,
        id: &SharedString,
        cx: &App,
    ) -> Vec<(CapabilityRule, Option<PermissionGrant>)> {
        self.manager
            .read(cx)
            .permissions(id)
            .into_iter()
            .map(|(rule, grant)| {
                let pending = self.pending_permissions.get(&(id.clone(), rule.clone()));
                let grant = pending.copied().or(grant);
                (rule, grant)
            })
            .collect()
    }

    /// Allows or denies one rule of a plugin; it takes effect on Apply.
    pub fn set_rule_allowed(
        &mut self,
        id: &SharedString,
        rule: &CapabilityRule,
        allowed: bool,
        cx: &mut Context<Self>,
    ) {
        let grant = if allowed {
            PermissionGrant::Granted
        } else {
            PermissionGrant::Denied
        };
        let key = (id.clone(), rule.clone());
        if self.manager.read(cx).rule_grant(id, rule) == Some(grant) {
            self.pending_permissions.remove(&key);
        } else {
            self.pending_permissions.insert(key, grant);
        }
        cx.notify();
    }

    /// Turns the detail pane to its Permissions tab (shown for a plugin
    /// whose manifest has process or download rules).
    pub fn show_permissions(&mut self, cx: &mut Context<Self>) {
        self.detail_tab = DetailTab::Permissions;
        cx.notify();
    }

    /// Whether the Permissions tab has answers to apply.
    pub fn is_modified(&self) -> bool {
        !self.pending_permissions.is_empty()
    }

    /// Applies the answers given on the Permissions tab: a revoked rule
    /// stops the plugin's next spawn or download, a newly allowed one
    /// restarts the plugin.
    pub fn apply_permissions(&mut self, cx: &mut Context<Self>) {
        let mut by_plugin: HashMap<SharedString, Vec<(CapabilityRule, PermissionGrant)>> =
            HashMap::new();
        for ((id, rule), grant) in self.pending_permissions.drain() {
            by_plugin.entry(id).or_default().push((rule, grant));
        }
        for (id, answers) in by_plugin {
            let result = self
                .manager
                .update(cx, |manager, cx| manager.set_permissions(&id, &answers, cx));
            match result {
                Ok(()) => {
                    self.enable_errors.remove(&id);
                }
                Err(error) => {
                    self.enable_errors.insert(id, error.to_string().into());
                }
            }
        }
        cx.notify();
    }

    /// The Permissions tab of the detail pane: a check box per rule, under
    /// a heading per kind.
    fn render_permissions(&self, id: &SharedString, cx: &mut Context<Self>) -> AnyElement {
        let settings = *cx.ij_tokens().settings();
        let text = *cx.ij_tokens().text();
        let page = cx.entity().downgrade();
        let groups = rule_groups(&self.permissions(id, cx));
        div()
            .id("plugin-detail-permissions-body")
            .test_support()
            .flex()
            .flex_col()
            .gap(ij_px(settings.row_gap(), cx))
            .child(
                div()
                    .text_color(text.info_foreground())
                    .child("A cleared box refuses the rule. The plugin keeps running without it."),
            )
            .children(groups.into_iter().map(|(heading, rules)| {
                let page = page.clone();
                let id = id.clone();
                div().flex().flex_col().child(div().child(heading)).child(
                    div()
                        .flex()
                        .flex_col()
                        .items_start()
                        .pl(ij_px(settings.group_indent(), cx))
                        .children(rules.into_iter().map(|(rule, grant)| {
                            let page = page.clone();
                            let id = id.clone();
                            let toggled = rule.clone();
                            let check_box =
                                CheckBox::new(rule_id("plugin-permission-toggle", &rule))
                                    .label(rule_label(&rule))
                                    .checked(grant == Some(PermissionGrant::Granted))
                                    // Not answered yet.
                                    .indeterminate(grant.is_none())
                                    .on_click(move |allowed, _, cx| {
                                        page.update(cx, |this, cx| {
                                            this.set_rule_allowed(&id, &toggled, *allowed, cx)
                                        })
                                        .ok();
                                    });
                            rule_row(&rule, check_box, cx)
                        })),
                )
            }))
            .into_any_element()
    }

    /// Enables or disables an installed plugin, as the user asked.
    pub fn set_enabled(&mut self, id: &SharedString, enabled: bool, cx: &mut Context<Self>) {
        let result = self
            .manager
            .update(cx, |manager, cx| manager.set_enabled(id, enabled, cx));
        match result {
            Ok(()) => {
                self.enable_errors.remove(id);
            }
            Err(error) => {
                self.enable_errors
                    .insert(id.clone(), error.to_string().into());
            }
        }
        cx.notify();
    }

    /// Uninstalls a plugin.
    pub fn uninstall(&mut self, id: &SharedString, cx: &mut Context<Self>) {
        if let Some(marketplace) = &self.marketplace {
            marketplace.update(cx, |marketplace, cx| marketplace.uninstall(id, cx));
        } else {
            let result = self
                .manager
                .update(cx, |manager, cx| manager.uninstall(id, cx));
            if let Err(error) = result {
                self.enable_errors
                    .insert(id.clone(), error.to_string().into());
            }
        }
        cx.notify();
    }

    fn update_all(&mut self, cx: &mut Context<Self>) {
        if let Some(marketplace) = &self.marketplace {
            marketplace.update(cx, |marketplace, cx| marketplace.update_all(cx));
        }
    }

    fn query(&self, cx: &App) -> SearchQuery {
        SearchQuery::parse(&self.search.read(cx).value())
    }

    fn index(&self, cx: &App) -> Option<Arc<MarketplaceIndex>> {
        self.marketplace
            .as_ref()
            .and_then(|marketplace| marketplace.read(cx).index().cloned())
    }

    fn operation(&self, id: &str, cx: &App) -> Option<Operation> {
        self.marketplace
            .as_ref()
            .and_then(|marketplace| marketplace.read(cx).operation(id))
    }

    fn error(&self, id: &str, cx: &App) -> Option<SharedString> {
        self.enable_errors.get(id).cloned().or_else(|| {
            self.marketplace
                .as_ref()
                .and_then(|marketplace| marketplace.read(cx).error(id).cloned())
        })
    }

    fn busy_control(operation: Operation) -> RowControl {
        match operation {
            Operation::Installing => RowControl::Busy("Installing…"),
            Operation::Updating => RowControl::Busy("Updating…"),
        }
    }

    /// The sections with rows, in the page's order.
    fn sections(&self, cx: &App) -> Vec<Section> {
        let query = self.query(cx);
        [
            self.installed_section(&query, cx),
            self.marketplace_section(&query, cx),
        ]
        .into_iter()
        .flatten()
        .filter(|section| !section.rows.is_empty())
        .collect()
    }

    fn marketplace_section(&self, query: &SearchQuery, cx: &App) -> Option<Section> {
        let index = self.index(cx)?;
        let manager = self.manager.read(cx);
        let rows: Vec<Row> = index
            .search(query)
            .into_iter()
            // Installed plugins are listed once, under Installed.
            .filter(|plugin| manager.plugin(plugin.id()).is_none())
            .map(|plugin| {
                let installed = manager.plugin(plugin.id());
                let control = match (self.operation(plugin.id(), cx), installed) {
                    (Some(operation), _) => Self::busy_control(operation),
                    (None, Some(info))
                        if plugin.update_for(info.manifest().version()).is_some() =>
                    {
                        RowControl::Update
                    }
                    (None, Some(_)) => RowControl::Installed,
                    (None, None) if plugin.latest(false).is_some() => RowControl::Install,
                    (None, None) => RowControl::None,
                };
                Row {
                    id: plugin.id().to_owned().into(),
                    name: plugin.name().to_owned().into(),
                    verified: plugin.is_verified(),
                    rating: plugin.rating(),
                    installs: Some(plugin.installs()),
                    version: None,
                    vendor: plugin
                        .repo()
                        .split_once('/')
                        .map(|(owner, _)| SharedString::from(owner.to_owned())),
                    dimmed: false,
                    control,
                }
            })
            .collect();
        Some(Section {
            kind: PluginSection::Marketplace,
            rows,
            update_all: false,
        })
    }

    fn installed_section(&self, query: &SearchQuery, cx: &App) -> Option<Section> {
        let manager = self.manager.read(cx);
        let index = self.index(cx);
        let mut rows = Vec::new();
        let mut updates = 0;
        for info in manager.plugins() {
            let manifest = info.manifest();
            if !query.matches_text([manifest.name(), info.id(), manifest.description()]) {
                continue;
            }
            let entry = index
                .as_ref()
                .and_then(|index| index.plugin(info.id()).cloned());
            if !query.tags().is_empty() && !entry.as_ref().is_some_and(|entry| query.matches(entry))
            {
                continue;
            }
            let has_update = entry
                .as_ref()
                .is_some_and(|entry| entry.update_for(manifest.version()).is_some());
            let control = match self.operation(info.id(), cx) {
                Some(operation) => Self::busy_control(operation),
                None if has_update => RowControl::Update,
                None => RowControl::Enabled(manager.is_enabled_by_user(info.id())),
            };
            updates += usize::from(has_update);
            rows.push(Row {
                id: info.id().to_owned().into(),
                name: manifest.name().to_owned().into(),
                verified: entry.as_ref().is_some_and(MarketplacePlugin::is_verified),
                rating: None,
                installs: None,
                version: Some(manifest.version().to_string().into()),
                vendor: None,
                dimmed: !manager.is_enabled_by_user(info.id()),
                control,
            });
        }
        Some(Section {
            kind: PluginSection::Installed,
            rows,
            update_all: updates > 0,
        })
    }

    fn rebuild_versions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.versions = None;
        let Some(id) = self.selected.clone() else {
            return;
        };
        let Some(plugin) = self.index(cx).and_then(|index| index.plugin(&id).cloned()) else {
            return;
        };
        let items: Vec<SharedString> = plugin
            .versions()
            .iter()
            .filter(|version| version.is_supported())
            .filter(|version| self.show_prereleases || !version.is_prerelease())
            .map(|version| SharedString::from(version.version().to_string()))
            .collect();
        if items.is_empty() {
            return;
        }
        let select = cx.new(|cx| SelectState::new(items, Some(IndexPath::new(0)), window, cx));
        self._subscriptions.push(
            cx.subscribe(&select, |_, _, _: &SelectEvent<Vec<SharedString>>, cx| {
                cx.notify()
            }),
        );
        self.versions = Some(select);
    }

    fn set_show_prereleases(&mut self, show: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.show_prereleases = show;
        self.rebuild_versions(window, cx);
        cx.notify();
    }

    /// The version the detail pane's selector shows.
    pub fn chosen_version(&self, cx: &App) -> Option<Version> {
        let select = self.versions.as_ref()?;
        let value = select.read(cx).selected_value()?;
        Version::parse(value).ok()
    }

    fn sync_icons(&mut self, cx: &App) {
        let index = self.index(cx);
        let same = match (&index, &self.icons_of) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        self.icons.clear();
        if let Some(index) = &index {
            for plugin in index.plugins() {
                if let Some(svg) = plugin.icon() {
                    self.icons.insert(
                        plugin.id().to_owned().into(),
                        Arc::new(Image::from_bytes(ImageFormat::Svg, svg.as_bytes().to_vec())),
                    );
                }
            }
        }
        self.icons_of = index;
    }

    fn logo(&self, id: &str, size: i32, dimmed: bool, cx: &App) -> AnyElement {
        let size = ij_px(size, cx);
        let source: ImageSource = match self.icons.get(id) {
            Some(image) => image.clone().into(),
            None => {
                let mode = if cx.ij_tokens().is_dark() {
                    ThemeMode::Dark
                } else {
                    ThemeMode::Light
                };
                let key = if dimmed {
                    icons::nodes::PLUGIN_LOGO_DISABLED
                } else {
                    icons::nodes::PLUGIN_LOGO
                };
                SharedString::from(key.asset_path(IconSize::Small, mode)).into()
            }
        };
        img(source)
            .flex_none()
            .size(size)
            .when(dimmed, |this| this.opacity(0.5))
            .into_any_element()
    }

    fn render_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let settings = *cx.ij_tokens().settings();
        let plugins = *cx.ij_tokens().plugins();
        let text = *cx.ij_tokens().text();
        let sections = self.sections(cx);
        let marketplace = self.marketplace.as_ref().map(|m| m.read(cx));
        // Marketplace's own state shows where its section would be.
        let marketplace_status: Option<(SharedString, IjColor)> = match marketplace {
            None => None,
            Some(marketplace) if marketplace.index().is_none() => match marketplace.load_error() {
                Some(error) => Some((error.clone(), text.error_foreground())),
                None => Some(("Loading plugins…".into(), text.info_foreground())),
            },
            Some(_) => None,
        };
        let status = marketplace_status.or_else(|| {
            sections.is_empty().then(|| {
                let message =
                    if self.query(cx).text().is_empty() && self.query(cx).tags().is_empty() {
                        "No plugins installed"
                    } else {
                        "Nothing found"
                    };
                (message.into(), text.info_foreground())
            })
        });
        // A repository the user chose need not sign its index.
        let unsigned = marketplace.is_some_and(|marketplace| {
            marketplace.index().is_some()
                && marketplace.is_custom_repository(cx)
                && !marketplace.is_index_verified()
        });
        let count = sections.len();
        div()
            .id("plugins-list")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.list_scroll)
            .when(unsigned, |this| this.child(unsigned_notice(cx)))
            .children(sections.into_iter().enumerate().map(|(ix, section)| {
                let last = ix + 1 == count;
                self.render_section(section, last, cx)
            }))
            .when_some(status, |this, (message, color)| {
                this.child(
                    div()
                        .id("plugins-list-status")
                        .test_support()
                        .flex()
                        .justify_center()
                        .p(ij_px(settings.group_gap(), cx))
                        .text_color(color)
                        .child(message),
                )
            })
            .child(div().h(ij_px(plugins.section_gap(), cx)))
            .into_any_element()
    }

    /// A section: its header (title, count, Update All, Show more / Show
    /// less), its rows, and the line to the next section.
    fn render_section(&self, section: Section, last: bool, cx: &mut Context<Self>) -> AnyElement {
        let plugins = *cx.ij_tokens().plugins();
        let insets = plugins.section_header_insets();
        let kind = section.kind;
        let total = section.rows.len();
        let limit = plugins.collapsed_limit().max(0) as usize;
        let expanded = self.is_expanded(kind);
        let can_expand = total > limit;
        let shown = if expanded || !can_expand {
            total
        } else {
            limit
        };
        let toggle = can_expand.then(|| {
            div()
                .id(SharedString::from(format!("{}-toggle", kind.id())))
                .test_support()
                .flex()
                .flex_row()
                .items_center()
                .gap(ij_px(plugins.list_line_gap(), cx))
                .text_color(plugins.section_header_foreground())
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| this.set_expanded(kind, !expanded, cx)))
                .child(if expanded { "Show less" } else { "Show more" })
                .child(IjIcon::new(if expanded {
                    icons::general::CHEVRON_UP
                } else {
                    icons::general::CHEVRON_DOWN
                }))
        });
        let header = div()
            .id(kind.id())
            .test_support()
            .flex()
            .flex_row()
            .items_center()
            .h(ij_px(plugins.section_header_height(), cx))
            .pt(ij_px(insets.top, cx))
            .pb(ij_px(insets.bottom, cx))
            .pl(ij_px(insets.left, cx))
            .pr(ij_px(insets.right, cx))
            .gap(ij_px(plugins.section_header_text_gap(), cx))
            .whitespace_nowrap()
            .child(kind.title())
            .child(
                div()
                    .flex_1()
                    .text_color(plugins.section_header_foreground())
                    .child(SharedString::from(total.to_string())),
            )
            .when(section.update_all, |this| {
                this.child(
                    LinkLabel::new("plugins-update-all-link", "Update All")
                        .on_click(cx.listener(|this, _, _, cx| this.update_all(cx))),
                )
            })
            .children(toggle);
        div()
            .flex()
            .flex_col()
            .child(header)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(ij_px(plugins.row_gap(), cx))
                    .children(
                        section
                            .rows
                            .into_iter()
                            .take(shown)
                            .map(|row| self.render_row(row, cx)),
                    ),
            )
            .when(!last, |this| {
                this.child(
                    div()
                        .mt(ij_px(plugins.section_gap(), cx))
                        .h(ij_px_f(1., cx))
                        .bg(plugins.divider_color()),
                )
            })
            .into_any_element()
    }

    fn render_row(&self, row: Row, cx: &mut Context<Self>) -> AnyElement {
        let plugins = *cx.ij_tokens().plugins();
        let text = *cx.ij_tokens().text();
        let selected = self.selected.as_ref() == Some(&row.id);
        let id = row.id.clone();
        let select_id = id.clone();
        let name_color = if row.dimmed {
            plugins.disabled_foreground()
        } else {
            text.foreground()
        };
        div()
            .px(ij_px(plugins.row_inset(), cx))
            .child(
                div()
                    .id(ElementId::from(SharedString::from(format!(
                        "plugin-row-{id}"
                    ))))
                    .test_support()
                    .flex()
                    .flex_row()
                    .items_center()
                    .h(ij_px(plugins.row_height(), cx))
                    .px(ij_px(plugins.row_padding(), cx))
                    .gap(ij_px(plugins.row_icon_gap(), cx))
                    .rounded(ij_radius(plugins.row_arc(), cx))
                    .when(selected, |this| this.bg(plugins.selection_background()))
                    .when(!selected, |this| {
                        this.hover(|style| style.bg(plugins.hover_background()))
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select_plugin(select_id.clone(), window, cx);
                    }))
                    .child(self.logo(&id, plugins.list_icon_size(), row.dimmed, cx))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(ij_px(plugins.list_line_gap(), cx))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(ij_px(plugins.list_line_gap(), cx))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .whitespace_nowrap()
                                            .text_color(name_color)
                                            .child(row.name.clone()),
                                    )
                                    .when(row.verified, |this| this.child(verified_badge(cx))),
                            )
                            .child(meta_line(
                                &id,
                                row.installs,
                                row.rating,
                                row.version.clone().or(row.vendor.clone()),
                                cx,
                            )),
                    )
                    .child(self.render_control(&id, row.control, cx)),
            )
            .into_any_element()
    }

    fn render_control(
        &self,
        id: &SharedString,
        control: RowControl,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let text = *cx.ij_tokens().text();
        let target = id.clone();
        match control {
            RowControl::Install => PushButton::new(
                ElementId::from(SharedString::from(format!("plugin-install-{id}"))),
                "Install",
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.install(&target, cx)
            }))
            .into_any_element(),
            RowControl::Update => PluginButton::update(format!("plugin-update-{id}"))
                .on_click(cx.listener(move |this, _, _, cx| this.install(&target, cx)))
                .into_any_element(),
            RowControl::Installed => PushButton::new(
                ElementId::from(SharedString::from(format!("plugin-installed-{id}"))),
                "Installed",
            )
            .disabled(true)
            .into_any_element(),
            RowControl::Busy(label) => div()
                .flex_none()
                .text_color(text.info_foreground())
                .child(label)
                .into_any_element(),
            RowControl::Enabled(enabled) => OnOffButton::new(
                ElementId::from(SharedString::from(format!("plugin-enabled-{id}"))),
                enabled,
            )
            .on_click({
                let view = cx.entity().downgrade();
                move |_, _, cx| {
                    view.update(cx, |this, cx| this.set_enabled(&target, !enabled, cx))
                        .ok();
                }
            })
            .into_any_element(),
            RowControl::None => div().into_any_element(),
        }
    }

    fn render_detail(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let settings = *cx.ij_tokens().settings();
        let plugins = *cx.ij_tokens().plugins();
        let text = *cx.ij_tokens().text();
        let Some(id) = self.selected.clone() else {
            return div()
                .flex()
                .size_full()
                .items_center()
                .justify_center()
                .text_color(text.info_foreground())
                .child("Select a plugin to see its details")
                .into_any_element();
        };
        let entry = self.index(cx).and_then(|index| index.plugin(&id).cloned());
        let manager = self.manager.read(cx);
        let info = manager.plugin(&id).cloned();
        if entry.is_none() && info.is_none() {
            return div().into_any_element();
        }
        let installed_here = manager.is_installed(&id);
        let needs_permission = manager.needs_permission(&id);
        let denied = manager.process_grant(&id) == Some(PermissionGrant::Denied)
            && info
                .as_ref()
                .is_some_and(|info| info.manifest().capabilities().wants_process());
        let name: SharedString = entry
            .as_ref()
            .map(|entry| entry.name().to_owned())
            .or_else(|| info.as_ref().map(|info| info.manifest().name().to_owned()))
            .unwrap_or_default()
            .into();
        let chosen: Option<MarketplaceVersion> = entry.as_ref().and_then(|entry| {
            self.chosen_version(cx)
                .and_then(|version| entry.version(&version).cloned())
                .or_else(|| entry.latest(false).cloned())
        });
        let installed_version = info.as_ref().map(|info| info.manifest().version().clone());
        let operation = self.operation(&id, cx);
        let error = self
            .error(&id, cx)
            .or_else(|| match info.as_ref()?.status() {
                PluginStatus::Failed(message) => Some(message.clone()),
                _ => None,
            });

        // Install / Update for the chosen version.
        let install_button: Option<AnyElement> = match (&chosen, &installed_version, operation) {
            (_, _, Some(operation)) => Some(
                div()
                    .text_color(text.info_foreground())
                    .child(match operation {
                        Operation::Installing => "Installing…",
                        Operation::Updating => "Updating…",
                    })
                    .into_any_element(),
            ),
            (Some(_), None, None) => {
                let target = id.clone();
                Some(
                    PushButton::new("plugin-detail-install", "Install")
                        .on_click(cx.listener(move |this, _, _, cx| this.install(&target, cx)))
                        .into_any_element(),
                )
            }
            (Some(version), Some(installed), None)
                if installed_here && version.version() != installed =>
            {
                let target = id.clone();
                let label = if version.version() > installed {
                    "Update"
                } else {
                    "Install This Version"
                };
                Some(
                    PluginButton::update("plugin-detail-update")
                        .label(label)
                        .on_click(cx.listener(move |this, _, _, cx| this.install(&target, cx)))
                        .into_any_element(),
                )
            }
            _ => None,
        };

        let enabled = manager.is_enabled_by_user(&id);
        let toggle_target = id.clone();
        let remove = id.clone();
        let version_text: Option<SharedString> = installed_version
            .as_ref()
            .map(|version| version.to_string().into())
            .or_else(|| {
                chosen
                    .as_ref()
                    .map(|version| version.version().to_string().into())
            });
        // Install, Update, Disable / Enable and Uninstall, then the version:
        // a selector for a repository plugin, else its text.
        let buttons = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(ij_px(settings.button_gap(), cx))
            .children(install_button)
            .when(info.is_some(), |this| {
                this.child(
                    PushButton::new(
                        "plugin-detail-enable",
                        if enabled { "Disable" } else { "Enable" },
                    )
                    .disabled(operation.is_some())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_enabled(&toggle_target, !enabled, cx)
                    })),
                )
                .when(installed_here, |this| {
                    this.child(
                        PushButton::new("plugin-detail-uninstall", "Uninstall")
                            .disabled(operation.is_some())
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.uninstall(&remove, cx)),
                            ),
                    )
                })
            })
            .map(|this| match self.versions.clone() {
                Some(versions) => this
                    .child(
                        div()
                            .flex_none()
                            .ml(ij_px(
                                plugins.detail_version_gap() - settings.button_gap(),
                                cx,
                            ))
                            .w(ij_px(plugins.version_combo_width(), cx))
                            .child(
                                Select::new(&versions)
                                    .id("plugin-detail-version")
                                    .h(ij_px(settings.combo_height(), cx))
                                    .text_size(ui_font(0, cx)),
                            ),
                    )
                    .child(
                        CheckBox::new("plugin-detail-prereleases")
                            .label("Pre-releases")
                            .checked(self.show_prereleases)
                            .on_click({
                                let view = cx.entity().downgrade();
                                move |checked, window, cx| {
                                    let checked = *checked;
                                    view.update(cx, |this, cx| {
                                        this.set_show_prereleases(checked, window, cx)
                                    })
                                    .ok();
                                }
                            }),
                    ),
                None => this.when_some(version_text.clone(), |this, version| {
                    this.child(
                        div()
                            .id("plugin-detail-version-text")
                            .test_support()
                            .ml(ij_px(
                                plugins.detail_version_gap() - settings.button_gap(),
                                cx,
                            ))
                            .child(version),
                    )
                }),
            });

        let header = div()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(ij_px(plugins.list_line_gap() * 2, cx))
                    .child(
                        div()
                            .id("plugin-detail-name")
                            .test_support()
                            .text_size(ui_font(plugins.detail_name_font_delta(), cx))
                            .child(name.clone()),
                    )
                    .when(
                        entry.as_ref().is_some_and(MarketplacePlugin::is_verified),
                        |this| this.child(verified_badge(cx)),
                    ),
            )
            .when_some(entry.as_ref(), |this, entry| {
                let homepage = entry.homepage();
                let rate = entry.rating_url();
                this.child(
                    div()
                        .mt(ij_px(plugins.list_line_gap(), cx))
                        .child(detail_metrics(entry, cx)),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap_x(ij_px(plugins.meta_gap() * 2, cx))
                        .mt(ij_px(plugins.detail_name_gap(), cx))
                        .child(
                            LinkLabel::new("plugin-detail-homepage", "Plugin homepage")
                                .external(true)
                                .on_click(move |_, _, cx| cx.open_url(&homepage)),
                        )
                        .child(
                            LinkLabel::new("plugin-detail-rate", "Rate on intelicraft.dev")
                                .external(true)
                                .on_click(move |_, _, cx| cx.open_url(&rate)),
                        ),
                )
            })
            .child(div().mt(ij_px(plugins.detail_row_gap(), cx)).child(buttons))
            .when_some(error, |this, error| {
                this.child(
                    div()
                        .id("plugin-detail-error")
                        .test_support()
                        .mt(ij_px(settings.row_gap(), cx))
                        .text_color(text.error_foreground())
                        .child(error),
                )
            })
            .when(
                chosen
                    .as_ref()
                    .is_some_and(|version| !version.is_attested()),
                |this| {
                    this.child(div().mt(ij_px(settings.row_gap(), cx)).child(warning_line(
                        "plugin-detail-unverified",
                        "Unverified build: GitHub has no build attestation for this release",
                        cx,
                    )))
                },
            )
            .when_some(
                chosen.as_ref().and_then(MarketplaceVersion::provenance),
                |this, provenance| {
                    let run = provenance.run_url.clone();
                    this.child(
                        div().mt(ij_px(settings.row_gap(), cx)).child(
                            LinkLabel::new("plugin-detail-provenance", built_by(provenance))
                                .external(true)
                                .on_click(move |_, _, cx| cx.open_url(&run)),
                        ),
                    )
                },
            )
            .when(needs_permission || denied, |this| {
                let message = if needs_permission {
                    "Has permissions you have not answered."
                } else {
                    "Not allowed to run programs."
                };
                this.child(
                    div()
                        .mt(ij_px(settings.row_gap(), cx))
                        .child(self.permission_line(&id, message, cx)),
                )
            });

        // Only a plugin on this machine has rules to answer.
        let has_rules = !self.manager.read(cx).permissions(&id).is_empty();
        let tab = match self.detail_tab {
            DetailTab::Permissions if !has_rules => DetailTab::Overview,
            tab => tab,
        };
        let permissions = (tab == DetailTab::Permissions).then(|| self.render_permissions(&id, cx));
        let tab_button = |which: DetailTab, id: &'static str, label: &'static str| {
            let selected = tab == which;
            div()
                .id(id)
                .test_support()
                .flex()
                .items_center()
                .h(ij_px(plugins.detail_tab_height(), cx))
                .px(ij_px(plugins.detail_tab_padding(), cx))
                .rounded(ij_radius(plugins.detail_tab_arc(), cx))
                .border(ij_px_f(1., cx))
                .map(|this| {
                    if selected {
                        this.bg(plugins.detail_tab_background())
                            .border_color(plugins.detail_tab_border_color())
                            .text_color(text.foreground())
                    } else {
                        this.border_color(IjColor::TRANSPARENT)
                            .text_color(text.foreground())
                    }
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.detail_tab = which;
                    cx.notify();
                }))
                .child(label)
        };
        let tabs = div()
            .flex()
            .flex_row()
            .items_center()
            .mt(ij_px(plugins.detail_row_gap(), cx))
            .child(tab_button(
                DetailTab::Overview,
                "plugin-detail-overview",
                "Overview",
            ))
            .child(tab_button(
                DetailTab::WhatsNew,
                "plugin-detail-whats-new",
                "What's New",
            ))
            .when(has_rules, |this| {
                this.child(tab_button(
                    DetailTab::Permissions,
                    "plugin-detail-permissions",
                    "Permissions",
                ))
            });

        let links = entry.as_ref().map(|entry| {
            let issues = entry.issues_url();
            let star = entry.repo_url();
            div()
                .flex()
                .flex_row()
                .gap(ij_px(plugins.meta_gap() * 2, cx))
                .child(
                    LinkLabel::new("plugin-detail-issues", "Issues")
                        .on_click(move |_, _, cx| cx.open_url(&issues)),
                )
                .child(
                    LinkLabel::new("plugin-detail-star", "Star on GitHub")
                        .on_click(move |_, _, cx| cx.open_url(&star)),
                )
        });

        let readme: Option<SharedString> = entry
            .as_ref()
            .and_then(|entry| entry.readme().map(str::to_owned))
            .or_else(|| {
                info.as_ref()
                    .map(|info| info.manifest().description().to_owned())
                    .filter(|description| !description.is_empty())
            })
            .or_else(|| entry.as_ref().map(|entry| entry.description().to_owned()))
            .map(SharedString::from);

        let capabilities = chosen
            .as_ref()
            .map(|version| version.capabilities().clone())
            .or_else(|| {
                info.as_ref()
                    .map(|info| info.manifest().capabilities().clone())
            })
            .map(|capabilities| capability_lines(&capabilities))
            .unwrap_or_default();
        let paragraph_gap =
            gpui_kit::rems(ij_px(settings.row_gap(), cx).as_f32() / window.rem_size().as_f32());

        let overview = div()
            .flex()
            .flex_col()
            .gap(ij_px(settings.row_gap() * 2, cx))
            .when_some(
                entry.as_ref().filter(|entry| !entry.tags().is_empty()),
                |this, entry| this.child(tag_row(entry.tags(), cx)),
            )
            .when_some(readme, |this, readme| {
                this.child(
                    TextView::markdown(SharedString::from(format!("plugin-readme-{id}")), readme)
                        .style(TextViewStyle::default().paragraph_gap(paragraph_gap))
                        // README images could come from anywhere; plugins
                        // reach the network only through the allowed hosts.
                        .image_source(|_| ImageSource::Custom(Arc::new(|_, _| None)))
                        .selectable(true),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(ij_px(settings.row_gap(), cx))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Capabilities"),
                    )
                    .child(
                        div()
                            .id("plugin-detail-capabilities")
                            .test_support()
                            .flex()
                            .flex_col()
                            .text_color(text.info_foreground())
                            .when(capabilities.is_empty(), |this| {
                                this.child("No access beyond its own package")
                            })
                            .children(capabilities.into_iter().map(|line| {
                                div().child(SharedString::from(format!("\u{2022} {line}")))
                            })),
                    ),
            )
            .children(links);

        // What's New: the releases, newest first, with their dates.
        let whats_new = div()
            .id("plugin-detail-releases")
            .test_support()
            .flex()
            .flex_col()
            .gap(ij_px(settings.row_gap(), cx))
            .children(
                entry
                    .iter()
                    .flat_map(|entry| entry.versions().iter())
                    .map(|version| {
                        let date = version
                            .published()
                            .and_then(|published| published.get(..10))
                            .map(str::to_owned);
                        div()
                            .flex()
                            .flex_row()
                            .gap(ij_px(plugins.meta_gap(), cx))
                            .child(SharedString::from(version.version().to_string()))
                            .when_some(date, |this, date| {
                                this.child(
                                    div()
                                        .text_color(text.info_foreground())
                                        .child(SharedString::from(date)),
                                )
                            })
                            .when(version.is_prerelease(), |this| {
                                this.child(
                                    div()
                                        .text_color(text.info_foreground())
                                        .child("Pre-release"),
                                )
                            })
                    }),
            )
            .when(entry.is_none(), |this| {
                this.text_color(text.info_foreground())
                    .child("No release history for a plugin outside the repository")
            });

        let insets = plugins.detail_insets();
        div()
            .id("plugins-detail")
            .test_support()
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.detail_scroll)
            .child(
                div()
                    .pt(ij_px(insets.top, cx))
                    .pl(ij_px(insets.left, cx))
                    .pr(ij_px(insets.right, cx))
                    .child(header)
                    .child(tabs),
            )
            .child(
                div()
                    .mt(ij_px(plugins.detail_tabs_bottom_gap(), cx))
                    .h(ij_px_f(1., cx))
                    .bg(plugins.divider_color()),
            )
            .child(
                div()
                    .pt(ij_px(plugins.detail_body_top_gap(), cx))
                    .pb(ij_px(settings.group_gap(), cx))
                    .pl(ij_px(insets.left, cx))
                    .pr(ij_px(insets.right, cx))
                    .map(|this| match tab {
                        DetailTab::Overview => this.child(overview),
                        DetailTab::WhatsNew => this.child(whats_new),
                        DetailTab::Permissions => this.children(permissions),
                    }),
            )
            .into_any_element()
    }

    fn permission_line(
        &self,
        id: &SharedString,
        message: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let plugins = *cx.ij_tokens().plugins();
        let review = id.clone();
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(ij_px(plugins.meta_gap(), cx))
            .child(warning_line("plugin-detail-permission", message, cx))
            .when_some(self.marketplace.clone(), |this, marketplace| {
                let manager = self.manager.clone();
                this.child(
                    LinkLabel::new("plugin-detail-review-permissions", "Review Permissions…")
                        .on_click(move |_, window, cx| {
                            let Some(info) = manager.read(cx).plugin(&review).cloned() else {
                                return;
                            };
                            let request = PermissionRequest::for_plugin(
                                review.clone(),
                                info.manifest().name().to_owned().into(),
                                info.manifest().capabilities().clone(),
                            );
                            open_permission_dialog(request, marketplace.clone(), window, cx);
                        }),
                )
            })
            .into_any_element()
    }

    /// The gear menu's "Install Plugin from Disk…": the platform file
    /// picker, then the install.
    fn pick_from_disk(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: true,
            multiple: false,
            prompt: Some("Install".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            this.update(cx, |this, cx| this.install_from_disk(path, cx))
                .ok();
        })
        .detach();
    }
}

impl Focusable for PluginsPage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for PluginsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_icons(cx);
        // A selection made before the index arrived gets its versions now.
        if self.versions.is_none()
            && let Some(id) = &self.selected
            && self
                .index(cx)
                .is_some_and(|index| index.plugin(id).is_some())
        {
            self.rebuild_versions(window, cx);
        }
        let settings = *cx.ij_tokens().settings();
        let plugins = *cx.ij_tokens().plugins();
        div()
            .id("settings-plugins")
            .test_support()
            .track_focus(&self.focus)
            .flex()
            .flex_row()
            .size_full()
            .bg(plugins.background())
            .child(
                // Half the page, up to `PLUGIN_LIST_DEFAULT_WIDTH`.
                div()
                    .flex_none()
                    .h_full()
                    .w(gpui_kit::relative(0.5))
                    .max_w(ij_px(plugins.list_width(), cx))
                    .min_w(ij_px(plugins.list_min_width(), cx))
                    .border_r(ij_px_f(1., cx))
                    .border_color(settings.divider_color())
                    .child(self.render_list(cx)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(self.render_detail(window, cx)),
            )
    }
}

/// The banner part of the page: the search field with its filter menu,
/// and the gear menu (`UnifiedPluginsSearchToolbar`).
#[derive(IntoElement)]
pub struct PluginsHeader {
    page: Entity<PluginsPage>,
}

impl PluginsHeader {
    pub fn new(page: Entity<PluginsPage>) -> Self {
        Self { page }
    }
}

/// The filter menu's sort orders, with the `/sortBy:` option each puts in
/// the search field.
fn sort_options() -> impl Iterator<Item = (&'static str, String)> {
    SortBy::ALL
        .into_iter()
        .map(|sort| (sort.label(), format!("/sortBy:{}", sort.keyword())))
}

impl RenderOnce for PluginsHeader {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let plugins = *cx.ij_tokens().plugins();
        let settings = *cx.ij_tokens().settings();
        let page = self.page.read(cx);
        let search = page.search.clone();
        let tags: Vec<String> = page
            .index(cx)
            .map(|index| {
                let mut tags: Vec<String> = index
                    .plugins()
                    .iter()
                    .flat_map(|plugin| plugin.tags().iter().cloned())
                    .collect();
                tags.sort();
                tags.dedup();
                tags
            })
            .unwrap_or_default();
        let filter_search = search.clone();
        let menu_page = self.page.downgrade();
        div()
            .flex()
            .flex_row()
            .items_center()
            .h_full()
            .gap(ij_px(settings.label_gap(), cx))
            .child(
                div()
                    .relative()
                    .w(ij_px(plugins.search_width(), cx))
                    .h(ij_px(settings.search_field_height(), cx))
                    .child(SearchField::new(&search))
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .right_0()
                            .flex()
                            .items_center()
                            .child(
                                ActionButton::new("plugins-filter", icons::general::FILTER)
                                    .tooltip("Sort and Filter")
                                    .popup_menu(move |menu, _, _| {
                                        let mut menu = menu.label("Sort By");
                                        for (label, option) in sort_options() {
                                            let search = filter_search.clone();
                                            menu = menu.item(PopupMenuItem::new(label).on_click(
                                                move |_, window, cx| {
                                                    set_option(&search, &option, window, cx)
                                                },
                                            ));
                                        }
                                        if !tags.is_empty() {
                                            menu = menu.separator().label("Tags");
                                        }
                                        for tag in &tags {
                                            let search = filter_search.clone();
                                            let option = format!("/tag:{tag}");
                                            menu = menu.item(
                                                PopupMenuItem::new(SharedString::from(tag.clone()))
                                                    .on_click(move |_, window, cx| {
                                                        set_option(&search, &option, window, cx)
                                                    }),
                                            );
                                        }
                                        menu
                                    }),
                            ),
                    ),
            )
            .child(
                ActionButton::new("plugins-gear", icons::general::SETTINGS)
                    .tooltip("Manage Repositories, Install from Disk, and Updates")
                    .popup_menu(move |menu, _, _| {
                        let disk = menu_page.clone();
                        let repositories = menu_page.clone();
                        let update = menu_page.clone();
                        menu.item(PopupMenuItem::new("Install Plugin from Disk…").on_click(
                            move |_, _, cx| {
                                disk.update(cx, |page, cx| page.pick_from_disk(cx)).ok();
                            },
                        ))
                        .item(PopupMenuItem::new("Manage Plugin Repositories…").on_click(
                            move |_, window, cx| {
                                let marketplace = repositories
                                    .upgrade()
                                    .and_then(|page| page.read(cx).marketplace.clone());
                                if let Some(marketplace) = marketplace {
                                    open_repository_dialog(marketplace, window, cx);
                                }
                            },
                        ))
                        .item(PopupMenuItem::new("Update All").on_click(move |_, _, cx| {
                            update.update(cx, |page, cx| page.update_all(cx)).ok();
                        }))
                    }),
            )
    }
}

/// Puts `option` (`/sortBy:name`, `/tag:lang`) in the search text,
/// replacing an option of the same kind, as the filter menu does.
fn set_option(search: &Entity<InputState>, option: &str, window: &mut Window, cx: &mut App) {
    let kind = option.split(':').next().unwrap_or(option);
    let current = search.read(cx).value().to_string();
    let mut words: Vec<&str> = current
        .split_whitespace()
        .filter(|word| !word.starts_with(&format!("{kind}:")))
        .collect();
    words.insert(0, option);
    let text = words.join(" ");
    search.update(cx, |search, cx| search.set_value(text, window, cx));
}

/// The count badge (`Counter.*`): updates on the Installed tab and the
/// Settings tree.
pub(crate) fn counter(count: usize, cx: &App) -> AnyElement {
    let plugins = *cx.ij_tokens().plugins();
    let insets = plugins.tag_insets();
    div()
        .flex_none()
        .px(ij_px(insets.left / 2 + 1, cx))
        .rounded_full()
        .bg(plugins.counter_background())
        .text_color(plugins.counter_foreground())
        .text_size(ui_font(plugins.meta_font_delta(), cx))
        .child(SharedString::from(count.to_string()))
        .into_any_element()
}

fn verified_badge(cx: &App) -> AnyElement {
    div()
        .id("plugin-verified")
        .flex_none()
        .text_color(cx.ij_tokens().plugins().verified_foreground())
        .child(IjIcon::new(icons::code_with_me::CWM_VERIFIED).size(IconSize::Small))
        .tooltip(|window, cx| ij_ui::IjTooltip::new("Verified publisher").build(window, cx))
        .into_any_element()
}

/// An icon and a number of the metadata line.
fn metric(icon: ij_assets::IconKey, value: String, cx: &App) -> gpui_kit::Div {
    div()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap(ij_px(cx.ij_tokens().plugins().list_line_gap() / 2, cx))
        .child(IjIcon::new(icon).size(IconSize::XSmall))
        .child(SharedString::from(value))
}

/// The stars of a rating and what follows them. Nothing is drawn for a
/// plugin nobody rated.
fn rating_stars(
    id: SharedString,
    rating: MarketplaceRating,
    after: String,
    cx: &App,
) -> AnyElement {
    div()
        .id(ElementId::from(id))
        .test_support()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap(ij_px(cx.ij_tokens().plugins().list_line_gap(), cx))
        .child(RatingStars::new(rating.average))
        .child(SharedString::from(after))
        .into_any_element()
}

/// A list row's second line: installs, the rating's stars with how many
/// rated, and the version or the vendor.
fn meta_line(
    id: &SharedString,
    installs: Option<u64>,
    rating: Option<MarketplaceRating>,
    version: Option<SharedString>,
    cx: &App,
) -> AnyElement {
    let plugins = *cx.ij_tokens().plugins();
    let text = *cx.ij_tokens().text();
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(ij_px(plugins.meta_gap(), cx))
        .overflow_hidden()
        .text_size(ui_font(plugins.meta_font_delta(), cx))
        .text_color(text.info_foreground())
        .whitespace_nowrap()
        .when_some(installs, |this, installs| {
            this.child(metric(
                icons::general::DOWNLOAD,
                compact_count(installs),
                cx,
            ))
        })
        .when_some(rating, |this, rating| {
            this.child(rating_stars(
                format!("plugin-row-rating-{id}").into(),
                rating,
                format!("({})", compact_count(rating.count)),
                cx,
            ))
        })
        .when_some(version, |this, version| {
            this.child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(version),
            )
        })
        .into_any_element()
}

/// The line under the detail pane's name: the rating's stars, its average
/// and how many rated, then the installs.
fn detail_metrics(plugin: &MarketplacePlugin, cx: &App) -> AnyElement {
    let plugins = *cx.ij_tokens().plugins();
    let text = *cx.ij_tokens().text();
    div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_x(ij_px(plugins.meta_gap() * 2, cx))
        .text_size(ui_font(plugins.meta_font_delta(), cx))
        .text_color(text.info_foreground())
        .whitespace_nowrap()
        .when_some(plugin.rating(), |this, rating| {
            let raters = match rating.count {
                1 => "1 rating".to_owned(),
                count => format!("{} ratings", compact_count(count)),
            };
            this.child(rating_stars(
                "plugin-detail-rating".into(),
                rating,
                format!("{} \u{b7} {raters}", rating_text(rating.average)),
                cx,
            ))
        })
        .child(
            metric(
                icons::general::DOWNLOAD,
                match plugin.installs() {
                    1 => "1 install".to_owned(),
                    installs => format!("{} installs", compact_count(installs)),
                },
                cx,
            )
            .id("plugin-detail-installs")
            .test_support(),
        )
        .into_any_element()
}

/// "Built by release.yml at 0123abc": the workflow file and the short
/// commit of the CI run that published a release.
fn built_by(provenance: &MarketplaceProvenance) -> String {
    // `owner/name/.github/workflows/release.yml@refs/tags/v1.0.0`.
    let workflow = provenance
        .workflow
        .split('@')
        .next()
        .and_then(|path| path.rsplit('/').next())
        .filter(|file| !file.is_empty())
        .unwrap_or(&provenance.repo);
    let commit = provenance.commit.get(..7).unwrap_or(&provenance.commit);
    format!("Built by {workflow} at {commit}")
}

/// "Unsigned repository": the index of a repository the user chose carries
/// no signature by a key this build trusts.
fn unsigned_notice(cx: &App) -> AnyElement {
    let plugins = *cx.ij_tokens().plugins();
    let insets = plugins.section_header_insets();
    div()
        .id("plugins-unsigned-repository")
        .test_support()
        .flex()
        .flex_row()
        .items_center()
        .pt(ij_px(insets.top, cx))
        .pl(ij_px(insets.left, cx))
        .pr(ij_px(insets.right, cx))
        .gap(ij_px(plugins.list_line_gap(), cx))
        .text_size(ui_font(plugins.meta_font_delta(), cx))
        .text_color(plugins.warning_foreground())
        .child(IjIcon::new(icons::status::WARNING).size(IconSize::XSmall))
        .child("Unsigned repository")
        .tooltip(|window, cx| {
            ij_ui::IjTooltip::new(
                "This repository does not sign its plugin list. Downloads are still checked \
                 against the list.",
            )
            .build(window, cx)
        })
        .into_any_element()
}

fn tag_row(tags: &[String], cx: &App) -> AnyElement {
    let plugins = *cx.ij_tokens().plugins();
    let insets = plugins.tag_insets();
    div()
        .flex()
        .flex_row()
        .flex_wrap()
        .gap(ij_px(plugins.list_line_gap(), cx))
        .children(tags.iter().map(|tag| {
            div()
                .pt(ij_px(insets.top, cx))
                .pb(ij_px(insets.bottom, cx))
                .pl(ij_px(insets.left, cx))
                .pr(ij_px(insets.right, cx))
                .rounded(ij_radius(plugins.tag_arc(), cx))
                .bg(plugins.tag_background())
                .text_color(plugins.tag_foreground())
                .text_size(ui_font(plugins.meta_font_delta(), cx))
                .child(SharedString::from(tag.clone()))
        }))
        .into_any_element()
}

fn warning_line(id: &'static str, message: &'static str, cx: &App) -> AnyElement {
    let plugins = *cx.ij_tokens().plugins();
    div()
        .id(id)
        .test_support()
        .flex()
        .flex_row()
        .items_start()
        .gap(ij_px(plugins.list_line_gap(), cx))
        .text_color(plugins.warning_foreground())
        .child(IjIcon::new(icons::status::WARNING))
        .child(div().flex_1().min_w_0().child(message))
        .into_any_element()
}

/// `1234` as `1.2K`, as IntelliJ's download counts are written.
fn compact_count(value: u64) -> String {
    match value {
        0..1_000 => value.to_string(),
        1_000..1_000_000 => format!("{:.1}K", value as f64 / 1_000.0).replace(".0K", "K"),
        _ => format!("{:.1}M", value as f64 / 1_000_000.0).replace(".0M", "M"),
    }
}

type ClickHandler = Box<dyn Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static>;

/// The filled blue Update button of the plugin list and detail pane
/// (`UpdateButton`).
#[derive(IntoElement)]
struct PluginButton {
    id: ElementId,
    label: SharedString,
    on_click: Option<ClickHandler>,
}

impl PluginButton {
    fn update(id: impl Into<SharedString>) -> Self {
        Self {
            id: ElementId::from(id.into()),
            label: "Update".into(),
            on_click: None,
        }
    }

    fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = label.into();
        self
    }

    fn on_click(
        mut self,
        handler: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for PluginButton {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let plugins = *cx.ij_tokens().plugins();
        let button = *cx.ij_tokens().button();
        let margin = cx.ij_tokens().vcs().push_button_insets();
        let on_click = self.on_click;
        BaseButton::new(self.id)
            .accessibility_label(self.label.clone())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .h(ij_px(button.minimum_size().height, cx))
            .pl(ij_px(margin.left, cx))
            .pr(ij_px(margin.right, cx))
            .rounded(ij_radius(button.arc(), cx))
            .border_1()
            .border_color(plugins.update_border_color())
            .bg(plugins.update_background())
            .text_color(plugins.update_foreground())
            .text_size(ui_font(0, cx))
            .whitespace_nowrap()
            .on_click(move |event, window, cx| {
                cx.stop_propagation();
                if let Some(handler) = &on_click {
                    handler(event, window, cx);
                }
            })
            .child(self.label)
    }
}

#[cfg(test)]
mod tests {
    use super::{MarketplaceProvenance, built_by, compact_count, sort_options};

    #[test]
    fn the_sort_options_are_the_index_s_orders() {
        let options: Vec<(&str, String)> = sort_options().collect();
        assert_eq!(
            options,
            [
                ("Rating", "/sortBy:rating".to_owned()),
                ("Installs", "/sortBy:installs".to_owned()),
                ("Name", "/sortBy:name".to_owned()),
                ("Updated", "/sortBy:updated".to_owned()),
            ]
        );
    }

    #[test]
    fn provenance_names_the_workflow_file_and_the_short_commit() {
        let provenance = MarketplaceProvenance {
            repo: "o/a".into(),
            workflow: "o/a/.github/workflows/release.yml@refs/tags/v1.0.0".into(),
            commit: "0123456789abcdef0123456789abcdef01234567".into(),
            run_url: "https://github.com/o/a/actions/runs/1".into(),
        };
        assert_eq!(built_by(&provenance), "Built by release.yml at 0123456");
        let odd = MarketplaceProvenance {
            workflow: String::new(),
            commit: "abc".into(),
            ..provenance
        };
        assert_eq!(built_by(&odd), "Built by o/a at abc");
    }

    #[test]
    fn counts_are_compact() {
        assert_eq!(compact_count(999), "999");
        assert_eq!(compact_count(1_000), "1K");
        assert_eq!(compact_count(12_345), "12.3K");
        assert_eq!(compact_count(2_000_000), "2M");
    }
}
