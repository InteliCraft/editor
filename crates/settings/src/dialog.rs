//! [`SettingsDialog`]: the Settings dialog view.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;

use actions::RunAction;
use gpui_kit::base::Button as BaseButton;
use gpui_kit::component::dialog::DialogId;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::{IndexPath, Theme, WindowExt as _};
use gpui_kit::prelude::*;
use gpui_kit::{
    Action as _, AnyElement, App, Context, Entity, FocusHandle, Focusable, FontWeight,
    HighlightStyle, IntoElement, SharedString, StyledText, Subscription, TestSupportExt as _,
    Window, div,
};
use ij_assets::{IconSize, IjIcon, icons};
use ij_theme::tokens::UI_FONT_SIZE;
use ij_theme::{ActiveIjTheme as _, ij_px, ij_px_f, ij_radius};
use ij_ui::{ActionButton, SearchField};

use crate::keymap::KeymapPanel;
use crate::page::{ROOTS, SettingsPage};
use crate::plugin_settings::PluginSettingsState;
use crate::plugins_page::{PluginsHeader, PluginsPage, counter};
use crate::store::{SettingsStore, UserSettings, apply_settings};
use crate::widgets::{PushButton, group_title, ui_font};

/// The key context of the dialog.
pub const KEY_CONTEXT: &str = "SettingsDialog";

/// The UI font sizes the Appearance page offers.
pub(crate) const UI_FONT_SIZES: [u32; 12] = [10, 11, 12, 13, 14, 15, 16, 18, 20, 22, 24, 28];

pub(crate) type TextSelect = SelectState<Vec<SharedString>>;

/// What a text field writes into the pending settings.
type InputApply = Rc<dyn Fn(&mut UserSettings, &str)>;
/// What picking the item at an index of a combo box writes.
type ChoiceApply = Rc<dyn Fn(&mut UserSettings, usize)>;

/// A combo box of a page and what picking an item does.
pub(crate) struct Choice {
    pub(crate) select: Entity<TextSelect>,
    apply: ChoiceApply,
}

/// One visible row of the settings tree.
struct TreeLine {
    page: SettingsPage,
    depth: usize,
    matches: Vec<Range<usize>>,
}

/// The Settings dialog: a searchable tree on the left, the selected page
/// under its breadcrumb on the right, and OK / Cancel / Apply.
///
/// The view is the dialog's 900×700 content; [`crate::open_settings`] hosts
/// it in an overlay with a title bar. Changes stay pending until Apply or
/// OK; Cancel and Escape drop them.
pub struct SettingsDialog {
    focus: FocusHandle,
    search: Entity<InputState>,
    page: SettingsPage,
    expanded: HashSet<SettingsPage>,
    pub(crate) pending: UserSettings,
    pub(crate) backup_message: Option<SharedString>,
    pub(crate) theme_select: Entity<TextSelect>,
    pub(crate) ui_size_select: Entity<TextSelect>,
    pub(crate) pinned: bool,
    back: Vec<SettingsPage>,
    forward: Vec<SettingsPage>,
    font_select: Entity<TextSelect>,
    font_size: Entity<InputState>,
    line_height: Entity<InputState>,
    keymap_panel: Entity<KeymapPanel>,
    plugins_page: Option<Entity<PluginsPage>>,
    pub(crate) server_panel: Option<Entity<crate::language_servers::ProjectServers>>,
    /// Tools > <plugin name> pages.
    pub(crate) plugin_settings: PluginSettingsState,
    /// The text fields of the feature pages, by element id.
    inputs: HashMap<SharedString, (Entity<InputState>, InputApply)>,
    /// The combo boxes of the feature pages, by element id.
    choices: HashMap<SharedString, Choice>,
    /// Advanced Settings: the plugin repository's index URL, applied to the
    /// marketplace (which keeps it with the plugins).
    pub(crate) index_url: Option<String>,
    /// Updates: the AppImage's two check boxes, applied to its updater
    /// (which keeps them with its state). `None` when Intelicraft does not
    /// update itself.
    pub(crate) pending_updates: Option<crate::updates::PendingUpdates>,
    /// Advanced Settings' search field.
    pub(crate) advanced_search: Option<Entity<InputState>>,
    dialog: Option<DialogId>,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for SettingsDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn index_of(items: &[SharedString], value: &str) -> Option<IndexPath> {
    items
        .iter()
        .position(|item| item.as_ref() == value)
        .map(IndexPath::new)
}

fn font_size_value(text: &str) -> Option<f32> {
    text.trim()
        .parse::<f32>()
        .ok()
        .filter(|n| (1.0..=288.0).contains(n))
}

fn line_height_value(text: &str) -> Option<f32> {
    text.trim()
        .parse::<f32>()
        .ok()
        .filter(|n| (0.6..=3.0).contains(n))
}

fn number_text(value: f32) -> SharedString {
    value.to_string().into()
}

impl SettingsDialog {
    /// The dialog on `page`, with the settings in effect.
    pub fn new(page: SettingsPage, window: &mut Window, cx: &mut Context<Self>) -> Self {
        crate::nodejs::reset(cx);
        let pending = cx
            .try_global::<SettingsStore>()
            .map(|store| store.settings().clone())
            .unwrap_or_default();

        let search = cx.new(|cx| InputState::new(window, cx));
        // The built-in themes, then the plugins'.
        let themes: Vec<SharedString> = ij_theme::themes(cx)
            .iter()
            .map(|theme| SharedString::from(theme.id().to_owned()))
            .collect();
        // The chosen theme, or, when it is a plugin's that is gone (its
        // plugin removed or disabled), the theme that took over: the combo
        // box is never empty. The setting keeps the choice until the user
        // picks another, so the theme applies again when its plugin is back.
        let theme_index = index_of(&themes, &pending.appearance.theme)
            .or_else(|| index_of(&themes, cx.ij_theme().id()));
        let theme_select = cx.new(|cx| SelectState::new(themes, theme_index, window, cx));

        let sizes: Vec<SharedString> = UI_FONT_SIZES
            .iter()
            .map(|size| SharedString::from(size.to_string()))
            .collect();
        let size_index = UI_FONT_SIZES
            .iter()
            .enumerate()
            .min_by_key(|(_, size)| (**size as f32 - pending.appearance.ui_font_size).abs() as u32)
            .map(|(index, _)| IndexPath::new(index));
        let ui_size_select = cx.new(|cx| SelectState::new(sizes, size_index, window, cx));

        let mut fonts: Vec<SharedString> = vec![ij_assets::EDITOR_FONT_FAMILY.into()];
        let mut system = cx.text_system().all_font_names();
        system.sort();
        system.dedup();
        fonts.extend(
            system
                .into_iter()
                .filter(|name| name != ij_assets::EDITOR_FONT_FAMILY && !name.starts_with('.'))
                .map(SharedString::from),
        );
        if !fonts.iter().any(|f| *f == pending.editor.font_family) {
            fonts.push(pending.editor.font_family.clone().into());
        }
        let font_index = index_of(&fonts, &pending.editor.font_family);
        let font_select = cx.new(|cx| SelectState::new(fonts, font_index, window, cx));

        let font_size = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            input.set_value(number_text(pending.editor.font_size), window, cx);
            input
        });
        let line_height = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            input.set_value(number_text(pending.editor.line_height), window, cx);
            input
        });
        let keymap_panel = cx.new(|cx| KeymapPanel::new(window, cx));

        let subscriptions = vec![
            cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
                if let InputEvent::Change = event {
                    this.search_changed(cx);
                }
            }),
            cx.subscribe(
                &theme_select,
                |this, _, event: &SelectEvent<Vec<SharedString>>, cx| {
                    let SelectEvent::Confirm(Some(theme)) = event else {
                        return;
                    };
                    this.pending.appearance.theme = theme.to_string();
                    cx.notify();
                },
            ),
            cx.subscribe(
                &ui_size_select,
                |this, _, event: &SelectEvent<Vec<SharedString>>, cx| {
                    let SelectEvent::Confirm(Some(size)) = event else {
                        return;
                    };
                    if let Ok(size) = size.parse::<f32>() {
                        this.pending.appearance.ui_font_size = size;
                        cx.notify();
                    }
                },
            ),
            cx.subscribe(
                &font_select,
                |this, _, event: &SelectEvent<Vec<SharedString>>, cx| {
                    let SelectEvent::Confirm(Some(font)) = event else {
                        return;
                    };
                    this.pending.editor.font_family = font.to_string();
                    cx.notify();
                },
            ),
            cx.subscribe(&font_size, |this, input, event: &InputEvent, cx| {
                if let InputEvent::Change = event {
                    if let Some(size) = font_size_value(&input.read(cx).value()) {
                        this.pending.editor.font_size = size;
                    }
                    cx.notify();
                }
            }),
            cx.subscribe(&line_height, |this, input, event: &InputEvent, cx| {
                if let InputEvent::Change = event {
                    if let Some(height) = line_height_value(&input.read(cx).value()) {
                        this.pending.editor.line_height = height;
                    }
                    cx.notify();
                }
            }),
            cx.observe(&keymap_panel, |_, _, cx| cx.notify()),
        ];

        let mut this = Self {
            focus: cx.focus_handle(),
            search,
            page,
            expanded: page.path().into_iter().collect(),
            pending,
            theme_select,
            ui_size_select,
            pinned: true,
            back: Vec::new(),
            forward: Vec::new(),
            font_select,
            font_size,
            line_height,
            keymap_panel,
            plugins_page: None,
            backup_message: None,
            server_panel: crate::language_servers::ProjectServers::for_window(window, cx),
            plugin_settings: PluginSettingsState::default(),
            inputs: HashMap::new(),
            choices: HashMap::new(),
            index_url: None,
            pending_updates: crate::updates::PendingUpdates::current(cx),
            advanced_search: None,
            dialog: None,
            _subscriptions: subscriptions,
        };
        if crate::plugins::slot(cx).is_some() {
            let page = cx.new(|cx| PluginsPage::new(window, cx).expect("a plugin manager is set"));
            this._subscriptions
                .push(cx.observe(&page, |_, _, cx| cx.notify()));
            this.plugins_page = Some(page);
        }
        if let Some(marketplace) = crate::plugins::slot(cx).and_then(|slot| slot.marketplace) {
            // The update badge on the tree follows the marketplace.
            this._subscriptions
                .push(cx.observe(&marketplace, |_, _, cx| cx.notify()));
        }
        this.watch_plugin_settings(window, cx);
        this.create_page_controls(window, cx);
        // A plugin can finish activation or be disabled while Settings is open.
        this._subscriptions
            .push(cx.observe_global_in::<crate::language_servers::Catalog>(
                window,
                |this, window, cx| {
                    this.create_language_server_inputs(window, cx);
                    cx.notify();
                },
            ));
        this
    }

    /// Creates the text fields and combo boxes of the feature pages.
    fn create_page_controls(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.create_appearance_controls(window, cx);
        self.create_editor_general_controls(window, cx);
        self.create_color_scheme_controls(window, cx);
        self.create_commit_inputs(window, cx);
        self.create_data_editor_controls(window, cx);
        self.create_debugger_inputs(window, cx);
        self.create_notification_choices(window, cx);
        self.create_file_color_controls(window, cx);
        self.create_scope_inputs(window, cx);
        self.create_quick_list_inputs(window, cx);
        self.create_language_server_inputs(window, cx);
        self.create_proxy_inputs(window, cx);
        self.create_advanced_controls(window, cx);
    }

    /// Adds a text field `id` showing `value`; each edit runs `apply` on the
    /// pending settings.
    pub(crate) fn text_input(
        &mut self,
        id: impl Into<SharedString>,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
        apply: impl Fn(&mut UserSettings, &str) + 'static,
    ) {
        let id = id.into();
        let input = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            input.set_value(value.to_owned(), window, cx);
            input
        });
        let key = id.clone();
        self._subscriptions.push(cx.subscribe(
            &input,
            move |this, input, event: &InputEvent, cx| {
                if let InputEvent::Change = event {
                    let text = input.read(cx).value().to_string();
                    if let Some((_, apply)) = this.inputs.get(&key) {
                        let apply = apply.clone();
                        apply(&mut this.pending, &text);
                        cx.notify();
                    }
                }
            },
        ));
        self.inputs.insert(id, (input, Rc::new(apply)));
    }

    /// The text field `id` of a feature page.
    pub fn input(&self, id: &str) -> Option<&Entity<InputState>> {
        match id {
            "settings-search" => Some(&self.search),
            "settings-font-size" => Some(&self.font_size),
            "settings-line-height" => Some(&self.line_height),
            _ => self.inputs.get(id).map(|(input, _)| input),
        }
    }

    /// Adds a combo box `id` over `items` with `selected` picked; picking
    /// runs `apply` with the item's index.
    pub(crate) fn choice(
        &mut self,
        id: impl Into<SharedString>,
        items: Vec<SharedString>,
        selected: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
        apply: impl Fn(&mut UserSettings, usize) + 'static,
    ) {
        let id = id.into();
        let select = cx.new(|cx| SelectState::new(items, selected.map(IndexPath::new), window, cx));
        let key = id.clone();
        self._subscriptions.push(cx.subscribe(
            &select,
            move |this, select, event: &SelectEvent<Vec<SharedString>>, cx| {
                if let SelectEvent::Confirm(Some(_)) = event
                    && let Some(index) = select.read(cx).selected_index(cx)
                {
                    this.choose(&key, index.row, cx);
                }
            },
        ));
        self.choices.insert(
            id,
            Choice {
                select,
                apply: Rc::new(apply),
            },
        );
    }

    /// Advanced Settings' search field.
    pub fn advanced_search(&self) -> Option<&Entity<InputState>> {
        self.advanced_search.as_ref()
    }

    /// The combo box `id` of a feature page.
    pub(crate) fn choice_select(&self, id: &str) -> Option<&Entity<TextSelect>> {
        self.choices.get(id).map(|choice| &choice.select)
    }

    /// Picks the item at `index` of the combo box `id`, as choosing it in
    /// the drop-down does.
    pub fn choose(&mut self, id: &str, index: usize, cx: &mut Context<Self>) {
        if let Some(choice) = self.choices.get(id) {
            let apply = choice.apply.clone();
            apply(&mut self.pending, index);
            cx.notify();
        }
    }

    pub(crate) fn push_subscription(&mut self, subscription: Subscription) {
        self._subscriptions.push(subscription);
    }

    /// The pages under `page`: the built-in ones, and for Tools a page per
    /// plugin with settings.
    pub(crate) fn children_of(&self, page: SettingsPage) -> Vec<SettingsPage> {
        let mut children = page.children().to_vec();
        if page == SettingsPage::Tools {
            children.extend(self.plugin_settings.pages());
        }
        children
    }

    pub(crate) fn set_dialog(&mut self, dialog: DialogId) {
        self.dialog = Some(dialog);
    }

    /// The page shown.
    pub fn page(&self) -> SettingsPage {
        self.page
    }

    /// Shows `page`, expanding its groups.
    pub fn select_page(&mut self, page: SettingsPage, cx: &mut Context<Self>) {
        if self.page != page {
            self.back.push(self.page);
            self.forward.clear();
        }
        self.show_page(page, cx);
    }

    fn navigate(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (from, to) = if back {
            (&mut self.back, &mut self.forward)
        } else {
            (&mut self.forward, &mut self.back)
        };
        if let Some(page) = from.pop() {
            to.push(self.page);
            self.search
                .update(cx, |field, cx| field.set_value("", window, cx));
            self.show_page(page, cx);
        }
    }

    fn show_page(&mut self, page: SettingsPage, cx: &mut Context<Self>) {
        self.page = page;
        let mut parent = page.parent();
        while let Some(group) = parent {
            self.expanded.insert(group);
            parent = group.parent();
        }
        cx.notify();
    }

    /// The theme the Appearance page's Theme combo box shows.
    pub fn theme_shown(&self, cx: &App) -> Option<SharedString> {
        self.theme_select.read(cx).selected_value().cloned()
    }

    /// The settings as edited, not yet applied.
    pub fn pending(&self) -> &UserSettings {
        &self.pending
    }

    /// Whether the pending settings differ from the ones in effect.
    pub fn is_modified(&self, cx: &App) -> bool {
        self.plugin_settings.is_modified()
            || self
                .plugins_page
                .as_ref()
                .is_some_and(|page| page.read(cx).is_modified())
            || self.index_url_modified(cx)
            || self.updates_modified(cx)
            || self.keymap_panel.read(cx).is_modified(cx)
            || cx
                .try_global::<SettingsStore>()
                .map(|store| store.settings() != &self.pending)
                .unwrap_or(true)
    }

    /// The Keymap page's actions under its search and shortcut filter:
    /// `(action text, shortcuts)`, whether their groups are open or not.
    pub fn keymap_rows_shown(&self, cx: &App) -> Vec<(SharedString, SharedString)> {
        self.keymap_panel.read(cx).matching_actions(cx)
    }

    /// Settings › Keymap.
    pub fn keymap_panel(&self) -> &Entity<KeymapPanel> {
        &self.keymap_panel
    }

    /// Applies the pending settings: the theme, density and UI font size
    /// change at once, the editor font is published, and the file is saved.
    pub fn apply(&mut self, cx: &mut Context<Self>) {
        if self.font_error(cx).is_some() {
            return;
        }
        if let Err(error) = apply_settings(self.pending.clone(), cx) {
            eprintln!("intelicraft: cannot save settings: {error:#}");
        }
        self.apply_plugin_settings(cx);
        if let Some(page) = &self.plugins_page {
            page.update(cx, |page, cx| page.apply_permissions(cx));
        }
        self.apply_index_url(cx);
        self.apply_updates(cx);
        self.keymap_panel.update(cx, |panel, cx| panel.apply(cx));
        cx.notify();
    }

    pub(crate) fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.dialog {
            Some(dialog) => window.close_dialog_by_id(dialog, cx),
            None => window.close_dialog(cx),
        }
    }

    fn search_changed(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).value().trim().to_lowercase();
        if !query.is_empty() {
            // Prefer a page title over a control label. Ancestors are shown
            // for context and should not steal the selection from a match.
            let matches = self.visible_tree(&query);
            if let Some(line) = matches
                .iter()
                .filter(|line| page_match(line.page, &query).is_some())
                .min_by_key(|line| {
                    (
                        line.page.title().to_lowercase() != query,
                        line.matches.is_empty(),
                    )
                })
            {
                self.show_page(line.page, cx);
            }
        }
        cx.notify();
    }

    /// The tree rows shown for `query`.
    fn visible_tree(&self, query: &str) -> Vec<TreeLine> {
        let mut lines = Vec::new();
        for page in ROOTS {
            self.collect_lines(*page, 0, query, false, &mut lines);
        }
        lines
    }

    /// Adds `page` and its shown descendants. While searching, a page shows
    /// when it, a group above it, or a page under it matches.
    fn collect_lines(
        &self,
        page: SettingsPage,
        depth: usize,
        query: &str,
        ancestor_matches: bool,
        lines: &mut Vec<TreeLine>,
    ) -> bool {
        let own = page_match(page, query);
        let matches = ancestor_matches || own.is_some();
        let at = lines.len();
        let mut children = Vec::new();
        let mut any_child = false;
        if query.is_empty() {
            if self.expanded.contains(&page) {
                for child in self.children_of(page) {
                    self.collect_lines(child, depth + 1, query, false, &mut children);
                }
            }
        } else {
            for child in self.children_of(page) {
                any_child |= self.collect_lines(child, depth + 1, query, matches, &mut children);
            }
        }
        let shown = query.is_empty() || matches || any_child;
        if shown {
            lines.insert(
                at,
                TreeLine {
                    page,
                    depth,
                    matches: own.unwrap_or_default(),
                },
            );
            lines.extend(children);
        }
        shown
    }
}

fn page_match(page: SettingsPage, query: &str) -> Option<Vec<Range<usize>>> {
    if query.is_empty() {
        return None;
    }
    let title = page.title().to_lowercase();
    title
        .find(query)
        .map(|start| std::iter::once(start..start + query.len()).collect())
        .or_else(|| {
            let controls: &[&str] = match page {
                SettingsPage::Appearance if crate::appearance::matches_option(query) => {
                    return Some(Vec::new());
                }
                SettingsPage::Appearance => &[
                    "theme",
                    "sync with os",
                    "ui font size",
                    "light theme",
                    "dark theme",
                    "compact mode",
                    "main menu",
                    "tree views",
                ],
                SettingsPage::Accessibility => &["blink the editor caret", "editor text"],
                SettingsPage::MenusToolbars => {
                    &["navigation bar", "main menu", "menu icons", "toggle items"]
                }
                SettingsPage::BuildTools => &["cargo", "offline", "release", "workspace"],
                SettingsPage::Updates => &[
                    "plugin updates",
                    "repository index",
                    "check for updates automatically",
                    "show in the app menu",
                    "current version",
                ],
                SettingsPage::Passwords => {
                    &["remember password", "forget password", "proxy password"]
                }
                SettingsPage::TrustedLocations => &["project-local compiler", "typescript"],
                SettingsPage::EditorFont => &["font size", "line height"],
                SettingsPage::EditorGeneral => &[
                    "soft wraps",
                    "smart home",
                    "caret blinking",
                    "trailing spaces",
                    "on save",
                ],
                SettingsPage::Keymap => &["keyboard shortcuts"],
                _ => return None,
            };
            controls
                .iter()
                .any(|label| label.contains(query))
                .then(Vec::new)
        })
}

/// `text` with the search matches highlighted (`SpeedSearchUtil`).
fn highlighted(text: &'static str, matches: &[Range<usize>], cx: &App) -> StyledText {
    let text_tokens = cx.ij_tokens().text();
    let style = HighlightStyle {
        background_color: Some(text_tokens.search_match_background().into()),
        color: Some(text_tokens.search_match_foreground().into()),
        ..HighlightStyle::default()
    };
    let highlights: Vec<_> = matches
        .iter()
        .filter(|range| range.end <= text.len() && range.start < range.end)
        .map(|range| (range.clone(), style))
        .collect();
    StyledText::new(text).with_highlights(highlights)
}

impl SettingsDialog {
    fn render_tree(
        &self,
        lines: Vec<TreeLine>,
        searching: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tokens = *cx.ij_tokens().settings();
        let insets = tokens.search_insets();
        let outer = tokens.control_outer_inset();
        // The settings tree keeps its active selection while the search
        // field has the focus.
        let selection = tokens.tree_selection_background();
        let chevron_width = tokens.tree_text_inset() - tokens.tree_chevron_inset();
        let updates = crate::plugins::update_count(cx);
        div()
            .id("settings-tree")
            .flex()
            .flex_col()
            .h_full()
            .bg(tokens.side_panel_background())
            .child(
                div()
                    .flex_none()
                    .pt(ij_px(insets.top + outer, cx))
                    .pb(ij_px(insets.bottom + outer, cx))
                    .pl(ij_px(insets.left + outer, cx))
                    .pr(ij_px(insets.right + outer, cx))
                    .child(
                        div()
                            .h(ij_px(tokens.search_field_height(), cx))
                            .child(SearchField::new(&self.search)),
                    ),
            )
            .child(
                div()
                    .id("settings-tree-rows")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(lines.into_iter().map(|line| {
                        let page = line.page;
                        let expandable = !self.children_of(page).is_empty();
                        let expanded = searching || self.expanded.contains(&page);
                        let selected = page == self.page;
                        let chevron = expandable.then(|| {
                            div()
                                .id(SharedString::from(format!("settings-toggle-{}", page.id())))
                                .flex()
                                .items_center()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    if !this.expanded.remove(&page) {
                                        this.expanded.insert(page);
                                    }
                                    cx.notify();
                                }))
                                .child(IjIcon::new(if expanded {
                                    icons::general::CHEVRON_DOWN
                                } else {
                                    icons::general::CHEVRON_RIGHT
                                }))
                        });
                        div()
                            .id(SharedString::from(format!("settings-node-{}", page.id())))
                            .test_support()
                            .flex()
                            .flex_row()
                            .items_center()
                            .flex_none()
                            .w_full()
                            .h(ij_px(tokens.tree_row_height(), cx))
                            .pl(ij_px(
                                tokens.tree_chevron_inset()
                                    + tokens.tree_indent() * line.depth as i32,
                                cx,
                            ))
                            .pr(ij_px(tokens.tree_marker_inset(), cx))
                            .whitespace_nowrap()
                            .when(selected, |this| this.bg(selection))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.select_page(page, cx);
                            }))
                            .child(
                                div()
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .w(ij_px(chevron_width, cx))
                                    .children(chevron),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .child(highlighted(page.title(), &line.matches, cx)),
                            )
                            .when(page.is_project_level(), |this| {
                                this.child(
                                    IjIcon::new(icons::general::PROJECT_CONFIGURABLE)
                                        .pixels(ij_px(tokens.tree_marker_size(), cx)),
                                )
                            })
                            .when(page == SettingsPage::Plugins && updates > 0, |this| {
                                this.child(counter(updates, cx))
                            })
                    })),
            )
    }

    fn render_banner(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = *cx.ij_tokens().settings();
        let crumbs = self.page.path();
        let last = crumbs.len() - 1;
        div()
            .id("settings-banner")
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            // The Plugins page's banner holds its search field.
            .h(ij_px(
                if self.page == SettingsPage::Plugins && self.plugins_page.is_some() {
                    cx.ij_tokens().plugins().banner_height()
                } else {
                    tokens.banner_height()
                },
                cx,
            ))
            .pl(ij_px(tokens.banner_text_inset(), cx))
            .pr(ij_px(tokens.banner_toolbar_inset(), cx))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .flex_1()
                    .min_w_0()
                    .gap(ij_px(tokens.label_gap(), cx))
                    .font_weight(FontWeight::MEDIUM)
                    .whitespace_nowrap()
                    .children(crumbs.into_iter().enumerate().flat_map(|(index, page)| {
                        let mut parts = vec![div().child(page.title()).into_any_element()];
                        if index < last {
                            parts.push(
                                IjIcon::new(icons::general::CHEVRON_RIGHT)
                                    .size(IconSize::Small)
                                    .into_any_element(),
                            );
                        }
                        parts
                    }))
                    // "Revert changes" beside the title of a page with
                    // changes not applied yet (`ConfigurableEditor`'s reset
                    // link, `button.revert.changes`). Only the Keymap page
                    // keeps its changes to itself, so only it can drop them.
                    .when(
                        self.page == SettingsPage::Keymap
                            && self.keymap_panel.read(cx).is_modified(cx),
                        |this| {
                            let panel = self.keymap_panel.downgrade();
                            this.child(
                                div()
                                    .ml(ij_px(tokens.banner_text_inset() - tokens.label_gap(), cx))
                                    .font_weight(FontWeight::NORMAL)
                                    .child(
                                        ij_ui::LinkLabel::new(
                                            "settings-revert-changes",
                                            "Revert changes",
                                        )
                                        .on_click(
                                            move |_, window, cx| {
                                                panel
                                                    .update(cx, |panel, cx| {
                                                        panel.revert(window, cx)
                                                    })
                                                    .ok();
                                            },
                                        ),
                                    ),
                            )
                        },
                    )
                    .when_some(
                        self.plugins_page
                            .clone()
                            .filter(|_| self.page == SettingsPage::Plugins),
                        |this, page| {
                            this.child(div().w(ij_px(tokens.banner_text_inset(), cx)))
                                .child(PluginsHeader::new(page))
                        },
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_none()
                    .items_center()
                    .gap(ij_px(tokens.button_gap() / 3, cx))
                    .child(
                        ActionButton::new("settings-back", icons::general::LEFT)
                            .tooltip("Back")
                            .disabled(self.back.is_empty())
                            .on_click(
                                cx.listener(|this, _, window, cx| this.navigate(true, window, cx)),
                            ),
                    )
                    .child(
                        ActionButton::new("settings-forward", icons::general::RIGHT)
                            .tooltip("Forward")
                            .disabled(self.forward.is_empty())
                            .on_click(
                                cx.listener(|this, _, window, cx| this.navigate(false, window, cx)),
                            ),
                    )
                    .child(
                        ActionButton::new("settings-pin", icons::general::PIN)
                            .tooltip("Keep the Dialog Open")
                            .selected(self.pinned)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.pinned = !this.pinned;
                                window.refresh();
                                cx.notify();
                            })),
                    ),
            )
    }

    pub(crate) fn font_error(&self, cx: &App) -> Option<&'static str> {
        if font_size_value(&self.font_size.read(cx).value()).is_none() {
            Some("Enter an editor font size from 1 to 288.")
        } else if line_height_value(&self.line_height.read(cx).value()).is_none() {
            Some("Enter an editor line height from 0.6 to 3.")
        } else {
            None
        }
    }

    pub(crate) fn render_font(&self, cx: &mut Context<Self>) -> AnyElement {
        let tokens = *cx.ij_tokens().settings();
        let combo = ij_px(tokens.combo_width(), cx);
        let editor = &self.pending.editor;
        let preview_size = gpui_kit::px(editor.font_size)
            * (Theme::global(cx).font_size / gpui_kit::px(UI_FONT_SIZE as f32));
        div()
            .flex()
            .flex_col()
            .gap(ij_px(tokens.row_gap(), cx))
            .child(form_row(
                "Font:",
                div()
                    .w(combo)
                    .child(Select::new(&self.font_select).id("settings-font"))
                    .into_any_element(),
                cx,
            ))
            .child(form_row(
                "Size:",
                div()
                    .w(combo / 3.)
                    .child(Input::new(&self.font_size).id("settings-font-size"))
                    .into_any_element(),
                cx,
            ))
            .child(form_row(
                "Line height:",
                div()
                    .w(combo / 3.)
                    .child(Input::new(&self.line_height).id("settings-line-height"))
                    .into_any_element(),
                cx,
            ))
            .child(group_title("Preview", cx))
            .child(
                div()
                    .p(ij_px(tokens.group_indent() / 2, cx))
                    .border_1()
                    .border_color(cx.ij_tokens().separator().color())
                    .rounded(ij_radius(cx.ij_tokens().component().arc(), cx))
                    .bg(cx.ij_tokens().editor().background())
                    .font_family(SharedString::from(editor.font_family.clone()))
                    .text_size(preview_size)
                    .line_height(gpui_kit::relative(editor.line_height))
                    .child("Intelicraft is a native IDE.")
                    .child("fn main() { println!(\"Hello\"); } // 0O 1lI"),
            )
            .into_any_element()
    }

    /// The Plugins page's view, when plugins are registered.
    pub fn plugins_page(&self) -> Option<&Entity<PluginsPage>> {
        self.plugins_page.as_ref()
    }

    /// A group page: links to the pages under it, as IntelliJ shows for a
    /// configurable without its own UI.
    fn render_group_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let tokens = *cx.ij_tokens().settings();
        let text = *cx.ij_tokens().text();
        div()
            .flex()
            .flex_col()
            .gap(ij_px(tokens.row_gap(), cx))
            .child(
                div()
                    .text_color(text.info_foreground())
                    .child("Use the pages under this node to configure the settings:"),
            )
            .children(self.children_of(self.page).into_iter().map(|page| {
                div()
                    .id(SharedString::from(format!("settings-link-{}", page.id())))
                    .test_support()
                    .pl(ij_px(tokens.group_indent(), cx))
                    .text_color(text.link_foreground())
                    .cursor_pointer()
                    .hover(|style| style.text_color(text.link_hover_foreground()))
                    .on_click(cx.listener(move |this, _, _, cx| this.select_page(page, cx)))
                    .child(page.title())
            }))
            .into_any_element()
    }

    fn render_page(&self, cx: &mut Context<Self>) -> AnyElement {
        match self.page {
            SettingsPage::Appearance => self.render_appearance(cx),
            SettingsPage::Accessibility => self.render_accessibility(cx),
            SettingsPage::MenusToolbars => self.render_menus_toolbars(cx),
            SettingsPage::Updates => self.render_updates(cx),
            SettingsPage::BuildTools => self.render_build_tools(cx),
            SettingsPage::EditorFont => self.render_font(cx),
            SettingsPage::Keymap => self.keymap_panel.clone().into_any_element(),
            SettingsPage::Plugins => match &self.plugins_page {
                Some(page) => page.clone().into_any_element(),
                None => empty_state("No plugins installed", cx),
            },
            SettingsPage::NodeJs => self.render_nodejs(cx),
            SettingsPage::PathVariables | SettingsPage::ExternalTools => {
                self.render_external_tools(cx)
            }
            SettingsPage::DataEditor => self.render_data_editor(cx),
            SettingsPage::ActionsOnSave => self.render_actions_on_save(cx),
            SettingsPage::EditorGeneral => self.render_editor_general(cx),
            SettingsPage::ColorScheme => self.render_color_scheme(cx),
            SettingsPage::Commit => self.render_commit(cx),
            SettingsPage::Debugger => self.render_debugger(cx),
            SettingsPage::Notifications => self.render_notifications(cx),
            SettingsPage::FileColors => self.render_file_colors(cx),
            SettingsPage::Scopes => self.render_scopes(cx),
            SettingsPage::QuickLists => self.render_quick_lists(cx),
            SettingsPage::PresentationAssistant => self.render_presentation_assistant(cx),
            SettingsPage::McpServer | SettingsPage::McpClients => self.render_mcp(cx),
            SettingsPage::RequiredPlugins => self.render_required_plugins(cx),
            SettingsPage::BackupSync => self.render_backups(cx),
            SettingsPage::LanguageServers => self.render_language_servers(cx),
            SettingsPage::Passwords => self.render_passwords(cx),
            SettingsPage::TrustedLocations => self.render_trusted_locations(cx),
            SettingsPage::HttpProxy => self.render_proxy(cx),
            SettingsPage::AdvancedSettings => self.render_advanced(cx),
            page @ SettingsPage::PluginSettings(_) => self.render_plugin_settings(page, cx),
            SettingsPage::AppearanceBehavior
            | SettingsPage::SystemSettings
            | SettingsPage::Editor
            | SettingsPage::VersionControl
            | SettingsPage::BuildExecutionDeployment
            | SettingsPage::LanguagesFrameworks
            | SettingsPage::Tools => self.render_group_page(cx),
        }
    }

    fn render_south(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = *cx.ij_tokens().settings();
        let button = *cx.ij_tokens().button();
        let insets = tokens.south_insets();
        let outer = tokens.control_outer_inset();
        let modified = self.is_modified(cx);
        let error = self.font_error(cx);
        div()
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .border_t(ij_px_f(1., cx))
            .border_color(tokens.divider_color())
            .pt(ij_px(insets.top + outer, cx))
            .pb(ij_px(insets.bottom + outer, cx))
            .pl(ij_px(insets.left + outer, cx))
            .pr(ij_px(insets.right + outer, cx))
            .gap(ij_px(tokens.button_gap(), cx))
            .child(
                BaseButton::new("settings-help")
                    .accessibility_label("Help")
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(ij_px(tokens.help_button_size(), cx))
                    .rounded_full()
                    .border(ij_px_f(1., cx))
                    .border_color(button.border_color())
                    .bg(button.background())
                    .on_click(|_, window, cx| {
                        window.dispatch_action(RunAction::new("HelpTopics").boxed_clone(), cx)
                    })
                    .child(IjIcon::new(icons::general::QUESTION_MARK)),
            )
            .child(div().flex_1().when_some(error, |row, message| {
                row.child(
                    div()
                        .id("settings-font-error")
                        .test_support()
                        .text_color(cx.ij_tokens().text().error_foreground())
                        .child(message),
                )
            }))
            .child(
                PushButton::new("settings-ok", "OK")
                    .default_button()
                    .disabled(error.is_some())
                    .on_click({
                        let view = cx.entity().downgrade();
                        move |_, window, cx| {
                            view.update(cx, |this, cx| {
                                this.apply(cx);
                                this.close(window, cx);
                            })
                            .ok();
                        }
                    }),
            )
            .child(PushButton::new("settings-cancel", "Cancel").on_click({
                let view = cx.entity().downgrade();
                move |_, window, cx| {
                    view.update(cx, |this, cx| this.close(window, cx)).ok();
                }
            }))
            .child(
                PushButton::new("settings-apply", "Apply")
                    .disabled(!modified || error.is_some())
                    .on_click({
                        let view = cx.entity().downgrade();
                        move |_, _, cx| {
                            view.update(cx, |this, cx| this.apply(cx)).ok();
                        }
                    }),
            )
    }
}

/// A label and its control on one row.
pub(crate) fn form_row(label: &'static str, control: AnyElement, cx: &App) -> AnyElement {
    let tokens = *cx.ij_tokens().settings();
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(ij_px(tokens.label_gap(), cx))
        .child(div().flex_none().child(label))
        .child(control)
        .into_any_element()
}

fn empty_state(message: &'static str, cx: &App) -> AnyElement {
    div()
        .flex()
        .justify_center()
        .pt(ij_px(cx.ij_tokens().settings().group_gap(), cx))
        .text_color(cx.ij_tokens().text().info_foreground())
        .child(message)
        .into_any_element()
}

impl Render for SettingsDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = *cx.ij_tokens().settings();
        let size = tokens.dialog_size();
        let side = ij_px(tokens.side_panel_width(), cx);
        let content = tokens.content_insets();
        let query = self.search.read(cx).value().trim().to_lowercase();
        let lines = self.visible_tree(&query);
        let empty = lines.is_empty();
        div()
            .id("settings-dialog")
            .test_support()
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .w_full()
            .h(ij_px(size.height, cx))
            .bg(cx.ij_tokens().component().panel_background())
            .font_family(ij_assets::UI_FONT_FAMILY)
            .text_size(ui_font(0, cx))
            .text_color(cx.ij_tokens().text().foreground())
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .flex_none()
                            .w(side)
                            .h_full()
                            .border_r(ij_px_f(1., cx))
                            .border_color(tokens.divider_color())
                            .child(self.render_tree(lines, !query.is_empty(), cx)),
                    )
                    .when(empty, |body| {
                        body.child(div().flex_1().id("settings-empty").test_support().child(
                            empty_state("No settings found. Try a different search.", cx),
                        ))
                    })
                    .when(!empty, |body| {
                        body.child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .child(self.render_banner(cx))
                                .child(div().flex_1().min_h_0().overflow_hidden().child(
                                    // The Plugins page spans the content area and
                                    // scrolls its list and details itself.
                                    if self.page == SettingsPage::Plugins
                                        && self.plugins_page.is_some()
                                    {
                                        div()
                                            .id("settings-page")
                                            .size_full()
                                            .border_t(ij_px_f(1., cx))
                                            .border_color(tokens.divider_color())
                                            .child(self.render_page(cx))
                                    } else {
                                        div()
                                            .id("settings-page")
                                            .size_full()
                                            .overflow_y_scroll()
                                            .pt(ij_px(tokens.page_top_inset(), cx))
                                            .pb(ij_px(content.bottom, cx))
                                            .pl(ij_px(content.left, cx))
                                            .pr(ij_px(content.right, cx))
                                            .child(self.render_page(cx))
                                    },
                                )),
                        )
                    }),
            )
            .child(self.render_south(cx))
    }
}
