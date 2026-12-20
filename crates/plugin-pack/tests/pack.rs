//! Packing: the licence rules (the cases shared with the publish action),
//! packages with and without grammars, and the zip layout.

use std::{collections::BTreeMap, io::Read as _, path::Path};

use plugin_pack::{
    GrammarSource, Package, build_component, grammar, licence,
    package::Manifest,
    testing::{cache_dir, sample_package, sample_plugin},
};
use serde::Deserialize;

fn fixtures() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

#[derive(Deserialize)]
struct Case {
    name: String,
    files: BTreeMap<String, String>,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    licence: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

/// `licence-cases.json` is the file the publish action tests its Python
/// with (`InteliCraft/actions`, `publish/tests/licence-cases.json`): both
/// implementations must give every case the same answer.
#[test]
fn the_shared_licence_cases_pass() {
    let cases: Vec<Case> = serde_json::from_str(
        &std::fs::read_to_string(fixtures().join("licence-cases.json")).unwrap(),
    )
    .unwrap();
    assert!(cases.len() > 20);
    for case in cases {
        let dir = tempfile::tempdir().unwrap();
        for (name, text) in &case.files {
            let path = dir.path().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let found = licence::check(dir.path(), case.path.as_deref());
        match (&case.licence, &case.error) {
            (Some(expected), None) => {
                let found = found.unwrap_or_else(|error| panic!("{}: {error:#}", case.name));
                assert_eq!(&found.expression, expected, "{}", case.name);
            }
            (None, Some(expected)) => {
                let error = format!("{:#}", found.expect_err(&case.name));
                assert!(error.contains(expected), "{}: {error}", case.name);
            }
            _ => panic!("{}: a case has either `licence` or `error`", case.name),
        }
    }
}

#[test]
fn a_grammar_with_a_forbidden_licence_is_not_built() {
    let source = GrammarSource {
        name: "gpl".into(),
        repository: "https://example.invalid/tree-sitter-gpl".into(),
        rev: "0123456789abcdef0123456789abcdef01234567".into(),
        path: None,
    };
    let out = tempfile::tempdir().unwrap();
    // The cache is empty: the check fails before any toolchain is fetched.
    let cache = tempfile::tempdir().unwrap();
    let error = grammar::build_from_checkout(
        &fixtures().join("gpl-grammar"),
        &source,
        cache.path(),
        &out.path().join("gpl"),
    )
    .unwrap_err();
    let message = format!("{error:#}");
    assert!(message.contains("GPL is not allowed"), "{message}");
    assert!(message.contains("MIT, Apache-2.0"), "{message}");
    assert!(!out.path().join("gpl").exists());
    assert!(std::fs::read_dir(cache.path()).unwrap().next().is_none());
}

#[test]
fn grammar_declarations_are_validated() {
    let build = |name: &str, repository: &str, rev: &str, path: Option<&str>| {
        let cache = tempfile::tempdir().unwrap();
        let source = GrammarSource {
            name: name.into(),
            repository: repository.into(),
            rev: rev.into(),
            path: path.map(str::to_owned),
        };
        format!("{:#}", grammar::build(cache.path(), &source).unwrap_err())
    };
    let rev = "0123456789abcdef0123456789abcdef01234567";
    assert!(build("x", "git@github.com:a/b", rev, None).contains("https://"));
    assert!(build("x", "https://example.invalid/a", "main", None).contains("full commit"));
    assert!(build("x", "https://example.invalid/a", rev, Some("../up")).contains("relative path"));
    assert!(build("a b", "https://example.invalid/a", rev, None).contains("grammar name"));
}

fn zip_entries(path: &Path) -> Vec<(String, Vec<u8>)> {
    let mut archive = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    (0..archive.len())
        .map(|index| {
            let mut entry = archive.by_index(index).unwrap();
            let name = entry.name().unwrap().into_owned();
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            (name, bytes)
        })
        .collect()
}

#[test]
fn a_manifest_only_plugin_packs_without_cargo() {
    let plugin = sample_plugin("theme-dusk");
    assert!(!plugin.join("Cargo.toml").exists());
    assert_eq!(build_component(&plugin).unwrap(), None);
    // No grammars: nothing is fetched, so an empty cache does.
    let cache = tempfile::tempdir().unwrap();
    let package = Package::collect(&plugin, None, &[], cache.path()).unwrap();
    let out = tempfile::tempdir().unwrap();
    let zip = package.write_zip(out.path()).unwrap();
    assert_eq!(zip.file_name().unwrap(), "theme-dusk-0.1.0.zip");
    let names: Vec<String> = zip_entries(&zip)
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert_eq!(
        names,
        ["plugin.toml", "themes/Dusk.icls", "themes/dusk.theme.json"]
    );

    // The same files give the same bytes.
    let again = tempfile::tempdir().unwrap();
    let second = package.write_zip(again.path()).unwrap();
    assert_eq!(std::fs::read(zip).unwrap(), std::fs::read(second).unwrap());
}

#[test]
fn packing_fails_for_missing_files() {
    let dir = tempfile::tempdir().unwrap();
    let manifest = |extra: &str| {
        std::fs::write(
            dir.path().join("plugin.toml"),
            format!("id = \"p\"\nname = \"P\"\nversion = \"1.0.0\"\napi = \"0.3\"\n{extra}"),
        )
        .unwrap();
    };
    let collect = |include: &[String]| {
        Package::collect(dir.path(), None, include, dir.path())
            .map(|_| ())
            .map_err(|error| format!("{error:#}"))
    };
    manifest("[[themes]]\npath = \"themes/missing.theme.json\"\n");
    assert!(
        collect(&[])
            .unwrap_err()
            .contains("themes/missing.theme.json")
    );
    manifest("[[themes]]\npath = \"../outside.json\"\n");
    assert!(collect(&[]).unwrap_err().contains("relative path"));
    manifest("component = \"plugin.wasm\"\n");
    assert!(collect(&[]).unwrap_err().contains("no Cargo package"));
    manifest("");
    assert!(collect(&["nope".into()]).unwrap_err().contains("nope"));
    assert!(collect(&[]).is_ok());
    assert!(Manifest::parse("id = \"Bad Id\"\nversion = \"1.0.0\"").is_err());
}

/// Needs the network on first use (the grammar's commit and wasi-sdk).
#[test]
fn lang_xml_packs_with_its_grammar_built_from_source() {
    let Some(package) = sample_package("lang-xml", None, &[]) else {
        return;
    };
    assert_eq!(package.grammars.len(), 1);
    assert_eq!(package.grammars[0].licence, "MIT");
    let out = tempfile::tempdir().unwrap();
    let zip = package.write_zip(out.path()).unwrap();
    let entries: BTreeMap<String, Vec<u8>> = zip_entries(&zip).into_iter().collect();
    assert!(entries["grammars/xml.wasm"].starts_with(b"\0asm"));
    assert!(entries.contains_key("languages/xml/highlights.scm"));
    assert!(entries.contains_key("languages/xml/outline.scm"));
    assert!(String::from_utf8_lossy(&entries["grammars/xml.LICENSE"]).contains("Permission"));
    let info: toml::Table =
        toml::from_str(std::str::from_utf8(&entries["grammars/xml.toml"]).unwrap()).unwrap();
    assert_eq!(
        info["repository"].as_str(),
        Some("https://github.com/tree-sitter-grammars/tree-sitter-xml")
    );
    assert_eq!(
        info["rev"].as_str(),
        Some("4b64dd3a03ec002258d6268d712fd93716d6ab57")
    );
    assert_eq!(info["path"].as_str(), Some("xml"));
    assert_eq!(info["license"].as_str(), Some("MIT"));
    assert_eq!(info["toolchain"].as_str(), Some("wasi-sdk-35.0"));
    // The built grammar is cached below the workspace's `.cache/`.
    assert!(package.grammars[0].wasm().starts_with(cache_dir()));
}
