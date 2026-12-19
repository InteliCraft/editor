//! Sample plugin: XML highlighting from a tree-sitter grammar compiled to
//! WebAssembly (`grammar/tree-sitter-xml.wasm`, MIT, see `grammar/LICENSE`)
//! and its highlight query, plus outline, bracket, fold and indent queries
//! (API 0.3). The grammar files ship in the plugin package next to
//! `plugin.wasm`; `grammar/build.sh` rebuilds the grammar.

use plugin_sdk::{
    Plugin, PluginContext,
    language::{Grammar, Queries},
};

struct LangXml;

impl Plugin for LangXml {
    fn activate(_context: &PluginContext) -> Result<Self, String> {
        Grammar::new("xml", "grammar/tree-sitter-xml.wasm")
            .highlights("grammar/highlights.scm")
            .file_glob("*.xml")
            .file_glob("*.xsd")
            .file_glob("*.xsl")
            .file_glob("*.svg")
            .register()?;
        Queries::new("xml")
            .outline("grammar/outline.scm")
            .brackets("grammar/brackets.scm")
            .folds("grammar/folds.scm")
            .indents("grammar/indents.scm")
            .register()?;
        Ok(Self)
    }
}

plugin_sdk::export_plugin!(LangXml);
