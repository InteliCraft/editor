//! Settings › Plugins: IntelliJ's `PluginManagerConfigurable`. The banner
//! carries the Marketplace and Installed tabs and the gear menu
//! ([`PluginsHeader`]); the page is the searchable plugin list beside the
//! selected plugin's details ([`PluginsPage`]).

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
use ij_ui::{ActionButton, CheckBox, LinkLabel, PushButton, SearchField};
use plugin_host::marketplace::{
    Marketplace, MarketplaceIndex, MarketplacePlugin, MarketplaceVersion, Operation, SearchQuery,
    SortBy,
};
use plugin_host::{PermissionGrant, PermissionRequest, PluginManager, PluginStatus};
use semver::Version;

use crate::plugin_dialogs::{capability_lines, open_permission_dialog, open_repository_dialog};
use crate::plugins::slot;
use crate::widgets::ui_font;

/// The two tabs of the page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PluginsTab {
    /// Plugins of the repository.
    #[default]
    Marketplace,
    /// Plugins on this machine.
    Installed,
}

impl PluginsTab {
    fn title(self) -> &'static str {
        match self {
            Self::Marketplace => "Marketplace",
            Self::Installed => "Installed",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Marketplace => "plugins-tab-marketplace",
            Self::Installed => "plugins-tab-installed",
        }
    }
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
    stars: Option<u64>,
    downloads: Option<u64>,
    version: Option<SharedString>,
    dimmed: bool,
    control: RowControl,
}

/// A titled group of rows.
struct Section {
    title: SharedString,
    rows: Vec<Row>,
    update_all: bool,
}

/// The Plugins page.
pub struct PluginsPage {
    manager: Entity<PluginManager>,
    marketplace: Option<Entity<Marketplace>>,
    tab: PluginsTab,
    search: Entity<InputState>,
    selected: Option<SharedString>,
    versions: Option<Entity<SelectState<Vec<SharedString>>>>,
    show_prereleases: bool,
    enable_errors: HashMap<SharedString, SharedString>,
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
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Type / to see options"));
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
        let tab = if slot.marketplace.is_some() {
            PluginsTab::Marketplace
        } else {
            PluginsTab::Installed
        };
        Some(Self {
            manager: slot.manager,
            marketplace: slot.marketplace,
            tab,
            search,
            selected: None,
            versions: None,
            show_prereleases: false,
            enable_errors: HashMap::new(),
            icons: HashMap::new(),
            icons_of: None,
            list_scroll: ScrollHandle::new(),
            detail_scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        })
    }

    /// The tab shown.
    pub fn tab(&self) -> PluginsTab {
        self.tab
    }

    /// Shows `tab`.
    pub fn select_tab(&mut self, tab: PluginsTab, cx: &mut Context<Self>) {
        if self.tab != tab {
            self.tab = tab;
            self.list_scroll.set_offset(Default::default());
            cx.notify();
        }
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
            self.detail_scroll.set_offset(Default::default());
            self.rebuild_versions(window, cx);
        }
        cx.notify();
    }

    /// The ids the list shows, top to bottom.
    pub fn visible_ids(&self, cx: &App) -> Vec<SharedString> {
        self.sections(cx)
            .into_iter()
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

    fn sections(&self, cx: &App) -> Vec<Section> {
        let query = self.query(cx);
        match self.tab {
            PluginsTab::Marketplace => self.marketplace_sections(&query, cx),
            PluginsTab::Installed => self.installed_sections(&query, cx),
        }
    }

    fn marketplace_sections(&self, query: &SearchQuery, cx: &App) -> Vec<Section> {
        let Some(index) = self.index(cx) else {
            return Vec::new();
        };
        let manager = self.manager.read(cx);
        let rows: Vec<Row> = index
            .search(query)
            .into_iter()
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
                    stars: Some(plugin.stars()),
                    downloads: Some(plugin.downloads()),
                    version: None,
                    dimmed: false,
                    control,
                }
            })
            .collect();
        let searching = !query.text().is_empty() || !query.tags().is_empty();
        let title: SharedString = if searching {
            format!("Search Results ({})", rows.len()).into()
        } else {
            match query.sort_by() {
                SortBy::Stars => "Top Rated".into(),
                SortBy::Downloads => "Top Downloads".into(),
                SortBy::Name => "All Plugins".into(),
                SortBy::Updated => "New and Updated".into(),
            }
        };
        vec![Section {
            title,
            rows,
            update_all: false,
        }]
    }

    fn installed_sections(&self, query: &SearchQuery, cx: &App) -> Vec<Section> {
        let manager = self.manager.read(cx);
        let index = self.index(cx);
        let mut downloaded = Vec::new();
        let mut development = Vec::new();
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
            let row = Row {
                id: info.id().to_owned().into(),
                name: manifest.name().to_owned().into(),
                verified: entry.as_ref().is_some_and(MarketplacePlugin::is_verified),
                stars: None,
                downloads: None,
                version: Some(manifest.version().to_string().into()),
                dimmed: !manager.is_enabled_by_user(info.id()),
                control,
            };
            if manager.is_installed(info.id()) {
                downloaded.push(row);
            } else {
                development.push(row);
            }
        }
        let mut sections = Vec::new();
        if !downloaded.is_empty() {
            sections.push(Section {
                title: format!("Downloaded ({})", downloaded.len()).into(),
                rows: downloaded,
                update_all: updates > 0,
            });
        }
        if !development.is_empty() {
            sections.push(Section {
                title: format!("Development ({})", development.len()).into(),
                rows: development,
                update_all: false,
            });
        }
        sections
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
        let status: Option<(SharedString, IjColor)> = match (self.tab, marketplace) {
            (PluginsTab::Marketplace, None) => Some((
                "The marketplace is not available".into(),
                text.info_foreground(),
            )),
            (PluginsTab::Marketplace, Some(marketplace)) if marketplace.index().is_none() => {
                match marketplace.load_error() {
                    Some(error) => Some((error.clone(), text.error_foreground())),
                    None => Some(("Loading plugins…".into(), text.info_foreground())),
                }
            }
            _ if sections.iter().all(|section| section.rows.is_empty()) => Some((
                match self.tab {
                    PluginsTab::Marketplace => "Nothing found".into(),
                    PluginsTab::Installed => "No plugins installed".into(),
                },
                text.info_foreground(),
            )),
            _ => None,
        };
        let insets = settings.search_insets();
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(
                div()
                    .flex_none()
                    .pt(ij_px(insets.top, cx))
                    .pb(ij_px(insets.bottom, cx))
                    .pl(ij_px(insets.left, cx))
                    .pr(ij_px(insets.right, cx))
                    .border_b(ij_px_f(1., cx))
                    .border_color(settings.divider_color())
                    .child(
                        div()
                            .h(ij_px(settings.search_field_height(), cx))
                            .child(SearchField::new(&self.search)),
                    ),
            )
            .child(
                div()
                    .id("plugins-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.list_scroll)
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
                    .children(
                        sections
                            .into_iter()
                            .filter(|s| !s.rows.is_empty())
                            .map(|section| {
                                let header = div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .h(ij_px(plugins.section_header_height(), cx))
                                    .px(ij_px(plugins.list_row_insets().left, cx))
                                    .bg(plugins.section_header_background())
                                    .text_color(plugins.section_header_foreground())
                                    .child(div().flex_1().child(section.title.clone()))
                                    .when(section.update_all, |this| {
                                        this.child(
                                            LinkLabel::new("plugins-update-all-link", "Update All")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.update_all(cx)
                                                })),
                                        )
                                    });
                                div().flex().flex_col().child(header).children(
                                    section.rows.into_iter().map(|row| self.render_row(row, cx)),
                                )
                            }),
                    ),
            )
            .into_any_element()
    }

    fn render_row(&self, row: Row, cx: &mut Context<Self>) -> AnyElement {
        let plugins = *cx.ij_tokens().plugins();
        let text = *cx.ij_tokens().text();
        let insets = plugins.list_row_insets();
        let selected = self.selected.as_ref() == Some(&row.id);
        let id = row.id.clone();
        let select_id = id.clone();
        let name_color = if row.dimmed {
            plugins.disabled_foreground()
        } else {
            text.foreground()
        };
        div()
            .id(ElementId::from(SharedString::from(format!(
                "plugin-row-{id}"
            ))))
            .test_support()
            .flex()
            .flex_row()
            .items_center()
            .gap(ij_px(plugins.list_row_gap(), cx))
            .pt(ij_px(insets.top, cx))
            .pb(ij_px(insets.bottom, cx))
            .pl(ij_px(insets.left, cx))
            .pr(ij_px(insets.right, cx))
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
                    .child(meta_line(row.stars, row.downloads, row.version.clone(), cx)),
            )
            .child(self.render_control(&id, row.control, cx))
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
            RowControl::Install => PluginButton::install(format!("plugin-install-{id}"))
                .on_click(cx.listener(move |this, _, _, cx| this.install(&target, cx)))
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
            RowControl::Enabled(enabled) => CheckBox::new(ElementId::from(SharedString::from(
                format!("plugin-enabled-{id}"),
            )))
            .checked(enabled)
            .on_click({
                let view = cx.entity().downgrade();
                move |checked, _, cx| {
                    let checked = *checked;
                    view.update(cx, |this, cx| this.set_enabled(&target, checked, cx))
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
        let dimmed = info.is_some() && !manager.is_enabled_by_user(&id);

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
                    PluginButton::install("plugin-detail-install")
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

        let header = div()
            .flex()
            .flex_row()
            .gap(ij_px(plugins.list_row_gap() * 2, cx))
            .child(self.logo(&id, plugins.detail_icon_size(), dimmed, cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(ij_px(settings.row_gap(), cx))
                    .when_some(
                        entry.as_ref().filter(|entry| !entry.tags().is_empty()),
                        |this, entry| this.child(tag_row(entry.tags(), cx)),
                    )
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
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(name.clone()),
                            )
                            .when(
                                entry.as_ref().is_some_and(MarketplacePlugin::is_verified),
                                |this| this.child(verified_badge(cx)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap(ij_px(settings.button_gap(), cx))
                            .when_some(self.versions.clone(), |this, versions| {
                                this.child(
                                    div()
                                        .flex_none()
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
                                )
                            })
                            .children(install_button)
                            .when(info.is_some(), |this| {
                                let enabled = manager.is_enabled_by_user(&id);
                                let toggle = id.clone();
                                let remove = id.clone();
                                this.child(
                                    PushButton::new(
                                        "plugin-detail-enable",
                                        if enabled { "Disable" } else { "Enable" },
                                    )
                                    .disabled(operation.is_some())
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            this.set_enabled(&toggle, !enabled, cx)
                                        },
                                    )),
                                )
                                .when(installed_here, |this| {
                                    this.child(
                                        PushButton::new("plugin-detail-uninstall", "Uninstall")
                                            .disabled(operation.is_some())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.uninstall(&remove, cx)
                                            })),
                                    )
                                })
                            }),
                    )
                    .child(meta_line(
                        entry.as_ref().map(MarketplacePlugin::stars),
                        entry.as_ref().map(MarketplacePlugin::downloads),
                        installed_version
                            .as_ref()
                            .map(|version| SharedString::from(format!("Installed {version}")))
                            .or_else(|| {
                                chosen
                                    .as_ref()
                                    .map(|version| version.version().to_string().into())
                            }),
                        cx,
                    ))
                    .when_some(error, |this, error| {
                        this.child(
                            div()
                                .id("plugin-detail-error")
                                .test_support()
                                .text_color(text.error_foreground())
                                .child(error),
                        )
                    })
                    .when(
                        chosen
                            .as_ref()
                            .is_some_and(|version| !version.is_attested()),
                        |this| {
                            this.child(warning_line(
                            "plugin-detail-unverified",
                            "Unverified build: GitHub has no build attestation for this release",
                            cx,
                        ))
                        },
                    )
                    .when(needs_permission || denied, |this| {
                        let message = if denied {
                            "Not allowed to run programs."
                        } else {
                            "Runs without permission to start programs until you allow it."
                        };
                        this.child(self.permission_line(&id, message, cx))
                    }),
            );

        let links = entry.as_ref().map(|entry| {
            let repo = entry.homepage();
            let issues = entry.issues_url();
            let star = entry.repo_url();
            div()
                .flex()
                .flex_row()
                .gap(ij_px(plugins.meta_gap() * 2, cx))
                .child(
                    LinkLabel::new("plugin-detail-repo", "Repository")
                        .on_click(move |_, _, cx| cx.open_url(&repo)),
                )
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

        div()
            .id("plugins-detail")
            .test_support()
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.detail_scroll)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(ij_px(settings.row_gap() * 2, cx))
                    .pt(ij_px(plugins.detail_insets().top, cx))
                    .pb(ij_px(settings.group_gap(), cx))
                    .pl(ij_px(plugins.detail_insets().left, cx))
                    .pr(ij_px(plugins.detail_insets().right, cx))
                    .child(header)
                    .children(links)
                    .child(div().h(ij_px_f(1., cx)).bg(settings.divider_color()))
                    .when_some(readme, |this, readme| {
                        this.child(
                            TextView::markdown(
                                SharedString::from(format!("plugin-readme-{id}")),
                                readme,
                            )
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
                    ),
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
                div()
                    .flex_none()
                    .h_full()
                    .w(gpui_kit::relative(plugins.list_proportion()))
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

/// The banner part of the page: the tabs and the gear menu.
#[derive(IntoElement)]
pub struct PluginsHeader {
    page: Entity<PluginsPage>,
}

impl PluginsHeader {
    pub fn new(page: Entity<PluginsPage>) -> Self {
        Self { page }
    }
}

impl RenderOnce for PluginsHeader {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let plugins = *cx.ij_tokens().plugins();
        let settings = *cx.ij_tokens().settings();
        let text = *cx.ij_tokens().text();
        let page = self.page.read(cx);
        let current = page.tab;
        let has_marketplace = page.marketplace.is_some();
        let updates = crate::plugins::update_count(cx);
        let tabs = [PluginsTab::Marketplace, PluginsTab::Installed]
            .into_iter()
            .filter(|tab| has_marketplace || *tab == PluginsTab::Installed)
            .map(|tab| {
                let selected = tab == current;
                let target = self.page.clone();
                div()
                    .id(tab.id())
                    .test_support()
                    .flex()
                    .flex_row()
                    .items_center()
                    .h_full()
                    .px(ij_px(plugins.tab_padding(), cx))
                    .gap(ij_px(plugins.list_line_gap(), cx))
                    .border_b(ij_px(plugins.tab_underline_height(), cx))
                    .border_color(if selected {
                        plugins.tab_underline_color()
                    } else {
                        IjColor::TRANSPARENT
                    })
                    .text_color(text.foreground())
                    .on_click(move |_, _, cx| {
                        target.update(cx, |page, cx| page.select_tab(tab, cx));
                    })
                    .child(tab.title())
                    .when(tab == PluginsTab::Installed && updates > 0, |this| {
                        this.child(counter(updates, cx))
                    })
            });
        let menu_page = self.page.downgrade();
        div()
            .flex()
            .flex_row()
            .items_center()
            .h_full()
            .gap(ij_px(settings.label_gap(), cx))
            .children(tabs)
            .child(div().w(ij_px(settings.label_gap(), cx)))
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

fn meta_line(
    stars: Option<u64>,
    downloads: Option<u64>,
    version: Option<SharedString>,
    cx: &App,
) -> AnyElement {
    let plugins = *cx.ij_tokens().plugins();
    let text = *cx.ij_tokens().text();
    let item = |icon, value: String| {
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(ij_px(plugins.list_line_gap() / 2, cx))
            .child(IjIcon::new(icon).size(IconSize::XSmall))
            .child(SharedString::from(value))
    };
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(ij_px(plugins.meta_gap(), cx))
        .text_size(ui_font(plugins.meta_font_delta(), cx))
        .text_color(text.info_foreground())
        .whitespace_nowrap()
        .when_some(downloads, |this, downloads| {
            this.child(item(icons::general::DOWNLOAD, compact_count(downloads)))
        })
        .when_some(stars, |this, stars| {
            this.child(item(icons::nodes::STAR, compact_count(stars)))
        })
        .when_some(version, |this, version| this.child(version))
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

/// The Install (outlined green) and Update (filled blue) buttons of the
/// plugin list and detail header (`InstallButton`, `UpdateButton`).
#[derive(IntoElement)]
struct PluginButton {
    id: ElementId,
    label: SharedString,
    update: bool,
    on_click: Option<ClickHandler>,
}

impl PluginButton {
    fn install(id: impl Into<SharedString>) -> Self {
        Self {
            id: ElementId::from(id.into()),
            label: "Install".into(),
            update: false,
            on_click: None,
        }
    }

    fn update(id: impl Into<SharedString>) -> Self {
        Self {
            id: ElementId::from(id.into()),
            label: "Update".into(),
            update: true,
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
        let (background, foreground, border) = if self.update {
            (
                plugins.update_background(),
                plugins.update_foreground(),
                plugins.update_border_color(),
            )
        } else {
            (
                IjColor::TRANSPARENT,
                plugins.install_foreground(),
                plugins.install_border_color(),
            )
        };
        let fill = (!self.update).then_some((
            plugins.install_fill_background(),
            plugins.install_fill_foreground(),
        ));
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
            .border_color(border)
            .bg(background)
            .text_color(foreground)
            .text_size(ui_font(0, cx))
            .whitespace_nowrap()
            .when_some(fill, |this, (fill_bg, fill_fg)| {
                this.hover(move |style| style.bg(fill_bg).text_color(fill_fg))
            })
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
    use super::compact_count;

    #[test]
    fn counts_are_compact() {
        assert_eq!(compact_count(999), "999");
        assert_eq!(compact_count(1_000), "1K");
        assert_eq!(compact_count(12_345), "12.3K");
        assert_eq!(compact_count(2_000_000), "2M");
    }
}
