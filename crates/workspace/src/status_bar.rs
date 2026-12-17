//! The status bar: a [`StatusBarWidgetRegistry`] of widget views, and
//! [`TextStatusWidget`], the stock text/icon widget.

use actions::{ActionId, RunAction};
use gpui_kit::prelude::*;
use gpui_kit::{
    Action as _, AnyView, Context, Entity, IntoElement, Render, SharedString, Window, div,
};
use ij_assets::{IconKey, icons};
use ij_ui::StatusBarWidget;

/// Ids of the built-in status bar widgets, as in IntelliJ's
/// `StatusBarWidgetFactory` ids.
pub mod widget_ids {
    /// Language server and indexing progress; empty until a provider fills it.
    pub const PROGRESS: &str = "InfoAndProgress";
    /// The caret position, `12:34`.
    pub const POSITION: &str = "Position";
    /// The line separator, `LF`.
    pub const LINE_SEPARATOR: &str = "LineSeparator";
    /// The file encoding, `UTF-8`.
    pub const ENCODING: &str = "Encoding";
    /// The indent, `4 spaces`.
    pub const INDENT: &str = "CodeStyleStatusBarWidget";
    /// The read-only toggle.
    pub const READ_ONLY: &str = "ReadOnlyAttribute";
    /// Notifications. The New UI shows them on the right stripe, so this
    /// id is free for a provider that wants a status bar bell.
    pub const NOTIFICATIONS: &str = "Notifications";
}

/// When a widget is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum StatusWidgetScope {
    /// Always.
    #[default]
    Always,
    /// Only while an editor tab is active, like the caret position.
    Editor,
}

/// One registered widget.
#[derive(Clone)]
struct Slot {
    id: SharedString,
    order: i32,
    scope: StatusWidgetScope,
    view: AnyView,
}

/// The widgets on the right of the status bar, ordered by `order` (lower
/// is further left).
///
/// The editor updates the stock widgets through [`Self::text_widget`];
/// plugins and the language client add their own views with
/// [`Self::add`]. A widget view renders one or more
/// [`ij_ui::StatusBarWidget`]s.
pub struct StatusBarWidgetRegistry {
    slots: Vec<Slot>,
    text_widgets: Vec<(SharedString, Entity<TextStatusWidget>)>,
}

impl StatusBarWidgetRegistry {
    pub(crate) fn new(cx: &mut Context<Self>) -> Self {
        let mut registry = Self {
            slots: Vec::new(),
            text_widgets: Vec::new(),
        };
        registry.add_text(
            widget_ids::POSITION,
            10,
            StatusWidgetScope::Editor,
            TextStatusWidget::new(widget_ids::POSITION)
                .text("1:1")
                .tooltip("Go to Line:Column")
                .action("GotoLine"),
            cx,
        );
        registry.add_text(
            widget_ids::LINE_SEPARATOR,
            20,
            StatusWidgetScope::Editor,
            TextStatusWidget::new(widget_ids::LINE_SEPARATOR)
                .text("LF")
                .tooltip("Line Separator: \\n"),
            cx,
        );
        registry.add_text(
            widget_ids::ENCODING,
            30,
            StatusWidgetScope::Editor,
            TextStatusWidget::new(widget_ids::ENCODING)
                .text("UTF-8")
                .tooltip("File Encoding: UTF-8"),
            cx,
        );
        registry.add_text(
            widget_ids::INDENT,
            40,
            StatusWidgetScope::Editor,
            TextStatusWidget::new(widget_ids::INDENT)
                .text("4 spaces")
                .tooltip("Indent: 4 spaces"),
            cx,
        );
        registry.add_text(
            widget_ids::READ_ONLY,
            50,
            StatusWidgetScope::Editor,
            TextStatusWidget::new(widget_ids::READ_ONLY)
                .icon(icons::general::UNLOCKED)
                .tooltip("Make File Read-Only"),
            cx,
        );
        registry
    }

    fn add_text(
        &mut self,
        id: &'static str,
        order: i32,
        scope: StatusWidgetScope,
        widget: TextStatusWidget,
        cx: &mut Context<Self>,
    ) {
        let entity = cx.new(|_| widget);
        self.text_widgets
            .push((SharedString::new_static(id), entity.clone()));
        self.add(id, order, scope, entity.into(), cx);
    }

    /// Adds a widget view, replacing one with the same id.
    pub fn add(
        &mut self,
        id: impl Into<SharedString>,
        order: i32,
        scope: StatusWidgetScope,
        view: AnyView,
        cx: &mut Context<Self>,
    ) {
        let id = id.into();
        self.slots.retain(|slot| slot.id != id);
        self.slots.push(Slot {
            id,
            order,
            scope,
            view,
        });
        self.slots.sort_by_key(|slot| slot.order);
        cx.notify();
    }

    /// Removes a widget.
    pub fn remove(&mut self, id: &str, cx: &mut Context<Self>) {
        self.slots.retain(|slot| slot.id.as_ref() != id);
        self.text_widgets
            .retain(|(widget, _)| widget.as_ref() != id);
        cx.notify();
    }

    /// Whether a widget with `id` is registered.
    pub fn contains(&self, id: &str) -> bool {
        self.slots.iter().any(|slot| slot.id.as_ref() == id)
    }

    /// The ids in display order.
    pub fn ids(&self) -> Vec<SharedString> {
        self.slots.iter().map(|slot| slot.id.clone()).collect()
    }

    /// A stock text widget, to update its text.
    pub fn text_widget(&self, id: &str) -> Option<Entity<TextStatusWidget>> {
        self.text_widgets
            .iter()
            .find(|(widget, _)| widget.as_ref() == id)
            .map(|(_, entity)| entity.clone())
    }

    /// The views to draw, given whether an editor is active.
    pub(crate) fn visible_views(&self, editor_active: bool) -> Vec<AnyView> {
        self.slots
            .iter()
            .filter(|slot| editor_active || slot.scope == StatusWidgetScope::Always)
            .map(|slot| slot.view.clone())
            .collect()
    }
}

/// A status bar widget showing text, an icon, or both; a click runs an
/// action.
pub struct TextStatusWidget {
    id: SharedString,
    text: Option<SharedString>,
    icon: Option<IconKey>,
    tooltip: Option<SharedString>,
    action: Option<ActionId>,
}

impl TextStatusWidget {
    /// An empty widget called `id`.
    pub fn new(id: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            text: None,
            icon: None,
            tooltip: None,
            action: None,
        }
    }

    /// The text.
    pub fn text(mut self, text: impl Into<SharedString>) -> Self {
        self.text = Some(text.into());
        self
    }

    /// The icon.
    pub fn icon(mut self, icon: IconKey) -> Self {
        self.icon = Some(icon);
        self
    }

    /// The tooltip.
    pub fn tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        self.tooltip = Some(tooltip.into());
        self
    }

    /// The action a click runs.
    pub fn action(mut self, id: impl Into<ActionId>) -> Self {
        self.action = Some(id.into());
        self
    }

    /// Replaces the text.
    pub fn set_text(&mut self, text: Option<SharedString>, cx: &mut Context<Self>) {
        self.text = text;
        cx.notify();
    }

    /// Replaces the icon.
    pub fn set_icon(&mut self, icon: Option<IconKey>, cx: &mut Context<Self>) {
        self.icon = icon;
        cx.notify();
    }

    /// Replaces the tooltip.
    pub fn set_tooltip(&mut self, tooltip: Option<SharedString>, cx: &mut Context<Self>) {
        self.tooltip = tooltip;
        cx.notify();
    }

    /// The current text.
    pub fn current_text(&self) -> Option<&SharedString> {
        self.text.as_ref()
    }
}

impl Render for TextStatusWidget {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        if self.text.is_none() && self.icon.is_none() {
            return div().into_any_element();
        }
        let action = self.action.clone();
        StatusBarWidget::new(SharedString::from(format!("status-{}", self.id)))
            .when_some(self.text.clone(), StatusBarWidget::text)
            .when_some(self.icon, StatusBarWidget::icon)
            .when_some(self.tooltip.clone(), StatusBarWidget::tooltip)
            .when_some(action, |this, action| {
                this.on_click(move |_, window, cx| {
                    window.dispatch_action(RunAction::new(action.clone()).boxed_clone(), cx);
                })
            })
            .into_any_element()
    }
}
