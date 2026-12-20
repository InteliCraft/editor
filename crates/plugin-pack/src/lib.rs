//! Builds Intelicraft plugin packages, for `cargo xtask plugin-pack`,
//! `cargo xtask install-plugins` and the tests that load sample plugins.
//!
//! A package is the directory the host loads and the zip the marketplace
//! serves: `plugin.toml`, the component it names (when the plugin has
//! code), `README.md`, `icon.svg`, the files the manifest declares, and
//! one `grammars/<name>.wasm` per `[grammars.<name>]`, built from the
//! grammar's repository at its commit with a pinned wasi-sdk.
//!
//! The publish action (`InteliCraft/actions`, `publish/pack.py`) does the
//! same in Python: the toolchain pins, the licence rules and the package
//! layout here and there must stay equal. Both are tested against the same
//! `licence-cases.json`.

pub mod grammar;
pub mod licence;
pub mod package;
pub mod testing;
pub mod toolchain;

pub use grammar::{BuiltGrammar, GrammarSource};
pub use package::{Package, build_component};
