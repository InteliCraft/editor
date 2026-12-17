//! [`SettingsDialog`]: the Settings dialog view.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use actions::{ActionId, ActionRegistry, ActiveKeymap, RunAction, display_shortcut};
use gpui_kit::base::Button as BaseButton;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::dialog::DialogId;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::{IndexPath, Theme, WindowExt as _};
use gpui_kit::prelude::*;
use gpui_kit::{
    Action as _, AnyElement, App, ClickEvent, Context, ElementId, Entity, FocusHandle, Focusable,
    FontWeight, IntoElement, ScrollStrategy, SharedString, Subscription, TestSupportExt as _,
    UniformListScrollHandle, Window, div, uniform_list,
};
use ij_assets::{IconSize, IjIcon, icons};
use ij_theme::tokens::UI_FONT_SIZE;
use ij_theme::{ActiveIjTheme as _, IjColor, IjThemeKind, ij_px, ij_px_f, ij_radius};
use ij_ui::{ActionButton, SearchField, TreeRow};

use crate::plugins::{PluginState, catalog};
use crate::store::{SettingsStore, UserSettings, apply_settings};

/// The key context of the dialog.
pub const KEY_CONTEXT: &str = "SettingsDialog";

/// A page of the Settings tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SettingsPage {
    /// The "Appearance & Behavior" group.
    AppearanceBehavior,
    /// Appearance & Behavior > Appearance: theme, zoom, compact mode.
    Appearance,
    /// Keymap: every action and its shortcuts.
    Keymap,
    /// The "Editor" group.
    Editor,
    /// Editor > General.
    EditorGeneral,
    /// Editor > Font.
    EditorFont,
    /// Editor > Color Scheme.
    ColorScheme,
    /// Plugins: the installed plugins.
    Plugins,
    /// Languages & Frameworks.
    LanguagesFrameworks,
    /// Tools.
    Tools,
}

/// The tree: top-level pages and their children, in IntelliJ's order.
const TREE: &[(SettingsPage, &[SettingsPage])] = &[
    (
        SettingsPage::AppearanceBehavior,
        &[SettingsPage::Appearance],
    ),
    (SettingsPage::Keymap, &[]),
    (
        SettingsPage::Editor,
        &[
            SettingsPage::EditorGeneral,
            SettingsPage::EditorFont,
            SettingsPage::ColorScheme,
        ],
    ),
    (SettingsPage::Plugins, &[]),
    (SettingsPage::LanguagesFrameworks, &[]),
    (SettingsPage::Tools, &[]),
];

impl SettingsPage {
    /// The tree text.
    pub const fn title(self) -> &'static str {
        match self {
            Self::AppearanceBehavior => "Appearance & Behavior",
            Self::Appearance => "Appearance",
            Self::Keymap => "Keymap",
            Self::Editor => "Editor",
            Self::EditorGeneral => "General",
            Self::EditorFont => "Font",
            Self::ColorScheme => "Color Scheme",
            Self::Plugins => "Plugins",
            Self::LanguagesFrameworks => "Languages & Frameworks",
            Self::Tools => "Tools",
        }
    }

    /// A stable id for element ids.
    pub const fn id(self) -> &'static str {
        match self {
            Self::AppearanceBehavior => "appearance-behavior",
            Self::Appearance => "appearance",
            Self::Keymap => "keymap",
            Self::Editor => "editor",
            Self::EditorGeneral => "editor-general",
            Self::EditorFont => "editor-font",
            Self::ColorScheme => "color-scheme",
            Self::Plugins => "plugins",
            Self::LanguagesFrameworks => "languages-frameworks",
            Self::Tools => "tools",
        }
    }

    /// The group the page is in.
    pub fn parent(self) -> Option<Self> {
        TREE.iter()
            .find(|(_, children)| children.contains(&self))
            .map(|(parent, _)| *parent)
    }

    fn children(self) -> &'static [Self] {
        TREE.iter()
            .find(|(page, _)| *page == self)
            .map(|(_, children)| *children)
            .unwrap_or(&[])
    }
}

/// The zoom levels offered, as IntelliJ's View | Appearance | Zoom IDE.
const ZOOM_LEVELS: [u32; 8] = [80, 90, 100, 110, 125, 150, 175, 200];

type TextSelect = SelectState<Vec<SharedString>>;

/// One row of the Keymap page.
struct KeymapRow {
    text: SharedString,
    shortcuts: SharedString,
    id: ActionId,
    haystack: String,
}

/// The Settings dialog: a searchable tree on the left, the selected page
/// under its breadcrumb on the right, and OK / Cancel / Apply.
///
/// Changes stay pending until Apply or OK; Cancel and Escape drop them.
pub struct SettingsDialog {
    focus: FocusHandle,
    search: Entity<InputState>,
    page: SettingsPage,
    expanded: HashSet<SettingsPage>,
    pending: UserSettings,
    theme_select: Entity<TextSelect>,
    zoom_select: Entity<TextSelect>,
    font_select: Entity<TextSelect>,
    font_size: Entity<InputState>,
    line_height: Entity<InputState>,
    keymap_search: Entity<InputState>,
    keymap_rows: Rc<Vec<KeymapRow>>,
    keymap_visible: Rc<Vec<usize>>,
    keymap_scroll: UniformListScrollHandle,
    plugin_errors: HashMap<SharedString, SharedString>,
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

fn zoom_label(percent: u32) -> SharedString {
    format!("{percent}%").into()
}

fn number_text(value: f32) -> SharedString {
    let text = format!("{value:.2}");
    text.trim_end_matches('0')
        .trim_end_matches('.')
        .to_owned()
        .into()
}

impl SettingsDialog {
    /// The dialog on `page`, with the settings in effect.
    pub fn new(page: SettingsPage, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let pending = cx
            .try_global::<SettingsStore>()
            .map(|store| store.settings().clone())
            .unwrap_or_default();

        let search = cx.new(|cx| InputState::new(window, cx));
        let themes: Vec<SharedString> = IjThemeKind::ALL
            .iter()
            .map(|kind| SharedString::from(kind.id()))
            .collect();
        let theme_index = index_of(&themes, &pending.appearance.theme);
        let theme_select = cx.new(|cx| SelectState::new(themes, theme_index, window, cx));

        let zooms: Vec<SharedString> = ZOOM_LEVELS.iter().map(|z| zoom_label(*z)).collect();
        let current_zoom = (pending.appearance.ui_font_size / UI_FONT_SIZE as f32 * 100.).round();
        let zoom_index = ZOOM_LEVELS
            .iter()
            .enumerate()
            .min_by_key(|(_, level)| (**level as f32 - current_zoom).abs() as u32)
            .map(|(index, _)| IndexPath::new(index));
        let zoom_select = cx.new(|cx| SelectState::new(zooms, zoom_index, window, cx));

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
        let keymap_search = cx.new(|cx| InputState::new(window, cx));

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
                &zoom_select,
                |this, _, event: &SelectEvent<Vec<SharedString>>, cx| {
                    let SelectEvent::Confirm(Some(zoom)) = event else {
                        return;
                    };
                    if let Ok(percent) = zoom.trim_end_matches('%').parse::<f32>() {
                        this.pending.appearance.ui_font_size = UI_FONT_SIZE as f32 * percent / 100.;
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
                if let InputEvent::Change = event
                    && let Ok(size) = input.read(cx).value().trim().parse::<f32>()
                    && (1.0..=288.0).contains(&size)
                {
                    this.pending.editor.font_size = size;
                    cx.notify();
                }
            }),
            cx.subscribe(&line_height, |this, input, event: &InputEvent, cx| {
                if let InputEvent::Change = event
                    && let Ok(height) = input.read(cx).value().trim().parse::<f32>()
                    && (0.6..=3.0).contains(&height)
                {
                    this.pending.editor.line_height = height;
                    cx.notify();
                }
            }),
            cx.subscribe(&keymap_search, |this, _, event: &InputEvent, cx| {
                if let InputEvent::Change = event {
                    this.filter_keymap(cx);
                }
            }),
        ];

        let mut this = Self {
            focus: cx.focus_handle(),
            search,
            page,
            expanded: TREE
                .iter()
                .filter(|(_, children)| !children.is_empty())
                .map(|(page, _)| *page)
                .collect(),
            pending,
            theme_select,
            zoom_select,
            font_select,
            font_size,
            line_height,
            keymap_search,
            keymap_rows: Rc::new(Vec::new()),
            keymap_visible: Rc::new(Vec::new()),
            keymap_scroll: UniformListScrollHandle::new(),
            plugin_errors: HashMap::new(),
            dialog: None,
            _subscriptions: subscriptions,
        };
        this.keymap_rows = Rc::new(keymap_rows(cx));
        this.filter_keymap(cx);
        if let Some(catalog) = catalog(cx) {
            let view = cx.entity().downgrade();
            if let Some(subscription) = catalog.observe(
                Box::new(move |cx| {
                    view.update(cx, |_, cx| cx.notify()).ok();
                }),
                cx,
            ) {
                this._subscriptions.push(subscription);
            }
        }
        this
    }

    pub(crate) fn set_dialog(&mut self, dialog: DialogId) {
        self.dialog = Some(dialog);
    }

    /// The page shown.
    pub fn page(&self) -> SettingsPage {
        self.page
    }

    /// Shows `page`, expanding its group.
    pub fn select_page(&mut self, page: SettingsPage, cx: &mut Context<Self>) {
        self.page = page;
        if let Some(parent) = page.parent() {
            self.expanded.insert(parent);
        }
        cx.notify();
    }

    /// The settings as edited, not yet applied.
    pub fn pending(&self) -> &UserSettings {
        &self.pending
    }

    /// Whether the pending settings differ from the ones in effect.
    pub fn is_modified(&self, cx: &App) -> bool {
        cx.try_global::<SettingsStore>()
            .map(|store| store.settings() != &self.pending)
            .unwrap_or(true)
    }

    /// The Keymap page's rows under its search: `(action text, shortcuts)`.
    pub fn keymap_rows_shown(&self) -> Vec<(SharedString, SharedString)> {
        self.keymap_visible
            .iter()
            .map(|index| {
                let row = &self.keymap_rows[*index];
                (row.text.clone(), row.shortcuts.clone())
            })
            .collect()
    }

    /// Applies the pending settings: the theme, density and zoom change at
    /// once, the editor font is published, and the file is saved.
    pub fn apply(&mut self, cx: &mut Context<Self>) {
        if let Err(error) = apply_settings(self.pending.clone(), cx) {
            eprintln!("intelicraft: cannot save settings: {error:#}");
        }
        cx.notify();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.dialog {
            Some(dialog) => window.close_dialog_by_id(dialog, cx),
            None => window.close_dialog(cx),
        }
    }

    fn search_changed(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).value().to_lowercase();
        if !query.is_empty() {
            // Select the first matching page, as IntelliJ's settings search
            // does.
            if let Some((page, _, _)) = self.visible_tree(&query).first()
                && !page_matches(self.page, &query)
            {
                self.page = *page;
            }
        }
        cx.notify();
    }

    fn filter_keymap(&mut self, cx: &mut Context<Self>) {
        let query = self.keymap_search.read(cx).value().trim().to_lowercase();
        let visible: Vec<usize> = self
            .keymap_rows
            .iter()
            .enumerate()
            .filter(|(_, row)| query.is_empty() || row.haystack.contains(&query))
            .map(|(index, _)| index)
            .collect();
        self.keymap_visible = Rc::new(visible);
        self.keymap_scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    /// The tree rows shown for `query`: page, depth, matched byte ranges.
    fn visible_tree(&self, query: &str) -> Vec<(SettingsPage, usize, Vec<std::ops::Range<usize>>)> {
        let mut rows = Vec::new();
        for (page, children) in TREE {
            let own = page_match(*page, query);
            let child_rows: Vec<_> = children
                .iter()
                .filter_map(|child| {
                    let found = page_match(*child, query);
                    (query.is_empty() || found.is_some() || own.is_some())
                        .then(|| (*child, 1, found.unwrap_or_default()))
                })
                .collect();
            if query.is_empty() || own.is_some() || !child_rows.is_empty() {
                rows.push((*page, 0, own.unwrap_or_default()));
                if query.is_empty() && !self.expanded.contains(page) {
                    continue;
                }
                rows.extend(child_rows);
            }
        }
        rows
    }
}

fn page_match(page: SettingsPage, query: &str) -> Option<Vec<std::ops::Range<usize>>> {
    if query.is_empty() {
        return None;
    }
    let title = page.title().to_lowercase();
    title
        .find(query)
        .map(|start| std::iter::once(start..start + query.len()).collect())
}

fn page_matches(page: SettingsPage, query: &str) -> bool {
    page_match(page, query).is_some()
}

fn keymap_rows(cx: &App) -> Vec<KeymapRow> {
    let keymap = ActiveKeymap::get(cx);
    let registry = cx.try_global::<ActionRegistry>();
    let mut ids: Vec<ActionId> = Vec::new();
    let mut seen = HashSet::new();
    if let Some(registry) = registry {
        for spec in registry.specs() {
            if seen.insert(spec.id().clone()) {
                ids.push(spec.id().clone());
            }
        }
    }
    if let Some(keymap) = keymap {
        for (id, _) in keymap.entries() {
            if seen.insert(id.clone()) {
                ids.push(id.clone());
            }
        }
    }
    let mut rows: Vec<KeymapRow> = ids
        .into_iter()
        .map(|id| {
            let text: SharedString = registry
                .and_then(|registry| registry.spec(id.as_str()))
                .map(|spec| spec.text().clone())
                .unwrap_or_else(|| id.as_shared().clone());
            let shortcuts: SharedString = keymap
                .map(|keymap| {
                    keymap
                        .shortcuts(id.as_str())
                        .iter()
                        .map(display_shortcut)
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default()
                .into();
            let haystack = format!("{text}\n{id}\n{shortcuts}").to_lowercase();
            KeymapRow {
                text,
                shortcuts,
                id,
                haystack,
            }
        })
        .collect();
    rows.sort_by(|a, b| {
        a.text
            .to_lowercase()
            .cmp(&b.text.to_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    rows
}

fn ui_font(offset: i32, cx: &App) -> gpui_kit::Pixels {
    ij_px(UI_FONT_SIZE + offset, cx)
}

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// An IntelliJ push button (`DarculaButtonUI`), plain or default.
#[derive(IntoElement)]
struct PushButton {
    id: ElementId,
    label: SharedString,
    default: bool,
    disabled: bool,
    on_click: Option<ClickHandler>,
}

impl PushButton {
    fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            default: false,
            disabled: false,
            on_click: None,
        }
    }

    fn default_button(mut self) -> Self {
        self.default = true;
        self
    }

    fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    fn on_click(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for PushButton {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = *cx.ij_tokens().button();
        let component = *cx.ij_tokens().component();
        let margin = cx.ij_tokens().welcome().button_insets();
        let (background, foreground, border, focus) = if self.disabled {
            (
                IjColor::TRANSPARENT,
                tokens.disabled_foreground(),
                tokens.disabled_border_color(),
                component.focus_color(),
            )
        } else if self.default {
            (
                tokens.default_background(),
                tokens.default_foreground(),
                tokens.default_border_color(),
                tokens.default_focus_color(),
            )
        } else {
            (
                tokens.background(),
                tokens.foreground(),
                tokens.border_color(),
                component.focus_color(),
            )
        };
        let on_click = self.on_click;
        let disabled = self.disabled;
        BaseButton::new(self.id)
            .accessibility_label(self.label.clone())
            .disabled(disabled)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .h(ij_px(tokens.minimum_size().height, cx))
            .min_w(ij_px(tokens.minimum_size().width, cx))
            .pl(ij_px(margin.left, cx))
            .pr(ij_px(margin.right, cx))
            .rounded(ij_radius(tokens.arc(), cx))
            .border_1()
            .border_color(border)
            .bg(background)
            .text_color(foreground)
            .text_size(ui_font(0, cx))
            .whitespace_nowrap()
            .focus_visible(move |style| style.border_color(focus))
            .on_click(move |event, window, cx| {
                if !disabled && let Some(handler) = &on_click {
                    handler(event, window, cx);
                }
            })
            .child(self.label)
    }
}

impl SettingsDialog {
    fn render_title(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = *cx.ij_tokens().settings();
        div()
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .h(ij_px(tokens.title_height(), cx))
            .pl(ij_px(tokens.title_inset(), cx))
            .pr(ij_px(tokens.title_inset() / 2, cx))
            .child(div().flex_1().child("Settings"))
            .child(
                ActionButton::new("settings-close", icons::general::CLOSE)
                    .tooltip("Close")
                    .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
            )
    }

    fn render_tree(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = *cx.ij_tokens().settings();
        let insets = tokens.search_insets();
        let query = self.search.read(cx).value().to_lowercase();
        let rows = self.visible_tree(&query);
        let searching = !query.is_empty();
        div()
            .id("settings-tree")
            .flex()
            .flex_col()
            .h_full()
            .bg(tokens.side_panel_background())
            .child(
                div()
                    .flex_none()
                    .pt(ij_px(insets.top, cx))
                    .pb(ij_px(insets.bottom, cx))
                    .pl(ij_px(insets.left, cx))
                    .pr(ij_px(insets.right, cx))
                    .child(SearchField::new(&self.search)),
            )
            .child(
                div()
                    .id("settings-tree-rows")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .pt(ij_px(tokens.tree_top_inset(), cx))
                    .px(ij_px(insets.left, cx))
                    .children(rows.into_iter().map(|(page, depth, matches)| {
                        let expandable = !page.children().is_empty();
                        let expanded = searching || self.expanded.contains(&page);
                        div()
                            .id(SharedString::from(format!("settings-node-{}", page.id())))
                            .test_support()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.select_page(page, cx);
                            }))
                            .child(
                                TreeRow::new(
                                    SharedString::from(format!("settings-page-{}", page.id())),
                                    page.title(),
                                )
                                .depth(depth)
                                .expandable(expandable)
                                .expanded(expanded)
                                .selected(page == self.page)
                                .matches(matches)
                                .on_toggle(cx.listener(
                                    move |this, _, _, cx| {
                                        if !this.expanded.remove(&page) {
                                            this.expanded.insert(page);
                                        }
                                        cx.notify();
                                    },
                                )),
                            )
                    })),
            )
    }

    fn render_banner(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = *cx.ij_tokens().settings();
        let insets = tokens.banner_insets();
        let mut crumbs: Vec<SettingsPage> = Vec::new();
        if let Some(parent) = self.page.parent() {
            crumbs.push(parent);
        }
        crumbs.push(self.page);
        let last = crumbs.len() - 1;
        div()
            .id("settings-banner")
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .pt(ij_px(insets.top, cx))
            .pb(ij_px(insets.bottom, cx))
            .pl(ij_px(insets.left + tokens.crumb_inset(), cx))
            .pr(ij_px(insets.right, cx))
            .gap(ij_px(tokens.label_gap(), cx))
            .font_weight(FontWeight::BOLD)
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
    }

    fn form_row(&self, label: &'static str, control: AnyElement, cx: &App) -> AnyElement {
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

    fn group_title(&self, title: &'static str, cx: &App) -> AnyElement {
        let tokens = *cx.ij_tokens().settings();
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(ij_px(tokens.label_gap(), cx))
            .mt(ij_px(tokens.group_gap() - tokens.row_gap(), cx))
            .child(
                div()
                    .flex_none()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(
                div()
                    .flex_1()
                    .h(ij_px_f(1., cx))
                    .bg(cx.ij_tokens().separator().color()),
            )
            .into_any_element()
    }

    fn render_appearance(&self, cx: &mut Context<Self>) -> AnyElement {
        let tokens = *cx.ij_tokens().settings();
        let combo = ij_px(tokens.combo_width(), cx);
        let compact = self.pending.appearance.compact;
        div()
            .flex()
            .flex_col()
            .gap(ij_px(tokens.row_gap(), cx))
            .child(
                self.form_row(
                    "Theme:",
                    div()
                        .w(combo)
                        .child(Select::new(&self.theme_select).id("settings-theme"))
                        .into_any_element(),
                    cx,
                ),
            )
            .child(
                self.form_row(
                    "Zoom:",
                    div()
                        .w(combo / 2.)
                        .child(Select::new(&self.zoom_select).id("settings-zoom"))
                        .into_any_element(),
                    cx,
                ),
            )
            .child(self.group_title("UI Options", cx))
            .child(
                div().pl(ij_px(tokens.group_indent(), cx)).child(
                    Checkbox::new("settings-compact")
                        .checked(compact)
                        .label("Use compact mode")
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            this.pending.appearance.compact = *checked;
                            cx.notify();
                        })),
                ),
            )
            .into_any_element()
    }

    fn render_font(&self, cx: &mut Context<Self>) -> AnyElement {
        let tokens = *cx.ij_tokens().settings();
        let combo = ij_px(tokens.combo_width(), cx);
        let editor = &self.pending.editor;
        let preview_size = gpui_kit::px(editor.font_size)
            * (Theme::global(cx).font_size / gpui_kit::px(UI_FONT_SIZE as f32));
        div()
            .flex()
            .flex_col()
            .gap(ij_px(tokens.row_gap(), cx))
            .child(
                self.form_row(
                    "Font:",
                    div()
                        .w(combo)
                        .child(Select::new(&self.font_select).id("settings-font"))
                        .into_any_element(),
                    cx,
                ),
            )
            .child(
                self.form_row(
                    "Size:",
                    div()
                        .w(combo / 3.)
                        .child(Input::new(&self.font_size).id("settings-font-size"))
                        .into_any_element(),
                    cx,
                ),
            )
            .child(
                self.form_row(
                    "Line height:",
                    div()
                        .w(combo / 3.)
                        .child(Input::new(&self.line_height).id("settings-line-height"))
                        .into_any_element(),
                    cx,
                ),
            )
            .child(self.group_title("Preview", cx))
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

    fn render_keymap(&self, cx: &mut Context<Self>) -> AnyElement {
        let tokens = *cx.ij_tokens().settings();
        let list = *cx.ij_tokens().list();
        let text = *cx.ij_tokens().text();
        let name: SharedString = ActiveKeymap::get(cx)
            .map(|keymap| keymap.name().clone())
            .unwrap_or_else(|| "None".into());
        let count = self.keymap_visible.len();
        let rows = self.keymap_rows.clone();
        let visible = self.keymap_visible.clone();
        let row_height = ij_px(list.row_height(), cx);
        let grid = tokens.grid_color();
        div()
            .flex()
            .flex_col()
            .size_full()
            .gap(ij_px(tokens.row_gap(), cx))
            .child(
                self.form_row(
                    "Keymap:",
                    div()
                        .text_color(text.foreground())
                        .child(name)
                        .into_any_element(),
                    cx,
                ),
            )
            .child(
                div()
                    .w(ij_px(tokens.combo_width(), cx) * 1.5)
                    .child(SearchField::new(&self.keymap_search)),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .border_1()
                    .border_color(cx.ij_tokens().separator().color())
                    .child(
                        uniform_list("keymap-rows", count, move |range, _, cx| {
                            range
                                .map(|ix| {
                                    let row = &rows[visible[ix]];
                                    div()
                                        .id(ElementId::from(SharedString::from(format!(
                                            "keymap-{}",
                                            row.id
                                        ))))
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .h(row_height)
                                        .px(ij_px(tokens.label_gap(), cx))
                                        .border_b_1()
                                        .border_color(grid)
                                        .hover(|style| style.bg(list.hover_background()))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .text_ellipsis()
                                                .whitespace_nowrap()
                                                .child(row.text.clone()),
                                        )
                                        .child(
                                            div()
                                                .flex_none()
                                                .text_color(text.info_foreground())
                                                .child(row.shortcuts.clone()),
                                        )
                                })
                                .collect()
                        })
                        .track_scroll(&self.keymap_scroll)
                        .size_full(),
                    ),
            )
            .into_any_element()
    }

    fn render_plugins(&self, cx: &mut Context<Self>) -> AnyElement {
        let tokens = *cx.ij_tokens().settings();
        let text = *cx.ij_tokens().text();
        let Some(catalog) = catalog(cx) else {
            return empty_state("No plugins installed", cx);
        };
        let plugins = catalog.plugins(cx);
        if plugins.is_empty() {
            return empty_state("No plugins installed", cx);
        }
        div()
            .id("settings-plugins")
            .flex()
            .flex_col()
            .border_1()
            .border_color(cx.ij_tokens().separator().color())
            .children(plugins.into_iter().map(|plugin| {
                let id = plugin.id().clone();
                let status: Option<(SharedString, IjColor)> =
                    match (self.plugin_errors.get(&id), plugin.state()) {
                        (Some(error), _) => Some((error.clone(), text.error_foreground())),
                        (None, PluginState::Failed(message)) => {
                            Some((message.clone(), text.error_foreground()))
                        }
                        (None, PluginState::Loading) => {
                            Some(("Loading…".into(), text.info_foreground()))
                        }
                        _ => None,
                    };
                let enabled = plugin.state().is_enabled();
                let toggle_id = id.clone();
                div()
                    .id(ElementId::from(SharedString::from(format!("plugin-{id}"))))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(ij_px(tokens.label_gap(), cx))
                    .p(ij_px(tokens.label_gap() + tokens.row_gap() / 2, cx))
                    .border_b_1()
                    .border_color(tokens.grid_color())
                    .child(IjIcon::new(icons::nodes::PLUGIN).size(IconSize::Toolbar))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .gap(ij_px(tokens.label_gap(), cx))
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(plugin.name().clone()),
                                    )
                                    .child(
                                        div()
                                            .text_color(text.info_foreground())
                                            .child(plugin.version().clone()),
                                    ),
                            )
                            .when(!plugin.description().is_empty(), |this| {
                                this.child(
                                    div()
                                        .text_color(text.info_foreground())
                                        .child(plugin.description().clone()),
                                )
                            })
                            .when_some(status, |this, (message, color)| {
                                this.child(div().text_color(color).child(message))
                            }),
                    )
                    .child(
                        Checkbox::new(ElementId::from(SharedString::from(format!(
                            "plugin-enabled-{id}"
                        ))))
                        .checked(enabled)
                        .accessibility_label(format!("Enable {}", plugin.name()))
                        .on_click(cx.listener(
                            move |this, checked: &bool, _, cx| {
                                this.toggle_plugin(&toggle_id, *checked, cx);
                            },
                        )),
                    )
            }))
            .into_any_element()
    }

    /// Enables or disables a plugin through the registered catalog.
    pub fn toggle_plugin(&mut self, id: &SharedString, enabled: bool, cx: &mut Context<Self>) {
        let Some(catalog) = catalog(cx) else {
            return;
        };
        match catalog.set_enabled(id, enabled, cx) {
            Ok(()) => {
                self.plugin_errors.remove(id);
            }
            Err(error) => {
                self.plugin_errors.insert(id.clone(), error);
            }
        }
        cx.notify();
    }

    fn render_group_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let tokens = *cx.ij_tokens().settings();
        let text = *cx.ij_tokens().text();
        let children = self.page.children();
        if children.is_empty() {
            return empty_state("Nothing to configure here yet", cx);
        }
        div()
            .flex()
            .flex_col()
            .gap(ij_px(tokens.row_gap(), cx))
            .children(children.iter().map(|child| {
                let page = *child;
                div()
                    .id(SharedString::from(format!("settings-link-{}", page.id())))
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
            SettingsPage::EditorFont => self.render_font(cx),
            SettingsPage::Keymap => self.render_keymap(cx),
            SettingsPage::Plugins => self.render_plugins(cx),
            SettingsPage::AppearanceBehavior | SettingsPage::Editor => self.render_group_page(cx),
            _ => empty_state("Nothing to configure here yet", cx),
        }
    }

    fn render_south(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = *cx.ij_tokens().settings();
        let button = *cx.ij_tokens().button();
        let insets = tokens.south_insets();
        let modified = self.is_modified(cx);
        let help_size = ij_px(button.minimum_size().height, cx);
        div()
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .border_t_1()
            .border_color(tokens.south_divider_color())
            .pt(ij_px(insets.top, cx))
            .pb(ij_px(insets.bottom, cx))
            .pl(ij_px(insets.left, cx))
            .pr(ij_px(insets.right, cx))
            .gap(ij_px(tokens.button_gap(), cx))
            .child(
                BaseButton::new("settings-help")
                    .accessibility_label("Help")
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(help_size)
                    .rounded_full()
                    .border_1()
                    .border_color(button.border_color())
                    .bg(button.background())
                    .on_click(|_, window, cx| {
                        window.dispatch_action(RunAction::new("HelpTopics").boxed_clone(), cx)
                    })
                    .child(IjIcon::new(icons::general::QUESTION_MARK)),
            )
            .child(div().flex_1())
            .child(
                PushButton::new("settings-ok", "OK")
                    .default_button()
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
                    .disabled(!modified)
                    .on_click({
                        let view = cx.entity().downgrade();
                        move |_, _, cx| {
                            view.update(cx, |this, cx| this.apply(cx)).ok();
                        }
                    }),
            )
    }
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = *cx.ij_tokens().settings();
        let size = tokens.dialog_size();
        let width = ij_px(size.width, cx).min(window.viewport_size().width);
        let side =
            (width * tokens.side_panel_proportion()).max(ij_px(tokens.side_panel_min_width(), cx));
        let content = tokens.content_insets();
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
            .child(self.render_title(cx))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h_0()
                    .border_t_1()
                    .border_color(tokens.south_divider_color())
                    .child(
                        div()
                            .flex_none()
                            .w(side)
                            .h_full()
                            .border_r_1()
                            .border_color(tokens.south_divider_color())
                            .child(self.render_tree(cx)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(self.render_banner(cx))
                            .child(
                                div()
                                    .id("settings-page")
                                    .flex_1()
                                    .min_h_0()
                                    .overflow_y_scroll()
                                    .pt(ij_px(content.top, cx))
                                    .pb(ij_px(content.bottom, cx))
                                    .pl(ij_px(content.left, cx))
                                    .pr(ij_px(content.right, cx))
                                    .child(self.render_page(cx)),
                            ),
                    ),
            )
            .child(self.render_south(cx))
    }
}
