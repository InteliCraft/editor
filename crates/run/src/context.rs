//! Runnable places in Rust source: `fn main`, `#[test]` functions and
//! test modules, found with tree-sitter, as the Rust plugin's
//! `CargoExecutableRunLineMarkerContributor` and
//! `CargoTestRunLineMarkerContributor` find them.

use std::ops::Range;
use std::path::Path;

use ij_assets::{IconKey, icons};
use tree_sitter::{Node, Parser};

use crate::config::{CargoCommand, CargoSettings, CargoTarget, RunConfiguration};
use crate::detect::{CargoWorkspace, TargetKind};

/// What a runnable place runs.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RunnableKind {
    /// The crate's `fn main`.
    Main,
    /// One `#[test]` function; the path inside its file, `tests::adds`.
    Test(String),
    /// A module holding tests; its path inside the file, `tests`.
    TestModule(String),
    /// A JavaScript/TypeScript test call (`test("adds", …)`,
    /// `Deno.test(…)`), by name.
    JsTest(String),
    /// A whole JavaScript/TypeScript file: run it, or run its tests.
    JsFile,
}

/// A runnable place in a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Runnable {
    kind: RunnableKind,
    /// The zero-based row of the item's name, where the marker goes.
    row: usize,
    /// The item's byte range.
    range: Range<usize>,
}

impl Runnable {
    pub(crate) fn new(kind: RunnableKind, row: usize, range: Range<usize>) -> Self {
        Self { kind, row, range }
    }

    /// What it runs.
    pub fn kind(&self) -> &RunnableKind {
        &self.kind
    }

    /// The zero-based row of its gutter marker.
    pub fn row(&self) -> usize {
        self.row
    }

    /// Its byte range in the file.
    pub fn range(&self) -> Range<usize> {
        self.range.clone()
    }

    /// The gutter icon: ▶ for `main` and a test, ▶▶ for a test module
    /// (`TestState.Run` and `TestState.Run_run`).
    pub fn icon(&self) -> IconKey {
        match self.kind {
            RunnableKind::TestModule(_) => icons::gutter::RERUN,
            _ => icons::gutter::RUN,
        }
    }

    /// The configuration that runs it from `file`. `workspace` names the
    /// package and target; without it, `cargo run` / `cargo test` with a
    /// filter.
    pub fn configuration(
        &self,
        file: &Path,
        workspace: Option<&CargoWorkspace>,
    ) -> RunConfiguration {
        let located = workspace.and_then(|workspace| workspace.locate(file));
        let module: Vec<String> = located
            .as_ref()
            .map(|(_, _, m)| m.clone())
            .unwrap_or_default();
        let package = located.as_ref().map(|(p, _, _)| p.name().to_owned());
        let target = located.as_ref().map(|(_, t, _)| *t);
        let full_path = |inner: &str| {
            module
                .iter()
                .map(String::as_str)
                .chain(inner.split("::").filter(|part| !part.is_empty()))
                .collect::<Vec<_>>()
                .join("::")
        };
        let with_location = |mut settings: CargoSettings| {
            settings.package = package.clone();
            settings.target = target.and_then(|target| target.cargo_target());
            settings
        };
        match &self.kind {
            RunnableKind::Main => {
                let name = match target {
                    Some(target) if target.kind() == TargetKind::Bin => target.name().to_owned(),
                    Some(target) => target.name().to_owned(),
                    None => "main".to_owned(),
                };
                let mut settings = with_location(CargoSettings::new(CargoCommand::Run));
                if let Some(target) = target.filter(|t| t.kind() == TargetKind::Example) {
                    settings.target = Some(CargoTarget::Example(target.name().to_owned()));
                }
                RunConfiguration::cargo(format!("Run {name}"), settings)
            }
            RunnableKind::Test(inner) => {
                let path = full_path(inner);
                RunConfiguration::cargo(
                    format!("Test {path}"),
                    with_location(CargoSettings::new(CargoCommand::Test)).test_filter(&path, true),
                )
            }
            RunnableKind::TestModule(inner) => {
                let path = full_path(inner);
                let settings = with_location(CargoSettings::new(CargoCommand::Test));
                let name = if path.is_empty() {
                    package.clone().unwrap_or_else(|| "tests".into())
                } else {
                    path.clone()
                };
                let settings = if path.is_empty() {
                    settings
                } else {
                    settings.test_filter(&path, false)
                };
                RunConfiguration::cargo(format!("Test {name}"), settings)
            }
            RunnableKind::JsTest(_) | RunnableKind::JsFile => self.js_configuration(file),
        }
    }

    /// The configuration of a JavaScript runnable; the runtime follows the
    /// project and the file's saved text (`bun:test`, `Deno.test`).
    fn js_configuration(&self, file: &Path) -> RunConfiguration {
        let source = std::fs::read_to_string(file).unwrap_or_default();
        let runtime = crate::js::runtime_for(file, &source);
        let test_file = crate::js::is_test_file(file, &source);
        let test = match &self.kind {
            RunnableKind::JsTest(name) => Some(name.as_str()),
            _ => None,
        };
        crate::js::file_configuration(file, runtime, test, test_file)
    }

    /// The name the gutter popup quotes: `Run 'Test tests::adds'`.
    pub fn configuration_name(&self, file: &Path, workspace: Option<&CargoWorkspace>) -> String {
        self.configuration(file, workspace).name
    }
}

fn rust_parser() -> Option<Parser> {
    let mut parser = Parser::new();
    parser
        .set_language(&tree_sitter_rust::LANGUAGE.into())
        .ok()?;
    Some(parser)
}

/// Every runnable place of `file`'s `source`: Rust items, or the tests of
/// a JavaScript/TypeScript test file.
pub fn runnables_in(file: &Path, source: &str) -> Vec<Runnable> {
    if crate::js::is_js_file(file) {
        crate::js::js_runnables(file, source)
    } else {
        runnables(source)
    }
}

/// [`runnable_at`] for `file`: in JavaScript/TypeScript, the test around
/// `offset`, else the whole file.
pub fn runnable_at_in(file: &Path, source: &str, offset: usize) -> Option<Runnable> {
    if !crate::js::is_js_file(file) {
        return runnable_at(source, offset);
    }
    crate::js::js_runnables(file, source)
        .into_iter()
        .filter(|runnable| runnable.range.contains(&offset))
        .min_by_key(|runnable| runnable.range.len())
        .or(Some(Runnable::new(
            RunnableKind::JsFile,
            0,
            0..source.len(),
        )))
}

/// Every runnable place in `source`, in source order.
pub fn runnables(source: &str) -> Vec<Runnable> {
    let Some(tree) = rust_parser().and_then(|mut parser| parser.parse(source, None)) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    collect(tree.root_node(), source, &mut Vec::new(), true, &mut found);
    found
}

/// The innermost runnable around `offset`: a test function, else a test
/// module, else `main`; outside all of them, the file's `main`.
pub fn runnable_at(source: &str, offset: usize) -> Option<Runnable> {
    let all = runnables(source);
    all.iter()
        .filter(|runnable| runnable.range.contains(&offset))
        .min_by_key(|runnable| runnable.range.len())
        .or_else(|| all.iter().find(|r| r.kind == RunnableKind::Main))
        .cloned()
}

/// The attributes right before the item at `index` among `parent`'s
/// children, as their source text without `#[` `]`.
fn attributes<'a>(parent: Node, index: usize, source: &'a str) -> Vec<&'a str> {
    let mut found = Vec::new();
    let mut ix = index;
    while ix > 0 {
        ix -= 1;
        let Some(sibling) = parent.child(ix as u32) else {
            break;
        };
        match sibling.kind() {
            "attribute_item" => {
                let text = &source[sibling.byte_range()];
                let inner = text
                    .trim()
                    .trim_start_matches("#[")
                    .trim_end_matches(']')
                    .trim();
                found.push(inner);
            }
            "line_comment" | "block_comment" => {}
            _ => break,
        }
    }
    found
}

fn is_test_attribute(attribute: &str) -> bool {
    let path = attribute.split('(').next().unwrap_or(attribute).trim();
    path == "test" || path.ends_with("::test")
}

fn is_cfg_test(attribute: &str) -> bool {
    attribute.replace(' ', "") == "cfg(test)"
}

fn collect(
    node: Node,
    source: &str,
    modules: &mut Vec<String>,
    top: bool,
    found: &mut Vec<Runnable>,
) {
    let mut cursor = node.walk();
    let children: Vec<Node> = node.children(&mut cursor).collect();
    for (ix, child) in children.iter().enumerate() {
        match child.kind() {
            "function_item" => {
                let Some(name) = child.child_by_field_name("name") else {
                    continue;
                };
                let name_text = &source[name.byte_range()];
                let row = name.start_position().row;
                if attributes(node, ix, source)
                    .iter()
                    .any(|a| is_test_attribute(a))
                {
                    let path = modules
                        .iter()
                        .map(String::as_str)
                        .chain([name_text])
                        .collect::<Vec<_>>()
                        .join("::");
                    found.push(Runnable {
                        kind: RunnableKind::Test(path),
                        row,
                        range: child.byte_range(),
                    });
                } else if top && name_text == "main" {
                    found.push(Runnable {
                        kind: RunnableKind::Main,
                        row,
                        range: child.byte_range(),
                    });
                }
            }
            "mod_item" => {
                let (Some(name), Some(body)) = (
                    child.child_by_field_name("name"),
                    child.child_by_field_name("body"),
                ) else {
                    continue;
                };
                modules.push(source[name.byte_range()].to_owned());
                let before = found.len();
                collect(body, source, modules, false, found);
                let has_tests = found[before..]
                    .iter()
                    .any(|r| matches!(r.kind, RunnableKind::Test(_)));
                let cfg_test = attributes(node, ix, source).iter().any(|a| is_cfg_test(a));
                if has_tests || cfg_test {
                    found.insert(
                        before,
                        Runnable {
                            kind: RunnableKind::TestModule(modules.join("::")),
                            row: name.start_position().row,
                            range: child.byte_range(),
                        },
                    );
                }
                modules.pop();
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detect::CargoWorkspace;

    const SOURCE: &str = "\
use std::io;

fn main() {
    println!(\"hi\");
}

fn helper() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds() {
        assert_eq!(1 + 1, 2);
    }

    // A comment between the attribute and the function.
    #[tokio::test]
    async fn waits() {}

    fn not_a_test() {}

    mod nested {
        #[test]
        #[ignore]
        fn deep() {}
    }
}
";

    fn offset_of(needle: &str) -> usize {
        SOURCE.find(needle).unwrap()
    }

    #[test]
    fn finds_main_tests_and_modules() {
        let found: Vec<_> = runnables(SOURCE)
            .into_iter()
            .map(|r| (r.kind().clone(), r.row(), r.icon()))
            .collect();
        assert_eq!(
            found,
            [
                (RunnableKind::Main, 2, icons::gutter::RUN),
                (
                    RunnableKind::TestModule("tests".into()),
                    9,
                    icons::gutter::RERUN
                ),
                (
                    RunnableKind::Test("tests::adds".into()),
                    13,
                    icons::gutter::RUN
                ),
                (
                    RunnableKind::Test("tests::waits".into()),
                    19,
                    icons::gutter::RUN
                ),
                (
                    RunnableKind::TestModule("tests::nested".into()),
                    23,
                    icons::gutter::RERUN
                ),
                (
                    RunnableKind::Test("tests::nested::deep".into()),
                    26,
                    icons::gutter::RUN
                ),
            ]
        );
    }

    #[test]
    fn the_context_at_the_caret() {
        let at = |needle| runnable_at(SOURCE, offset_of(needle)).map(|r| r.kind().clone());
        assert_eq!(at("println"), Some(RunnableKind::Main));
        assert_eq!(at("1 + 1"), Some(RunnableKind::Test("tests::adds".into())));
        assert_eq!(
            at("fn not_a_test"),
            Some(RunnableKind::TestModule("tests".into()))
        );
        assert_eq!(
            at("fn deep"),
            Some(RunnableKind::Test("tests::nested::deep".into()))
        );
        // Outside everything, the file's main.
        assert_eq!(at("fn helper"), Some(RunnableKind::Main));
        assert_eq!(runnable_at("fn helper() {}", 3), None);
    }

    #[test]
    fn runnables_become_configurations() {
        let workspace =
            CargoWorkspace::parse(include_str!("../tests/fixtures/metadata.json").as_bytes())
                .unwrap();
        let main = Path::new("/w/src/main.rs");
        let all = runnables(SOURCE);
        let config = |ix: usize, file: &Path| {
            let config = all[ix].configuration(file, Some(&workspace));
            (config.name.clone(), config.spec(Path::new("/w")).display())
        };
        assert_eq!(
            config(0, main),
            (
                "Run inventory".into(),
                "cargo run --package inventory --bin inventory".into()
            )
        );
        assert_eq!(
            config(2, main),
            (
                "Test tests::adds".into(),
                "cargo test --package inventory --bin inventory -- tests::adds --exact".into()
            )
        );
        assert_eq!(
            config(1, Path::new("/w/src/store/mod.rs")),
            (
                "Test store::tests".into(),
                "cargo test --package inventory --lib -- store::tests".into()
            )
        );
        let bare = all[2].configuration(main, None);
        assert_eq!(
            bare.spec(Path::new("/w")).display(),
            "cargo test -- tests::adds --exact"
        );
    }
}
