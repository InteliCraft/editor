//! Registers rust-analyzer as the language server for Rust files.

use plugin_sdk::{Plugin, PluginContext, language::LspServer};

struct LangRust;

impl Plugin for LangRust {
    fn activate(_context: &PluginContext) -> Result<Self, String> {
        LspServer::new("rust-analyzer", "rust", "rust-analyzer")
            .file_glob("*.rs")
            .register()?;
        Ok(Self)
    }
}

plugin_sdk::export_plugin!(LangRust);
