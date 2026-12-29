use std::rc::Rc;

use gpui_kit::{Action, App, Global, KeyContext, SharedString, Window};
use indexmap::IndexMap;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::group::{GroupAnchor, GroupItem, arrange};
use crate::{ActionId, ActionSpec};

/// What runs when an action is performed.
pub type ActionHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// Reads an action's current state, for example whether a toggle is on.
pub type ActionState<T> = Rc<dyn Fn(&App) -> T>;

/// The GPUI action every keymap binding and menu item dispatches: run the
/// registered action with this id.
///
/// One data-carrying GPUI action stands in for all dynamic actions, so
/// bindings can target ids that plugins register at runtime. Its JSON name is
/// `intelicraft::RunAction`, for example
/// `["intelicraft::RunAction", { "id": "GotoAction" }]` in a keymap file.
///
/// Dispatch it from a view with
/// `window.dispatch_action(RunAction::new("GotoAction").boxed_clone(), cx)`,
/// and handle it on the workspace root with
/// `.on_action(actions::handle_run_action)`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Action)]
#[action(namespace = intelicraft)]
#[serde(deny_unknown_fields)]
pub struct RunAction {
    id: ActionId,
}

impl RunAction {
    /// Targets the action `id`.
    pub fn new(id: impl Into<ActionId>) -> Self {
        Self { id: id.into() }
    }

    /// The id of the action to run.
    pub fn id(&self) -> &ActionId {
        &self.id
    }
}

/// The application's actions: their specs and handlers, keyed by id.
///
/// A GPUI global, installed by [`init`](crate::init). Plugins register specs
/// and handlers when they load and unregister them when they unload. Specs
/// iterate in registration order, which Find Action uses as a tie-breaker.
#[derive(Default)]
pub struct ActionRegistry {
    specs: IndexMap<ActionId, ActionSpec>,
    handlers: IndexMap<ActionId, ActionHandler>,
    /// Actions added to groups, by group id, in the order they were added.
    groups: IndexMap<SharedString, Vec<(ActionId, GroupAnchor)>>,
    /// The ids views handle themselves through their own [`RunAction`]
    /// listener, by the views' key context identifier.
    view_actions: IndexMap<SharedString, Vec<ActionId>>,
    /// The main menu groups each action is in, outermost first.
    group_paths: IndexMap<ActionId, Vec<SharedString>>,
    /// The state of the toggle actions (IntelliJ's `ToggleAction`).
    toggles: IndexMap<ActionId, ActionState<bool>>,
    /// The texts that replace a spec's text while the action shows
    /// (`AnAction.update` changing the presentation).
    texts: IndexMap<ActionId, ActionState<SharedString>>,
}

impl Global for ActionRegistry {}

impl ActionRegistry {
    /// The registry global. Panics if [`init`](crate::init) was not called.
    pub fn global(cx: &App) -> &Self {
        cx.global::<Self>()
    }

    /// The registry global, mutably. Panics if [`init`](crate::init) was not called.
    pub fn global_mut(cx: &mut App) -> &mut Self {
        cx.global_mut::<Self>()
    }

    /// Adds or replaces a spec, returning the one it replaced.
    pub fn register(&mut self, spec: ActionSpec) -> Option<ActionSpec> {
        self.specs.insert(spec.id().clone(), spec)
    }

    /// Removes an action's spec and handler, returning the spec.
    pub fn unregister(&mut self, id: &str) -> Option<ActionSpec> {
        self.handlers.shift_remove(id);
        self.group_paths.shift_remove(id);
        self.toggles.shift_remove(id);
        self.texts.shift_remove(id);
        for added in self.groups.values_mut() {
            added.retain(|(action, _)| action.as_str() != id);
        }
        self.specs.shift_remove(id)
    }

    /// The spec registered for `id`.
    pub fn spec(&self, id: &str) -> Option<&ActionSpec> {
        self.specs.get(id)
    }

    /// Every registered spec, in registration order.
    pub fn specs(&self) -> impl Iterator<Item = &ActionSpec> {
        self.specs.values()
    }

    /// Sets what runs when `id` is performed, replacing any previous handler.
    ///
    /// A handler may be set before or without a spec; actions without a spec
    /// can be run but do not appear in Find Action.
    pub fn on_run(
        &mut self,
        id: impl Into<ActionId>,
        handler: impl Fn(&mut Window, &mut App) + 'static,
    ) {
        self.handlers.insert(id.into(), Rc::new(handler));
    }

    /// Removes the handler for `id`, keeping its spec.
    pub fn remove_handler(&mut self, id: &str) -> Option<ActionHandler> {
        self.handlers.shift_remove(id)
    }

    /// The handler for `id`.
    pub fn handler(&self, id: &str) -> Option<ActionHandler> {
        self.handlers.get(id).cloned()
    }

    /// Whether `id` has a handler and can be run.
    pub fn has_handler(&self, id: &str) -> bool {
        self.handlers.contains_key(id)
    }

    /// Whether a global handler or at least one view implements the command.
    /// A command picker can offer it even when its view lacks focus.
    pub fn has_implementation(&self, id: &str) -> bool {
        self.has_handler(id)
            || self
                .view_actions
                .values()
                .any(|ids| ids.iter().any(|action| action.as_str() == id))
    }

    /// Declares that a view whose element has the key context `context`
    /// handles `ids` in its own [`RunAction`] listener, so they are enabled
    /// while focus is in that view (see [`is_enabled`](Self::is_enabled)).
    pub fn handle_in_view(
        &mut self,
        context: impl Into<SharedString>,
        ids: impl IntoIterator<Item = impl Into<ActionId>>,
    ) {
        let handled = self.view_actions.entry(context.into()).or_default();
        for id in ids {
            let id = id.into();
            if !handled.contains(&id) {
                handled.push(id);
            }
        }
    }

    /// Whether `id` can run with focus where the key contexts are
    /// `contexts` (outermost first, as `Window::context_stack` gives them):
    /// it has a handler, or a view on that path declared it with
    /// [`handle_in_view`](Self::handle_in_view). IntelliJ greys out the
    /// actions this is false for, and clicking them does nothing.
    pub fn is_enabled(&self, id: &str, contexts: &[KeyContext]) -> bool {
        self.has_handler(id) || self.is_handled_in_view(id, contexts)
    }

    /// Whether a view on the focus path described by `contexts` declared
    /// `id` with [`handle_in_view`](Self::handle_in_view), so a
    /// [`RunAction`] dispatched there reaches that view's listener.
    pub fn is_handled_in_view(&self, id: &str, contexts: &[KeyContext]) -> bool {
        self.view_actions.iter().any(|(context, ids)| {
            ids.iter().any(|handled| handled.as_str() == id)
                && contexts.iter().any(|stack| stack.contains(context))
        })
    }

    /// Records that `id` is in the menu group `path` (outermost first, for
    /// example `["Edit", "Find"]`). Find Action shows the path beside the
    /// action, as IntelliJ's `GotoActionModel` does with its group
    /// mapping.
    pub fn set_group_path(
        &mut self,
        id: impl Into<ActionId>,
        path: impl IntoIterator<Item = impl Into<SharedString>>,
    ) {
        self.group_paths
            .insert(id.into(), path.into_iter().map(Into::into).collect());
    }

    /// The menu group path of `id`, if it is in one.
    pub fn group_path(&self, id: &str) -> Option<&[SharedString]> {
        self.group_paths.get(id).map(Vec::as_slice)
    }

    /// Makes `id` a toggle action whose state `is_selected` reads
    /// (IntelliJ's `ToggleAction.isSelected`): Find Action shows a switch
    /// for it.
    pub fn on_toggle_state(
        &mut self,
        id: impl Into<ActionId>,
        is_selected: impl Fn(&App) -> bool + 'static,
    ) {
        self.toggles.insert(id.into(), Rc::new(is_selected));
    }

    /// How to read the state of `id`, if it is a toggle action.
    pub fn toggle_state(&self, id: &str) -> Option<ActionState<bool>> {
        self.toggles.get(id).cloned()
    }

    /// Gives `id` a text that depends on the application's state, shown
    /// instead of the spec's text, as an action's `update` changes its
    /// presentation in IntelliJ. Find Action still matches the spec's
    /// text (the template presentation).
    pub fn on_update_text(
        &mut self,
        id: impl Into<ActionId>,
        text: impl Fn(&App) -> SharedString + 'static,
    ) {
        self.texts.insert(id.into(), Rc::new(text));
    }

    /// How to read the current text of `id`, if it changes.
    pub fn text_state(&self, id: &str) -> Option<ActionState<SharedString>> {
        self.texts.get(id).cloned()
    }

    /// Adds `action` to the group `group` (for example
    /// [`TOOLS_MENU`](crate::TOOLS_MENU)), or moves it to `anchor` when it
    /// is there already. Unregistering the action removes it again.
    pub fn add_to_group(
        &mut self,
        group: impl Into<SharedString>,
        action: impl Into<ActionId>,
        anchor: GroupAnchor,
    ) {
        let action = action.into();
        let added = self.groups.entry(group.into()).or_default();
        added.retain(|(existing, _)| *existing != action);
        added.push((action, anchor));
    }

    /// Takes `action` out of `group`. Returns whether it was there.
    pub fn remove_from_group(&mut self, group: &str, action: &str) -> bool {
        let Some(added) = self.groups.get_mut(group) else {
            return false;
        };
        let before = added.len();
        added.retain(|(existing, _)| existing.as_str() != action);
        added.len() != before
    }

    /// The actions added to `group`, in the order they were added.
    pub fn group_additions(&self, group: &str) -> &[(ActionId, GroupAnchor)] {
        self.groups.get(group).map_or(&[], Vec::as_slice)
    }

    /// Merges the actions added to `group` into the group's own items:
    /// [`GroupAnchor::First`] ones before them, anchored ones next to their
    /// target, the rest after them. `id_of` names the action of an own
    /// item; separators and submenus return `None`.
    pub fn arrange_group<T>(
        &self,
        group: &str,
        own: Vec<T>,
        id_of: impl Fn(&T) -> Option<&str>,
    ) -> Vec<GroupItem<T>> {
        arrange(own, self.group_additions(group), id_of)
    }
}

/// Runs the handler registered for `id`. Returns `false` when there is none.
///
/// The handler is cloned out of the registry first, so it may itself change
/// the registry or run other actions.
pub fn run_action(id: &str, window: &mut Window, cx: &mut App) -> bool {
    let Some(handler) = cx
        .try_global::<ActionRegistry>()
        .and_then(|registry| registry.handler(id))
    else {
        return false;
    };
    handler(window, cx);
    true
}

/// The text `id` shows now: the one [`ActionRegistry::on_update_text`]
/// gives, else its spec's text.
pub fn action_text(id: &str, cx: &App) -> Option<SharedString> {
    let registry = cx.try_global::<ActionRegistry>()?;
    match registry.text_state(id) {
        Some(text) => Some(text(cx)),
        None => registry.spec(id).map(|spec| spec.text().clone()),
    }
}

/// Whether the toggle action `id` is on; `None` when it is not a toggle.
pub fn toggle_state(id: &str, cx: &App) -> Option<bool> {
    let state = cx.try_global::<ActionRegistry>()?.toggle_state(id)?;
    Some(state(cx))
}

/// Whether `id` can run with the window's current focus: see
/// [`ActionRegistry::is_enabled`].
pub fn is_action_enabled(id: &str, window: &Window, cx: &App) -> bool {
    cx.try_global::<ActionRegistry>()
        .is_some_and(|registry| registry.is_enabled(id, &window.context_stack()))
}

/// The [`RunAction`] listener for the workspace root:
/// `div().on_action(actions::handle_run_action)`.
///
/// When the id has no handler the action propagates, so GPUI tries the next
/// binding for the same keystroke. That mirrors IntelliJ running the first
/// enabled action among those sharing a shortcut.
pub fn handle_run_action(action: &RunAction, window: &mut Window, cx: &mut App) {
    if !run_action(action.id().as_str(), window, cx) {
        cx.propagate();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn register_and_unregister() {
        let mut registry = ActionRegistry::default();
        assert!(
            registry
                .register(ActionSpec::new("GotoFile", "Go to File…"))
                .is_none()
        );
        registry.register(ActionSpec::new("GotoAction", "Find Action…"));
        registry.on_run("GotoAction", |_, _| {});
        let replaced = registry.register(ActionSpec::new("GotoFile", "File…"));
        assert_eq!(replaced.unwrap().text(), "Go to File…");

        let ids: Vec<_> = registry.specs().map(|s| s.id().as_str()).collect();
        assert_eq!(ids, ["GotoFile", "GotoAction"]);
        assert!(registry.has_handler("GotoAction"));

        registry.unregister("GotoAction");
        assert!(registry.spec("GotoAction").is_none());
        assert!(!registry.has_handler("GotoAction"));
    }

    #[test]
    fn enabled_by_handler_or_by_a_view_on_the_focus_path() {
        let mut registry = ActionRegistry::default();
        registry.on_run("SaveAll", |_, _| {});
        registry.handle_in_view("FileEditor", ["$Copy"]);
        let editor = [
            KeyContext::parse("Workspace").unwrap(),
            KeyContext::parse("FileEditor").unwrap(),
        ];
        let tree = [KeyContext::parse("Workspace").unwrap()];
        assert!(registry.is_enabled("SaveAll", &tree));
        assert!(registry.is_enabled("$Copy", &editor));
        assert!(!registry.is_enabled("$Copy", &tree));
        assert!(!registry.is_enabled("Dead", &editor));
    }

    #[test]
    fn run_action_round_trips_through_json() {
        let action = RunAction::new("GotoAction");
        assert_eq!(RunAction::name_for_type(), "intelicraft::RunAction");
        let built = RunAction::build(serde_json::json!({ "id": "GotoAction" })).unwrap();
        assert!(built.partial_eq(&action));
        assert!(RunAction::build(serde_json::json!({ "id": 1 })).is_err());
    }
}
