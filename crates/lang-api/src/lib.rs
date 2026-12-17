//! Language-intelligence seam for Intelicraft.
//!
//! Feature crates talk to languages only through these types:
//!
//! - [`LanguageRegistry`]: which language a file is, and its configuration.
//! - [`LanguageService`]: document-oriented language intelligence expressed
//!   in `lsp-types` structs. `lang-lsp` implements it over the Language Server
//!   Protocol; WASM plugins and future native (PSI-like) engines implement the
//!   same trait.
//! - [`ServiceRegistry`]: the prioritised services for each language.
//! - [`SymbolIndex`]: the project-wide symbol and file index.
//!
//! The crate has no view code. `lsp_types` is re-exported so every
//! implementation uses the exact version the editor (gpui-base) uses.

mod document;
mod language;
mod registry;
mod service;
mod symbols;

pub use document::{
    DocumentChange, DocumentId, DocumentSnapshot, DocumentVersion, path_to_uri, uri_to_path,
};
pub use language::{LanguageConfig, LanguageId, LanguageRegistry, glob_matches};
pub use lsp_types;
pub use registry::{ServicePriority, ServiceRegistry};
pub use service::{
    Capability, DiagnosticsStream, DocumentDiagnostics, LangFuture, LanguageService,
    SharedLanguageService,
};
pub use symbols::{
    InMemorySymbolIndex, IndexedSymbol, SymbolIndex, SymbolMatch, SymbolQuery, fuzzy_match,
    symbols_from_document_symbols,
};
