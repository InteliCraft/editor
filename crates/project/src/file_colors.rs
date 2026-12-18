//! File colors (`FileColorManager`): a background per scope, drawn under
//! the scope's files in the Project view and behind their editor tabs, as
//! Settings › File Colors sets them.

use std::path::{Component, Path};

use gpui_kit::{App, Global, Hsla};
use ij_theme::ActiveIjTheme as _;

/// A color of the `FileColor.*` palette.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FileColorName {
    Yellow,
    Green,
    Orange,
    Rose,
    Violet,
    Blue,
    Gray,
}

impl FileColorName {
    /// The theme's color.
    pub fn color(self, cx: &App) -> Hsla {
        let tokens = cx.ij_tokens().file_color();
        match self {
            Self::Yellow => tokens.yellow(),
            Self::Green => tokens.green(),
            Self::Orange => tokens.orange(),
            Self::Rose => tokens.rose(),
            Self::Violet => tokens.violet(),
            Self::Blue => tokens.blue(),
            Self::Gray => tokens.gray(),
        }
        .into()
    }
}

/// A scope a color applies to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileScope {
    /// Test sources: under a `test`, `tests`, `__tests__` or `spec` folder,
    /// or named `*_test.*`, `*.test.*`, `*.spec.*` or `test_*.py`.
    Tests,
    /// Files outside the project.
    NonProject,
    /// A pattern over the project-relative path, `/`-separated: `*` within
    /// a name, `**` across folders, `?` one character. A pattern without
    /// `/` matches the file name anywhere.
    Pattern(String),
}

impl FileScope {
    /// Whether `path` is in the scope, for the project at `root`.
    pub fn contains(&self, path: &Path, root: Option<&Path>) -> bool {
        let relative = root.and_then(|root| path.strip_prefix(root).ok());
        match self {
            Self::NonProject => root.is_some() && relative.is_none(),
            Self::Tests => relative.is_some_and(is_test_path),
            Self::Pattern(pattern) => relative.is_some_and(|relative| {
                let text = relative
                    .components()
                    .map(|part| part.as_os_str().to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("/");
                if pattern.contains('/') {
                    glob(pattern, &text)
                } else {
                    relative
                        .file_name()
                        .is_some_and(|name| glob(pattern, &name.to_string_lossy()))
                }
            }),
        }
    }
}

fn is_test_path(relative: &Path) -> bool {
    let folders = relative.parent().into_iter().flat_map(Path::components);
    let in_test_folder = folders.into_iter().any(|part| {
        matches!(part, Component::Normal(name)
            if matches!(name.to_str(), Some("test" | "tests" | "__tests__" | "spec")))
    });
    let name = relative
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let stem = name.split('.').next().unwrap_or_default();
    in_test_folder
        || (relative.components().count() == 1
            && matches!(name.as_str(), "test" | "tests" | "__tests__" | "spec"))
        || stem.ends_with("_test")
        || name.contains(".test.")
        || name.contains(".spec.")
        || (name.starts_with("test_") && name.ends_with(".py"))
}

/// `*` (no `/`), `**` (anything) and `?` matching of a whole path.
fn glob(pattern: &str, text: &str) -> bool {
    fn matches(pattern: &[u8], text: &[u8]) -> bool {
        match pattern {
            [] => text.is_empty(),
            [b'*', b'*', rest @ ..] => {
                let rest = rest.strip_prefix(b"/").unwrap_or(rest);
                (0..=text.len()).any(|skip| matches(rest, &text[skip..]))
            }
            [b'*', rest @ ..] => (0..=text.len())
                .take_while(|skip| *skip == 0 || text[skip - 1] != b'/')
                .any(|skip| matches(rest, &text[skip..])),
            [b'?', rest @ ..] => {
                text.first().is_some_and(|c| *c != b'/') && matches(rest, &text[1..])
            }
            [c, rest @ ..] => {
                text.first().is_some_and(|t| t.eq_ignore_ascii_case(c)) && matches(rest, &text[1..])
            }
        }
    }
    matches(pattern.as_bytes(), text.as_bytes())
}

/// The file colors in effect, a GPUI global.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileColors {
    /// "Enable file colors".
    pub enabled: bool,
    /// "Use in project view".
    pub project_view: bool,
    /// "Use in editor tabs".
    pub editor_tabs: bool,
    /// The scopes and their colors; the first match wins.
    pub rules: Vec<(FileScope, FileColorName)>,
}

impl Default for FileColors {
    fn default() -> Self {
        Self {
            enabled: true,
            project_view: true,
            editor_tabs: true,
            rules: vec![
                (FileScope::NonProject, FileColorName::Yellow),
                (FileScope::Tests, FileColorName::Green),
            ],
        }
    }
}

impl Global for FileColors {}

/// Where a color is asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileColorPlace {
    ProjectView,
    EditorTab,
}

impl FileColors {
    /// Sets the file colors; the Project view and the tabs repaint.
    pub fn set(colors: FileColors, cx: &mut App) {
        if cx.try_global::<Self>() != Some(&colors) {
            cx.set_global(colors);
            cx.refresh_windows();
        }
    }

    /// The color of `path` in the project at `root`, at `place`.
    pub fn color_of(
        path: &Path,
        root: Option<&Path>,
        place: FileColorPlace,
        cx: &App,
    ) -> Option<Hsla> {
        let colors = cx.try_global::<Self>()?;
        let used = match place {
            FileColorPlace::ProjectView => colors.project_view,
            FileColorPlace::EditorTab => colors.editor_tabs,
        };
        if !colors.enabled || !used {
            return None;
        }
        colors
            .rules
            .iter()
            .find(|(scope, _)| scope.contains(path, root))
            .map(|(_, name)| name.color(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scopes_match_tests_non_project_files_and_patterns() {
        let root = Path::new("/work/app");
        let at = |path: &str| Path::new(path).to_path_buf();
        assert!(FileScope::Tests.contains(&at("/work/app/tests/it.rs"), Some(root)));
        assert!(FileScope::Tests.contains(&at("/work/app/src/a.test.ts"), Some(root)));
        assert!(!FileScope::Tests.contains(&at("/work/app/src/main.rs"), Some(root)));
        assert!(FileScope::NonProject.contains(&at("/usr/lib/x.rs"), Some(root)));
        assert!(!FileScope::NonProject.contains(&at("/work/app/x.rs"), Some(root)));
        let docs = FileScope::Pattern("docs/**".into());
        assert!(docs.contains(&at("/work/app/docs/a/b.md"), Some(root)));
        assert!(!docs.contains(&at("/work/app/src/docs.rs"), Some(root)));
        let toml = FileScope::Pattern("*.toml".into());
        assert!(toml.contains(&at("/work/app/crates/a/Cargo.toml"), Some(root)));
    }
}
