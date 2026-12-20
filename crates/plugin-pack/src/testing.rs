//! Helpers for the tests that need a real grammar or sample package.
//!
//! The sample plugins declare their grammars by repository and commit, so
//! a test that needs one builds it the way packing does: on first use the
//! pinned wasi-sdk and the grammar's commit are downloaded into the
//! workspace's `.cache/`; later runs need neither network nor compiler.
//!
//! When that first build fails outside CI (no network), the helpers print
//! `SKIPPED` and return `None`, and the test passes without running, like
//! the tests that need the `wasm32-wasip2` target. In CI (`CI` set) they
//! panic.

use std::{
    path::{Path, PathBuf},
    sync::OnceLock,
};

use crate::{
    grammar::{self, BuiltGrammar},
    package::{Manifest, Package},
};

/// The workspace root.
pub fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the workspace root exists")
}

/// The workspace's `.cache/`, where `cargo xtask` keeps toolchains.
pub fn cache_dir() -> PathBuf {
    workspace_root().join(".cache")
}

/// The sample plugin `plugins/<name>`.
pub fn sample_plugin(name: &str) -> PathBuf {
    workspace_root().join("plugins").join(name)
}

fn or_skip<T>(what: &str, result: anyhow::Result<T>) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(error) if std::env::var_os("CI").is_none() => {
            eprintln!("SKIPPED: {what} could not be built: {error:#}");
            None
        }
        Err(error) => panic!("{what} could not be built: {error:#}"),
    }
}

/// The `xml` grammar the `lang-xml` sample declares, built once.
pub fn xml_grammar() -> Option<&'static BuiltGrammar> {
    static BUILT: OnceLock<Option<BuiltGrammar>> = OnceLock::new();
    BUILT
        .get_or_init(|| {
            let result = Manifest::read(&sample_plugin("lang-xml")).and_then(|manifest| {
                let source = manifest
                    .grammars
                    .iter()
                    .find(|grammar| grammar.name == "xml")
                    .expect("lang-xml declares the xml grammar");
                grammar::build(&cache_dir(), source)
            });
            or_skip("the lang-xml grammar", result)
        })
        .as_ref()
}

/// The bytes of [`xml_grammar`]'s module.
pub fn xml_grammar_wasm() -> Option<Vec<u8>> {
    Some(std::fs::read(xml_grammar()?.wasm()).expect("the built grammar is readable"))
}

/// The directory of `lang-xml`'s query files (`highlights.scm` …).
pub fn xml_queries() -> PathBuf {
    sample_plugin("lang-xml").join("languages/xml")
}

/// The package of the sample plugin `name`, as `cargo xtask plugin-pack`
/// gathers it. `component` is its built component, for a plugin with code;
/// `include` names more of its files or directories.
pub fn sample_package(name: &str, component: Option<&Path>, include: &[String]) -> Option<Package> {
    or_skip(
        &format!("the {name} package"),
        Package::collect(&sample_plugin(name), component, include, &cache_dir()),
    )
}
