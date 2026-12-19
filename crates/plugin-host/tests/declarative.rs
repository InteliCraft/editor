//! Plugins without code (API 0.3): their manifest declarations are applied
//! when they are enabled and taken back when they stop, without Wasmtime.

use std::{path::Path, rc::Rc};

use gpui_kit::{AppContext as _, Entity, TestAppContext};
use plugin_host::{
    LanguageGrammar, PluginError, PluginHostConfig, PluginManager, PluginStatus,
    RecordingLanguageHost,
};

/// The sample `lang-xml` grammar, a real tree-sitter module.
fn xml_grammar() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../plugins/lang-xml/grammar/tree-sitter-xml.wasm")
}

const MANIFEST: &str = r#"
id = "dusk"
name = "Dusk"
version = "1.0.0"
license = "MIT OR Apache-2.0"
api = "0.3"

[grammars.xml]
repository = "https://github.com/tree-sitter-grammars/tree-sitter-xml"
rev = "0123456789abcdef0123456789abcdef01234567"

[[languages]]
id = "dusk-xml"
name = "Dusk XML"
grammar = "xml"
files = ["*.dusk"]
first-line = "^<\\?dusk"
queries = "languages/dusk-xml"
block-comment = ["<!--", "-->"]
brackets = [["<", ">"]]
indent = "  "

[[languages]]
id = "dusk-json"
name = "Dusk JSON"
grammar = "json"
files = ["*.djson"]
line-comment = "//"

[[themes]]
path = "themes/dusk.theme.json"

[[color-schemes]]
path = "themes/Dusk.icls"
"#;

/// Lays out a code-free package in `<plugins>/dusk`.
fn write_package(plugins: &Path, with_grammar: bool) -> std::path::PathBuf {
    let package = plugins.join("dusk");
    std::fs::create_dir_all(package.join("languages/dusk-xml")).unwrap();
    std::fs::create_dir_all(package.join("themes")).unwrap();
    std::fs::create_dir_all(package.join("grammars")).unwrap();
    std::fs::write(package.join("plugin.toml"), MANIFEST).unwrap();
    std::fs::write(
        package.join("languages/dusk-xml/highlights.scm"),
        "(Name) @tag\n",
    )
    .unwrap();
    std::fs::write(
        package.join("languages/dusk-xml/outline.scm"),
        "(element (STag (Name) @name)) @item\n",
    )
    .unwrap();
    std::fs::write(
        package.join("themes/dusk.theme.json"),
        r#"{"name": "Dusk", "dark": true, "parentTheme": "Islands Dark"}"#,
    )
    .unwrap();
    std::fs::write(
        package.join("themes/Dusk.icls"),
        r#"<scheme name="Dusk" parent_scheme="Darcula" version="142"/>"#,
    )
    .unwrap();
    if with_grammar {
        std::fs::copy(xml_grammar(), package.join("grammars/xml.wasm")).unwrap();
    }
    package
}

fn manager(
    plugins: &Path,
    language: Rc<RecordingLanguageHost>,
    cx: &mut TestAppContext,
) -> Entity<PluginManager> {
    cx.update(actions::init);
    cx.new(|cx| {
        let mut manager = PluginManager::new(PluginHostConfig::new().with_plugins_dir(plugins), cx);
        manager.set_language_host(language);
        manager.discover(cx);
        manager
    })
}

#[gpui_kit::test]
fn a_plugin_without_code_applies_and_removes_its_declarations(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let plugins = tmp.path().canonicalize().unwrap();
    let package = write_package(&plugins, true);
    let language = Rc::new(RecordingLanguageHost::new());
    let manager = manager(&plugins, language.clone(), cx);

    // Enabling needs no thread: the plugin is Active at once.
    manager
        .update(cx, |manager, cx| manager.enable("dusk", cx))
        .unwrap();
    manager.read_with(cx, |manager, _| {
        assert_eq!(
            manager.plugin("dusk").unwrap().status(),
            &PluginStatus::Active
        );
        assert_eq!(manager.declared_languages().count(), 2);
        assert_eq!(manager.declared_themes().count(), 1);
    });

    let languages = language.languages();
    let xml = languages.iter().find(|l| l.id() == "dusk-xml").unwrap();
    assert_eq!(xml.plugin_id(), "dusk");
    assert_eq!(xml.name(), "Dusk XML");
    assert_eq!(
        xml.grammar(),
        Some(&LanguageGrammar::Wasm(package.join("grammars/xml.wasm")))
    );
    assert_eq!(xml.files(), ["*.dusk"]);
    assert_eq!(xml.first_line().map(|p| p.as_ref()), Some("^<\\?dusk"));
    assert_eq!(
        xml.block_comment().map(|(o, c)| (o.as_ref(), c.as_ref())),
        Some(("<!--", "-->"))
    );
    assert_eq!(xml.indent().map(|i| i.as_ref()), Some("  "));
    let queries = xml.queries();
    assert_eq!(
        queries.highlights(),
        Some(package.join("languages/dusk-xml/highlights.scm").as_path())
    );
    assert_eq!(
        queries.outline(),
        Some(package.join("languages/dusk-xml/outline.scm").as_path())
    );
    assert_eq!(queries.folds(), None);
    let json = languages.iter().find(|l| l.id() == "dusk-json").unwrap();
    assert_eq!(
        json.grammar(),
        Some(&LanguageGrammar::Bundled("json".into()))
    );
    assert_eq!(json.line_comment().map(|t| t.as_ref()), Some("//"));

    assert_eq!(
        language.themes()[0].path(),
        package.join("themes/dusk.theme.json")
    );
    assert_eq!(
        language.scheme_files()[0].path(),
        package.join("themes/Dusk.icls")
    );

    // Disabling takes everything back.
    manager
        .update(cx, |manager, cx| manager.disable("dusk", cx))
        .unwrap();
    assert!(language.languages().is_empty());
    assert!(language.themes().is_empty());
    assert!(language.scheme_files().is_empty());
    manager.read_with(cx, |manager, _| {
        assert_eq!(
            manager.plugin("dusk").unwrap().status(),
            &PluginStatus::Disabled
        );
        assert_eq!(manager.declared_languages().count(), 0);
    });

    // Enabled again, then unloaded (as uninstall and update do).
    manager
        .update(cx, |manager, cx| manager.enable("dusk", cx))
        .unwrap();
    assert_eq!(language.languages().len(), 2);
    manager
        .update(cx, |manager, cx| manager.unload("dusk", cx))
        .unwrap();
    assert!(language.languages().is_empty());
    assert!(language.themes().is_empty());
}

#[gpui_kit::test]
fn a_missing_grammar_module_fails_the_plugin_clearly(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let plugins = tmp.path().canonicalize().unwrap();
    write_package(&plugins, false);
    let language = Rc::new(RecordingLanguageHost::new());
    let manager = manager(&plugins, language.clone(), cx);

    let error = manager
        .update(cx, |manager, cx| manager.enable("dusk", cx))
        .unwrap_err();
    let PluginError::Runtime(message) = &error else {
        panic!("{error:?}");
    };
    assert!(message.contains("grammar `xml`"), "{message}");
    assert!(message.contains("grammars/xml.wasm"), "{message}");
    manager.read_with(cx, |manager, _| {
        let status = manager.plugin("dusk").unwrap().status().clone();
        assert!(
            matches!(&status, PluginStatus::Failed(reason) if reason.contains("grammars/xml.wasm")),
            "{status:?}"
        );
    });
    // Nothing stays applied.
    assert!(language.languages().is_empty());
    assert!(language.themes().is_empty());
}

#[gpui_kit::test]
fn a_declared_file_outside_the_package_is_refused(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let plugins = tmp.path().canonicalize().unwrap();
    let package = write_package(&plugins, true);
    // The theme is a link out of the package.
    let outside = plugins.join("elsewhere.theme.json");
    std::fs::write(&outside, "{}").unwrap();
    std::fs::remove_file(package.join("themes/dusk.theme.json")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, package.join("themes/dusk.theme.json")).unwrap();
    #[cfg(not(unix))]
    return;

    let language = Rc::new(RecordingLanguageHost::new());
    let manager = manager(&plugins, language.clone(), cx);
    let error = manager
        .update(cx, |manager, cx| manager.enable("dusk", cx))
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("not a file inside the plugin package"),
        "{error}"
    );
    assert!(language.scheme_files().is_empty());
}
