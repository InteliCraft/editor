//! Editor tab content: the [`EditorItemView`] extension point, its
//! object-safe [`EditorItem`] handle, persistence through
//! [`EditorItemRegistry`], and the dock panel that hosts an item.

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::base::dock::{Panel, PanelEvent, PanelInfo, PanelState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyView, App, Context, Entity, EventEmitter, FocusHandle, Focusable, Global, IntoElement,
    Render, SharedString, Subscription, Task, Window, div,
};
use ij_assets::IconKey;
use ij_theme::ActiveIjTheme as _;
use serde::{Deserialize, Serialize};

/// A view that can be opened as an editor tab, such as a file editor.
///
/// Implement it on the view; the workspace holds the entity behind the
/// object-safe [`EditorItem`] handle, which every `Entity<T>` of an
/// `EditorItemView` implements.
#[allow(unused_variables)]
pub trait EditorItemView: Render + Focusable {
    /// The tab title, usually the file name.
    fn tab_title(&self, cx: &App) -> SharedString;

    /// The tab icon, usually the file type icon.
    fn tab_icon(&self, cx: &App) -> Option<IconKey> {
        None
    }

    /// Whether the item has unsaved changes.
    fn is_modified(&self, cx: &App) -> bool {
        false
    }

    /// Saves a modified item before closing. A failed save keeps the tab open.
    fn save_before_close(&self, cx: &mut App) -> Task<bool> {
        Task::ready(false)
    }

    /// The color of the tab title, such as a VCS file status color;
    /// `None` keeps the tab's own.
    fn tab_title_color(&self, cx: &App) -> Option<gpui_kit::Hsla> {
        None
    }

    /// The tab background: the file color of the item's scope (Settings ›
    /// File Colors). `None` keeps the tab's own.
    fn tab_background(&self, cx: &App) -> Option<gpui_kit::Hsla> {
        None
    }

    /// The navigation path the status bar shows while the item is active,
    /// from the project root to the file (and symbol).
    fn breadcrumbs(&self, cx: &App) -> Vec<SharedString> {
        Vec::new()
    }

    /// A second view of the same content for Split Right / Split Down.
    /// `None` moves the tab instead of duplicating it.
    fn duplicate(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<Self>>
    where
        Self: Sized,
    {
        None
    }

    /// What reopens the item in a later session; `None` is not restored.
    fn persisted_state(&self, cx: &App) -> Option<EditorItemState> {
        None
    }
}

/// The object-safe handle the workspace keeps for an [`EditorItemView`].
pub trait EditorItem: 'static {
    /// See [`EditorItemView::tab_title`].
    fn tab_title(&self, cx: &App) -> SharedString;
    /// See [`EditorItemView::tab_icon`].
    fn tab_icon(&self, cx: &App) -> Option<IconKey>;
    /// See [`EditorItemView::is_modified`].
    fn is_modified(&self, cx: &App) -> bool;
    /// See [`EditorItemView::save_before_close`].
    fn save_before_close(&self, cx: &mut App) -> Task<bool>;
    /// See [`EditorItemView::tab_title_color`].
    fn tab_title_color(&self, cx: &App) -> Option<gpui_kit::Hsla>;
    /// See [`EditorItemView::tab_background`].
    fn tab_background(&self, cx: &App) -> Option<gpui_kit::Hsla>;
    /// See [`EditorItemView::breadcrumbs`].
    fn breadcrumbs(&self, cx: &App) -> Vec<SharedString>;
    /// See [`EditorItemView::duplicate`].
    fn duplicate(&self, window: &mut Window, cx: &mut App) -> Option<Rc<dyn EditorItem>>;
    /// See [`EditorItemView::persisted_state`].
    fn persisted_state(&self, cx: &App) -> Option<EditorItemState>;
    /// The view to draw.
    fn view(&self) -> AnyView;
    /// The item's focus handle.
    fn focus_handle(&self, cx: &App) -> FocusHandle;
}

impl<T: EditorItemView> EditorItem for Entity<T> {
    fn tab_title(&self, cx: &App) -> SharedString {
        self.read(cx).tab_title(cx)
    }

    fn tab_icon(&self, cx: &App) -> Option<IconKey> {
        self.read(cx).tab_icon(cx)
    }

    fn is_modified(&self, cx: &App) -> bool {
        self.read(cx).is_modified(cx)
    }

    fn save_before_close(&self, cx: &mut App) -> Task<bool> {
        self.update(cx, |item, cx| item.save_before_close(cx))
    }

    fn tab_title_color(&self, cx: &App) -> Option<gpui_kit::Hsla> {
        self.read(cx).tab_title_color(cx)
    }

    fn tab_background(&self, cx: &App) -> Option<gpui_kit::Hsla> {
        self.read(cx).tab_background(cx)
    }

    fn breadcrumbs(&self, cx: &App) -> Vec<SharedString> {
        self.read(cx).breadcrumbs(cx)
    }

    fn duplicate(&self, window: &mut Window, cx: &mut App) -> Option<Rc<dyn EditorItem>> {
        self.update(cx, |item, cx| item.duplicate(window, cx))
            .map(|entity| Rc::new(entity) as Rc<dyn EditorItem>)
    }

    fn persisted_state(&self, cx: &App) -> Option<EditorItemState> {
        self.read(cx).persisted_state(cx)
    }

    fn view(&self) -> AnyView {
        self.clone().into()
    }

    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.read(cx).focus_handle(cx)
    }
}

/// The persisted form of an editor item: a kind that names its
/// [`EditorItemRegistry`] builder, and builder-specific data such as a path.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EditorItemState {
    kind: SharedString,
    data: serde_json::Value,
}

impl EditorItemState {
    /// A state for the builder registered as `kind`.
    pub fn new(kind: impl Into<SharedString>, data: serde_json::Value) -> Self {
        Self {
            kind: kind.into(),
            data,
        }
    }

    /// The builder name.
    pub fn kind(&self) -> &SharedString {
        &self.kind
    }

    /// The builder's data.
    pub fn data(&self) -> &serde_json::Value {
        &self.data
    }
}

type ItemBuilder =
    Rc<dyn Fn(&EditorItemState, &mut Window, &mut App) -> Option<Rc<dyn EditorItem>>>;

/// Rebuilds editor items from a saved layout, keyed by
/// [`EditorItemState::kind`]. A global; the editor crate registers its file
/// editor here, before the workspace opens.
#[derive(Default)]
pub struct EditorItemRegistry {
    builders: HashMap<SharedString, ItemBuilder>,
}

impl Global for EditorItemRegistry {}

impl EditorItemRegistry {
    /// Registers the builder for `kind`, replacing any previous one.
    pub fn register(
        cx: &mut App,
        kind: impl Into<SharedString>,
        build: impl Fn(&EditorItemState, &mut Window, &mut App) -> Option<Rc<dyn EditorItem>> + 'static,
    ) {
        cx.default_global::<Self>()
            .builders
            .insert(kind.into(), Rc::new(build));
    }

    /// Rebuilds an item; `None` when no builder knows the kind or the
    /// builder declines.
    pub fn build(
        state: &EditorItemState,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Rc<dyn EditorItem>> {
        let build = cx
            .try_global::<Self>()
            .and_then(|registry| registry.builders.get(state.kind()).cloned())?;
        build(state, window, cx)
    }
}

/// What an [`EditorPanel`] reports to the workspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EditorPanelEvent {
    /// Focus moved into the item.
    Focused,
}

/// The dock panel that hosts one editor item in a tab group.
pub struct EditorPanel {
    item: Rc<dyn EditorItem>,
    _focus_in: Subscription,
}

/// The persisted panel name of every editor tab.
pub(crate) const EDITOR_PANEL_NAME: &str = "intelicraft.EditorItem";

impl EditorPanel {
    pub(crate) fn new(
        item: Rc<dyn EditorItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = item.focus_handle(cx);
        let focus_in = cx.on_focus_in(&focus, window, |_, _, cx| {
            cx.emit(EditorPanelEvent::Focused);
        });
        Self {
            item,
            _focus_in: focus_in,
        }
    }

    /// The hosted item.
    pub fn item(&self) -> &Rc<dyn EditorItem> {
        &self.item
    }
}

impl EventEmitter<PanelEvent> for EditorPanel {}
impl EventEmitter<EditorPanelEvent> for EditorPanel {}

impl Focusable for EditorPanel {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.item.focus_handle(cx)
    }
}

impl Panel for EditorPanel {
    fn panel_name(&self) -> &'static str {
        EDITOR_PANEL_NAME
    }

    fn zoomable(&self, _: &App) -> bool {
        false
    }

    fn dump(&self, cx: &App) -> PanelState {
        let mut state = PanelState::new(EDITOR_PANEL_NAME);
        state.info = PanelInfo::panel(
            self.item
                .persisted_state(cx)
                .and_then(|state| serde_json::to_value(state).ok())
                .unwrap_or(serde_json::Value::Null),
        );
        state
    }
}

impl Render for EditorPanel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.item.view())
    }
}

/// A stand-in editor tab: a title, an icon, a path for the breadcrumbs, and
/// optional text, drawn in the editor font. It persists as the
/// `"placeholder"` kind.
pub struct PlaceholderEditor {
    title: SharedString,
    icon: Option<IconKey>,
    path: Vec<SharedString>,
    text: Option<SharedString>,
    focus: FocusHandle,
}

/// The [`EditorItemState::kind`] of a [`PlaceholderEditor`].
pub const PLACEHOLDER_KIND: &str = "placeholder";

impl PlaceholderEditor {
    /// A placeholder titled `title`.
    pub fn new(title: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self {
            title: title.into(),
            icon: None,
            path: Vec::new(),
            text: None,
            focus: cx.focus_handle(),
        }
    }

    /// The tab icon.
    pub fn icon(mut self, icon: IconKey) -> Self {
        self.icon = Some(icon);
        self
    }

    /// The breadcrumb path, project root first.
    pub fn path(mut self, path: impl IntoIterator<Item = impl Into<SharedString>>) -> Self {
        self.path = path.into_iter().map(Into::into).collect();
        self
    }

    /// Text drawn in the editor font.
    pub fn text(mut self, text: impl Into<SharedString>) -> Self {
        self.text = Some(text.into());
        self
    }

    /// Registers the builder that restores placeholders from a saved layout.
    pub(crate) fn register(cx: &mut App) {
        EditorItemRegistry::register(cx, PLACEHOLDER_KIND, |state, _, cx| {
            let saved: PlaceholderData = serde_json::from_value(state.data().clone()).ok()?;
            let entity = cx.new(|cx| {
                let mut editor = PlaceholderEditor::new(saved.title, cx).path(saved.path);
                editor.icon = saved.icon.as_deref().and_then(IconKey::from_name);
                editor
            });
            Some(Rc::new(entity) as Rc<dyn EditorItem>)
        });
    }
}

#[derive(Serialize, Deserialize)]
struct PlaceholderData {
    title: SharedString,
    icon: Option<String>,
    path: Vec<SharedString>,
}

impl Focusable for PlaceholderEditor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EditorItemView for PlaceholderEditor {
    fn tab_title(&self, _: &App) -> SharedString {
        self.title.clone()
    }

    fn tab_icon(&self, _: &App) -> Option<IconKey> {
        self.icon
    }

    fn breadcrumbs(&self, _: &App) -> Vec<SharedString> {
        self.path.clone()
    }

    fn duplicate(&self, _: &mut Window, cx: &mut Context<Self>) -> Option<Entity<Self>> {
        let (title, icon, path, text) = (
            self.title.clone(),
            self.icon,
            self.path.clone(),
            self.text.clone(),
        );
        Some(cx.new(|cx| PlaceholderEditor {
            title,
            icon,
            path,
            text,
            focus: cx.focus_handle(),
        }))
    }

    fn persisted_state(&self, _: &App) -> Option<EditorItemState> {
        let data = PlaceholderData {
            title: self.title.clone(),
            icon: self.icon.map(|icon| icon.name().to_owned()),
            path: self.path.clone(),
        };
        Some(EditorItemState::new(
            PLACEHOLDER_KIND,
            serde_json::to_value(data).ok()?,
        ))
    }
}

impl Render for PlaceholderEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let scheme = cx.ij_theme().scheme();
        let tokens = cx.ij_tokens();
        let foreground = scheme
            .default_foreground()
            .unwrap_or_else(|| tokens.editor().foreground());
        div()
            .id("placeholder-editor")
            .track_focus(&self.focus)
            .size_full()
            .font_family(ij_assets::EDITOR_FONT_FAMILY)
            .text_color(foreground)
            .whitespace_nowrap()
            .when_some(self.text.clone(), |this, text| {
                this.children(
                    text.lines()
                        .map(|line| div().child(SharedString::from(line.to_owned())))
                        .collect::<Vec<_>>(),
                )
            })
    }
}
