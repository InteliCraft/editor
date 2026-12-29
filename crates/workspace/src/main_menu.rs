//! The main menu: IntelliJ's top-level groups with a default set of
//! actions, registered as [`ActionSpec`]s. The hamburger button expands
//! them into a menu bar in the main toolbar (`ExpandableMenu`), each group
//! a popup menu under its name.

use std::rc::Rc;

use actions::{ActionId, ActionRegistry, ActionSpec, GroupItem};
use gpui_kit::{App, Context, KeyContext, SharedString, Window};
use ij_assets::IconKey;
use ij_ui::{IjMenu, MenuItem};

/// One entry of a main menu group.
#[derive(Clone, Copy)]
enum Entry {
    Action(&'static str, &'static str),
    /// A nested popup group (`popup="true"`), by its text and entries.
    Submenu(&'static str, &'static [Entry]),
    /// A nested popup group whose main menu text differs from its own
    /// (`<override-text place="MainMenu"/>`): the menu text, the group's
    /// text that Find Action shows in group paths, and the entries.
    Renamed(&'static str, &'static str, &'static [Entry]),
    Separator,
}

use Entry::{Action, Renamed, Separator, Submenu};

/// Edit › Find (`FindMenuGroup` in PlatformActions.xml).
const FIND_MENU: &[Entry] = &[
    Action("Find", "Find…"),
    Action("Replace", "Replace…"),
    Action("FindNext", "Find Next / Move to Next Occurrence"),
    Action(
        "FindPrevious",
        "Find Previous / Move to Previous Occurrence",
    ),
    Action("SelectAllOccurrences", "Select All Occurrences"),
    Action("SelectNextOccurrence", "Add Selection for Next Occurrence"),
    Action("UnselectPreviousOccurrence", "Unselect Occurrence"),
    Action(
        "ToggleScrollToResultsDuringTypingAction",
        "Scroll to Results During Typing",
    ),
    Separator,
    Action("FindWordAtCaret", "Next Occurrence of the Word at Caret"),
    Action(
        "FindPrevWordAtCaret",
        "Previous Occurrence of the Word at Caret",
    ),
    Separator,
    Action("FindInPath", "Find in Files…"),
    Action("ReplaceInPath", "Replace in Files…"),
];

/// Edit › Find Usages (`FindUsagesMenuGroup`, added after the Find group
/// by LangActions.xml).
const FIND_USAGES_MENU: &[Entry] = &[
    Action("FindUsages", "Find Usages"),
    Action("ShowSettingsAndFindUsages", "Find Usages Settings…"),
    Action("ShowUsages", "Show Usages"),
    Separator,
    Action("FindUsagesInFile", "Find Usages in File"),
    Action("HighlightUsagesInFile", "Highlight Usages in File"),
    Action("GotoNextElementUnderCaretUsage", "Next Highlighted Usage"),
    Action(
        "GotoPrevElementUnderCaretUsage",
        "Previous Highlighted Usage",
    ),
];

/// Edit › Macros (`Macros` in the macros plugin): the standard macro
/// actions.
const MACROS_MENU: &[Entry] = &[
    Action("PlaybackLastMacro", "Play Back Last Macro"),
    Action("StartStopMacroRecording", "Start/Stop Macro Recording"),
];

/// File › Manage IDE Settings (`ExportImportGroup`).
const MANAGE_SETTINGS_MENU: &[Entry] = &[Action(
    "RestoreDefaultSettings",
    "Restore Default Settings…",
)];

/// Window › Layouts (`LayoutsGroup`, "Tool Window Layouts").
const LAYOUTS_MENU: &[Entry] = &[
    Action("RestoreFactoryDefaultLayout", "Default"),
    Separator,
    Action("RestoreDefaultLayout", "Restore Current Layout"),
    Action("StoreDefaultLayout", "Save Changes in Current Layout"),
];

/// File › New (`NewGroup` in PlatformActions.xml).
const NEW_MENU: &[Entry] = &[
    Action("NewProject", "Project…"),
    Separator,
    Action("NewFile", "File"),
    Action("NewDir", "Directory"),
];

/// The groups and their default actions, with IntelliJ's ids and texts.
const GROUPS: &[(&str, &[Entry])] = &[
    (
        "File",
        &[
            Submenu("New", NEW_MENU),
            Action("OpenFile", "Open…"),
            Action("CloseProject", "Close Project"),
            Separator,
            Action("ShowSettings", "Settings…"),
            Action("ShowProjectStructureSettings", "Project Structure…"),
            Separator,
            Action("SaveAll", "Save All"),
            Action("LocalHistory.ShowHistory", "Local History…"),
            Action("Synchronize", "Reload All from Disk"),
            Action("InvalidateCaches", "Invalidate Caches…"),
            Separator,
            Submenu("Manage IDE Settings", MANAGE_SETTINGS_MENU),
            Separator,
            Action("Exit", "Exit"),
        ],
    ),
    (
        "Edit",
        &[
            Action("$Undo", "Undo"),
            Action("$Redo", "Redo"),
            Separator,
            Action("$Cut", "Cut"),
            Action("$Copy", "Copy"),
            Action("$Paste", "Paste"),
            Action("$Delete", "Delete"),
            Separator,
            Submenu("Find", FIND_MENU),
            Submenu("Find Usages", FIND_USAGES_MENU),
            Separator,
            Action("$SelectAll", "Select All"),
            Separator,
            Action("EditorJoinLines", "Join Lines"),
            Action("EditorCloneCaretAbove", "Add Caret Above"),
            Action("EditorCloneCaretBelow", "Add Caret Below"),
            Action("EditorDuplicate", "Duplicate Line or Selection"),
            Separator,
            Submenu("Macros", MACROS_MENU),
        ],
    ),
    (
        "View",
        &[
            Action("QuickChangeLookAndFeel", "Toggle Light/Dark Theme"),
            Separator,
            Action("ShowNavBar", "Navigation Bar"),
            Action("RecentFiles", "Recent Files"),
            Action("RecentChangedFiles", "Recently Changed Files"),
            Separator,
            Action("QuickJavaDoc", "Quick Documentation"),
            Action("ViewAsTable", "View as Table…"),
            Action("ToggleFullScreen", "Toggle Full Screen"),
            Action("ToggleZenMode", "Toggle Zen Mode"),
        ],
    ),
    (
        "Navigate",
        &[
            Action("Back", "Back"),
            Action("Forward", "Forward"),
            Separator,
            Action("GotoClass", "Class…"),
            Action("GotoFile", "File…"),
            Action("GotoSymbol", "Symbol…"),
            Action("GotoLine", "Line:Column…"),
            Separator,
            Action("GotoDeclaration", "Declaration or Usages"),
            Action("GotoImplementation", "Implementation(s)"),
            Action("GotoTypeDeclaration", "Type Declaration"),
            Action("GotoSuperMethod", "Super Method"),
            Action("GotoTest", "Test"),
            Separator,
            Action("FileStructurePopup", "File Structure"),
        ],
    ),
    (
        "Code",
        &[
            Action("OverrideMethods", "Override Methods…"),
            Action("ImplementMethods", "Implement Methods…"),
            Action("InsertLiveTemplate", "Insert Live Template…"),
            Action("Generate", "Generate…"),
            Separator,
            Action("CommentByLineComment", "Comment with Line Comment"),
            Action("CommentByBlockComment", "Comment with Block Comment"),
            Action("ReformatCode", "Reformat Code"),
            Action("OptimizeImports", "Optimize Imports"),
            Separator,
            Action("MoveStatementUp", "Move Statement Up"),
            Action("MoveStatementDown", "Move Statement Down"),
            Separator,
            Action("InspectCode", "Inspect Code…"),
        ],
    ),
    (
        "Refactor",
        &[
            Action("RenameElement", "Rename…"),
            Action("ChangeSignature", "Change Signature…"),
            Action("Move", "Move…"),
            Action("CopyElement", "Copy…"),
            Action("SafeDelete", "Safe Delete…"),
            Separator,
            Action("IntroduceVariable", "Introduce Variable…"),
            Action("IntroduceConstant", "Introduce Constant…"),
            Action("IntroduceParameter", "Introduce Parameter…"),
            Action("ExtractMethod", "Extract Method…"),
            Action("Inline", "Inline…"),
        ],
    ),
    (
        "Build",
        &[
            Action("CompileDirty", "Build Project"),
            Action("CompileProject", "Rebuild Project"),
        ],
    ),
    (
        "Run",
        &[
            Action("Run", "Run"),
            Action("Debug", "Debug"),
            Action("ChooseRunConfiguration", "Run…"),
            Action("ChooseDebugConfiguration", "Debug…"),
            Action("editRunConfigurations", "Edit Configurations…"),
            Separator,
            Action("Stop", "Stop"),
            Separator,
            Action("ToggleLineBreakpoint", "Toggle Line Breakpoint"),
            Action("ViewBreakpoints", "View Breakpoints…"),
        ],
    ),
    (
        "Tools",
        &[
            Action("SaveFileAsTemplate", "Save File as Template…"),
            Action("IdeScriptingConsole", "IDE Scripting Console"),
        ],
    ),
    (
        // IntelliJ names the group after the project's VCS.
        "Git",
        &[
            Action("CheckinProject", "Commit…"),
            Action("Vcs.Push", "Push…"),
            Action("Vcs.UpdateProject", "Update Project…"),
            Action("Git.Fetch", "Fetch"),
            Action("Git.Pull", "Pull…"),
            Separator,
            Action("Git.Branches", "Branches…"),
            Action("Vcs.ShowTabbedFileHistory", "Show History"),
            Action("ChangesView.Rollback", "Rollback…"),
        ],
    ),
    (
        "Window",
        &[
            Renamed("Layouts", "Tool Window Layouts", LAYOUTS_MENU),
            Separator,
            Action("HideAllWindows", "Hide All Tool Windows"),
            Action("JumpToLastWindow", "Jump to Last Tool Window"),
            Action("HideActiveWindow", "Hide Active Tool Window"),
            Separator,
            Action("SplitVertically", "Split Right"),
            Action("SplitHorizontally", "Split Down"),
            Action("UnsplitAll", "Unsplit All"),
            Separator,
            Action("CloseContent", "Close Tab"),
            Action("NextTab", "Select Next Tab"),
            Action("PreviousTab", "Select Previous Tab"),
        ],
    ),
    (
        "Help",
        &[
            Action("GotoAction", "Find Action…"),
            Action("SearchEverywhere", "Search Everywhere"),
            Action("HelpTopics", "Help"),
            Action("ShowTips", "Tip of the Day"),
            Action("Help.KeymapReference", "Keyboard Shortcuts PDF"),
            Separator,
            Action("About", "About"),
        ],
    ),
];

/// The top-level groups, in menu order.
pub fn main_menu_groups() -> impl Iterator<Item = &'static str> {
    GROUPS.iter().map(|(name, _)| *name)
}

/// The actions of `entries` and their submenus, in menu order, with their
/// default texts.
fn flatten(entries: &'static [Entry], out: &mut Vec<(&'static str, &'static str)>) {
    for entry in entries {
        match entry {
            Action(id, text) => out.push((id, text)),
            Submenu(_, entries) | Renamed(_, _, entries) => flatten(entries, out),
            Separator => {}
        }
    }
}

/// The actions of `entries` and their submenus with the group path of
/// each: `path`, then the submenus' texts (a renamed group's own text).
fn group_paths(
    entries: &'static [Entry],
    path: &mut Vec<&'static str>,
    out: &mut Vec<(&'static str, Vec<&'static str>)>,
) {
    for entry in entries {
        match entry {
            Action(id, _) => out.push((id, path.clone())),
            Submenu(name, entries) | Renamed(_, name, entries) => {
                path.push(name);
                group_paths(entries, path, out);
                path.pop();
            }
            Separator => {}
        }
    }
}

/// The action ids of a group and its submenus, in menu order.
pub fn main_menu_actions(group: &str) -> Vec<ActionId> {
    let mut actions = Vec::new();
    if let Some((_, entries)) = GROUPS.iter().find(|(name, _)| *name == group) {
        flatten(entries, &mut actions);
    }
    actions
        .into_iter()
        .map(|(id, _)| ActionId::from(id))
        .collect()
}

/// Registers a spec for every main menu action that has none yet, so a
/// feature that registered a richer spec keeps it.
pub(crate) fn register_specs(cx: &mut App) {
    let registry = ActionRegistry::global_mut(cx);
    let mut actions = Vec::new();
    for (_, entries) in GROUPS {
        flatten(entries, &mut actions);
    }
    for (id, text) in actions {
        if registry.spec(id).is_none() {
            registry.register(ActionSpec::new(id, text));
        }
    }
    // Find Action shows where each action is in the main menu.
    let mut paths = Vec::new();
    for (name, entries) in GROUPS {
        group_paths(entries, &mut vec![*name], &mut paths);
    }
    for (id, path) in paths {
        if registry.group_path(id).is_none() {
            registry.set_group_path(id, path);
        }
    }
}

/// The text of `id` now (see [`actions::action_text`]), else the id.
fn action_text(id: &str, cx: &App) -> SharedString {
    actions::action_text(id, cx).unwrap_or_else(|| SharedString::from(id.to_owned()))
}

/// What the main menu enables: the key contexts on the focus path of the
/// view the menu acts on, captured when it opens (the popup takes focus
/// after that).
#[derive(Clone)]
pub(crate) struct MenuTarget {
    contexts: Rc<[KeyContext]>,
}

impl MenuTarget {
    /// The target for the window's current focus.
    pub(crate) fn capture(window: &Window) -> Self {
        Self {
            contexts: window.context_stack().into(),
        }
    }

    /// Whether `id` is enabled: it has a handler, or a view on the focus
    /// path handles it.
    fn is_enabled(&self, id: &str, cx: &App) -> bool {
        cx.try_global::<ActionRegistry>()
            .is_some_and(|registry| registry.is_enabled(id, &self.contexts))
    }
}

/// The icon IntelliJ shows for a main menu action (`AllIcons` in
/// PlatformActions.xml), by the action's id.
fn action_icon(id: &str) -> Option<IconKey> {
    let name = match id {
        "OpenFile" => "general/open",
        "ShowSettings" => "general/settings",
        "ShowProjectStructureSettings" => "general/projectStructure",
        "SaveAll" => "general/save",
        "Synchronize" => "general/refresh",
        "NewFile" => "fileTypes/text",
        "NewDir" => "nodes/folder",
        "$Undo" => "general/undo",
        "$Redo" => "general/redo",
        "$Cut" => "general/cut",
        "$Copy" => "general/copy",
        "$Paste" => "general/paste",
        "$Delete" => "general/delete",
        "Find" | "FindInPath" => "actions/find",
        "Replace" | "ReplaceInPath" => "general/replace",
        "Back" => "general/chevronLeft",
        "Forward" => "general/chevronRight",
        "Run" => "run/run",
        "Debug" => "run/debug",
        "Stop" => "run/stop",
        "Vcs.Push" => "vcs/push",
        "Vcs.UpdateProject" => "vcs/update",
        "Git.Fetch" => "vcs/fetch",
        "Vcs.ShowTabbedFileHistory" => "general/history",
        "ChangesView.Rollback" => "general/rollback",
        "CheckinProject" => "actions/commit",
        "SplitVertically" => "general/splitVertically",
        "SplitHorizontally" => "general/splitHorizontally",
        "Exit" => "general/exit",
        "HelpTopics" => "general/help",
        _ => return None,
    };
    IconKey::from_name(name)
}

/// The item for `id`, greyed out and inert when it is not enabled, as
/// IntelliJ shows actions whose `update` disables them; a toggle action
/// shows its state as a check mark.
fn action_item(id: &str, text: SharedString, target: &MenuTarget, cx: &App) -> MenuItem {
    let item = MenuItem::run_action(id, text, cx)
        .icon(action_icon(id))
        .disabled(!target.is_enabled(id, cx));
    match actions::toggle_state(id, cx) {
        Some(on) => item.checked(on),
        None => item,
    }
}

/// Fills the popup of the main menu group `group` (an index into
/// [`main_menu_groups`]). Items dispatch [`actions::RunAction`], so their shortcuts
/// come from the active keymap; items no handler and no view on
/// `target`'s focus path can run are disabled. `tool_windows` adds the
/// tool window activations to the View group.
pub(crate) fn build_group(
    group: usize,
    menu: IjMenu,
    tool_windows: &[(ActionId, SharedString)],
    target: &MenuTarget,
    window: &mut Window,
    cx: &mut Context<IjMenu>,
) -> IjMenu {
    let Some((name, entries)) = GROUPS.get(group) else {
        return menu;
    };
    let mut menu = menu;
    if *name == "View" && !tool_windows.is_empty() {
        for (id, title) in tool_windows {
            menu = menu.item(action_item(id.as_str(), title.clone(), target, cx));
        }
        menu = menu.separator();
    }
    // Plugins add actions to Tools (`ToolsMenu`) at runtime.
    let registry = cx
        .try_global::<ActionRegistry>()
        .filter(|_| *name == "Tools");
    let items = if let Some(registry) = registry {
        registry.arrange_group(actions::TOOLS_MENU, entries.to_vec(), |entry| match entry {
            Action(id, _) => Some(*id),
            Submenu(..) | Renamed(..) | Separator => None,
        })
    } else {
        entries.iter().copied().map(GroupItem::Own).collect()
    };
    for item in items {
        menu = match item {
            GroupItem::Own(entry) => add_entry(menu, entry, target, window, cx),
            GroupItem::Added(id) => {
                let text = action_text(id.as_str(), cx);
                menu.item(action_item(id.as_str(), text, target, cx))
            }
        };
    }
    menu
}

/// Adds one of the menu's own entries to `menu`: an action item, a
/// separator, or a nested submenu filled the same way.
fn add_entry(
    menu: IjMenu,
    entry: Entry,
    target: &MenuTarget,
    _: &mut Window,
    cx: &mut Context<IjMenu>,
) -> IjMenu {
    match entry {
        // Preserve the plugin ordering anchor without advertising a
        // scripting console when no plugin provides one.
        Action("IdeScriptingConsole", _) if !target.is_enabled("IdeScriptingConsole", cx) => menu,
        Action(id, text) => {
            let text = actions::action_text(id, cx).unwrap_or_else(|| text.into());
            menu.item(action_item(id, text, target, cx))
        }
        Separator => menu.separator(),
        Submenu(name, entries) | Renamed(name, _, entries) => {
            let target = target.clone();
            menu.submenu(name, None, false, move |mut submenu, window, cx| {
                for entry in entries {
                    submenu = add_entry(submenu, *entry, &target, window, cx);
                }
                submenu
            })
        }
    }
}
