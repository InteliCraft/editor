//! Settings › Keymap: IntelliJ's `KeymapPanel`.
//!
//! - The keymap selector (`KeymapSelector`): the keymaps in a combo box, the
//!   bundled ones bold and the user's indented under the keymap they derive
//!   from; a gear menu with Duplicate…, Rename…, Restore Defaults and
//!   Delete…, whose names are edited in place of the combo box.
//! - The actions tree (`ActionsTree`), grouped as IntelliJ groups it, with
//!   each action's shortcuts as key caps on the right; search by text and
//!   Find Actions by Shortcut.
//! - Editing an action (right-click, Enter or a double click): Add Keyboard
//!   Shortcut, Remove <shortcut>, Remove All Shortcuts, Reset Shortcuts.
//!   Editing a bundled or plugin keymap first makes a copy and selects it
//!   (`KeymapSchemeManager.getMutableKeymap`).
//!
//! Changes stay in the panel until the Settings dialog's Apply or OK, which
//! hand them to the [`KeymapManager`]; Cancel drops them.

mod filter;
mod key_caps;
mod shortcut_dialog;
mod strokes;
mod tree;

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use actions::{
    ActionId, ActiveKeymap, KeyboardShortcut, Keymap, KeymapKind, KeymapLibrary, KeymapManager,
    LINUX_DEFAULT_KEYMAP, ResolvedKeymap, Shortcut, display_shortcut, install_active_keymap,
    is_registered, keymap_presentable_name,
};
use gpui_kit::component::IndexPath;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::select::{Select, SelectEvent, SelectItem, SelectState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Bounds, Context, Entity, FocusHandle, FontWeight, IntoElement, KeyBinding,
    MouseButton, Pixels, Point, ScrollStrategy, SharedString, Subscription,
    UniformListScrollHandle, Window, canvas, div, point, uniform_list,
};
use ij_assets::icons;
use ij_theme::{ActiveIjTheme as _, ij_px, ij_px_f};
use ij_ui::{ActionButton, SearchField, TreeRow};

pub use filter::ShortcutFilterPopup;
pub use shortcut_dialog::{ConflictLine, KEYBOARD_SHORTCUT_TITLE, KeyboardShortcutDialog};

use key_caps::KeyCaps;
use shortcut_dialog::{ConflictChoice, open_conflict_warning, open_keyboard_shortcut_dialog};
use tree::{ActionTree, PluginActions, Row, RowKey, TreeFilter, shortcuts_text};

/// The key context of the actions tree.
const TREE_CONTEXT: &str = "KeymapActionsTree";
/// The key context of the keymap name editor.
const NAME_CONTEXT: &str = "KeymapNameEditor";

gpui_kit::actions!(
    keymap_panel,
    [
        SelectPrevious,
        SelectNext,
        ExpandNode,
        CollapseNode,
        EditShortcuts,
        CancelNameEdit
    ]
);

/// Binds the actions tree's keys: arrows move and fold, Enter edits.
pub(crate) fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("up", SelectPrevious, Some(TREE_CONTEXT)),
        KeyBinding::new("down", SelectNext, Some(TREE_CONTEXT)),
        KeyBinding::new("right", ExpandNode, Some(TREE_CONTEXT)),
        KeyBinding::new("left", CollapseNode, Some(TREE_CONTEXT)),
        KeyBinding::new("enter", EditShortcuts, Some(TREE_CONTEXT)),
        KeyBinding::new("escape", CancelNameEdit, Some(NAME_CONTEXT)),
    ]);
}

/// A keymap in the combo box.
#[derive(Clone)]
struct KeymapChoice {
    name: SharedString,
    label: SharedString,
    custom: bool,
}

impl SelectItem for KeymapChoice {
    type Value = SharedString;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn render(&self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        // `useBoldForNonRemovableSchemes`, `getIndent`: bundled bold, the
        // user's keymaps one level in.
        let indent = cx.ij_tokens().settings().group_indent();
        div()
            .when(self.custom, |this| this.pl(ij_px(indent, cx)))
            .when(!self.custom, |this| this.font_weight(FontWeight::BOLD))
            .child(self.label.clone())
    }

    fn value(&self) -> &SharedString {
        &self.name
    }
}

/// What the name editor is for.
#[derive(Clone, Debug, PartialEq, Eq)]
enum NameEditKind {
    Duplicate,
    Rename,
}

struct NameEdit {
    kind: NameEditKind,
    initial: SharedString,
    input: Entity<InputState>,
}

/// The message beside the selector: "Based on … keymap", the editing hint,
/// or a name error.
#[derive(Clone)]
struct Info {
    text: SharedString,
    error: bool,
}

/// Settings › Keymap.
pub struct KeymapPanel {
    focus: FocusHandle,
    library: KeymapLibrary,
    kinds: HashMap<SharedString, KeymapKind>,
    default_name: SharedString,
    selected: SharedString,
    resolved: ResolvedKeymap,
    parent_resolved: Option<ResolvedKeymap>,
    tree: Rc<ActionTree>,
    combo: Entity<SelectState<Vec<KeymapChoice>>>,
    name_edit: Option<NameEdit>,
    info: Option<Info>,
    search: Entity<InputState>,
    shortcut_filter: Option<Shortcut>,
    expanded: HashSet<SharedString>,
    selection: Option<RowKey>,
    rows: Rc<Vec<Row>>,
    scroll: UniformListScrollHandle,
    selection_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    apply_error: Option<SharedString>,
    _subscriptions: Vec<Subscription>,
}

impl KeymapPanel {
    /// The panel over the keymaps of the [`KeymapManager`], or over the
    /// bundled keymaps when the application has none.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (library, kinds, default_name, active) = match KeymapManager::try_global(cx) {
            Some(manager) => (
                manager.library(|id| is_registered(id, cx)),
                manager
                    .keymaps()
                    .into_iter()
                    .map(|info| (info.name().clone(), info.kind().clone()))
                    .collect(),
                manager.default_name().clone(),
                manager.active_name(),
            ),
            None => {
                let library = KeymapLibrary::bundled().unwrap_or_default();
                let kinds = library
                    .keymaps()
                    .map(|keymap| (keymap.name().clone(), KeymapKind::Bundled))
                    .collect();
                let active = ActiveKeymap::get(cx)
                    .map(|keymap| keymap.name().clone())
                    .unwrap_or_else(|| LINUX_DEFAULT_KEYMAP.into());
                (library, kinds, active.clone(), active)
            }
        };
        let resolved = library
            .resolve(&active)
            .or_else(|_| library.resolve(&default_name))
            .unwrap_or_else(|_| ActiveKeymap::get(cx).cloned().expect("a keymap to show"));
        let plugins = plugin_actions(cx);
        let tree = Rc::new(ActionTree::build(&resolved, &plugins, cx));
        let combo = cx.new(|cx| SelectState::new(Vec::new(), None, window, cx));
        let search = cx.new(|cx| InputState::new(window, cx));
        let subscriptions = vec![
            cx.subscribe_in(
                &combo,
                window,
                |this, _, event: &SelectEvent<Vec<KeymapChoice>>, window, cx| {
                    if let SelectEvent::Confirm(Some(name)) = event {
                        this.select_keymap(name.clone(), window, cx);
                    }
                },
            ),
            cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
                if let InputEvent::Change = event {
                    // Typing clears the shortcut filter (`FilterComponent.filter`).
                    this.shortcut_filter = None;
                    this.refresh_rows(cx);
                }
            }),
        ];
        let mut this = Self {
            focus: cx.focus_handle(),
            library,
            kinds,
            default_name,
            selected: resolved.name().clone(),
            resolved,
            parent_resolved: None,
            tree,
            combo,
            name_edit: None,
            info: None,
            search,
            shortcut_filter: None,
            expanded: HashSet::new(),
            selection: None,
            rows: Rc::new(Vec::new()),
            scroll: UniformListScrollHandle::new(),
            selection_bounds: Rc::default(),
            apply_error: None,
            _subscriptions: subscriptions,
        };
        this.refresh_combo(window, cx);
        this.resolve(cx);
        this
    }

    // MARK: readers

    /// The keymap selected in the combo box.
    pub fn selected_keymap(&self) -> &SharedString {
        &self.selected
    }

    /// The keymaps in the combo box, in its order.
    pub fn keymap_names(&self) -> Vec<SharedString> {
        self.ordered_keymaps()
            .into_iter()
            .map(|(name, _)| name)
            .collect()
    }

    /// Whether `name` is one of the user's keymaps, which can be edited.
    pub fn is_custom(&self, name: &str) -> bool {
        self.kinds.get(name) == Some(&KeymapKind::Custom)
    }

    /// The user's keymaps as edited.
    pub fn custom_keymaps(&self) -> Vec<Keymap> {
        let mut keymaps: Vec<Keymap> = self
            .library
            .keymaps()
            .filter(|keymap| self.is_custom(keymap.name()))
            .cloned()
            .collect();
        keymaps.sort_by(|a, b| a.name().cmp(b.name()));
        keymaps
    }

    /// The shortcuts of `id` in the selected keymap.
    pub fn shortcuts(&self, id: &str) -> Vec<Shortcut> {
        self.resolved.shortcuts(id).to_vec()
    }

    /// The visible rows: `(text, shortcuts)`, groups included.
    pub fn visible_rows(&self) -> Vec<(SharedString, SharedString)> {
        self.rows
            .iter()
            .map(|row| (row.text.clone(), shortcuts_text(&row.shortcuts)))
            .collect()
    }

    /// Every action the search and the shortcut filter let through, open
    /// groups or not: `(text, shortcuts)`.
    pub fn matching_actions(&self, cx: &App) -> Vec<(SharedString, SharedString)> {
        let query = self.search.read(cx).value().trim().to_lowercase();
        let filter = self.filter_of(&query);
        self.tree
            .action_ids()
            .into_iter()
            .filter(|id| self.tree.matches(id, &self.resolved, &filter))
            .map(|id| {
                (
                    self.tree.text(&id),
                    shortcuts_text(self.resolved.shortcuts(&id)),
                )
            })
            .collect()
    }

    /// The search field.
    pub fn search_input(&self) -> &Entity<InputState> {
        &self.search
    }

    /// The Find Actions by Shortcut filter.
    pub fn shortcut_filter(&self) -> Option<&Shortcut> {
        self.shortcut_filter.as_ref()
    }

    /// The message beside the keymap selector.
    pub fn info(&self) -> Option<SharedString> {
        self.info.as_ref().map(|info| info.text.clone())
    }

    /// The name field while Duplicate… or Rename… edits a name.
    pub fn name_input(&self) -> Option<&Entity<InputState>> {
        self.name_edit.as_ref().map(|edit| &edit.input)
    }

    /// Why the last Apply failed.
    pub fn apply_error(&self) -> Option<&SharedString> {
        self.apply_error.as_ref()
    }

    /// The selected action, if an action row is selected.
    pub fn selected_action(&self) -> Option<&ActionId> {
        self.selection.as_ref().and_then(RowKey::action_id)
    }

    // MARK: settings dialog seam

    /// Whether the keymaps or the choice differ from the ones in effect
    /// (`KeymapSchemeManager.isModified`).
    pub fn is_modified(&self, cx: &App) -> bool {
        let Some(manager) = KeymapManager::try_global(cx) else {
            let active = ActiveKeymap::get(cx).map(|keymap| keymap.name().clone());
            return active.as_ref() != Some(&self.selected) || !self.custom_keymaps().is_empty();
        };
        if manager.active_name() != self.selected {
            return true;
        }
        let saved = manager.custom_keymaps();
        let edited = self.custom_keymaps();
        saved.len() != edited.len()
            || saved
                .iter()
                .zip(&edited)
                .any(|(saved, edited)| !saved.same_content(edited))
    }

    /// Hands the keymaps and the choice to the [`KeymapManager`], which saves
    /// them, and binds the selected keymap.
    pub fn apply(&mut self, cx: &mut Context<Self>) {
        if !cx.has_global::<KeymapManager>() {
            match KeymapManager::new(self.default_name.clone()) {
                Ok(manager) => cx.set_global(manager),
                Err(error) => {
                    self.apply_error = Some(format!("{error:#}").into());
                    return;
                }
            }
        }
        let custom = self.custom_keymaps();
        let selected = self.selected.clone();
        let result = cx.global_mut::<KeymapManager>().apply(custom, selected);
        self.apply_error = result.err().map(|error| format!("{error:#}").into());
        install_active_keymap(cx);
        cx.notify();
    }

    // MARK: keymaps

    fn ordered_keymaps(&self) -> Vec<(SharedString, bool)> {
        let mut infos: Vec<(SharedString, SharedString, bool)> = self
            .library
            .keymaps()
            // A keymap whose parent is gone (a disabled plugin's) cannot
            // be shown; it stays on disk until its parent is back.
            .filter(|keymap| self.library.resolve(keymap.name()).is_ok())
            .map(|keymap| {
                let custom = self.is_custom(keymap.name());
                let group = match (custom, keymap.parent()) {
                    (true, Some(parent)) => parent.clone(),
                    _ => keymap.name().clone(),
                };
                (keymap.name().clone(), group, custom)
            })
            .collect();
        let default = self.default_name.clone();
        let rank = |name: &SharedString| (*name != default, keymap_presentable_name(name));
        infos.sort_by(|a, b| {
            rank(&a.1)
                .cmp(&rank(&b.1))
                .then_with(|| a.2.cmp(&b.2))
                .then_with(|| keymap_presentable_name(&a.0).cmp(&keymap_presentable_name(&b.0)))
        });
        infos
            .into_iter()
            .map(|(name, _, custom)| (name, custom))
            .collect()
    }

    fn refresh_combo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let choices: Vec<KeymapChoice> = self
            .ordered_keymaps()
            .into_iter()
            .map(|(name, custom)| KeymapChoice {
                label: keymap_presentable_name(&name),
                name,
                custom,
            })
            .collect();
        let index = choices
            .iter()
            .position(|choice| choice.name == self.selected)
            .map(IndexPath::new);
        self.combo.update(cx, |combo, cx| {
            combo.set_items(choices, window, cx);
            combo.set_selected_index(index, window, cx);
        });
    }

    /// Re-resolves the selected keymap and its parent and refreshes the rows.
    fn resolve(&mut self, cx: &mut Context<Self>) {
        if let Ok(resolved) = self.library.resolve(&self.selected) {
            self.resolved = resolved;
        }
        let parent = self
            .library
            .get(&self.selected)
            .filter(|keymap| self.is_custom(keymap.name()))
            .and_then(|keymap| keymap.parent().cloned());
        self.parent_resolved = parent.and_then(|parent| self.library.resolve(&parent).ok());
        self.info = self.based_on_info();
        self.refresh_rows(cx);
    }

    /// "Based on {0} keymap" for a user keymap (`KeymapSelector.notifyConsumer`).
    fn based_on_info(&self) -> Option<Info> {
        let keymap = self.library.get(&self.selected)?;
        if !self.is_custom(keymap.name()) {
            return None;
        }
        let parent = keymap.parent()?;
        Some(Info {
            text: format!("Based on {} keymap", keymap_presentable_name(parent)).into(),
            error: false,
        })
    }

    /// Selects the keymap `name`, as picking it in the combo box does.
    pub fn select_keymap(
        &mut self,
        name: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.library.get(&name).is_none() {
            return;
        }
        self.selected = name;
        self.refresh_combo(window, cx);
        self.resolve(cx);
    }

    /// A unique name for a copy of `name`: `"<presentable name> copy"`, then
    /// `"… copy 1"` and on (`new.keymap.name`, `new.indexed.keymap.name`).
    fn copy_name(&self, name: &str) -> SharedString {
        let base = format!("{} copy", keymap_presentable_name(name));
        let mut candidate = base.clone();
        let mut index = 1;
        while self.library.get(&candidate).is_some() {
            candidate = format!("{base} {index}");
            index += 1;
        }
        candidate.into()
    }

    /// The keymap edits go to: the selected one if it is the user's, else a
    /// new copy of it, which is selected (`getMutableKeymap`).
    fn mutable_keymap(&mut self, window: &mut Window, cx: &mut Context<Self>) -> SharedString {
        if self.is_custom(&self.selected) {
            return self.selected.clone();
        }
        let name = self.copy_name(&self.selected);
        self.library
            .insert(Keymap::new(name.clone(), Some(self.selected.clone())));
        self.kinds.insert(name.clone(), KeymapKind::Custom);
        self.selected = name.clone();
        self.refresh_combo(window, cx);
        name
    }

    /// Duplicates the selected keymap as `name` and selects the copy
    /// (`KeymapScheme.copy`: a copy of a user keymap keeps its parent and
    /// entries; a copy of another derives from it).
    pub fn duplicate_as(
        &mut self,
        name: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.library.get(&self.selected).cloned() else {
            return;
        };
        let copy = if self.is_custom(&self.selected) {
            let mut copy = source;
            copy.set_name(name.clone());
            copy
        } else {
            Keymap::new(name.clone(), Some(self.selected.clone()))
        };
        self.library.insert(copy);
        self.kinds.insert(name.clone(), KeymapKind::Custom);
        self.select_keymap(name, window, cx);
    }

    /// Renames the selected user keymap; keymaps derived from it follow.
    pub fn rename_to(&mut self, name: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_custom(&self.selected) || self.library.get(&name).is_some() {
            return;
        }
        let old = self.selected.clone();
        let Some(mut keymap) = self.library.remove(&old) else {
            return;
        };
        keymap.set_name(name.clone());
        self.library.insert(keymap);
        self.kinds.remove(&old);
        self.kinds.insert(name.clone(), KeymapKind::Custom);
        self.reparent(&old, Some(name.clone()));
        self.select_keymap(name, window, cx);
    }

    /// Deletes the selected user keymap and selects its parent; keymaps
    /// derived from it derive from that parent.
    pub fn delete_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_custom(&self.selected) {
            return;
        }
        let old = self.selected.clone();
        let parent = self
            .library
            .remove(&old)
            .and_then(|keymap| keymap.parent().cloned());
        self.kinds.remove(&old);
        self.reparent(&old, parent.clone());
        let next = parent
            .filter(|parent| self.library.get(parent).is_some())
            .unwrap_or_else(|| self.default_name.clone());
        self.select_keymap(next, window, cx);
    }

    fn reparent(&mut self, old: &str, new: Option<SharedString>) {
        let children: Vec<SharedString> = self
            .library
            .keymaps()
            .filter(|keymap| keymap.parent().is_some_and(|parent| parent == old))
            .map(|keymap| keymap.name().clone())
            .collect();
        for child in children {
            if let Some(keymap) = self.library.get_mut(&child) {
                keymap.set_parent(new.clone());
            }
        }
    }

    /// Restore Defaults: drops every change the selected user keymap makes
    /// to its parent (`KeymapScheme.reset`).
    pub fn restore_defaults(&mut self, cx: &mut Context<Self>) {
        if !self.is_custom(&self.selected) {
            return;
        }
        if let Some(keymap) = self.library.get_mut(&self.selected) {
            keymap.clear_all_shortcuts();
        }
        self.resolve(cx);
    }

    fn can_restore_defaults(&self) -> bool {
        self.library
            .get(&self.selected)
            .is_some_and(|keymap| self.is_custom(keymap.name()) && keymap.has_own_entries())
    }

    // MARK: shortcuts

    /// Gives `id` the shortcut `shortcut` in the selected keymap, copying it
    /// first when it is not the user's; with `remove_conflicts`, takes the
    /// shortcut from the actions that have it (`KeymapPanel.addKeyboardShortcut`).
    pub fn add_shortcut(
        &mut self,
        id: &ActionId,
        shortcut: Shortcut,
        remove_conflicts: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = self.mutable_keymap(window, cx);
        self.resolve(cx);
        if remove_conflicts {
            let conflicts: Vec<(ActionId, Vec<Shortcut>)> = match &shortcut {
                Shortcut::Keyboard(keyboard) => self
                    .resolved
                    .conflicts(id, keyboard)
                    .into_iter()
                    .map(|(other, taken)| {
                        (other, taken.into_iter().map(Shortcut::Keyboard).collect())
                    })
                    .collect(),
                other => self
                    .resolved
                    .actions_for(other)
                    .filter(|other| *other != id)
                    .map(|other| (other.clone(), vec![shortcut.clone()]))
                    .collect(),
            };
            for (other, taken) in conflicts {
                let kept: Vec<Shortcut> = self
                    .resolved
                    .shortcuts(&other)
                    .iter()
                    .filter(|s| !taken.contains(s))
                    .cloned()
                    .collect();
                if let Some(keymap) = self.library.get_mut(&name) {
                    keymap.set_shortcuts(other, kept);
                }
            }
        }
        let mut shortcuts = self.resolved.shortcuts(id).to_vec();
        if !shortcuts.contains(&shortcut) {
            shortcuts.push(shortcut);
        }
        if let Some(keymap) = self.library.get_mut(&name) {
            keymap.set_shortcuts(id.clone(), shortcuts);
        }
        self.resolve(cx);
    }

    /// Takes `shortcut` from `id` in the selected keymap, copying it first
    /// when it is not the user's.
    pub fn remove_shortcut(
        &mut self,
        id: &ActionId,
        shortcut: &Shortcut,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let kept: Vec<Shortcut> = self
            .resolved
            .shortcuts(id)
            .iter()
            .filter(|s| *s != shortcut)
            .cloned()
            .collect();
        self.set_action_shortcuts(id, kept, window, cx);
    }

    /// Takes every shortcut from `id` (Remove All Shortcuts).
    pub fn remove_all_shortcuts(
        &mut self,
        id: &ActionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_action_shortcuts(id, Vec::new(), window, cx);
    }

    fn set_action_shortcuts(
        &mut self,
        id: &ActionId,
        shortcuts: Vec<Shortcut>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = self.mutable_keymap(window, cx);
        if let Some(keymap) = self.library.get_mut(&name) {
            keymap.set_shortcuts(id.clone(), shortcuts);
        }
        self.resolve(cx);
    }

    /// Reset Shortcuts: `id` inherits from the parent again.
    pub fn reset_shortcuts(&mut self, id: &ActionId, cx: &mut Context<Self>) {
        if !self.is_custom(&self.selected) {
            return;
        }
        if let Some(keymap) = self.library.get_mut(&self.selected) {
            keymap.clear_shortcuts(id);
        }
        self.resolve(cx);
    }

    fn can_reset(&self, id: &str) -> bool {
        self.library
            .get(&self.selected)
            .is_some_and(|keymap| self.is_custom(keymap.name()) && keymap.shortcuts(id).is_some())
    }

    /// Opens the Keyboard Shortcut dialog for the selected action. OK adds
    /// the shortcut, after asking about conflicts.
    pub fn add_keyboard_shortcut(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<KeyboardShortcutDialog>> {
        let id = self.selected_action()?.clone();
        let panel = cx.entity().downgrade();
        let action = id.clone();
        let dialog = open_keyboard_shortcut_dialog(
            id,
            self.tree.clone(),
            self.resolved.clone(),
            Rc::new(move |shortcut, conflicts, window, cx| {
                let panel = panel.clone();
                let action = action.clone();
                if !conflicts {
                    panel
                        .update(cx, |this, cx| {
                            this.add_shortcut(&action, shortcut, false, window, cx)
                        })
                        .ok();
                    return;
                }
                open_conflict_warning(
                    move |choice, window, cx| {
                        let remove = choice == ConflictChoice::Remove;
                        panel
                            .update(cx, |this, cx| {
                                this.add_shortcut(&action, shortcut.clone(), remove, window, cx)
                            })
                            .ok();
                    },
                    window,
                    cx,
                );
            }),
            window,
            cx,
        );
        Some(dialog)
    }

    // MARK: tree

    fn filter_of<'a>(&'a self, query: &'a str) -> TreeFilter<'a> {
        if let Some(shortcut) = &self.shortcut_filter {
            TreeFilter::Shortcut(shortcut)
        } else if !query.is_empty() {
            TreeFilter::Text(query)
        } else {
            TreeFilter::None
        }
    }

    fn refresh_rows(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).value().trim().to_lowercase();
        let filter = self.filter_of(&query);
        let rows = self.tree.rows(
            &self.resolved,
            self.parent_resolved.as_ref(),
            &self.expanded,
            &filter,
        );
        if self
            .selection
            .as_ref()
            .is_some_and(|selected| !rows.iter().any(|row| row.key == *selected))
        {
            self.selection = None;
        }
        self.rows = Rc::new(rows);
        cx.notify();
    }

    /// Filters the tree by shortcut, as Find Actions by Shortcut does; the
    /// text search is cleared (`FindByShortcutAction`).
    pub fn set_shortcut_filter(
        &mut self,
        shortcut: Option<Shortcut>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if shortcut.is_some() && !self.search.read(cx).value().is_empty() {
            self.search
                .update(cx, |search, cx| search.set_value("", window, cx));
        }
        self.shortcut_filter = shortcut;
        self.refresh_rows(cx);
    }

    /// Opens the Find Shortcut popup under the filter button.
    pub fn find_by_shortcut(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<ShortcutFilterPopup> {
        let panel = cx.entity().downgrade();
        let popup = cx.new(|cx| {
            ShortcutFilterPopup::new(
                self.shortcut_filter.clone(),
                Rc::new(move |shortcut, window, cx| {
                    panel
                        .update(cx, |this, cx| {
                            this.set_shortcut_filter(shortcut, window, cx)
                        })
                        .ok();
                }),
                cx,
            )
        });
        let focus = popup.read(cx).focus_handle().clone();
        ij_ui::open_anchored_popup(position, popup.clone().into(), focus, window, cx);
        popup
    }

    /// Opens every group.
    pub fn expand_all(&mut self, cx: &mut Context<Self>) {
        self.expanded = self.tree.group_keys().into_iter().collect();
        self.refresh_rows(cx);
    }

    /// Opens or closes the group at `path`, `"Main Menu | Navigate"`.
    pub fn set_group_expanded(&mut self, path: &str, open: bool, cx: &mut Context<Self>) {
        if open {
            self.expanded.insert(SharedString::from(path.to_owned()));
        } else {
            self.expanded.remove(path);
        }
        self.refresh_rows(cx);
    }

    /// Closes every group.
    pub fn collapse_all(&mut self, cx: &mut Context<Self>) {
        self.expanded.clear();
        self.refresh_rows(cx);
    }

    /// Selects the row of action `id`, opening the groups above it.
    pub fn select_action(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(path) = self.tree.group_path(id).cloned() else {
            return;
        };
        let mut prefix = String::new();
        for part in path.split(" | ") {
            if !prefix.is_empty() {
                prefix.push_str(" | ");
            }
            prefix.push_str(part);
            self.expanded.insert(prefix.clone().into());
        }
        self.selection = Some(RowKey::Action {
            group: path,
            id: ActionId::from(id.to_owned()),
        });
        self.refresh_rows(cx);
        if let Some(index) = self.selected_index() {
            self.scroll.scroll_to_item(index, ScrollStrategy::Center);
        }
    }

    fn selected_index(&self) -> Option<usize> {
        let selected = self.selection.as_ref()?;
        self.rows.iter().position(|row| row.key == *selected)
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.rows.is_empty() {
            return;
        }
        let next = match self.selected_index() {
            Some(index) => (index as isize + delta).clamp(0, self.rows.len() as isize - 1) as usize,
            None => 0,
        };
        self.selection = Some(self.rows[next].key.clone());
        self.scroll.scroll_to_item(next, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn toggle_group(&mut self, key: &SharedString, cx: &mut Context<Self>) {
        if !self.expanded.remove(key) {
            self.expanded.insert(key.clone());
        }
        self.refresh_rows(cx);
    }

    fn set_group_open(&mut self, open: bool, cx: &mut Context<Self>) {
        let Some(RowKey::Group(key)) = self.selection.clone() else {
            return;
        };
        if open {
            self.expanded.insert(key);
        } else {
            self.expanded.remove(&key);
        }
        self.refresh_rows(cx);
    }

    /// The Edit Shortcuts menu of `id` (`createEditActionGroup`).
    fn open_edit_menu(
        &mut self,
        id: ActionId,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panel = cx.entity().downgrade();
        let shortcuts = self.resolved.shortcuts(&id).to_vec();
        let can_reset = self.can_reset(&id);
        ij_ui::open_context_menu(position, window, cx, move |mut menu, _, _| {
            let add = panel.clone();
            menu = menu.item(ij_ui::MenuItem::new("Add Keyboard Shortcut").on_click(
                move |window, cx| {
                    add.update(cx, |this, cx| {
                        this.add_keyboard_shortcut(window, cx);
                    })
                    .ok();
                },
            ));
            menu = menu.separator();
            for shortcut in &shortcuts {
                let remove = panel.clone();
                let action = id.clone();
                let taken = shortcut.clone();
                menu = menu.item(
                    ij_ui::MenuItem::new(format!("Remove {}", display_shortcut(shortcut)))
                        .on_click(move |window, cx| {
                            remove
                                .update(cx, |this, cx| {
                                    this.remove_shortcut(&action, &taken, window, cx)
                                })
                                .ok();
                        }),
                );
            }
            let mut separator = true;
            if shortcuts.len() > 2 {
                let remove = panel.clone();
                let action = id.clone();
                menu =
                    menu.separator()
                        .item(ij_ui::MenuItem::new("Remove All Shortcuts").on_click(
                            move |window, cx| {
                                remove
                                    .update(cx, |this, cx| {
                                        this.remove_all_shortcuts(&action, window, cx)
                                    })
                                    .ok();
                            },
                        ));
                separator = false;
            }
            if can_reset {
                if separator {
                    menu = menu.separator();
                }
                let reset = panel.clone();
                let action = id.clone();
                menu = menu.item(
                    ij_ui::MenuItem::new("Reset Shortcuts").on_click(move |_, cx| {
                        reset
                            .update(cx, |this, cx| this.reset_shortcuts(&action, cx))
                            .ok();
                    }),
                );
            }
            menu
        });
    }

    fn edit_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.selected_action().cloned() else {
            return;
        };
        let position = self
            .selection_bounds
            .get()
            .map(|bounds| bounds.bottom_left())
            .unwrap_or_else(|| point(Pixels::ZERO, Pixels::ZERO));
        self.open_edit_menu(id, position, window, cx);
    }

    // MARK: name editing

    fn start_name_edit(&mut self, kind: NameEditKind, window: &mut Window, cx: &mut Context<Self>) {
        let initial = match kind {
            NameEditKind::Duplicate => self.copy_name(&self.selected),
            NameEditKind::Rename => self.selected.clone(),
        };
        let input = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            input.set_value(initial.clone(), window, cx);
            input
        });
        input.update(cx, |input, cx| input.focus(window, cx));
        let subscription = cx.subscribe_in(
            &input,
            window,
            |this, input, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } | InputEvent::Blur => this.stop_name_edit(window, cx),
                InputEvent::Change => {
                    let name = input.read(cx).value().to_string();
                    this.info = Some(match this.validate_name(&name) {
                        Some(error) => Info {
                            text: error,
                            error: true,
                        },
                        None => editing_hint(),
                    });
                    cx.notify();
                }
                InputEvent::Focus => {}
            },
        );
        self._subscriptions.push(subscription);
        self.name_edit = Some(NameEdit {
            kind,
            initial,
            input,
        });
        self.info = Some(editing_hint());
        cx.notify();
    }

    /// Duplicate… from the gear menu: edits the copy's name in place.
    pub fn start_duplicate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.start_name_edit(NameEditKind::Duplicate, window, cx);
    }

    /// Rename… from the gear menu.
    pub fn start_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_custom(&self.selected) {
            self.start_name_edit(NameEditKind::Rename, window, cx);
        }
    }

    fn validate_name(&self, name: &str) -> Option<SharedString> {
        if name.trim().is_empty() {
            return Some("The name must not be empty".into());
        }
        let current = self
            .name_edit
            .as_ref()
            .filter(|edit| edit.kind == NameEditKind::Rename)
            .map(|edit| edit.initial.clone());
        if self.library.get(name).is_some() && current.as_deref() != Some(name) {
            return Some("Name is already in use. Please change to unique name.".into());
        }
        None
    }

    /// Enter in the name field (`EditableSchemesCombo.stopEdit`).
    pub fn stop_name_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.name_edit.as_ref() else {
            return;
        };
        let name: SharedString = edit.input.read(cx).value().trim().to_owned().into();
        if let Some(error) = self.validate_name(&name) {
            self.info = Some(Info {
                text: error,
                error: true,
            });
            cx.notify();
            return;
        }
        let edit = self.name_edit.take().expect("checked above");
        self.info = None;
        match edit.kind {
            NameEditKind::Duplicate => self.duplicate_as(name, window, cx),
            NameEditKind::Rename if name != edit.initial => self.rename_to(name, window, cx),
            NameEditKind::Rename => self.resolve(cx),
        }
        self.focus.focus(window, cx);
    }

    fn cancel_name_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.name_edit.take().is_some() {
            self.info = self.based_on_info();
            self.focus.focus(window, cx);
            cx.notify();
        }
    }
}

fn editing_hint() -> Info {
    Info {
        text: "Enter to save, Esc to cancel".into(),
        error: false,
    }
}

/// The actions each enabled plugin registered, for the Plugins group.
fn plugin_actions(cx: &App) -> Vec<PluginActions> {
    let Some(slot) = crate::plugins::slot(cx) else {
        return Vec::new();
    };
    let Some(registry) = cx.try_global::<actions::ActionRegistry>() else {
        return Vec::new();
    };
    let manager = slot.manager.read(cx);
    let mut by_plugin: Vec<PluginActions> = Vec::new();
    for spec in registry.specs() {
        let Some(owner) = manager.action_owner(spec.id()) else {
            continue;
        };
        let name: SharedString = manager
            .plugin(owner)
            .map(|info| SharedString::from(info.manifest().name().to_owned()))
            .unwrap_or_else(|| owner.clone());
        match by_plugin.iter_mut().find(|plugin| plugin.name == name) {
            Some(plugin) => plugin.actions.push(spec.id().clone()),
            None => by_plugin.push(PluginActions {
                name,
                actions: vec![spec.id().clone()],
            }),
        }
    }
    by_plugin
}

impl KeymapPanel {
    fn render_selector(&self, cx: &mut Context<Self>) -> AnyElement {
        let tokens = *cx.ij_tokens().keymap();
        let text = *cx.ij_tokens().text();
        let settings = *cx.ij_tokens().settings();
        let can_edit = self.is_custom(&self.selected);
        let can_restore = self.can_restore_defaults();
        let panel = cx.entity().downgrade();
        let control: AnyElement = match &self.name_edit {
            Some(edit) => div()
                .key_context(NAME_CONTEXT)
                .on_action(cx.listener(|this, _: &CancelNameEdit, window, cx| {
                    this.cancel_name_edit(window, cx)
                }))
                .w(ij_px(tokens.combo_width(), cx))
                .child(crate::widgets::text_field(
                    &edit.input,
                    "keymap-name",
                    true,
                    cx,
                ))
                .into_any_element(),
            None => div()
                .w(ij_px(tokens.combo_width(), cx))
                .child(Select::new(&self.combo).id("keymap-combo"))
                .into_any_element(),
        };
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .h(ij_px(settings.combo_height(), cx))
                    .child(control)
                    .child(div().w(ij_px(tokens.gear_gap_before(), cx)))
                    .child(
                        ActionButton::new("keymap-gear", icons::general::SETTINGS)
                            .tooltip("Show Scheme Actions")
                            .popup_menu(move |menu, _, _| {
                                let duplicate = panel.clone();
                                let rename = panel.clone();
                                let restore = panel.clone();
                                let delete = panel.clone();
                                let mut menu =
                                    menu.item(PopupMenuItem::new("Duplicate…").on_click(
                                        move |_, window, cx| {
                                            duplicate
                                                .update(cx, |this, cx| {
                                                    this.start_duplicate(window, cx)
                                                })
                                                .ok();
                                        },
                                    ));
                                // Rename, Restore Defaults and Delete apply to
                                // the user's keymaps only; Restore Defaults
                                // shows for them, enabled once they differ
                                // from their parent (`AbstractSchemeActions`).
                                if can_edit {
                                    menu = menu
                                        .item(PopupMenuItem::new("Rename…").on_click(
                                            move |_, window, cx| {
                                                rename
                                                    .update(cx, |this, cx| {
                                                        this.start_rename(window, cx)
                                                    })
                                                    .ok();
                                            },
                                        ))
                                        .item(
                                            PopupMenuItem::new("Restore Defaults")
                                                .disabled(!can_restore)
                                                .on_click(move |_, _, cx| {
                                                    restore
                                                        .update(cx, |this, cx| {
                                                            this.restore_defaults(cx)
                                                        })
                                                        .ok();
                                                }),
                                        )
                                        .item(PopupMenuItem::new("Delete…").on_click(
                                            move |_, window, cx| {
                                                delete
                                                    .update(cx, |this, cx| {
                                                        this.delete_selected(window, cx)
                                                    })
                                                    .ok();
                                            },
                                        ));
                                }
                                menu
                            }),
                    )
                    .child(div().w(ij_px(tokens.gear_gap_after(), cx)))
                    .when_some(self.info.clone(), |this, info| {
                        this.child(
                            div()
                                .id("keymap-info")
                                .whitespace_nowrap()
                                .text_color(if info.error {
                                    text.error_foreground()
                                } else {
                                    text.info_foreground()
                                })
                                .child(info.text),
                        )
                    }),
            )
            .child(
                div()
                    .pt(ij_px(tokens.link_top_gap(), cx))
                    .pb(ij_px(tokens.link_bottom_gap(), cx))
                    .pl(ij_px(tokens.link_indent(), cx))
                    .child(
                        div()
                            .id("keymap-more-plugins")
                            .text_color(text.link_foreground())
                            .cursor_pointer()
                            .hover(|style| style.text_color(text.link_hover_foreground()))
                            .on_click(|_, window, cx| {
                                actions::run_action(crate::SHOW_PLUGINS, window, cx);
                            })
                            .child("Get more keymaps in Settings | Plugins"),
                    ),
            )
            .into_any_element()
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let settings = *cx.ij_tokens().settings();
        let filtering = self.shortcut_filter.is_some();
        let has_selection = self.selected_action().is_some();
        let panel = cx.entity().downgrade();
        div()
            .flex()
            .flex_row()
            .items_center()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .items_center()
                    .child(
                        ActionButton::new("keymap-expand-all", icons::general::EXPAND_ALL)
                            .tooltip("Expand All")
                            .on_click(cx.listener(|this, _, _, cx| this.expand_all(cx))),
                    )
                    .child(
                        ActionButton::new("keymap-collapse-all", icons::general::COLLAPSE_ALL)
                            .tooltip("Collapse All")
                            .on_click(cx.listener(|this, _, _, cx| this.collapse_all(cx))),
                    )
                    .child(
                        ActionButton::new("keymap-edit", icons::general::EDIT)
                            .tooltip("Edit Shortcut")
                            .disabled(!has_selection)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.edit_selection(window, cx)),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .h(ij_px(settings.search_field_height(), cx))
                            .child(SearchField::new(&self.search)),
                    )
                    .child(
                        ActionButton::new(
                            "keymap-find-by-shortcut",
                            icons::actions::SHORTCUT_FILTER,
                        )
                        .tooltip("Find Actions by Shortcut")
                        .selected(filtering)
                        .on_click(move |event, window, cx| {
                            let position = event.position();
                            panel
                                .update(cx, |this, cx| {
                                    this.find_by_shortcut(position, window, cx);
                                })
                                .ok();
                        }),
                    )
                    .child(
                        ActionButton::new("keymap-clear-filter", icons::general::CLOSE)
                            .tooltip("Clear Filtering")
                            .disabled(!filtering)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.set_shortcut_filter(None, window, cx);
                                this.collapse_all(cx);
                            })),
                    ),
            )
            .into_any_element()
    }

    fn render_tree(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let tokens = *cx.ij_tokens().keymap();
        let separator = cx.ij_tokens().separator().color();
        let rows = self.rows.clone();
        let selection = self.selection.clone();
        let focused = self.focus.contains_focused(window, cx);
        let bounds = self.selection_bounds.clone();
        let view = cx.entity().downgrade();
        div()
            .id("keymap-tree")
            .key_context(TREE_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &SelectPrevious, _, cx| this.move_selection(-1, cx)))
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.move_selection(1, cx)))
            .on_action(cx.listener(|this, _: &ExpandNode, _, cx| this.set_group_open(true, cx)))
            .on_action(cx.listener(|this, _: &CollapseNode, _, cx| this.set_group_open(false, cx)))
            .on_action(
                cx.listener(|this, _: &EditShortcuts, window, cx| this.edit_selection(window, cx)),
            )
            .flex_1()
            .min_h_0()
            .border(ij_px_f(1., cx))
            .border_color(separator)
            .child(
                uniform_list("keymap-rows", rows.len(), move |range, _, cx| {
                    range
                        .map(|index| {
                            let row = &rows[index];
                            let selected = selection.as_ref() == Some(&row.key);
                            let key = row.key.clone();
                            let toggle_key = key.clone();
                            let click_view = view.clone();
                            let toggle_view = view.clone();
                            let menu_view = view.clone();
                            let menu_key = key.clone();
                            let mut tree_row = TreeRow::new(row.key.element_id(), row.text.clone())
                                .depth(row.depth)
                                .expandable(row.expandable)
                                .expanded(row.expanded)
                                .selected(selected)
                                .focused(focused)
                                .matches(row.matches.clone())
                                .on_toggle(move |_, _, cx| {
                                    if let RowKey::Group(group) = &toggle_key {
                                        toggle_view
                                            .update(cx, |this, cx| this.toggle_group(group, cx))
                                            .ok();
                                    }
                                });
                            if row.expandable {
                                tree_row = tree_row.icon(icons::nodes::FOLDER);
                            }
                            if row.modified {
                                tree_row = tree_row.text_style(ij_ui::RowTextStyle::ModifiedItem);
                            }
                            if !row.shortcuts.is_empty() {
                                tree_row = tree_row.trailing(
                                    div()
                                        .flex_none()
                                        .pl(ij_px(tokens.text_shortcuts_gap(), cx))
                                        .pr(ij_px(tokens.shortcuts_right_gap(), cx))
                                        .child(KeyCaps::new(row.shortcuts.clone())),
                                );
                            }
                            let tracked = bounds.clone();
                            div()
                                .id(SharedString::from(format!("{}-cell", row.key.element_id())))
                                .relative()
                                .on_click(move |event, window, cx| {
                                    let key = key.clone();
                                    click_view
                                        .update(cx, |this, cx| {
                                            this.focus.focus(window, cx);
                                            this.selection = Some(key.clone());
                                            match &key {
                                                RowKey::Group(group)
                                                    if event.click_count() >= 2 =>
                                                {
                                                    this.toggle_group(group, cx)
                                                }
                                                RowKey::Action { id, .. }
                                                    if event.click_count() >= 2 =>
                                                {
                                                    this.open_edit_menu(
                                                        id.clone(),
                                                        event.position(),
                                                        window,
                                                        cx,
                                                    )
                                                }
                                                _ => cx.notify(),
                                            }
                                        })
                                        .ok();
                                })
                                .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                                    let key = menu_key.clone();
                                    menu_view
                                        .update(cx, |this, cx| {
                                            this.focus.focus(window, cx);
                                            this.selection = Some(key.clone());
                                            if let RowKey::Action { id, .. } = &key {
                                                this.open_edit_menu(
                                                    id.clone(),
                                                    event.position,
                                                    window,
                                                    cx,
                                                );
                                            }
                                            cx.notify();
                                        })
                                        .ok();
                                })
                                .when(selected, |this| {
                                    this.child(
                                        canvas(
                                            move |row_bounds, _, _| tracked.set(Some(row_bounds)),
                                            |_, _, _, _| {},
                                        )
                                        .absolute()
                                        .size_full(),
                                    )
                                })
                                .child(tree_row)
                        })
                        .collect()
                })
                .track_scroll(&self.scroll)
                .size_full(),
            )
            .into_any_element()
    }
}

impl Render for KeymapPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = *cx.ij_tokens().settings();
        let text = *cx.ij_tokens().text();
        div()
            .id("keymap-panel")
            .flex()
            .flex_col()
            .size_full()
            .child(self.render_selector(cx))
            .child(
                div()
                    .h(ij_px_f(1., cx))
                    .bg(cx.ij_tokens().separator().color()),
            )
            .child(div().h(ij_px(settings.row_gap(), cx)))
            .child(self.render_toolbar(cx))
            .child(self.render_tree(window, cx))
            .when_some(self.apply_error.clone(), |this, error| {
                this.child(
                    div()
                        .pt(ij_px(settings.row_gap(), cx))
                        .text_color(text.error_foreground())
                        .child(error),
                )
            })
    }
}

/// The plain keystroke `stroke` as a shortcut: for tests and callers that
/// build shortcuts from text.
pub fn keyboard_shortcut(text: &str) -> Option<Shortcut> {
    KeyboardShortcut::parse(text).ok().map(Shortcut::Keyboard)
}
