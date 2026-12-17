//! Scheme-driven syntax highlighting.
//!
//! Highlight names come from two producers: tree-sitter capture names
//! (`keyword`, `function.method`, `comment.doc`, …) and LSP semantic token
//! types (`parameter`, `enumMember`, `selfKeyword`, …). Both map to IntelliJ's
//! language-independent text attributes keys, `DefaultLanguageHighlighterColors`
//! (`platform/core-api/src/com/intellij/openapi/editor/DefaultLanguageHighlighterColors.java`),
//! and the active [`EditorColorScheme`] gives each key its attributes.
//!
//! [`SchemeHighlightStyles`] is the [`HighlightStyleResolver`] the editor
//! engine asks for every name it paints. It is rebuilt whenever the IntelliJ
//! theme changes.
//!
//! Semantic tokens arrive named by `lang_lsp`'s bridge as
//! `lsp:<type>+<modifier>…` ([`lang_lsp::semantic_token_name`]): the engine
//! drops LSP modifiers, so the bridge folds them into the name, and the
//! resolver maps them with [`semantic_token_key_with_modifiers`].

use std::collections::HashMap;

use gpui_kit::base::input::HighlightStyleResolver;
use gpui_kit::{
    FontStyle, FontWeight, HighlightStyle, Hsla, Pixels, StrikethroughStyle, UnderlineStyle,
};
use ij_theme::{EditorColorScheme, EffectType, TextAttributes};

/// The plain-text key. Its attributes are the editor's own foreground and
/// background, so a name that resolves to it keeps the default style.
pub const TEXT: &str = "TEXT";

/// `DefaultLanguageHighlighterColors`: each key and the key Java code gives
/// as its fallback (`createTextAttributesKey(name, fallback)`). The bundled
/// schemes only spell some of these relations as `baseAttributes`, so the
/// editor follows this table when a scheme defines neither the key nor an
/// XML fallback.
const DEFAULT_KEYS: &[(&str, Option<&str>)] = &[
    ("DEFAULT_TEMPLATE_LANGUAGE_COLOR", Some(TEXT)),
    ("DEFAULT_IDENTIFIER", Some(TEXT)),
    ("DEFAULT_NUMBER", None),
    ("DEFAULT_KEYWORD", None),
    ("DEFAULT_STRING", None),
    ("DEFAULT_BLOCK_COMMENT", None),
    ("DEFAULT_LINE_COMMENT", None),
    ("DEFAULT_DOC_COMMENT", None),
    ("DEFAULT_OPERATION_SIGN", None),
    ("DEFAULT_BRACES", None),
    ("DEFAULT_DOT", None),
    ("DEFAULT_SEMICOLON", None),
    ("DEFAULT_COMMA", None),
    ("DEFAULT_PARENTHS", None),
    ("DEFAULT_BRACKETS", None),
    ("DEFAULT_LABEL", Some("DEFAULT_IDENTIFIER")),
    ("DEFAULT_CONSTANT", Some("DEFAULT_IDENTIFIER")),
    ("DEFAULT_LOCAL_VARIABLE", Some("DEFAULT_IDENTIFIER")),
    (
        "DEFAULT_REASSIGNED_LOCAL_VARIABLE",
        Some("DEFAULT_LOCAL_VARIABLE"),
    ),
    ("DEFAULT_GLOBAL_VARIABLE", Some("DEFAULT_IDENTIFIER")),
    ("DEFAULT_FUNCTION_DECLARATION", Some("DEFAULT_IDENTIFIER")),
    ("DEFAULT_FUNCTION_CALL", Some("DEFAULT_IDENTIFIER")),
    ("DEFAULT_PARAMETER", Some("DEFAULT_IDENTIFIER")),
    ("DEFAULT_REASSIGNED_PARAMETER", Some("DEFAULT_PARAMETER")),
    ("DEFAULT_CLASS_NAME", Some("DEFAULT_IDENTIFIER")),
    ("DEFAULT_INTERFACE_NAME", Some("DEFAULT_IDENTIFIER")),
    ("DEFAULT_CLASS_REFERENCE", Some("DEFAULT_IDENTIFIER")),
    (
        "DEFAULT_INSTANCE_METHOD",
        Some("DEFAULT_FUNCTION_DECLARATION"),
    ),
    ("DEFAULT_INSTANCE_FIELD", Some("DEFAULT_IDENTIFIER")),
    (
        "DEFAULT_STATIC_METHOD",
        Some("DEFAULT_FUNCTION_DECLARATION"),
    ),
    ("DEFAULT_STATIC_FIELD", Some("DEFAULT_IDENTIFIER")),
    ("DEFAULT_DOC_MARKUP", None),
    ("DEFAULT_DOC_COMMENT_TAG", None),
    ("DEFAULT_DOC_COMMENT_TAG_VALUE", None),
    ("DEFAULT_VALID_STRING_ESCAPE", None),
    ("DEFAULT_INVALID_STRING_ESCAPE", None),
    ("DEFAULT_PREDEFINED_SYMBOL", Some("DEFAULT_IDENTIFIER")),
    ("DEFAULT_HIGHLIGHTED_REFERENCE", Some("DEFAULT_STRING")),
    ("DEFAULT_METADATA", Some(TEXT)),
    ("DEFAULT_TAG", Some(TEXT)),
    ("DEFAULT_ATTRIBUTE", Some("DEFAULT_IDENTIFIER")),
    ("DEFAULT_ENTITY", Some("DEFAULT_IDENTIFIER")),
];

/// The Java-code fallback of a `DEFAULT_*` key.
pub fn default_key_fallback(key: &str) -> Option<&'static str> {
    DEFAULT_KEYS
        .iter()
        .find(|(name, _)| *name == key)
        .and_then(|(_, fallback)| *fallback)
}

/// Tree-sitter capture names and their IntelliJ keys. Lookups try the full
/// name first, then drop trailing `.segment`s (`keyword.control.return` →
/// `keyword`), as the tree-sitter highlight convention intends.
const CAPTURE_KEYS: &[(&str, &str)] = &[
    // Keywords and literals.
    ("keyword", "DEFAULT_KEYWORD"),
    ("keyword.operator", "DEFAULT_KEYWORD"),
    ("boolean", "DEFAULT_KEYWORD"),
    ("constant", "DEFAULT_CONSTANT"),
    ("constant.builtin", "DEFAULT_KEYWORD"),
    ("constant.macro", "DEFAULT_CONSTANT"),
    ("number", "DEFAULT_NUMBER"),
    ("float", "DEFAULT_NUMBER"),
    ("string", "DEFAULT_STRING"),
    ("character", "DEFAULT_STRING"),
    ("string.escape", "DEFAULT_VALID_STRING_ESCAPE"),
    ("escape", "DEFAULT_VALID_STRING_ESCAPE"),
    ("string.special", "DEFAULT_VALID_STRING_ESCAPE"),
    ("string.special.symbol", "DEFAULT_CONSTANT"),
    ("string.special.key", "DEFAULT_INSTANCE_FIELD"),
    ("string.regex", "DEFAULT_STRING"),
    // Comments.
    ("comment", "DEFAULT_LINE_COMMENT"),
    ("comment.line", "DEFAULT_LINE_COMMENT"),
    ("comment.block", "DEFAULT_BLOCK_COMMENT"),
    ("comment.doc", "DEFAULT_DOC_COMMENT"),
    ("comment.documentation", "DEFAULT_DOC_COMMENT"),
    // Functions. Definitions are tagged `function.definition` by the
    // editor's own query patterns (see `grammar`); plain `function` and
    // `function.method` are calls in the bundled queries.
    ("function", "DEFAULT_FUNCTION_CALL"),
    ("function.call", "DEFAULT_FUNCTION_CALL"),
    ("function.method", "DEFAULT_FUNCTION_CALL"),
    ("function.method.call", "DEFAULT_FUNCTION_CALL"),
    ("function.definition", "DEFAULT_FUNCTION_DECLARATION"),
    ("function.declaration", "DEFAULT_FUNCTION_DECLARATION"),
    ("function.method.definition", "DEFAULT_INSTANCE_METHOD"),
    ("function.builtin", "DEFAULT_PREDEFINED_SYMBOL"),
    ("function.macro", "DEFAULT_FUNCTION_CALL"),
    ("method", "DEFAULT_FUNCTION_CALL"),
    ("constructor", "DEFAULT_CLASS_REFERENCE"),
    // Types.
    ("type", "DEFAULT_CLASS_NAME"),
    ("type.builtin", "DEFAULT_KEYWORD"),
    ("type.interface", "DEFAULT_INTERFACE_NAME"),
    ("type.definition", "DEFAULT_CLASS_NAME"),
    ("enum", "DEFAULT_CLASS_NAME"),
    ("variant", "DEFAULT_STATIC_FIELD"),
    ("namespace", "DEFAULT_IDENTIFIER"),
    ("module", "DEFAULT_IDENTIFIER"),
    // Variables and members.
    ("variable", "DEFAULT_IDENTIFIER"),
    ("variable.parameter", "DEFAULT_PARAMETER"),
    ("variable.member", "DEFAULT_INSTANCE_FIELD"),
    ("variable.builtin", "DEFAULT_KEYWORD"),
    ("variable.special", "DEFAULT_KEYWORD"),
    ("property", "DEFAULT_INSTANCE_FIELD"),
    ("field", "DEFAULT_INSTANCE_FIELD"),
    ("label", "DEFAULT_LABEL"),
    ("lifetime", "DEFAULT_LABEL"),
    // Metadata.
    ("attribute", "DEFAULT_METADATA"),
    ("decorator", "DEFAULT_METADATA"),
    ("annotation", "DEFAULT_METADATA"),
    ("preproc", "DEFAULT_METADATA"),
    // Operators and punctuation.
    ("operator", "DEFAULT_OPERATION_SIGN"),
    ("punctuation", "DEFAULT_DOT"),
    ("punctuation.bracket", "DEFAULT_BRACKETS"),
    ("punctuation.brace", "DEFAULT_BRACES"),
    ("punctuation.parenthesis", "DEFAULT_PARENTHS"),
    ("punctuation.delimiter", "DEFAULT_COMMA"),
    ("punctuation.special", "DEFAULT_OPERATION_SIGN"),
    ("punctuation.list_marker", "DEFAULT_KEYWORD"),
    // Markup.
    ("tag", "DEFAULT_TAG"),
    ("tag.attribute", "DEFAULT_ATTRIBUTE"),
    ("tag.doctype", "DEFAULT_METADATA"),
    ("title", "DEFAULT_KEYWORD"),
    ("text.literal", "DEFAULT_STRING"),
    ("text.code.span", "DEFAULT_STRING"),
    ("text.uri", "DEFAULT_STRING"),
    ("text.reference", "DEFAULT_IDENTIFIER"),
    ("link_text", "DEFAULT_IDENTIFIER"),
    ("link_uri", "DEFAULT_STRING"),
];

/// Highlight names whose style is a font change rather than a key.
const FONT_ONLY: &[(&str, bool, bool)] = &[
    // (name, bold, italic)
    ("emphasis", false, true),
    ("emphasis.strong", true, false),
];

/// LSP semantic token types (the standard set plus rust-analyzer's) and
/// their keys.
const SEMANTIC_KEYS: &[(&str, &str)] = &[
    ("namespace", "DEFAULT_IDENTIFIER"),
    ("type", "DEFAULT_CLASS_NAME"),
    ("class", "DEFAULT_CLASS_NAME"),
    ("enum", "DEFAULT_CLASS_NAME"),
    ("interface", "DEFAULT_INTERFACE_NAME"),
    ("struct", "DEFAULT_CLASS_NAME"),
    ("union", "DEFAULT_CLASS_NAME"),
    ("typeAlias", "DEFAULT_CLASS_NAME"),
    ("typeParameter", "DEFAULT_CLASS_NAME"),
    ("parameter", "DEFAULT_PARAMETER"),
    ("variable", "DEFAULT_LOCAL_VARIABLE"),
    ("property", "DEFAULT_INSTANCE_FIELD"),
    ("enumMember", "DEFAULT_STATIC_FIELD"),
    ("event", "DEFAULT_IDENTIFIER"),
    ("function", "DEFAULT_FUNCTION_CALL"),
    ("method", "DEFAULT_FUNCTION_CALL"),
    ("macro", "DEFAULT_FUNCTION_CALL"),
    ("keyword", "DEFAULT_KEYWORD"),
    ("modifier", "DEFAULT_KEYWORD"),
    ("comment", "DEFAULT_LINE_COMMENT"),
    ("string", "DEFAULT_STRING"),
    ("number", "DEFAULT_NUMBER"),
    ("regexp", "DEFAULT_STRING"),
    ("operator", "DEFAULT_OPERATION_SIGN"),
    ("decorator", "DEFAULT_METADATA"),
    // rust-analyzer.
    ("attribute", "DEFAULT_METADATA"),
    ("builtinAttribute", "DEFAULT_METADATA"),
    ("deriveHelper", "DEFAULT_METADATA"),
    ("builtinType", "DEFAULT_KEYWORD"),
    ("boolean", "DEFAULT_KEYWORD"),
    ("selfKeyword", "DEFAULT_KEYWORD"),
    ("selfTypeKeyword", "DEFAULT_KEYWORD"),
    ("constParameter", "DEFAULT_CONSTANT"),
    ("const", "DEFAULT_CONSTANT"),
    ("static", "DEFAULT_STATIC_FIELD"),
    ("lifetime", "DEFAULT_LABEL"),
    ("label", "DEFAULT_LABEL"),
    ("escapeSequence", "DEFAULT_VALID_STRING_ESCAPE"),
    ("formatSpecifier", "DEFAULT_VALID_STRING_ESCAPE"),
    ("unresolvedReference", "WRONG_REFERENCES_ATTRIBUTES"),
    ("brace", "DEFAULT_BRACES"),
    ("bracket", "DEFAULT_BRACKETS"),
    ("parenthesis", "DEFAULT_PARENTHS"),
    ("angle", "DEFAULT_BRACKETS"),
    ("comma", "DEFAULT_COMMA"),
    ("semicolon", "DEFAULT_SEMICOLON"),
    ("dot", "DEFAULT_DOT"),
    ("colon", "DEFAULT_OPERATION_SIGN"),
    ("arithmetic", "DEFAULT_OPERATION_SIGN"),
    ("bitwise", "DEFAULT_OPERATION_SIGN"),
    ("comparison", "DEFAULT_OPERATION_SIGN"),
    ("logical", "DEFAULT_OPERATION_SIGN"),
    ("punctuation", "DEFAULT_DOT"),
];

/// The IntelliJ key of a tree-sitter capture name, following the dotted
/// prefix fallback. `None` for names that only carry a font change or that
/// have no IntelliJ counterpart; such text keeps the editor foreground.
pub fn capture_key(name: &str) -> Option<&'static str> {
    let mut name = name;
    loop {
        if let Some((_, key)) = CAPTURE_KEYS.iter().find(|(capture, _)| *capture == name) {
            return Some(key);
        }
        name = &name[..name.rfind('.')?];
    }
}

/// The IntelliJ key of an LSP semantic token type, without modifiers.
pub fn semantic_token_key(token_type: &str) -> Option<&'static str> {
    SEMANTIC_KEYS
        .iter()
        .find(|(name, _)| *name == token_type)
        .map(|(_, key)| *key)
}

/// The IntelliJ key of an LSP semantic token type refined by its modifiers,
/// as IntelliJ's own LSP highlighting does: a `declaration` of a function is
/// a function declaration, a `static` method a static method, a `readonly`
/// variable a constant, a `documentation` comment a doc comment.
///
/// The editor paints semantic tokens with this mapping: the bridge names
/// each token with its type and modifiers (`lsp:method+static`).
pub fn semantic_token_key_with_modifiers(
    token_type: &str,
    modifiers: &[&str],
) -> Option<&'static str> {
    let has = |modifier: &str| modifiers.contains(&modifier);
    let declares = has("declaration") || has("definition");
    let refined = match token_type {
        "function" if declares => Some("DEFAULT_FUNCTION_DECLARATION"),
        "function" if has("defaultLibrary") => Some("DEFAULT_PREDEFINED_SYMBOL"),
        "method" if has("static") => Some("DEFAULT_STATIC_METHOD"),
        "method" if declares => Some("DEFAULT_INSTANCE_METHOD"),
        "property" | "variable" if has("static") => Some("DEFAULT_STATIC_FIELD"),
        "variable" if has("readonly") && has("static") => Some("DEFAULT_CONSTANT"),
        "variable" if has("readonly") && has("global") => Some("DEFAULT_CONSTANT"),
        "variable" if has("global") => Some("DEFAULT_GLOBAL_VARIABLE"),
        "parameter" if has("mutable") => Some("DEFAULT_REASSIGNED_PARAMETER"),
        "variable" if has("mutable") => Some("DEFAULT_REASSIGNED_LOCAL_VARIABLE"),
        "comment" if has("documentation") => Some("DEFAULT_DOC_COMMENT"),
        _ => None,
    };
    refined.or_else(|| semantic_token_key(token_type))
}

/// The keys [`semantic_token_key_with_modifiers`] refines token types to.
const REFINED_SEMANTIC_KEYS: &[&str] = &[
    "DEFAULT_FUNCTION_DECLARATION",
    "DEFAULT_PREDEFINED_SYMBOL",
    "DEFAULT_STATIC_METHOD",
    "DEFAULT_INSTANCE_METHOD",
    "DEFAULT_STATIC_FIELD",
    "DEFAULT_CONSTANT",
    "DEFAULT_GLOBAL_VARIABLE",
    "DEFAULT_REASSIGNED_PARAMETER",
    "DEFAULT_REASSIGNED_LOCAL_VARIABLE",
    "DEFAULT_DOC_COMMENT",
];

/// The attributes of `key` in `scheme`, following the scheme's own
/// `baseAttributes` fallbacks and then [`default_key_fallback`]. `None` when
/// the chain ends at [`TEXT`]: plain text keeps the editor's default style.
pub fn resolve_attributes(scheme: &EditorColorScheme, key: &str) -> Option<TextAttributes> {
    let mut current = key;
    // The table is acyclic; its depth bounds the walk.
    for _ in 0..=DEFAULT_KEYS.len() {
        if current == TEXT {
            return None;
        }
        if let Some(attributes) = scheme.attributes(current) {
            return Some(attributes);
        }
        current = default_key_fallback(current)?;
    }
    None
}

/// Physical stroke widths for text effects, at the current UI scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EffectMetrics {
    line: Pixels,
    bold_line: Pixels,
}

impl EffectMetrics {
    /// `line` for underlines and strikeouts, `bold_line` for
    /// `BOLD_LINE_UNDERSCORE`.
    pub fn new(line: Pixels, bold_line: Pixels) -> Self {
        Self { line, bold_line }
    }
}

/// The GPUI style of IntelliJ text attributes: foreground, background,
/// bold/italic, and the effect (underline, wave, strikeout, faded). A boxed
/// effect has no GPUI counterpart and is dropped.
pub fn attributes_style(attributes: &TextAttributes, metrics: EffectMetrics) -> HighlightStyle {
    let mut style = HighlightStyle {
        color: attributes.foreground().map(Hsla::from),
        background_color: attributes.background().map(Hsla::from),
        font_weight: attributes.is_bold().then_some(FontWeight::BOLD),
        font_style: attributes.is_italic().then_some(FontStyle::Italic),
        ..HighlightStyle::default()
    };
    let effect_color = attributes.effect_color().map(Hsla::from);
    let underline = |thickness: Pixels, wavy: bool| UnderlineStyle {
        color: effect_color,
        thickness,
        wavy,
    };
    if effect_color.is_some() {
        match attributes.effect_type() {
            EffectType::LineUnderscore | EffectType::BoldDottedLine => {
                style.underline = Some(underline(metrics.line, false));
            }
            EffectType::BoldLineUnderscore => {
                style.underline = Some(underline(metrics.bold_line, false));
            }
            EffectType::WaveUnderscore => style.underline = Some(underline(metrics.line, true)),
            EffectType::Strikeout => {
                style.strikethrough = Some(StrikethroughStyle {
                    thickness: metrics.line,
                    color: effect_color,
                });
            }
            _ => {}
        }
    }
    if attributes.effect_type() == EffectType::Faded {
        style.fade_out = Some(0.5);
    }
    style
}

/// Resolves highlight names to the active scheme's styles.
///
/// Every known name is resolved once, when the resolver is built; painting is
/// a map lookup.
#[derive(Clone, Debug, Default)]
pub struct SchemeHighlightStyles {
    styles: HashMap<&'static str, HighlightStyle>,
    /// Semantic token styles by IntelliJ key.
    semantic: HashMap<&'static str, HighlightStyle>,
}

impl SchemeHighlightStyles {
    /// Resolves every capture and semantic token name against `scheme`.
    pub fn new(scheme: &EditorColorScheme, metrics: EffectMetrics) -> Self {
        let mut styles = HashMap::new();
        let mut add = |name: &'static str, key: &str| {
            if let Some(attributes) = resolve_attributes(scheme, key) {
                styles.insert(name, attributes_style(&attributes, metrics));
            }
        };
        // Semantic names first, so that a capture name shared with a token
        // type (`function`, `type`, …) wins with the tree-sitter meaning.
        for (name, key) in SEMANTIC_KEYS {
            add(name, key);
        }
        for (name, key) in CAPTURE_KEYS {
            add(name, key);
        }
        for (name, bold, italic) in FONT_ONLY {
            styles.insert(
                name,
                HighlightStyle {
                    font_weight: bold.then_some(FontWeight::BOLD),
                    font_style: italic.then_some(FontStyle::Italic),
                    ..HighlightStyle::default()
                },
            );
        }
        let semantic = SEMANTIC_KEYS
            .iter()
            .map(|(_, key)| *key)
            .chain(REFINED_SEMANTIC_KEYS.iter().copied())
            .filter_map(|key| {
                let attributes = resolve_attributes(scheme, key)?;
                Some((key, attributes_style(&attributes, metrics)))
            })
            .collect();
        Self { styles, semantic }
    }

    /// The style of a semantic token named by the LSP bridge
    /// (`lsp:function+declaration`). `None` for other names, and for tokens
    /// that keep the default text style.
    pub fn semantic_token(&self, name: &str) -> Option<HighlightStyle> {
        let (token_type, modifiers) = lang_lsp::parse_semantic_token_name(name)?;
        let key = semantic_token_key_with_modifiers(token_type, &modifiers)?;
        self.semantic.get(key).copied()
    }

    /// The style of one highlight name, with the dotted prefix fallback.
    pub fn lookup(&self, name: &str) -> Option<HighlightStyle> {
        let mut name = name;
        loop {
            if let Some(style) = self.styles.get(name) {
                return Some(*style);
            }
            name = &name[..name.rfind('.')?];
        }
    }
}

impl HighlightStyleResolver for SchemeHighlightStyles {
    fn style(&self, name: &str) -> Option<HighlightStyle> {
        if name.is_empty() {
            return None;
        }
        if name.starts_with(lang_lsp::SEMANTIC_TOKEN_PREFIX) {
            return self.semantic_token(name);
        }
        self.lookup(name)
    }
}

/// The capture-to-key table, for documentation and tests.
pub fn capture_keys() -> impl Iterator<Item = (&'static str, &'static str)> {
    CAPTURE_KEYS.iter().copied()
}

/// The semantic-token-to-key table, for documentation and tests.
pub fn semantic_keys() -> impl Iterator<Item = (&'static str, &'static str)> {
    SEMANTIC_KEYS.iter().copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::px;
    use ij_theme::{IjColor, IjOs, SchemeLoader};

    fn scheme(name: &str) -> EditorColorScheme {
        SchemeLoader::builtin_for(IjOs::Linux).load(name).unwrap()
    }

    fn metrics() -> EffectMetrics {
        EffectMetrics::new(px(1.), px(2.))
    }

    fn hsla(hex: &str) -> Hsla {
        Hsla::from(IjColor::parse_hex(hex).unwrap())
    }

    #[test]
    fn capture_names_map_to_intellij_keys() {
        let table = [
            ("keyword", "DEFAULT_KEYWORD"),
            ("keyword.control.return", "DEFAULT_KEYWORD"),
            ("function", "DEFAULT_FUNCTION_CALL"),
            ("function.definition", "DEFAULT_FUNCTION_DECLARATION"),
            ("function.method", "DEFAULT_FUNCTION_CALL"),
            ("function.method.definition", "DEFAULT_INSTANCE_METHOD"),
            ("type", "DEFAULT_CLASS_NAME"),
            ("type.builtin", "DEFAULT_KEYWORD"),
            ("string", "DEFAULT_STRING"),
            ("string.escape", "DEFAULT_VALID_STRING_ESCAPE"),
            ("number", "DEFAULT_NUMBER"),
            ("number.float", "DEFAULT_NUMBER"),
            ("comment", "DEFAULT_LINE_COMMENT"),
            ("comment.doc", "DEFAULT_DOC_COMMENT"),
            ("comment.documentation", "DEFAULT_DOC_COMMENT"),
            ("constant", "DEFAULT_CONSTANT"),
            ("constant.builtin", "DEFAULT_KEYWORD"),
            ("variable.parameter", "DEFAULT_PARAMETER"),
            ("variable.member", "DEFAULT_INSTANCE_FIELD"),
            ("attribute", "DEFAULT_METADATA"),
            ("punctuation.bracket", "DEFAULT_BRACKETS"),
            ("punctuation.delimiter", "DEFAULT_COMMA"),
            ("punctuation", "DEFAULT_DOT"),
            ("property", "DEFAULT_INSTANCE_FIELD"),
            ("operator", "DEFAULT_OPERATION_SIGN"),
            ("function.macro", "DEFAULT_FUNCTION_CALL"),
            ("lifetime", "DEFAULT_LABEL"),
            ("label", "DEFAULT_LABEL"),
            ("tag", "DEFAULT_TAG"),
            ("tag.attribute", "DEFAULT_ATTRIBUTE"),
        ];
        for (capture, key) in table {
            assert_eq!(capture_key(capture), Some(key), "{capture}");
        }
        assert_eq!(capture_key("nonsense"), None);
        assert_eq!(capture_key("emphasis"), None);
    }

    #[test]
    fn semantic_tokens_map_with_and_without_modifiers() {
        assert_eq!(semantic_token_key("parameter"), Some("DEFAULT_PARAMETER"));
        assert_eq!(
            semantic_token_key("enumMember"),
            Some("DEFAULT_STATIC_FIELD")
        );
        assert_eq!(semantic_token_key("selfKeyword"), Some("DEFAULT_KEYWORD"));
        assert_eq!(
            semantic_token_key_with_modifiers("function", &["declaration"]),
            Some("DEFAULT_FUNCTION_DECLARATION")
        );
        assert_eq!(
            semantic_token_key_with_modifiers("method", &["static"]),
            Some("DEFAULT_STATIC_METHOD")
        );
        assert_eq!(
            semantic_token_key_with_modifiers("comment", &["documentation"]),
            Some("DEFAULT_DOC_COMMENT")
        );
        assert_eq!(
            semantic_token_key_with_modifiers("variable", &[]),
            Some("DEFAULT_LOCAL_VARIABLE")
        );
    }

    #[test]
    fn every_mapped_key_is_known() {
        let known = |key: &str| {
            key == TEXT
                || DEFAULT_KEYS.iter().any(|(name, _)| *name == key)
                || key == "WRONG_REFERENCES_ATTRIBUTES"
        };
        for (_, key) in capture_keys().chain(semantic_keys()) {
            assert!(known(key), "{key}");
        }
    }

    #[test]
    fn islands_dark_keyword_is_the_scheme_value() {
        let styles = SchemeHighlightStyles::new(&scheme("Islands Dark"), metrics());
        // IslandSchemeDark.xml: DEFAULT_KEYWORD FOREGROUND cf8e6d.
        assert_eq!(styles.style("keyword").unwrap().color, Some(hsla("cf8e6d")));
        // DEFAULT_STRING 6aab73, DEFAULT_NUMBER 2aacb8, DEFAULT_LINE_COMMENT 7a7e85.
        assert_eq!(styles.style("string").unwrap().color, Some(hsla("6aab73")));
        assert_eq!(styles.style("number").unwrap().color, Some(hsla("2aacb8")));
        assert_eq!(styles.style("comment").unwrap().color, Some(hsla("7a7e85")));
        // DEFAULT_FUNCTION_DECLARATION 56a8f5.
        let declaration = styles.style("function.definition").unwrap();
        assert_eq!(declaration.color, Some(hsla("56a8f5")));
        // DEFAULT_DOC_COMMENT 5f826b, italic.
        let doc = styles.style("comment.doc").unwrap();
        assert_eq!(doc.color, Some(hsla("5f826b")));
        assert_eq!(doc.font_style, Some(FontStyle::Italic));
        // DEFAULT_CONSTANT c77dbb, italic.
        let constant = styles.style("constant").unwrap();
        assert_eq!(constant.color, Some(hsla("c77dbb")));
        assert_eq!(constant.font_style, Some(FontStyle::Italic));
        // Prefix fallback.
        assert_eq!(styles.style("keyword.import"), styles.style("keyword"));
        // Semantic tokens with modifiers, as the LSP bridge names them: a
        // function declaration is not a call.
        let declared = styles.style("lsp:function+declaration").unwrap();
        assert_eq!(declared.color, Some(hsla("56a8f5")));
        assert_eq!(
            styles.style("lsp:comment+documentation"),
            styles.style("comment.doc")
        );
        assert_ne!(
            styles.style("lsp:function+declaration"),
            styles.style("lsp:function")
        );
        assert_eq!(styles.style("lsp:"), None);
    }

    #[test]
    fn java_fallbacks_reach_the_identifier_and_stop_at_text() {
        let scheme = scheme("Islands Dark");
        // DEFAULT_LABEL is not in the bundled schemes; Java falls it back to
        // DEFAULT_IDENTIFIER.
        assert_eq!(
            resolve_attributes(&scheme, "DEFAULT_LABEL"),
            scheme.attributes("DEFAULT_IDENTIFIER")
        );
        assert_eq!(resolve_attributes(&scheme, TEXT), None);
    }

    #[test]
    fn light_scheme_resolves_too() {
        let styles = SchemeHighlightStyles::new(&scheme("Light"), metrics());
        let keyword = styles.style("keyword").unwrap();
        let expected = scheme("Light")
            .attributes("DEFAULT_KEYWORD")
            .and_then(|attributes| attributes.foreground())
            .map(Hsla::from);
        assert_eq!(keyword.color, expected);
        assert!(keyword.color.is_some());
    }

    #[test]
    fn effects_become_gpui_decorations() {
        let scheme = scheme("Islands Dark");
        let errors = scheme.attributes("ERRORS_ATTRIBUTES").unwrap();
        let style = attributes_style(&errors, metrics());
        if errors.effect_type() == EffectType::WaveUnderscore {
            let underline = style.underline.unwrap();
            assert!(underline.wavy);
            assert_eq!(underline.color, errors.effect_color().map(Hsla::from));
        }
        let deprecated = scheme.attributes("DEPRECATED_ATTRIBUTES").unwrap();
        assert!(
            attributes_style(&deprecated, metrics())
                .strikethrough
                .is_some()
        );
    }
}
