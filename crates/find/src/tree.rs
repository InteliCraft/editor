//! The usage tree of a Find tool window tab (`UsageViewTreeModelBuilder`):
//! the target, then the usages grouped by module, directory and file, each
//! group with its count, and one node per line.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::{App, ElementId, SharedString};
use ij_assets::icons;
use ij_ui::{TreeDelegate, TreeNode};

use crate::usage::Usage;

/// A node of the usage tree.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum UsageNode {
    /// The symbol whose usages were found.
    Target,
    /// "Usages in …": the group of every usage.
    Usages,
    /// The project's module.
    Module,
    /// A directory, relative to the project root.
    Directory(PathBuf),
    /// A file.
    File(PathBuf),
    /// One usage, by [`Usage::key`].
    Usage(SharedString),
}

impl From<UsageNode> for ElementId {
    fn from(node: UsageNode) -> Self {
        let key = match node {
            UsageNode::Target => "target".to_owned(),
            UsageNode::Usages => "usages".to_owned(),
            UsageNode::Module => "module".to_owned(),
            UsageNode::Directory(dir) => format!("dir:{}", dir.display()),
            UsageNode::File(file) => format!("file:{}", file.display()),
            UsageNode::Usage(key) => format!("usage:{key}"),
        };
        ElementId::from(SharedString::from(key))
    }
}

/// How the usages are grouped (Group By in the tool window's View
/// Options).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grouping {
    /// `UsageGrouping.Module`.
    pub module: bool,
    /// `UsageGrouping.Directory`.
    pub directory: bool,
}

impl Default for Grouping {
    fn default() -> Self {
        Self {
            module: true,
            directory: true,
        }
    }
}

/// The usages of one search, as a tree.
pub struct UsageTree {
    root: PathBuf,
    target: Option<SharedString>,
    /// "Usages in Project Files" or "Occurrences of 'x' in Project Files".
    usages_label: SharedString,
    /// "usage" or "result".
    noun: &'static str,
    usages: Rc<Vec<Usage>>,
    grouping: Grouping,
}

fn count(n: usize, noun: &str) -> SharedString {
    if n == 1 {
        format!("1 {noun}").into()
    } else {
        format!("{n} {noun}s").into()
    }
}

impl UsageTree {
    pub fn new(
        root: PathBuf,
        target: Option<SharedString>,
        usages_label: impl Into<SharedString>,
        noun: &'static str,
    ) -> Self {
        Self {
            root,
            target,
            usages_label: usages_label.into(),
            noun,
            usages: Rc::new(Vec::new()),
            grouping: Grouping::default(),
        }
    }

    pub fn set_usages(&mut self, usages: Rc<Vec<Usage>>) {
        self.usages = usages;
    }

    pub fn usages(&self) -> &Rc<Vec<Usage>> {
        &self.usages
    }

    pub fn grouping(&self) -> Grouping {
        self.grouping
    }

    pub fn set_grouping(&mut self, grouping: Grouping) {
        self.grouping = grouping;
    }

    /// The usage of a usage node.
    pub fn usage(&self, node: &UsageNode) -> Option<&Usage> {
        let UsageNode::Usage(key) = node else {
            return None;
        };
        self.usages.iter().find(|usage| usage.key() == key.as_ref())
    }

    /// The node of `usage`.
    pub fn node_of(usage: &Usage) -> UsageNode {
        UsageNode::Usage(usage.key().into())
    }

    /// The nodes from the root to `usage`'s parent, to expand.
    pub fn ancestors(&self, usage: &Usage) -> Vec<UsageNode> {
        let mut path = vec![UsageNode::Usages];
        if self.grouping.module {
            path.push(UsageNode::Module);
        }
        if self.grouping.directory
            && let Some(dir) = self.directory_of(usage.path())
        {
            path.push(UsageNode::Directory(dir));
        }
        path.push(UsageNode::File(usage.path().to_path_buf()));
        path
    }

    fn module_name(&self) -> SharedString {
        self.root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
            .into()
    }

    /// A file's directory relative to the root; `None` for the root itself.
    fn directory_of(&self, file: &Path) -> Option<PathBuf> {
        let parent = file.parent()?;
        let relative = parent.strip_prefix(&self.root).unwrap_or(parent);
        (!relative.as_os_str().is_empty()).then(|| relative.to_path_buf())
    }

    fn files_in(&self, dir: Option<&Path>) -> Vec<UsageNode> {
        let mut files: Vec<PathBuf> = self
            .usages
            .iter()
            .filter(|usage| {
                !self.grouping.directory || self.directory_of(usage.path()).as_deref() == dir
            })
            .map(|usage| usage.path().to_path_buf())
            .collect();
        files.sort();
        files.dedup();
        files.into_iter().map(UsageNode::File).collect()
    }

    /// The groups under the module (or under "Usages" without one).
    fn module_children(&self) -> Vec<UsageNode> {
        if !self.grouping.directory {
            return self.files_in(None);
        }
        let mut dirs: BTreeMap<PathBuf, ()> = BTreeMap::new();
        let mut root_files = false;
        for usage in self.usages.iter() {
            match self.directory_of(usage.path()) {
                Some(dir) => {
                    dirs.insert(dir, ());
                }
                None => root_files = true,
            }
        }
        let mut nodes: Vec<UsageNode> = dirs.into_keys().map(UsageNode::Directory).collect();
        if root_files {
            nodes.extend(self.files_in(None));
        }
        nodes
    }

    fn count_under(&self, node: &UsageNode) -> usize {
        match node {
            UsageNode::Usages | UsageNode::Module => self.usages.len(),
            UsageNode::Directory(dir) => self
                .usages
                .iter()
                .filter(|usage| self.directory_of(usage.path()).as_ref() == Some(dir))
                .count(),
            UsageNode::File(file) => self
                .usages
                .iter()
                .filter(|usage| usage.path() == file)
                .count(),
            UsageNode::Target | UsageNode::Usage(_) => 0,
        }
    }
}

impl TreeDelegate for UsageTree {
    type NodeId = UsageNode;

    fn roots(&self, _: &App) -> Vec<UsageNode> {
        let mut roots = Vec::new();
        if self.target.is_some() {
            roots.push(UsageNode::Target);
        }
        roots.push(UsageNode::Usages);
        roots
    }

    fn children(&self, node: &UsageNode, _: &App) -> Vec<UsageNode> {
        match node {
            UsageNode::Usages if self.grouping.module => vec![UsageNode::Module],
            UsageNode::Usages | UsageNode::Module => self.module_children(),
            UsageNode::Directory(dir) => self.files_in(Some(dir)),
            UsageNode::File(file) => self
                .usages
                .iter()
                .filter(|usage| usage.path() == file)
                .map(Self::node_of)
                .collect(),
            UsageNode::Target | UsageNode::Usage(_) => Vec::new(),
        }
    }

    fn is_expandable(&self, node: &UsageNode, _: &App) -> bool {
        !matches!(node, UsageNode::Target | UsageNode::Usage(_)) && !self.usages.is_empty()
    }

    fn node(&self, node: &UsageNode, _: &App) -> TreeNode {
        let counted = |label: SharedString| {
            TreeNode::new(label).secondary(count(self.count_under(node), self.noun))
        };
        match node {
            UsageNode::Target => {
                TreeNode::new(self.target.clone().unwrap_or_default()).icon(icons::nodes::FUNCTION)
            }
            UsageNode::Usages => counted(self.usages_label.clone()),
            UsageNode::Module => counted(self.module_name()).icon(icons::nodes::MODULE),
            UsageNode::Directory(dir) => {
                counted(dir.display().to_string().into()).icon(icons::nodes::FOLDER)
            }
            UsageNode::File(file) => {
                let name = file
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                counted(name.clone().into()).icon(project::file_icon(&name))
            }
            UsageNode::Usage(_) => match self.usage(node) {
                Some(usage) => TreeNode::new(usage.code().clone())
                    .prefix(SharedString::from((usage.line() + 1).to_string()))
                    .emphasis([usage.highlight()]),
                None => TreeNode::new(""),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lsp_types::Position;

    fn usage(path: &str, line: u32) -> Usage {
        Usage::new(
            path.into(),
            Position::new(line, 0),
            Position::new(line, 6),
            "answer()",
        )
    }

    #[gpui_kit::test]
    fn usages_group_by_module_directory_and_file(cx: &mut gpui_kit::TestAppContext) {
        let mut tree = UsageTree::new("/p/sample".into(), Some("answer".into()), "Usages", "usage");
        tree.set_usages(Rc::new(vec![
            usage("/p/sample/src/main.rs", 2),
            usage("/p/sample/src/main.rs", 5),
            usage("/p/sample/src/lib.rs", 0),
            usage("/p/sample/build.rs", 1),
        ]));
        cx.update(|cx| {
            assert_eq!(tree.roots(cx), [UsageNode::Target, UsageNode::Usages]);
            assert_eq!(tree.children(&UsageNode::Usages, cx), [UsageNode::Module]);
            assert_eq!(
                tree.children(&UsageNode::Module, cx),
                [
                    UsageNode::Directory("src".into()),
                    UsageNode::File("/p/sample/build.rs".into())
                ]
            );
            let src = UsageNode::Directory("src".into());
            assert_eq!(
                tree.node(&src, cx).secondary_text().unwrap().as_ref(),
                "3 usages"
            );
            assert_eq!(
                tree.children(&src, cx),
                [
                    UsageNode::File("/p/sample/src/lib.rs".into()),
                    UsageNode::File("/p/sample/src/main.rs".into())
                ]
            );
            let main = UsageNode::File("/p/sample/src/main.rs".into());
            assert_eq!(tree.children(&main, cx).len(), 2);
        });
        tree.set_grouping(Grouping {
            module: false,
            directory: false,
        });
        cx.update(|cx| assert_eq!(tree.children(&UsageNode::Usages, cx).len(), 3));
    }
}
