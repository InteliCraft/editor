//! The built-in languages: file associations and their tree-sitter grammar.

use std::path::Path;

use gpui_kit::App;
use lang_api::{LanguageConfig, LanguageRegistry};

use crate::grammar;

/// The grammar name for files no language claims.
pub const PLAIN_TEXT: &str = "text";

/// The built-in language configurations. The grammar names are
/// gpui-component's tree-sitter language names.
pub fn builtin_languages() -> Vec<LanguageConfig> {
    vec![
        LanguageConfig::new("rust", "Rust")
            .extensions(["rs"])
            .line_comment("//")
            .block_comment("/*", "*/")
            .grammar("rust")
            .lsp_servers(["rust-analyzer"]),
        LanguageConfig::new("toml", "TOML")
            .extensions(["toml"])
            .file_names(["Cargo.lock", "Pipfile", "poetry.lock"])
            .line_comment("#")
            .grammar("toml"),
        LanguageConfig::new("json", "JSON")
            .extensions(["json", "jsonc", "json5"])
            .file_names([".prettierrc", ".babelrc", ".eslintrc"])
            .grammar("json"),
        LanguageConfig::new("markdown", "Markdown")
            .extensions(["md", "markdown"])
            .grammar("markdown"),
        LanguageConfig::new("python", "Python")
            .extensions(["py", "pyi", "pyw"])
            .line_comment("#")
            .grammar("python"),
        LanguageConfig::new("javascript", "JavaScript")
            .extensions(["js", "mjs", "cjs", "jsx"])
            .line_comment("//")
            .block_comment("/*", "*/")
            .grammar("javascript")
            // `deno lsp` replaces it in Deno projects.
            .lsp_servers(["typescript"]),
        LanguageConfig::new("typescript", "TypeScript")
            .extensions(["ts", "mts", "cts"])
            .line_comment("//")
            .block_comment("/*", "*/")
            .grammar("typescript")
            // `deno lsp` replaces it in Deno projects.
            .lsp_servers(["typescript"]),
        LanguageConfig::new("tsx", "TypeScript JSX")
            .extensions(["tsx"])
            .line_comment("//")
            .block_comment("/*", "*/")
            .grammar("tsx")
            // `deno lsp` replaces it in Deno projects.
            .lsp_servers(["typescript"]),
        LanguageConfig::new("java", "Java")
            .extensions(["java"])
            .line_comment("//")
            .block_comment("/*", "*/")
            .grammar("java"),
        LanguageConfig::new("kotlin", "Kotlin")
            .extensions(["kt", "kts"])
            .line_comment("//")
            .block_comment("/*", "*/")
            .grammar("kotlin"),
        LanguageConfig::new("go", "Go")
            .extensions(["go"])
            .line_comment("//")
            .block_comment("/*", "*/")
            .grammar("go"),
        LanguageConfig::new("c", "C")
            .extensions(["c", "h"])
            .line_comment("//")
            .block_comment("/*", "*/")
            .grammar("c"),
        LanguageConfig::new("cpp", "C++")
            .extensions(["cpp", "cc", "cxx", "hpp", "hh", "hxx", "ipp"])
            .line_comment("//")
            .block_comment("/*", "*/")
            .grammar("cpp"),
        LanguageConfig::new("yaml", "YAML")
            .extensions(["yaml", "yml"])
            .line_comment("#")
            .grammar("yaml"),
        LanguageConfig::new("html", "HTML")
            .extensions(["html", "htm", "xhtml"])
            .block_comment("<!--", "-->")
            .grammar("html"),
        // No XML grammar ships with gpui-component; XML files open as text.
        LanguageConfig::new("xml", "XML")
            .extensions(["xml", "xsd", "xsl", "svg", "iml", "plist"])
            .block_comment("<!--", "-->"),
        LanguageConfig::new("shell", "Shell Script")
            .extensions(["sh", "bash", "zsh"])
            .file_names([".bashrc", ".zshrc", ".profile", "*.bash_profile"])
            .line_comment("#")
            .grammar("bash"),
    ]
}

/// Registers the built-in languages the registry does not know yet, and the
/// editor's highlight query refinements.
pub fn register_builtin_languages(cx: &mut App) {
    grammar::register_refinements();
    let registry = LanguageRegistry::global_mut(cx);
    for config in builtin_languages() {
        if registry.get(config.id()).is_none() {
            registry.register(config);
        }
    }
}

/// The language of `path`, if any registered language claims it.
pub fn language_for_path(path: &Path, cx: &App) -> Option<LanguageConfig> {
    LanguageRegistry::try_global(cx)?.for_path(path).cloned()
}

/// The grammar the editor highlights `language` with: its grammar when
/// gpui-component can parse it, else plain text.
pub fn grammar_for(language: Option<&LanguageConfig>) -> &str {
    language
        .and_then(|language| language.grammar_name())
        .map(|grammar| grammar.as_ref())
        .filter(|grammar| grammar::has_grammar(grammar))
        .unwrap_or(PLAIN_TEXT)
}
