//! IntelliJ's main menu as the keymap tree shows it.
//!
//! `ActionsTreeUtil.createMainMenuGroup` walks the `MainMenu` action group:
//! a child group that is a popup or has a text of its own becomes a
//! sub-group under that text ("Goto by Name Actions"), any other child
//! group is inlined, and separators stay (`addActionImpl`). The groups
//! here are transcribed from the group XML, for the actions Intelicraft
//! registers; the tree drops what is not registered, and the groups left
//! empty with it.
//!
//! Sources, under `.cache/intellij-community`:
//! - `platform/platform-impl/resources/idea/PlatformActions.xml` (`MainMenu`:
//!   File, Edit, View, Navigate, Window, Help);
//! - `platform/platform-impl/resources/idea/LangActions.xml` (`NewGroup`,
//!   `QuickActions`, `GoToCodeGroup`, `CodeMenu`, `RefactoringMenu`);
//! - `platform/execution-impl/resources/intellij.platform.execution.impl.actions.xml`
//!   (`RunMenu`, `BuildMenu`);
//! - `platform/usageView-impl/resources/intellij.platform.usageView.impl.actions.xml`
//!   (`FindUsagesMenuGroup`);
//! - `platform/platform-resources-en/src/messages/ActionsBundle.properties`
//!   (`group.<id>.text`, `action.<id>.text`).

use ij_assets::IconKey;

/// One child of a group.
#[derive(Clone, Copy)]
pub(crate) enum Item {
    /// An action, by id.
    Action(&'static str),
    Separator,
    /// A sub-group, by its text.
    Group(&'static str, &'static [Item]),
}

use Item::{Action as A, Group as G, Separator as S};

/// `MainMenu`'s groups, in menu order.
pub(crate) const MAIN_MENU: &[Item] = &[
    G(
        "File",
        &[
            // `FileOpenGroup`; `NewGroup` is added to it first.
            G(
                "File Open Actions",
                &[
                    G("New", &[A("NewProject"), S, A("NewFile"), A("NewDir")]),
                    A("OpenFile"),
                    A("CloseProject"),
                ],
            ),
            S,
            // `FileMainSettingsGroup`.
            G(
                "Settings Actions",
                &[A("ShowSettings"), A("ShowProjectStructureSettings")],
            ),
            S,
            A("SaveAll"),
            A("LocalHistory.ShowHistory"),
            A("Synchronize"),
            A("InvalidateCaches"),
            S,
            // `ExportImportGroup`.
            G("Manage IDE Settings", &[A("RestoreDefaultSettings")]),
            A("SaveFileAsTemplate"),
            S,
            A("Exit"),
        ],
    ),
    G(
        "Edit",
        &[
            A("$Undo"),
            A("$Redo"),
            S,
            // `CutCopyPasteGroup`, with `PasteGroup` in it.
            G(
                "Cut/Copy/Paste Actions",
                &[A("$Cut"), A("$Copy"), G("Paste", &[A("$Paste")])],
            ),
            // `EditCreateDeleteGroup`.
            G("Editor Create/Delete Actions", &[A("$Delete")]),
            S,
            // `FindMenuGroup`.
            G(
                "Find",
                &[
                    A("Find"),
                    A("Replace"),
                    A("FindNext"),
                    A("FindPrevious"),
                    A("SelectAllOccurrences"),
                    A("SelectNextOccurrence"),
                    A("UnselectPreviousOccurrence"),
                    A("ToggleScrollToResultsDuringTypingAction"),
                    S,
                    A("FindWordAtCaret"),
                    A("FindPrevWordAtCaret"),
                    S,
                    A("FindInPath"),
                    A("ReplaceInPath"),
                ],
            ),
            // `FindUsagesMenuGroup`, added after the Find group.
            G(
                "Find Usages",
                &[
                    A("FindUsages"),
                    A("ShowSettingsAndFindUsages"),
                    A("ShowUsages"),
                    S,
                    A("FindUsagesInFile"),
                    A("HighlightUsagesInFile"),
                    A("GotoNextElementUnderCaretUsage"),
                    A("GotoPrevElementUnderCaretUsage"),
                ],
            ),
            S,
            // `EditSelectGroup`.
            G("Editor Select Actions", &[A("$SelectAll")]),
            A("EditorCloneCaretAbove"),
            A("EditorCloneCaretBelow"),
            S,
            // `EditSmartGroup`.
            G(
                "Edit Code Actions",
                &[A("EditorJoinLines"), A("EditorDuplicate")],
            ),
            S,
            // The macros plugin's group, added after the code actions.
            G(
                "Macros",
                &[A("PlaybackLastMacro"), A("StartStopMacroRecording")],
            ),
        ],
    ),
    G(
        "View",
        &[
            // `ViewAppearanceGroup`; its `ToggleFullScreenGroup` has no text
            // and is inlined.
            G("Appearance", &[A("ToggleFullScreen"), A("ToggleZenMode")]),
            // `QuickActions` has no text: inlined.
            A("QuickJavaDoc"),
            S,
            // `ViewRecentActions`.
            G(
                "View Recent Actions Group",
                &[A("RecentFiles"), A("RecentChangedFiles")],
            ),
            S,
            A("QuickChangeLookAndFeel"),
            A("ShowNavBar"),
        ],
    ),
    G(
        "Navigate",
        &[
            A("Back"),
            A("Forward"),
            S,
            A("SearchEverywhere"),
            S,
            // `GoToTargetEx`.
            G(
                "Goto by Name Actions",
                &[A("GotoClass"), A("GotoFile"), A("GotoSymbol")],
            ),
            A("GotoLine"),
            S,
            // `GoToCodeGroup`, added after `NavigateInFileGroup`.
            G(
                "Goto by Reference Actions",
                &[
                    A("GotoDeclaration"),
                    A("GotoImplementation"),
                    A("GotoTypeDeclaration"),
                    A("GotoSuperMethod"),
                    A("GotoTest"),
                    S,
                    A("FileStructurePopup"),
                ],
            ),
        ],
    ),
    G(
        "Code",
        &[
            A("OverrideMethods"),
            A("ImplementMethods"),
            A("Generate"),
            A("InsertLiveTemplate"),
            S,
            // `InspectCodeGroup`, in the text-less `InspectCodeInCodeMenuGroup`.
            G("Inspect Code Actions", &[A("InspectCode")]),
            S,
            // `CommentGroup`.
            G(
                "Comment Actions",
                &[A("CommentByLineComment"), A("CommentByBlockComment")],
            ),
            // `CodeFormatGroup`.
            G(
                "Code Formatting Actions",
                &[A("ReformatCode"), A("OptimizeImports")],
            ),
            S,
            A("MoveStatementDown"),
            A("MoveStatementUp"),
        ],
    ),
    G(
        "Refactor",
        &[
            A("RenameElement"),
            A("ChangeSignature"),
            S,
            // `IntroduceActionsGroup`.
            G(
                "Extract/Introduce",
                &[
                    A("IntroduceVariable"),
                    A("IntroduceConstant"),
                    A("IntroduceParameter"),
                    S,
                    A("ExtractMethod"),
                ],
            ),
            A("Inline"),
            S,
            A("Move"),
            A("CopyElement"),
            A("SafeDelete"),
        ],
    ),
    G("Build", &[A("CompileDirty"), A("CompileProject")]),
    G(
        "Run",
        &[
            // `RunnerActions`.
            G("Run/Debug", &[A("Run"), A("Debug")]),
            S,
            A("ChooseRunConfiguration"),
            A("ChooseDebugConfiguration"),
            A("editRunConfigurations"),
            S,
            A("Stop"),
            S,
            // `DebugMainMenu`, with `BreakpointActionsGroup` in it.
            G(
                "Debugger Actions",
                &[
                    G("Toggle Breakpoint", &[A("ToggleLineBreakpoint")]),
                    A("ViewBreakpoints"),
                ],
            ),
        ],
    ),
    G(
        "Git",
        &[
            A("CheckinProject"),
            A("Vcs.Push"),
            A("Vcs.UpdateProject"),
            A("Git.Pull"),
            A("Git.Fetch"),
            S,
            A("Git.Branches"),
            A("Vcs.ShowTabbedFileHistory"),
            A("ChangesView.Rollback"),
        ],
    ),
    G(
        "Window",
        &[
            // `LayoutsGroup`.
            G(
                "Tool Window Layouts",
                &[
                    A("RestoreFactoryDefaultLayout"),
                    S,
                    A("RestoreDefaultLayout"),
                    A("StoreDefaultLayout"),
                ],
            ),
            S,
            // `ActiveToolwindowGroup`.
            G(
                "Active Tool Window",
                &[
                    A("HideActiveWindow"),
                    A("HideAllWindows"),
                    A("JumpToLastWindow"),
                    S,
                    A("NextTab"),
                    A("PreviousTab"),
                ],
            ),
            // `EditorTabsGroup`, with `CloseEditorsGroup` in it.
            G(
                "Editor Tabs",
                &[
                    A("NextTab"),
                    A("PreviousTab"),
                    S,
                    G("Editor Close Actions", &[A("CloseContent")]),
                    S,
                    A("SplitVertically"),
                    A("SplitHorizontally"),
                    A("UnsplitAll"),
                ],
            ),
        ],
    ),
    G(
        "Help",
        &[
            A("GotoAction"),
            S,
            A("HelpTopics"),
            A("ShowTips"),
            S,
            A("Help.KeymapReference"),
            S,
            A("About"),
        ],
    ),
];

/// The text the keymap tree shows for `id` where it differs from the main
/// menu's: the action's own text (`action.<id>.text`), which the menu
/// replaces with `action.<id>.MainMenu.text` ("Go to File…" is "File…"
/// under Navigate).
pub(crate) fn template_text(id: &str) -> Option<&'static str> {
    Some(match id {
        "GotoClass" => "Go to Class…",
        "GotoFile" => "Go to File…",
        "GotoSymbol" => "Go to Symbol…",
        "GotoLine" => "Go to Line:Column…",
        "GotoDeclaration" => "Go to Declaration or Usages",
        "GotoImplementation" => "Go to Implementation(s)",
        "GotoTypeDeclaration" => "Go to Type Declaration",
        "GotoSuperMethod" => "Go to Super Method",
        "GotoTest" => "Go to Test",
        "ToggleFullScreen" => "Toggle Full Screen Mode",
        "ToggleZenMode" => "Toggle Zen Mode",
        _ => return None,
    })
}

/// The New UI icon name of `id`'s template presentation: the `icon`
/// attribute of its `<action>` element, through `PlatformIconMappings.json`
/// (`AllIcons.Actions.Back` is `expui/general/left.svg`).
fn template_icon_name(id: &str) -> Option<&'static str> {
    Some(match id {
        "Back" => "general/left",
        "Forward" => "general/right",
        "SearchEverywhere" | "Find" => "general/search",
        "OpenFile" => "general/open",
        "SaveAll" => "general/save",
        "Synchronize" => "general/refresh",
        "NewFile" => "fileTypes/text",
        "$Undo" => "general/undo",
        "$Redo" => "general/redo",
        "$Cut" => "general/cut",
        "$Copy" => "general/copy",
        "$Paste" => "general/paste",
        "Replace" => "actions/replace",
        "ReformatCode" => "actions/reformatCode",
        "CompileDirty" => "build/build",
        "CompileProject" => "build/rebuild",
        "ChooseRunConfiguration" => "run/run",
        "ChooseDebugConfiguration" => "run/debug",
        "Stop" => "run/stop",
        "ViewBreakpoints" => "run/viewBreakpoints",
        "CheckinProject" => "vcs/commit",
        "Vcs.Push" => "vcs/push",
        "Vcs.UpdateProject" => "vcs/update",
        "Git.Fetch" => "vcs/fetch",
        "Git.Branches" => "general/vcs",
        "SplitVertically" => "general/splitVertically",
        "SplitHorizontally" => "general/splitHorizontally",
        "HelpTopics" => "general/help",
        _ => return None,
    })
}

/// The icon the keymap tree shows before `id` (see [`template_icon_name`]).
pub(crate) fn template_icon(id: &str) -> Option<IconKey> {
    template_icon_name(id).and_then(IconKey::from_name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn actions(items: &[Item], out: &mut Vec<&'static str>) {
        for item in items {
            match item {
                Item::Action(id) => out.push(id),
                Item::Group(_, items) => actions(items, out),
                Item::Separator => {}
            }
        }
    }

    #[test]
    fn every_template_icon_is_an_asset() {
        let mut ids = Vec::new();
        actions(MAIN_MENU, &mut ids);
        assert!(ids.contains(&"Back"));
        for id in ids {
            if let Some(name) = template_icon_name(id) {
                assert!(IconKey::from_name(name).is_some(), "{id}: {name}");
            }
        }
    }

    #[test]
    fn navigate_is_as_intellij_groups_it() {
        let Some(Item::Group(_, navigate)) = MAIN_MENU
            .iter()
            .find(|item| matches!(item, Item::Group("Navigate", _)))
        else {
            panic!("no Navigate group");
        };
        let shape: Vec<&str> = navigate
            .iter()
            .map(|item| match item {
                Item::Action(id) => *id,
                Item::Separator => "-",
                Item::Group(title, _) => title,
            })
            .collect();
        assert_eq!(
            shape,
            [
                "Back",
                "Forward",
                "-",
                "SearchEverywhere",
                "-",
                "Goto by Name Actions",
                "GotoLine",
                "-",
                "Goto by Reference Actions",
            ]
        );
    }
}
