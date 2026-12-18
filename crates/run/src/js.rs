//! JavaScript and TypeScript: configurations detected from `package.json`
//! scripts and `deno.json` tasks (IntelliJ's npm and Deno run
//! configurations), test places in test files, and the configuration that
//! runs a file.

use std::path::{Path, PathBuf};

use crate::config::{JsSettings, NpmSettings, RunConfiguration};
use crate::context::{Runnable, RunnableKind};

/// The extensions of JavaScript and TypeScript sources.
pub const JS_EXTENSIONS: [&str; 10] = [
    "js", "mjs", "cjs", "jsx", "ts", "mts", "cts", "tsx", "es6", "es",
];

/// Whether `path` is a JavaScript or TypeScript source.
pub fn is_js_file(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| JS_EXTENSIONS.contains(&ext))
}

/// The JavaScript runtime that runs a project's files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JsRuntime {
    Node,
    Deno,
    Bun,
}

/// The configurations of `root`'s `package.json` scripts and `deno.json`
/// tasks: npm scripts, Bun scripts when the project has Bun's lockfile,
/// and Deno tasks. Blocking.
pub fn detect_configurations(root: &Path) -> Vec<RunConfiguration> {
    let mut found = Vec::new();
    if let Some(scripts) = read_json(&root.join("package.json"))
        .as_ref()
        .and_then(|package| package.get("scripts"))
        .and_then(|scripts| scripts.as_object())
    {
        let bun = is_bun_project(root);
        for name in scripts.keys() {
            found.push(if bun {
                RunConfiguration::new(
                    name.clone(),
                    crate::ConfigurationKind::Bun(JsSettings::command("run", name.clone())),
                )
            } else {
                RunConfiguration::new(
                    name.clone(),
                    crate::ConfigurationKind::Npm(NpmSettings::new(name.clone())),
                )
            });
        }
    }
    for file in ["deno.json", "deno.jsonc"] {
        let Some(tasks) = read_json(&root.join(file))
            .as_ref()
            .and_then(|deno| deno.get("tasks"))
            .and_then(|tasks| tasks.as_object())
            .map(|tasks| tasks.keys().cloned().collect::<Vec<_>>())
        else {
            continue;
        };
        for name in tasks {
            let config_name = if found.iter().any(|c: &RunConfiguration| c.name == name) {
                format!("deno task {name}")
            } else {
                name.clone()
            };
            found.push(RunConfiguration::new(
                config_name,
                crate::ConfigurationKind::Deno(JsSettings::command("task", name)),
            ));
        }
        break;
    }
    found
}

fn is_bun_project(root: &Path) -> bool {
    ["bun.lock", "bun.lockb"]
        .iter()
        .any(|name| root.join(name).is_file())
}

fn is_deno_project(root: &Path) -> bool {
    ["deno.json", "deno.jsonc"]
        .iter()
        .any(|name| root.join(name).is_file())
}

/// Reads a JSON or JSONC file (comments and trailing commas allowed).
fn read_json(path: &Path) -> Option<serde_json::Value> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&strip_jsonc(&text))
        .inspect_err(|error| log::info!("cannot parse {}: {error}", path.display()))
        .ok()
}

/// JSONC as JSON: drops `//` and `/* */` comments outside strings, and
/// commas before `}` or `]`.
fn strip_jsonc(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            match c {
                '\\' => out.extend(chars.next()),
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match c {
            '"' => {
                in_string = true;
                out.push(c);
            }
            '/' if chars.peek() == Some(&'/') => {
                for c in chars.by_ref() {
                    if c == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut last = ' ';
                for c in chars.by_ref() {
                    if last == '*' && c == '/' {
                        break;
                    }
                    last = c;
                }
            }
            ',' => {
                let rest: String = chars.clone().collect();
                let next = strip_jsonc_lookahead(&rest);
                if next != Some('}') && next != Some(']') {
                    out.push(c);
                }
            }
            _ => out.push(c),
        }
    }
    out
}

/// The next significant character, skipping whitespace and comments.
fn strip_jsonc_lookahead(rest: &str) -> Option<char> {
    let mut rest = rest.trim_start();
    loop {
        if let Some(after) = rest.strip_prefix("//") {
            rest = after.split_once('\n').map_or("", |(_, r)| r).trim_start();
        } else if let Some(after) = rest.strip_prefix("/*") {
            rest = after.split_once("*/").map_or("", |(_, r)| r).trim_start();
        } else {
            return rest.chars().next();
        }
    }
}

/// The nearest ancestor of `file` with a `package.json`, `deno.json` or
/// `deno.jsonc`, else the file's directory.
pub fn project_root(file: &Path) -> PathBuf {
    file.ancestors()
        .skip(1)
        .find(|dir| {
            ["package.json", "deno.json", "deno.jsonc"]
                .iter()
                .any(|name| dir.join(name).is_file())
        })
        .or_else(|| file.parent())
        .map(Path::to_path_buf)
        .unwrap_or_default()
}

/// The runtime for `file`: Deno in a Deno project, Bun when the file uses
/// `bun:test` or the project has Bun's lockfile, else Node.js.
pub fn runtime_for(file: &Path, source: &str) -> JsRuntime {
    let root = project_root(file);
    if is_deno_project(&root) || source.contains("Deno.test(") {
        JsRuntime::Deno
    } else if uses_bun_test(source) || is_bun_project(&root) {
        JsRuntime::Bun
    } else {
        JsRuntime::Node
    }
}

fn uses_bun_test(source: &str) -> bool {
    source.contains("\"bun:test\"") || source.contains("'bun:test'")
}

/// Whether `file` (with `source`) is a test file: `*.test.*`, `*.spec.*`,
/// Deno's `*_test.*`, or one that calls `Deno.test` or imports `bun:test`.
pub fn is_test_file(file: &Path, source: &str) -> bool {
    let stem = file.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    stem.ends_with(".test")
        || stem.ends_with(".spec")
        || stem.ends_with("_test")
        || source.contains("Deno.test(")
        || uses_bun_test(source)
}

/// The test places of a JavaScript/TypeScript test file: `Deno.test(…)`,
/// `test(…)`, `it(…)` and `describe(…)` calls with a literal name, found
/// line by line (cheap, and enough for the gutter). Other files have none.
pub fn js_runnables(file: &Path, source: &str) -> Vec<Runnable> {
    if !is_test_file(file, source) {
        return Vec::new();
    }
    let mut starts: Vec<(usize, usize, String)> = Vec::new();
    let mut offset = 0;
    for (row, line) in source.split_inclusive('\n').enumerate() {
        if let Some(name) = test_name(line) {
            starts.push((row, offset, name));
        }
        offset += line.len();
    }
    let ends: Vec<usize> = starts
        .iter()
        .skip(1)
        .map(|(_, start, _)| *start)
        .chain([source.len()])
        .collect();
    starts
        .into_iter()
        .zip(ends)
        .map(|((row, start, name), end)| Runnable::new(RunnableKind::JsTest(name), row, start..end))
        .collect()
}

/// The test name of a line that starts a test call.
fn test_name(line: &str) -> Option<String> {
    let trimmed = line.trim_start();
    let rest = ["Deno.test", "test", "it", "describe"]
        .iter()
        .find_map(|callee| {
            let rest = trimmed.strip_prefix(callee)?;
            // `test.only(` and `test.skip(` count; `tests(` does not.
            let rest = rest
                .strip_prefix(".only")
                .or_else(|| rest.strip_prefix(".skip"))
                .unwrap_or(rest);
            rest.trim_start().strip_prefix('(')
        })?
        .trim_start();
    // `Deno.test({ name: "x", fn })`.
    let rest = match rest.strip_prefix('{') {
        Some(object) => object.split_once("name:")?.1.trim_start(),
        None => rest,
    };
    let quote = rest
        .chars()
        .next()
        .filter(|c| matches!(c, '"' | '\'' | '`'))?;
    let body = &rest[1..];
    let end = body.find(quote)?;
    Some(body[..end].to_owned())
}

/// The configuration that runs `file`, or the test `test` in it, with
/// `runtime`. The script is relative to the project root, which is the
/// working directory.
pub fn file_configuration(
    file: &Path,
    runtime: JsRuntime,
    test: Option<&str>,
    test_file: bool,
) -> RunConfiguration {
    let root = project_root(file);
    let script = file
        .strip_prefix(&root)
        .unwrap_or(file)
        .to_string_lossy()
        .into_owned();
    let file_name = file
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| script.clone());
    let (name, kind) = match (runtime, test) {
        (JsRuntime::Node, None) if test_file => (
            file_name.clone(),
            crate::ConfigurationKind::NodeJs(JsSettings::script(&script).runtime_args(["--test"])),
        ),
        (JsRuntime::Node, None) => (
            file_name.clone(),
            crate::ConfigurationKind::NodeJs(JsSettings::script(&script)),
        ),
        (JsRuntime::Node, Some(test)) => (
            test.to_owned(),
            crate::ConfigurationKind::NodeJs(
                JsSettings::script(&script)
                    .runtime_args(["--test".to_owned(), format!("--test-name-pattern={test}")]),
            ),
        ),
        (JsRuntime::Deno, None) => (
            file_name.clone(),
            crate::ConfigurationKind::Deno(
                JsSettings::command(if test_file { "test" } else { "run" }, &script)
                    .runtime_args(["-A"]),
            ),
        ),
        (JsRuntime::Deno, Some(test)) => (
            test.to_owned(),
            crate::ConfigurationKind::Deno(JsSettings::command("test", &script).runtime_args([
                "-A".to_owned(),
                "--filter".to_owned(),
                test.to_owned(),
            ])),
        ),
        (JsRuntime::Bun, None) => (
            file_name.clone(),
            crate::ConfigurationKind::Bun(JsSettings::command(
                if test_file { "test" } else { "run" },
                // `bun test` takes a path filter; `./` makes it a path.
                if test_file && !script.starts_with('.') && !script.starts_with('/') {
                    format!("./{script}")
                } else {
                    script.clone()
                },
            )),
        ),
        (JsRuntime::Bun, Some(test)) => (
            test.to_owned(),
            crate::ConfigurationKind::Bun(
                JsSettings::command(
                    "test",
                    if script.starts_with('.') || script.starts_with('/') {
                        script.clone()
                    } else {
                        format!("./{script}")
                    },
                )
                .args(["-t".to_owned(), test.to_owned()]),
            ),
        ),
    };
    let config = RunConfiguration::new(name, kind);
    if root.as_os_str().is_empty() {
        config
    } else {
        config.working_dir(root)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ConfigurationKind;

    #[test]
    fn package_scripts_and_deno_tasks_are_detected() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(
            root.join("package.json"),
            r#"{ "name": "p", "scripts": { "build": "tsc", "start": "node main.js" } }"#,
        )
        .unwrap();
        let found = detect_configurations(root);
        let names: Vec<_> = found.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["build", "start"]);
        assert_eq!(
            found[0].spec(root).display(),
            "npm run build",
            "an npm script runs with npm"
        );

        // Bun's lockfile makes them Bun scripts.
        std::fs::write(root.join("bun.lock"), "{}").unwrap();
        let found = detect_configurations(root);
        assert!(
            matches!(&found[0].kind, ConfigurationKind::Bun(s) if s.command_line() == ["run", "build"])
        );

        // deno.jsonc tasks, with comments and trailing commas.
        std::fs::write(
            root.join("deno.jsonc"),
            "{\n  // tasks\n  \"tasks\": { \"dev\": \"deno run -A main.ts\", /* x */ \"build\": \"x\", },\n}\n",
        )
        .unwrap();
        let found = detect_configurations(root);
        let deno: Vec<_> = found
            .iter()
            .filter(|c| matches!(c.kind, ConfigurationKind::Deno(_)))
            .map(|c| (c.name.as_str(), c.spec(root).display()))
            .collect();
        assert_eq!(
            deno,
            [
                ("dev", "deno task dev".to_owned()),
                ("deno task build", "deno task build".to_owned())
            ]
        );
    }

    #[test]
    fn jsonc_strips_comments_but_not_strings() {
        let text = r#"{ "a": "x // not a comment", /* c */ "b": [1, 2,], }"#;
        let value: serde_json::Value = serde_json::from_str(&strip_jsonc(text)).unwrap();
        assert_eq!(value["a"], "x // not a comment");
        assert_eq!(value["b"], serde_json::json!([1, 2]));
    }

    #[test]
    fn test_places_in_test_files() {
        let source = "import { test, expect } from \"bun:test\";\n\
                      \n\
                      test(\"adds\", () => {\n  expect(1 + 1).toBe(2);\n});\n\
                      describe('group', () => {\n  it.only(`nested`, () => {});\n});\n";
        let found = js_runnables(Path::new("/p/math.ts"), source);
        let names: Vec<_> = found
            .iter()
            .map(|r| match r.kind() {
                RunnableKind::JsTest(name) => (r.row(), name.as_str()),
                _ => unreachable!(),
            })
            .collect();
        assert_eq!(names, [(2, "adds"), (5, "group"), (6, "nested")]);
        // Not a test file: no markers.
        assert!(js_runnables(Path::new("/p/main.ts"), "test(\"x\", () => {})").is_empty());
        // Deno.test with an options object.
        let deno = "Deno.test({ name: \"opts\", fn() {} });\nDeno.test(\"plain\", () => {});\n";
        let found = js_runnables(Path::new("/p/a_test.ts"), deno);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].kind(), &RunnableKind::JsTest("opts".into()));
    }

    #[test]
    fn file_configurations_per_runtime() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("package.json"), "{}").unwrap();
        let file = root.join("src/main.ts");
        let node = file_configuration(&file, JsRuntime::Node, None, false);
        assert_eq!(node.name, "main.ts");
        assert_eq!(node.spec(root).display(), "node src/main.ts");
        let test = file_configuration(&file, JsRuntime::Deno, Some("adds"), true);
        assert_eq!(
            test.spec(root).display(),
            "deno test -A --filter adds src/main.ts"
        );
        let bun = file_configuration(&file, JsRuntime::Bun, Some("adds"), true);
        assert_eq!(bun.spec(root).display(), "bun test ./src/main.ts -t adds");
        assert_eq!(runtime_for(&file, "import 'bun:test'"), JsRuntime::Bun);
        assert_eq!(runtime_for(&file, ""), JsRuntime::Node);
    }
}
