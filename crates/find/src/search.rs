//! Text search for Find in Files and Replace in Files (`FindInProjectUtil`)
//! on the ripgrep crates: `ignore` walks the scope and honors `.gitignore`,
//! `grep-searcher` reads the files, `grep-regex` matches.
//!
//! [`search_text`] is blocking; callers run it on the background executor
//! and receive the results in batches as files are searched.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context as _, Result};
use grep_matcher::Matcher as _;
use grep_regex::{RegexMatcher, RegexMatcherBuilder};
use grep_searcher::{BinaryDetection, Searcher, SearcherBuilder, sinks::UTF8};
use lsp_types::Position;

use crate::usage::Usage;

/// Where Find in Files looks (`FindPopupScopeUI`'s tabs).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FindScope {
    /// In Project: the project root.
    Project,
    /// Module: the module the project is, its root.
    Module,
    /// Directory: one folder, with its subfolders.
    Directory(PathBuf),
    /// Scope: a named scope; only "Project Files" exists.
    Scope,
}

impl FindScope {
    /// The tab title.
    pub fn title(&self) -> &'static str {
        match self {
            Self::Project => "In Project",
            Self::Module => "Module",
            Self::Directory(_) => "Directory",
            Self::Scope => "Scope",
        }
    }

    /// How a usage view names the scope: "Project Files", "Directory src".
    pub fn presentable(&self, root: &Path) -> String {
        match self {
            Self::Project | Self::Scope => "Project Files".to_owned(),
            Self::Module => format!(
                "Module {}",
                root.file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default()
            ),
            Self::Directory(dir) => format!("Directory {}", dir.display()),
        }
    }

    fn dir<'a>(&'a self, root: &'a Path) -> &'a Path {
        match self {
            Self::Directory(dir) => dir,
            _ => root,
        }
    }
}

/// What Find in Files searches for (`FindModel`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FindModel {
    query: String,
    case_sensitive: bool,
    whole_words: bool,
    regex: bool,
    file_mask: Option<String>,
    scope: FindScope,
}

impl FindModel {
    /// A case-insensitive, plain-text search for `query` in the project.
    pub fn new(query: impl Into<String>) -> Self {
        Self {
            query: query.into(),
            case_sensitive: false,
            whole_words: false,
            regex: false,
            file_mask: None,
            scope: FindScope::Project,
        }
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn set_query(&mut self, query: impl Into<String>) {
        self.query = query.into();
    }

    pub fn is_case_sensitive(&self) -> bool {
        self.case_sensitive
    }

    pub fn set_case_sensitive(&mut self, on: bool) {
        self.case_sensitive = on;
    }

    pub fn is_whole_words(&self) -> bool {
        self.whole_words
    }

    pub fn set_whole_words(&mut self, on: bool) {
        self.whole_words = on;
    }

    pub fn is_regex(&self) -> bool {
        self.regex
    }

    pub fn set_regex(&mut self, on: bool) {
        self.regex = on;
    }

    /// Comma-separated globs such as `*.rs, *.toml`; `None` for all files.
    pub fn file_mask(&self) -> Option<&str> {
        self.file_mask.as_deref()
    }

    pub fn set_file_mask(&mut self, mask: Option<String>) {
        self.file_mask = mask.filter(|mask| !mask.trim().is_empty());
    }

    pub fn scope(&self) -> &FindScope {
        &self.scope
    }

    pub fn set_scope(&mut self, scope: FindScope) {
        self.scope = scope;
    }

    /// The pattern as a regular expression.
    fn pattern(&self) -> String {
        if self.regex {
            self.query.clone()
        } else {
            regex::escape(&self.query)
        }
    }

    pub(crate) fn matcher(&self) -> Result<RegexMatcher> {
        RegexMatcherBuilder::new()
            .case_insensitive(!self.case_sensitive)
            .word(self.whole_words)
            .multi_line(false)
            .build(&self.pattern())
            .context("invalid search pattern")
    }

    /// The same pattern for replacing, with captures for `$1`.
    fn regex(&self) -> Result<regex::Regex> {
        let mut pattern = self.pattern();
        if self.whole_words {
            pattern = format!(r"\b(?:{pattern})\b");
        }
        regex::RegexBuilder::new(&pattern)
            .case_insensitive(!self.case_sensitive)
            .build()
            .context("invalid search pattern")
    }

    /// What `matched` is replaced with: the replacement, with `$1` groups
    /// expanded in a regex search.
    pub fn replacement_for(&self, matched: &str, replacement: &str) -> String {
        if !self.regex {
            return replacement.to_owned();
        }
        match self.regex() {
            Ok(regex) => regex.replace(matched, replacement).into_owned(),
            Err(_) => replacement.to_owned(),
        }
    }
}

/// Searches `model`'s scope under `root` and hands the matches of each file
/// to `sink`, which returns `false` to stop. Files whose text is in
/// `buffers` (open, unsaved editors) are searched in that text instead of
/// on disk. Stops early when `cancel` is set.
pub fn search_text(
    root: &Path,
    model: &FindModel,
    buffers: &HashMap<PathBuf, String>,
    cancel: &Arc<AtomicBool>,
    mut sink: impl FnMut(Vec<Usage>) -> bool,
) -> Result<()> {
    if model.query.is_empty() {
        return Ok(());
    }
    let matcher = model.matcher()?;
    let dir = model.scope.dir(root);
    let mut walk = ignore::WalkBuilder::new(dir);
    walk.hidden(true).git_ignore(true).parents(true);
    if let Some(mask) = model.file_mask() {
        let mut overrides = ignore::overrides::OverrideBuilder::new(dir);
        for glob in mask
            .split(',')
            .map(str::trim)
            .filter(|glob| !glob.is_empty())
        {
            overrides.add(glob)?;
        }
        walk.overrides(overrides.build()?);
    }
    let mut searcher = SearcherBuilder::new()
        .binary_detection(BinaryDetection::quit(0))
        .line_number(true)
        .build();
    let mut files: Vec<PathBuf> = walk
        .build()
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.file_type().is_some_and(|kind| kind.is_file()))
        .map(|entry| entry.into_path())
        .collect();
    files.sort();
    for path in files {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let found = match buffers.get(&path) {
            Some(text) => search_one(&mut searcher, &matcher, &path, |searcher, sink| {
                searcher.search_slice(&matcher, text.as_bytes(), sink)
            }),
            None => search_one(&mut searcher, &matcher, &path, |searcher, sink| {
                searcher.search_path(&matcher, &path, sink)
            }),
        };
        if !found.is_empty() && !sink(found) {
            break;
        }
    }
    Ok(())
}

fn search_one(
    searcher: &mut Searcher,
    matcher: &RegexMatcher,
    path: &Path,
    run: impl FnOnce(
        &mut Searcher,
        UTF8<&mut dyn FnMut(u64, &str) -> std::io::Result<bool>>,
    ) -> std::io::Result<()>,
) -> Vec<Usage> {
    let mut usages = Vec::new();
    let mut on_line = |line_number: u64, line: &str| -> std::io::Result<bool> {
        let row = line_number.saturating_sub(1) as u32;
        let text = line.trim_end_matches(['\n', '\r']);
        let _ = matcher.find_iter(text.as_bytes(), |found| {
            let range: Range<usize> = found.start()..found.end();
            if range.is_empty() {
                return true;
            }
            let column = |byte: usize| text[..byte].encode_utf16().count() as u32;
            usages.push(Usage::new(
                path.to_path_buf(),
                Position::new(row, column(range.start)),
                Position::new(row, column(range.end)),
                text,
            ));
            true
        });
        Ok(true)
    };
    let sink: &mut dyn FnMut(u64, &str) -> std::io::Result<bool> = &mut on_line;
    if let Err(error) = run(searcher, UTF8(sink)) {
        log::debug!("cannot search {}: {error}", path.display());
    }
    usages
}

#[cfg(test)]
mod tests {
    use super::*;

    fn search(root: &Path, model: &FindModel) -> Vec<(String, u32, String)> {
        let mut found = Vec::new();
        search_text(
            root,
            model,
            &HashMap::new(),
            &Arc::new(AtomicBool::new(false)),
            |batch| {
                found.extend(batch.into_iter().map(|usage| {
                    let code = usage.code().to_string();
                    (
                        usage.file_name(),
                        usage.line(),
                        code[usage.highlight()].to_owned(),
                    )
                }));
                true
            },
        )
        .unwrap();
        found
    }

    #[test]
    fn finds_text_honoring_case_words_masks_and_gitignore() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::write(root.join(".gitignore"), "target/\n").unwrap();
        std::fs::create_dir_all(root.join("target")).unwrap();
        std::fs::write(root.join("target/out.rs"), "Answer\n").unwrap();
        std::fs::write(
            root.join("src/a.rs"),
            "fn answer() {}\nlet answers = Answer;\n",
        )
        .unwrap();
        std::fs::write(root.join("notes.txt"), "answer\n").unwrap();

        let mut model = FindModel::new("answer");
        let all = search(root, &model);
        assert_eq!(all.len(), 4, "{all:?}");

        model.set_case_sensitive(true);
        assert_eq!(search(root, &model).len(), 3);

        model.set_whole_words(true);
        let words = search(root, &model);
        assert_eq!(words.len(), 2, "{words:?}");

        model.set_file_mask(Some("*.rs".into()));
        assert_eq!(
            search(root, &model),
            [("a.rs".to_owned(), 0, "answer".to_owned())]
        );
    }

    #[test]
    fn regex_replacements_expand_groups() {
        let mut model = FindModel::new(r"(\w+)_old");
        model.set_regex(true);
        assert_eq!(model.replacement_for("value_old", "${1}_new"), "value_new");
    }
}
