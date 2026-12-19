//! The main menu: IntelliJ's top-level groups with a default set of
//! actions, registered as [`ActionSpec`]s and shown from the hamburger
//! button as a popup menu.

use std::rc::Rc;

use actions::{ActionId, ActionRegistry, ActionSpec, GroupItem, RunAction};
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::{App, Context, KeyContext, SharedString, Window};

/// One entry of a main menu group.
#[derive(Clone, Copy)]
enum Entry {
    Action(&'static str, &'static str),
    /// A nested popup group (`popup="true"`), by its text and entries.
    Submenu(&'static str, &'static [Entry]),
    Separator,
}

use Entry::{Action, Separator, Submenu};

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

/// The groups and their default actions, with IntelliJ's ids and texts.
const GROUPS: &[(&str, &[Entry])] = &[
    (
        "File",
        &[
            Action("NewProject", "New Project…"),
            Action("OpenFile", "Open…"),
            Action("CloseProject", "Close Project"),
            Separator,
            Action("ShowSettings", "Settings…"),
            Action("ShowProjectStructureSettings", "Project Structure…"),
            Separator,
            Action("SaveAll", "Save All"),
            Action("Synchronize", "Reload All from Disk"),
            Action("InvalidateCaches", "Invalidate Caches…"),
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
            Action("EditorDuplicate", "Duplicate Line or Selection"),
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
            Action("ToggleFullScreen", "Enter Full Screen"),
            Action("ToggleZenMode", "Enter Zen Mode"),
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
        "VCS",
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
            Action("StoreDefaultLayout", "Store Current Layout as Default"),
            Action("RestoreDefaultLayout", "Restore Default Layout"),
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
            Submenu(_, entries) => flatten(entries, out),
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
}

/// The text of `id`: the registered spec's, else the id.
fn action_text(id: &str, cx: &App) -> SharedString {
    ActionRegistry::global(cx)
        .spec(id)
        .map(|spec| spec.text().clone())
        .unwrap_or_else(|| SharedString::from(id.to_owned()))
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

/// Adds the item for `id`, greyed out and inert when it is not enabled, as
/// IntelliJ shows actions whose `update` disables them.
fn action_item(
    menu: PopupMenu,
    id: impl Into<ActionId>,
    text: SharedString,
    target: &MenuTarget,
    cx: &App,
) -> PopupMenu {
    let id = id.into();
    let disabled = !target.is_enabled(id.as_str(), cx);
    menu.menu_with_disabled(text, Box::new(RunAction::new(id)), disabled)
}

/// Fills the hamburger popup: one submenu per group. Items dispatch
/// [`RunAction`], so their shortcuts come from the active keymap; items no
/// handler and no view on `target`'s focus path can run are disabled.
/// `tool_windows` adds the tool window activations to the View group.
pub(crate) fn build_menu(
    menu: PopupMenu,
    tool_windows: Vec<(ActionId, SharedString)>,
    target: MenuTarget,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let mut menu = menu;
    for (name, entries) in GROUPS {
        let tool_windows = tool_windows.clone();
        let target = target.clone();
        let entries: &'static [Entry] = entries;
        let is_view = *name == "View";
        let is_tools = *name == "Tools";
        menu = menu.submenu(*name, window, cx, move |mut submenu, window, cx| {
            if is_view && !tool_windows.is_empty() {
                for (id, title) in &tool_windows {
                    submenu = action_item(submenu, id.clone(), title.clone(), &target, cx);
                }
                submenu = submenu.separator();
            }
            // Plugins add actions to Tools (`ToolsMenu`) at runtime.
            let registry = cx.try_global::<ActionRegistry>().filter(|_| is_tools);
            let items = if let Some(registry) = registry {
                registry.arrange_group(actions::TOOLS_MENU, entries.to_vec(), |entry| match entry {
                    Action(id, _) => Some(*id),
                    Submenu(..) | Separator => None,
                })
            } else {
                entries.iter().copied().map(GroupItem::Own).collect()
            };
            for item in items {
                submenu = match item {
                    GroupItem::Own(entry) => add_entry(submenu, entry, &target, window, cx),
                    GroupItem::Added(id) => {
                        let text = action_text(id.as_str(), cx);
                        action_item(submenu, id, text, &target, cx)
                    }
                };
            }
            submenu
        });
    }
    menu
}

/// Adds one of the menu's own entries to `menu`: an action item, a
/// separator, or a nested submenu filled the same way.
fn add_entry(
    menu: PopupMenu,
    entry: Entry,
    target: &MenuTarget,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    match entry {
        Action(id, _) => action_item(menu, id, action_text(id, cx), target, cx),
        Separator => menu.separator(),
        Submenu(name, entries) => {
            let target = target.clone();
            menu.submenu(name, window, cx, move |mut submenu, window, cx| {
                for entry in entries {
                    submenu = add_entry(submenu, *entry, &target, window, cx);
                }
                submenu
            })
        }
    }
}
