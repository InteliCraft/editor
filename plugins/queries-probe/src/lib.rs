//! Test fixture: registers a grammar and extra queries from code, the way
//! a plugin does that picks them at run time. The grammar is the one the
//! manifest declares (`grammars/xml.wasm`, built when the plugin is
//! packed); the queries are the package's `queries/` directory.

use plugin_sdk::{
    Plugin, PluginContext,
    language::{Grammar, Queries},
};

struct QueriesProbe;

impl Plugin for QueriesProbe {
    fn activate(_context: &PluginContext) -> Result<Self, String> {
        Grammar::new("xml", "grammars/xml.wasm")
            .highlights("queries/highlights.scm")
            .file_glob("*.xml")
            .file_glob("*.svg")
            .register()?;
        Queries::new("xml")
            .outline("queries/outline.scm")
            .brackets("queries/brackets.scm")
            .folds("queries/folds.scm")
            .indents("queries/indents.scm")
            .register()?;
        Ok(Self)
    }
}

plugin_sdk::export_plugin!(QueriesProbe);
