//! Language contributions: language servers, grammars, queries, color
//! schemes.

use crate::HostResult;
use crate::bindings::intelicraft::plugin::language as host;
pub use crate::bindings::intelicraft::plugin::types::{
    ColorSchemeFragment, GrammarSpec, LspServerConfig, QuerySet, SchemeMapping,
};

/// Builder for a language server registration.
#[derive(Clone, Debug)]
pub struct LspServer {
    config: LspServerConfig,
}

impl LspServer {
    /// A server `id` for `language_id`, started by running `command`.
    pub fn new(
        id: impl Into<String>,
        language_id: impl Into<String>,
        command: impl Into<String>,
    ) -> Self {
        Self {
            config: LspServerConfig {
                id: id.into(),
                language_id: language_id.into(),
                file_globs: Vec::new(),
                command: command.into(),
                args: Vec::new(),
                initialization_options: None,
            },
        }
    }

    /// Adds a file glob the server handles, for example `*.rs`.
    pub fn file_glob(mut self, glob: impl Into<String>) -> Self {
        self.config.file_globs.push(glob.into());
        self
    }

    /// Adds a command-line argument.
    pub fn arg(mut self, arg: impl Into<String>) -> Self {
        self.config.args.push(arg.into());
        self
    }

    /// Sets the LSP `initializationOptions` as JSON text.
    pub fn initialization_options(mut self, json: impl Into<String>) -> Self {
        self.config.initialization_options = Some(json.into());
        self
    }

    /// The record sent to the host.
    pub fn config(&self) -> &LspServerConfig {
        &self.config
    }

    /// Registers the server. The IDE starts and owns the process.
    pub fn register(self) -> HostResult<()> {
        host::register_lsp_server(&self.config)
    }
}

/// Builder for a tree-sitter grammar shipped in the plugin package: the
/// grammar compiled to WebAssembly (`tree-sitter build --wasm`) and its
/// `highlights.scm`. The editor highlights files of the language with it.
///
/// ```ignore
/// Grammar::new("xml", "grammar/tree-sitter-xml.wasm")
///     .file_glob("*.xml")
///     .highlights("grammar/highlights.scm")
///     .register()?;
/// ```
#[derive(Clone, Debug)]
pub struct Grammar {
    spec: GrammarSpec,
}

impl Grammar {
    /// A grammar for `language_id`, read from `grammar_path` (relative to
    /// the plugin package).
    pub fn new(language_id: impl Into<String>, grammar_path: impl Into<String>) -> Self {
        Self {
            spec: GrammarSpec {
                language_id: language_id.into(),
                file_globs: Vec::new(),
                grammar_path: grammar_path.into(),
                highlights_path: None,
            },
        }
    }

    /// Adds a file glob of the language, for example `*.xml`.
    pub fn file_glob(mut self, glob: impl Into<String>) -> Self {
        self.spec.file_globs.push(glob.into());
        self
    }

    /// Sets the highlight query, relative to the plugin package.
    pub fn highlights(mut self, path: impl Into<String>) -> Self {
        self.spec.highlights_path = Some(path.into());
        self
    }

    /// The record sent to the host.
    pub fn spec(&self) -> &GrammarSpec {
        &self.spec
    }

    /// Registers the grammar.
    pub fn register(self) -> HostResult<()> {
        host::register_grammar(&self.spec)
    }
}

/// Builder for the extra tree-sitter queries of a language whose grammar is
/// registered (API 0.3). Paths are relative to the plugin package.
///
/// ```ignore
/// Queries::new("xml")
///     .outline("grammar/outline.scm")
///     .folds("grammar/folds.scm")
///     .register()?;
/// ```
#[derive(Clone, Debug)]
pub struct Queries {
    set: QuerySet,
}

impl Queries {
    /// No queries yet, for `language_id`.
    pub fn new(language_id: impl Into<String>) -> Self {
        Self {
            set: QuerySet {
                language_id: language_id.into(),
                brackets_path: None,
                indents_path: None,
                outline_path: None,
                injections_path: None,
                folds_path: None,
            },
        }
    }

    /// `brackets.scm`: bracket pairs.
    pub fn brackets(mut self, path: impl Into<String>) -> Self {
        self.set.brackets_path = Some(path.into());
        self
    }

    /// `indents.scm`: the indent after Enter.
    pub fn indents(mut self, path: impl Into<String>) -> Self {
        self.set.indents_path = Some(path.into());
        self
    }

    /// `outline.scm`: symbols for Structure and the breadcrumbs.
    pub fn outline(mut self, path: impl Into<String>) -> Self {
        self.set.outline_path = Some(path.into());
        self
    }

    /// `injections.scm`: embedded languages.
    pub fn injections(mut self, path: impl Into<String>) -> Self {
        self.set.injections_path = Some(path.into());
        self
    }

    /// `folds.scm`: folding regions.
    pub fn folds(mut self, path: impl Into<String>) -> Self {
        self.set.folds_path = Some(path.into());
        self
    }

    /// The record sent to the host.
    pub fn set(&self) -> &QuerySet {
        &self.set
    }

    /// Registers the queries.
    pub fn register(self) -> HostResult<()> {
        host::register_queries(&self.set)
    }
}

/// Registers a tree-sitter grammar shipped in the plugin package.
pub fn register_grammar(grammar: &GrammarSpec) -> HostResult<()> {
    host::register_grammar(grammar)
}

/// Maps highlight captures of `language_id` to IntelliJ `TextAttributesKey`
/// names, as `(capture, attributes_key)` pairs.
pub fn register_color_scheme(language_id: &str, mappings: &[(&str, &str)]) -> HostResult<()> {
    host::register_color_scheme(&ColorSchemeFragment {
        language_id: language_id.to_owned(),
        mappings: mappings
            .iter()
            .map(|(capture, attributes_key)| SchemeMapping {
                capture: (*capture).to_owned(),
                attributes_key: (*attributes_key).to_owned(),
            })
            .collect(),
    })
}
