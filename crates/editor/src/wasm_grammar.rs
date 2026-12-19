//! Tree-sitter grammars compiled to WebAssembly, registered at runtime:
//! what plugins ship for languages the editor has no grammar for.
//!
//! gpui-component's highlighter takes a runtime language through
//! [`GrammarRegistry::register`] plus a parser factory
//! ([`GrammarRegistry::register_parser_factory`]). A WebAssembly grammar
//! parses only with a parser that holds a [`WasmStore`], so the factory
//! makes a parser with a fresh store each time; the compiled module is
//! shared through the `tree_sitter::Language`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use anyhow::{Context as _, Result, anyhow, bail};
use gpui_kit::component::highlighter::{GrammarConfig, LanguageRegistry as GrammarRegistry};
use tree_sitter::{Parser, Query, WasmStore, wasmtime::Engine};

/// The engine every WebAssembly grammar compiles and runs on.
static ENGINE: LazyLock<Engine> = LazyLock::new(Engine::default);

/// The grammars registered here, by name, with the switch their parser
/// factory checks.
static REGISTERED: LazyLock<Mutex<HashMap<String, Arc<AtomicBool>>>> =
    LazyLock::new(Default::default);

fn registered() -> std::sync::MutexGuard<'static, HashMap<String, Arc<AtomicBool>>> {
    REGISTERED
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
}

/// Loads a grammar compiled to WebAssembly (`tree-sitter build --wasm`)
/// and registers it with the highlighter as `name`, highlighting with the
/// `highlights` query. `symbol` is the grammar's name in the module (its
/// `tree_sitter_<symbol>` export), usually the language name.
///
/// Refuses to replace a grammar built into the editor. Registering a name
/// again replaces the earlier WebAssembly grammar. Compiles the module, so
/// call it off the UI thread.
pub fn register_wasm_grammar(
    name: &str,
    symbol: &str,
    wasm: &[u8],
    highlights: &str,
) -> Result<()> {
    let registry = GrammarRegistry::singleton();
    let ours = registered().contains_key(name);
    if !ours
        && registry
            .language(name)
            .is_some_and(|config| config.has_grammar())
    {
        bail!("the editor already has a `{name}` grammar");
    }
    let mut store = WasmStore::new(&ENGINE).map_err(|error| anyhow!("{error}"))?;
    let language = store
        .load_language(symbol, wasm)
        .map_err(|error| anyhow!("cannot load the grammar `{symbol}`: {error}"))?;
    Query::new(&language, highlights)
        .with_context(|| format!("the highlight query of `{name}` does not compile"))?;

    // Injections registered for the name before the grammar loaded.
    let injections = crate::queries::injections_source(name)
        .filter(|source| Query::new(&language, source).is_ok())
        .unwrap_or_default();

    let active = Arc::new(AtomicBool::new(true));
    if let Some(previous) = registered().insert(name.to_owned(), active.clone()) {
        previous.store(false, Ordering::SeqCst);
    }
    crate::queries::invalidate(name);
    registry.register(
        name,
        &GrammarConfig::new(
            name,
            language.clone(),
            Vec::new(),
            highlights,
            &injections,
            "",
        ),
    );
    let grammar = name.to_owned();
    registry.register_parser_factory(
        name,
        Arc::new(move || {
            if !active.load(Ordering::SeqCst) {
                return Err(anyhow!("the grammar `{grammar}` was unregistered"));
            }
            let store = WasmStore::new(&ENGINE).map_err(|error| anyhow!("{error}"))?;
            let mut parser = Parser::new();
            parser.set_wasm_store(store)?;
            Ok((parser, language.clone()))
        }),
    );
    Ok(())
}

/// Registers `name` as a copy of the grammar the editor bundles as
/// `bundled`, for a language a plugin declares on a bundled grammar
/// (`grammar = "json"`): its own queries then apply to its files only.
/// `highlights` replaces the bundled highlight query when given.
///
/// Refuses to replace a grammar built into the editor, and an unknown
/// `bundled` grammar. Taken away with [`unregister_wasm_grammar`].
pub fn register_grammar_alias(name: &str, bundled: &str, highlights: Option<&str>) -> Result<()> {
    let registry = GrammarRegistry::singleton();
    if !registered().contains_key(name)
        && registry
            .language(name)
            .is_some_and(|config| config.has_grammar())
    {
        bail!("the editor already has a `{name}` grammar");
    }
    let base = registry
        .language(bundled)
        .filter(|config| config.has_grammar() && !registered().contains_key(bundled))
        .ok_or_else(|| anyhow!("the editor bundles no `{bundled}` grammar"))?;
    let language = base.language.clone().expect("has_grammar checked it");
    let highlights = match highlights {
        Some(query) => {
            Query::new(&language, query)
                .with_context(|| format!("the highlight query of `{name}` does not compile"))?;
            query.to_owned().into()
        }
        None => base.highlights.clone(),
    };
    let injections = crate::queries::injections_source(name)
        .filter(|source| Query::new(&language, source).is_ok())
        .map(Into::into)
        .unwrap_or_else(|| base.injections.clone());
    if let Some(previous) = registered().insert(name.to_owned(), Arc::new(AtomicBool::new(true))) {
        previous.store(false, Ordering::SeqCst);
    }
    crate::queries::invalidate(name);
    registry.register(
        name,
        &GrammarConfig {
            name: name.to_owned().into(),
            highlights,
            injections,
            ..base
        },
    );
    Ok(())
}

/// Takes a grammar registered with [`register_wasm_grammar`] or
/// [`register_grammar_alias`] away: its files open as plain text again.
/// Returns whether it was registered.
pub fn unregister_wasm_grammar(name: &str) -> bool {
    let Some(active) = registered().remove(name) else {
        return false;
    };
    active.store(false, Ordering::SeqCst);
    crate::queries::invalidate(name);
    GrammarRegistry::singleton().register(name, &GrammarConfig::plain(name));
    true
}

/// Whether `name` is a grammar registered at runtime, with
/// [`register_wasm_grammar`] or [`register_grammar_alias`].
pub fn is_wasm_grammar(name: &str) -> bool {
    registered().contains_key(name)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use gpui_kit::HighlightStyle;
    use gpui_kit::base::input::{HighlightStyleResolver, Rope};
    use gpui_kit::component::highlighter::SyntaxHighlighter;

    use super::*;

    /// Records the highlight names the highlighter resolves, encoding each
    /// name's index in the style.
    #[derive(Default)]
    struct Names(Mutex<Vec<String>>);

    impl HighlightStyleResolver for Names {
        fn style(&self, name: &str) -> Option<HighlightStyle> {
            let mut names = self.0.lock().unwrap();
            let ix = names
                .iter()
                .position(|known| known == name)
                .unwrap_or_else(|| {
                    names.push(name.to_owned());
                    names.len() - 1
                });
            Some(HighlightStyle {
                fade_out: Some(ix as f32),
                ..HighlightStyle::default()
            })
        }
    }

    /// The sample `lang-xml` plugin's grammar package.
    fn grammar_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../plugins/lang-xml/grammar")
    }

    #[test]
    fn a_wasm_grammar_highlights_and_unregisters() {
        let wasm = std::fs::read(grammar_dir().join("tree-sitter-xml.wasm")).unwrap();
        let highlights = std::fs::read_to_string(grammar_dir().join("highlights.scm")).unwrap();
        // A distinct name, so tests running in parallel do not share it.
        let name = "xml-wasm-test";
        register_wasm_grammar(name, "xml", &wasm, &highlights).unwrap();
        assert!(is_wasm_grammar(name));

        let source = "<?xml version=\"1.0\"?>\n<root id=\"1\"><child>text</child></root>\n";
        let text = Rope::from(source);
        let mut highlighter = SyntaxHighlighter::new(name);
        assert_eq!(highlighter.language().as_ref(), name);
        highlighter.update(None, &text, None);
        assert!(highlighter.tree().is_some(), "the grammar parsed the text");
        let names = Names::default();
        let styles = highlighter.styles(&(0..text.len()), &names);
        let names = names.0.lock().unwrap();
        let captures: Vec<(&str, &str)> = styles
            .iter()
            .filter_map(|(range, style)| {
                Some((
                    &source[range.clone()],
                    names.get(style.fade_out? as usize)?.as_str(),
                ))
            })
            .collect();
        assert!(captures.contains(&("root", "tag")), "{captures:?}");
        assert!(captures.contains(&("id", "property")), "{captures:?}");
        assert!(captures.contains(&("1.0", "number")), "{captures:?}");

        // A built-in grammar cannot be replaced; a broken module is refused.
        assert!(register_wasm_grammar("rust", "xml", &wasm, &highlights).is_err());
        assert!(register_wasm_grammar("broken", "broken", b"not wasm", "").is_err());
        assert!(register_wasm_grammar(name, "xml", &wasm, "(no_such_node) @x").is_err());

        assert!(unregister_wasm_grammar(name));
        assert!(!is_wasm_grammar(name));
        assert!(
            !GrammarRegistry::singleton()
                .language(name)
                .unwrap()
                .has_grammar()
        );
        assert!(!unregister_wasm_grammar(name));
    }
}
