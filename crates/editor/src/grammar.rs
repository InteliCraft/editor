//! Grammar registration on top of gpui-component's tree-sitter registry.
//!
//! The bundled highlight queries tag function definitions and calls with the
//! same `@function` capture, and Rust literals as `@constant.builtin`.
//! IntelliJ colors them apart (`DEFAULT_FUNCTION_DECLARATION` vs
//! `DEFAULT_FUNCTION_CALL`, `DEFAULT_NUMBER` vs `DEFAULT_KEYWORD`), so the
//! editor puts a few patterns in front of those queries. For one node the
//! first matching pattern wins (`SyntaxHighlighter::styles` keeps the first
//! capture of a node range), so these refine without replacing anything.

use gpui_kit::component::highlighter::{GrammarConfig, LanguageRegistry as GrammarRegistry};

/// Marks a query this module has already refined.
const MARKER: &str = "; intelicraft: IntelliJ refinements\n";

/// Patterns put in front of a grammar's highlight query.
const REFINEMENTS: &[(&str, &str)] = &[
    (
        "rust",
        r#"
(function_item name: (identifier) @function.definition)
(function_signature_item name: (identifier) @function.definition)
(integer_literal) @number
(float_literal) @number
(boolean_literal) @boolean
(lifetime) @lifetime
"#,
    ),
    (
        "python",
        r#"
(function_definition name: (identifier) @function.definition)
(class_definition name: (identifier) @type.definition)
"#,
    ),
    (
        "javascript",
        r#"
(function_declaration name: (identifier) @function.definition)
(method_definition name: (property_identifier) @function.method.definition)
"#,
    ),
    (
        "typescript",
        r#"
(function_declaration name: (identifier) @function.definition)
(method_definition name: (property_identifier) @function.method.definition)
"#,
    ),
    (
        "tsx",
        r#"
(function_declaration name: (identifier) @function.definition)
(method_definition name: (property_identifier) @function.method.definition)
"#,
    ),
    (
        "go",
        r#"
(function_declaration name: (identifier) @function.definition)
(method_declaration name: (field_identifier) @function.method.definition)
"#,
    ),
    (
        "java",
        r#"
(method_declaration name: (identifier) @function.definition)
(constructor_declaration name: (identifier) @function.definition)
"#,
    ),
    (
        "c",
        r#"
(function_definition declarator: (function_declarator declarator: (identifier) @function.definition))
"#,
    ),
    (
        "cpp",
        r#"
(function_definition declarator: (function_declarator declarator: (identifier) @function.definition))
"#,
    ),
];

/// Puts the editor's refinements in front of the bundled highlight queries.
/// Idempotent; editors created afterwards use the refined queries.
pub fn register_refinements() {
    let registry = GrammarRegistry::singleton();
    for (language, patterns) in REFINEMENTS {
        let Some(config) = registry.language(language) else {
            continue;
        };
        if config.highlights.starts_with(MARKER) || !config.has_grammar() {
            continue;
        }
        let refined = GrammarConfig {
            highlights: format!("{MARKER}{patterns}\n{}", config.highlights).into(),
            ..config
        };
        registry.register(language, &refined);
    }
}

/// Whether `language` has a tree-sitter grammar to parse with.
pub fn has_grammar(language: &str) -> bool {
    GrammarRegistry::singleton()
        .language(language)
        .is_some_and(|config| config.has_grammar())
}

/// The languages this module refines.
#[cfg(test)]
pub fn refined_languages() -> impl Iterator<Item = &'static str> {
    REFINEMENTS.iter().map(|(language, _)| *language)
}
