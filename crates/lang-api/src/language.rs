//! Languages: identity, configuration and the path → language registry.

use std::path::Path;

use gpui_kit::{App, Global, SharedString};
use regex::Regex;

/// A stable language identifier, matching the LSP `languageId` where one
/// exists (`"rust"`, `"java"`, `"typescript"`, …).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LanguageId(SharedString);

impl LanguageId {
    /// Create an identifier from its string form.
    pub fn new(id: impl Into<SharedString>) -> Self {
        Self(id.into())
    }

    /// The identifier as a string, as sent in `textDocument/didOpen`.
    pub fn as_str(&self) -> &str {
        self.0.as_ref()
    }
}

impl std::fmt::Display for LanguageId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl From<&'static str> for LanguageId {
    fn from(value: &'static str) -> Self {
        Self::new(value)
    }
}

/// Static description of a language: how files are recognised, how comments
/// are written, and which grammar and language servers serve it.
#[derive(Debug, Clone)]
pub struct LanguageConfig {
    id: LanguageId,
    name: SharedString,
    extensions: Vec<SharedString>,
    file_names: Vec<SharedString>,
    line_comment: Option<SharedString>,
    block_comment: Option<(SharedString, SharedString)>,
    grammar: Option<SharedString>,
    lsp_servers: Vec<SharedString>,
    first_line: Option<Regex>,
    brackets: Vec<(SharedString, SharedString)>,
    indent_unit: Option<SharedString>,
}

impl LanguageConfig {
    /// A language with no file associations. Add them with the builders.
    pub fn new(id: impl Into<LanguageId>, name: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            extensions: Vec::new(),
            file_names: Vec::new(),
            line_comment: None,
            block_comment: None,
            grammar: None,
            lsp_servers: Vec::new(),
            first_line: None,
            brackets: Vec::new(),
            indent_unit: None,
        }
    }

    /// A pattern matched against the first line of a file no glob or
    /// extension claims (`^#!.*\bpython`).
    pub fn first_line(mut self, pattern: Regex) -> Self {
        self.first_line = Some(pattern);
        self
    }

    /// Bracket pairs (`("{", "}")`): auto-closing and the indent of Enter
    /// between them. Empty means the editor's defaults.
    pub fn brackets<I, O, C>(mut self, pairs: I) -> Self
    where
        I: IntoIterator<Item = (O, C)>,
        O: Into<SharedString>,
        C: Into<SharedString>,
    {
        self.brackets.extend(
            pairs
                .into_iter()
                .map(|(open, close)| (open.into(), close.into())),
        );
        self
    }

    /// One indent level (`"  "`, `"\t"`). `None` means the editor's tab
    /// size.
    pub fn indent_unit(mut self, unit: impl Into<SharedString>) -> Self {
        self.indent_unit = Some(unit.into());
        self
    }

    /// File extensions without the dot (`"rs"`). Matching ignores ASCII case.
    pub fn extensions<I, S>(mut self, extensions: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<SharedString>,
    {
        self.extensions
            .extend(extensions.into_iter().map(Into::into));
        self
    }

    /// File-name globs (`"Cargo.toml"`, `"*.gradle.kts"`, `"Dockerfile.*"`).
    /// `*` matches any run of characters and `?` exactly one.
    pub fn file_names<I, S>(mut self, globs: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<SharedString>,
    {
        self.file_names.extend(globs.into_iter().map(Into::into));
        self
    }

    /// The line comment token (`"//"`).
    pub fn line_comment(mut self, token: impl Into<SharedString>) -> Self {
        self.line_comment = Some(token.into());
        self
    }

    /// The block comment tokens (`"/*"`, `"*/"`).
    pub fn block_comment(
        mut self,
        open: impl Into<SharedString>,
        close: impl Into<SharedString>,
    ) -> Self {
        self.block_comment = Some((open.into(), close.into()));
        self
    }

    /// The tree-sitter grammar name used for highlighting.
    pub fn grammar(mut self, grammar: impl Into<SharedString>) -> Self {
        self.grammar = Some(grammar.into());
        self
    }

    /// Ids of the language server configurations (`lang-lsp`'s
    /// `LspServerConfig::id`) that serve this language, in preference order.
    pub fn lsp_servers<I, S>(mut self, ids: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<SharedString>,
    {
        self.lsp_servers.extend(ids.into_iter().map(Into::into));
        self
    }

    pub fn id(&self) -> &LanguageId {
        &self.id
    }

    pub fn name(&self) -> &SharedString {
        &self.name
    }

    pub fn extension_list(&self) -> &[SharedString] {
        &self.extensions
    }

    pub fn file_name_globs(&self) -> &[SharedString] {
        &self.file_names
    }

    pub fn line_comment_token(&self) -> Option<&SharedString> {
        self.line_comment.as_ref()
    }

    pub fn block_comment_tokens(&self) -> Option<(&SharedString, &SharedString)> {
        self.block_comment
            .as_ref()
            .map(|(open, close)| (open, close))
    }

    pub fn grammar_name(&self) -> Option<&SharedString> {
        self.grammar.as_ref()
    }

    pub fn lsp_server_ids(&self) -> &[SharedString] {
        &self.lsp_servers
    }

    /// The first-line pattern, if any.
    pub fn first_line_pattern(&self) -> Option<&Regex> {
        self.first_line.as_ref()
    }

    /// The declared bracket pairs; empty for the editor's defaults.
    pub fn bracket_pairs(&self) -> &[(SharedString, SharedString)] {
        &self.brackets
    }

    /// One indent level, when the language sets it.
    pub fn indent_unit_text(&self) -> Option<&SharedString> {
        self.indent_unit.as_ref()
    }

    /// How well this language claims `path`: file-name globs beat extensions.
    fn match_score(&self, path: &Path) -> Option<u8> {
        let file_name = path.file_name()?.to_str()?;
        if self
            .file_names
            .iter()
            .any(|glob| glob_matches(glob.as_ref(), file_name))
        {
            return Some(2);
        }
        let extension = path.extension()?.to_str()?;
        self.extensions
            .iter()
            .any(|ext| ext.eq_ignore_ascii_case(extension))
            .then_some(1)
    }
}

/// Match `text` against a glob with `*` and `?` wildcards.
pub fn glob_matches(glob: &str, text: &str) -> bool {
    let glob: Vec<char> = glob.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let (mut g, mut t) = (0, 0);
    let mut backtrack: Option<(usize, usize)> = None;
    while t < text.len() {
        match glob.get(g) {
            Some('*') => {
                backtrack = Some((g, t));
                g += 1;
            }
            Some(&c) if c == '?' || c == text[t] => {
                g += 1;
                t += 1;
            }
            _ => match backtrack {
                Some((star, matched)) => {
                    g = star + 1;
                    t = matched + 1;
                    backtrack = Some((star, matched + 1));
                }
                None => return false,
            },
        }
    }
    glob[g..].iter().all(|&c| c == '*')
}

/// All known languages, looked up by id or by file path. Stored as a GPUI
/// global; register languages at startup and from plugins.
#[derive(Debug, Default, Clone)]
pub struct LanguageRegistry {
    languages: Vec<LanguageConfig>,
}

impl Global for LanguageRegistry {}

impl LanguageRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// The registry global, created empty on first use.
    pub fn global_mut(cx: &mut App) -> &mut Self {
        cx.default_global::<Self>()
    }

    /// The registry global, if one has been installed.
    pub fn try_global(cx: &App) -> Option<&Self> {
        cx.try_global::<Self>()
    }

    /// Add a language, replacing any earlier one with the same id.
    pub fn register(&mut self, config: LanguageConfig) {
        self.languages.retain(|existing| existing.id != config.id);
        self.languages.push(config);
    }

    pub fn get(&self, id: &LanguageId) -> Option<&LanguageConfig> {
        self.languages.iter().find(|language| &language.id == id)
    }

    /// The language for `path`. A file-name glob match wins over an extension
    /// match; among equals, the language registered last wins.
    pub fn for_path(&self, path: &Path) -> Option<&LanguageConfig> {
        self.languages
            .iter()
            .enumerate()
            .filter_map(|(order, language)| {
                language
                    .match_score(path)
                    .map(|score| (score, order, language))
            })
            .max_by_key(|(score, order, _)| (*score, *order))
            .map(|(_, _, language)| language)
    }

    /// The language of a file: by [`for_path`](Self::for_path), else the
    /// last registered language whose first-line pattern matches
    /// `first_line`.
    pub fn for_file(&self, path: &Path, first_line: Option<&str>) -> Option<&LanguageConfig> {
        self.for_path(path).or_else(|| {
            let line = first_line?;
            self.languages.iter().rev().find(|language| {
                language
                    .first_line
                    .as_ref()
                    .is_some_and(|pattern| pattern.is_match(line))
            })
        })
    }

    /// Removes the language `id`; returns whether it was registered.
    pub fn unregister(&mut self, id: &LanguageId) -> bool {
        let before = self.languages.len();
        self.languages.retain(|language| &language.id != id);
        self.languages.len() != before
    }

    pub fn iter(&self) -> impl Iterator<Item = &LanguageConfig> {
        self.languages.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_line_patterns_claim_files_paths_miss() {
        let mut registry = LanguageRegistry::new();
        registry.register(LanguageConfig::new("toml", "TOML").extensions(["toml"]));
        registry.register(
            LanguageConfig::new("python", "Python")
                .extensions(["py"])
                .first_line(Regex::new(r"^#!.*\bpython").unwrap()),
        );
        let id = |language: Option<&LanguageConfig>| language.map(|l| l.id().as_str().to_owned());
        let shebang = Some("#!/usr/bin/env python3");
        assert_eq!(
            id(registry.for_file(Path::new("run"), shebang)).as_deref(),
            Some("python")
        );
        assert_eq!(id(registry.for_file(Path::new("run"), Some("echo"))), None);
        // A path match wins over the first line.
        assert_eq!(
            id(registry.for_file(Path::new("a.toml"), shebang)).as_deref(),
            Some("toml")
        );
        assert!(registry.unregister(&LanguageId::new("python")));
        assert_eq!(id(registry.for_file(Path::new("run"), shebang)), None);
    }

    #[test]
    fn globs() {
        assert!(glob_matches("*.rs", "main.rs"));
        assert!(glob_matches("Cargo.toml", "Cargo.toml"));
        assert!(glob_matches("Dockerfile*", "Dockerfile"));
        assert!(glob_matches("Dockerfile.*", "Dockerfile.dev"));
        assert!(glob_matches("a?c", "abc"));
        assert!(glob_matches("*a*b", "xxaybzb"));
        assert!(!glob_matches("*.rs", "main.rsx"));
        assert!(!glob_matches("a?c", "ac"));
        assert!(glob_matches("*.ß", "straße.ß"));
    }

    #[test]
    fn path_lookup_prefers_file_names() {
        let mut registry = LanguageRegistry::new();
        registry.register(
            LanguageConfig::new("toml", "TOML")
                .extensions(["toml"])
                .line_comment("#"),
        );
        registry
            .register(LanguageConfig::new("cargo", "Cargo manifest").file_names(["Cargo.toml"]));
        registry.register(
            LanguageConfig::new("rust", "Rust")
                .extensions(["rs"])
                .line_comment("//")
                .block_comment("/*", "*/")
                .grammar("rust")
                .lsp_servers(["rust-analyzer"]),
        );

        let id = |path: &str| {
            registry
                .for_path(Path::new(path))
                .map(|language| language.id().as_str().to_owned())
        };
        assert_eq!(id("/p/src/main.rs").as_deref(), Some("rust"));
        assert_eq!(id("/p/src/MAIN.RS").as_deref(), Some("rust"));
        assert_eq!(id("/p/Cargo.toml").as_deref(), Some("cargo"));
        assert_eq!(id("/p/rustfmt.toml").as_deref(), Some("toml"));
        assert_eq!(id("/p/README"), None);

        let rust = registry.get(&"rust".into()).unwrap();
        assert_eq!(rust.lsp_server_ids(), ["rust-analyzer"]);
        assert_eq!(rust.block_comment_tokens().unwrap().1.as_ref(), "*/");
    }

    #[test]
    fn register_replaces_same_id() {
        let mut registry = LanguageRegistry::new();
        registry.register(LanguageConfig::new("rust", "Old").extensions(["rs"]));
        registry.register(LanguageConfig::new("rust", "Rust").extensions(["rs"]));
        assert_eq!(registry.iter().count(), 1);
        assert_eq!(
            registry.get(&"rust".into()).unwrap().name().as_ref(),
            "Rust"
        );
    }
}
