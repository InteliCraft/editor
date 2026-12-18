//! Action groups that take contributions at runtime: IntelliJ's
//! `<add-to-group group-id="ToolsMenu" anchor="last"/>`.
//!
//! A menu built in code lists its own items; plugins add actions to it by
//! group id through [`ActionRegistry::add_to_group`]. The menu merges both
//! with [`ActionRegistry::arrange_group`] each time it opens.
//!
//! [`ActionRegistry::add_to_group`]: crate::ActionRegistry::add_to_group
//! [`ActionRegistry::arrange_group`]: crate::ActionRegistry::arrange_group

use crate::ActionId;

/// The main menu's Tools menu.
pub const TOOLS_MENU: &str = "ToolsMenu";
/// The editor's context menu.
pub const EDITOR_POPUP_MENU: &str = "EditorPopupMenu";
/// The Project view's context menu.
pub const PROJECT_VIEW_POPUP_MENU: &str = "ProjectViewPopupMenu";

/// Where an added action goes in its group.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum GroupAnchor {
    /// Before the group's own items.
    First,
    /// After the group's own items.
    Last,
    /// Right before this action; last when the group does not show it.
    Before(ActionId),
    /// Right after this action; last when the group does not show it.
    After(ActionId),
}

/// One item of an arranged group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GroupItem<T> {
    /// One of the group's own items, as passed in.
    Own(T),
    /// An action added to the group.
    Added(ActionId),
}

/// Merges `added` (in the order they were added) into `own`. `id_of` names
/// the action of an own item, if it has one; separators and submenus have
/// none and cannot be anchored to.
pub(crate) fn arrange<T>(
    own: Vec<T>,
    added: &[(ActionId, GroupAnchor)],
    id_of: impl Fn(&T) -> Option<&str>,
) -> Vec<GroupItem<T>> {
    let mut first = Vec::new();
    let mut last = Vec::new();
    let mut before: Vec<(&str, &ActionId)> = Vec::new();
    let mut after: Vec<(&str, &ActionId)> = Vec::new();
    let own_ids: Vec<Option<String>> = own
        .iter()
        .map(|item| id_of(item).map(str::to_owned))
        .collect();
    let anchored = |target: &ActionId| {
        own_ids
            .iter()
            .any(|id| id.as_deref() == Some(target.as_str()))
    };
    for (action, anchor) in added {
        match anchor {
            GroupAnchor::First => first.push(action.clone()),
            GroupAnchor::Before(target) if anchored(target) => {
                before.push((target.as_str(), action))
            }
            GroupAnchor::After(target) if anchored(target) => after.push((target.as_str(), action)),
            _ => last.push(action.clone()),
        }
    }

    let mut items: Vec<GroupItem<T>> = first.into_iter().map(GroupItem::Added).collect();
    for (item, id) in own.into_iter().zip(own_ids) {
        let id = id.as_deref();
        items.extend(
            before
                .iter()
                .filter(|(target, _)| Some(*target) == id)
                .map(|(_, action)| GroupItem::Added((*action).clone())),
        );
        items.push(GroupItem::Own(item));
        items.extend(
            after
                .iter()
                .filter(|(target, _)| Some(*target) == id)
                .map(|(_, action)| GroupItem::Added((*action).clone())),
        );
    }
    items.extend(last.into_iter().map(GroupItem::Added));
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(items: Vec<GroupItem<&str>>) -> Vec<String> {
        items
            .into_iter()
            .map(|item| match item {
                GroupItem::Own(own) => own.to_owned(),
                GroupItem::Added(id) => format!("+{id}"),
            })
            .collect()
    }

    #[test]
    fn places_added_actions_by_anchor() {
        let added = [
            (ActionId::from("last"), GroupAnchor::Last),
            (ActionId::from("first"), GroupAnchor::First),
            (ActionId::from("before-b"), GroupAnchor::Before("b".into())),
            (ActionId::from("after-a"), GroupAnchor::After("a".into())),
            (ActionId::from("lost"), GroupAnchor::After("missing".into())),
        ];
        let own = vec!["a", "-", "b"];
        let arranged = arrange(own, &added, |item| (*item != "-").then_some(*item));
        assert_eq!(
            ids(arranged),
            [
                "+first",
                "a",
                "+after-a",
                "-",
                "+before-b",
                "b",
                "+last",
                "+lost"
            ]
        );
    }
}
