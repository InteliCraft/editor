//! JavaScript runtimes and the TypeScript/JavaScript language server choice.
//!
//! - A Deno project (`deno.json` or `deno.jsonc` at its root) is served by
//!   `deno lsp`, and the TypeScript server is not started for it.
//! - Any other project is served by TypeScript 7's `tsc --lsp --stdio`:
//!   the project's own `node_modules/typescript` when it is TypeScript 7 or
//!   later (IntelliJ prefers the project's TypeScript too), else the pinned
//!   [`TYPESCRIPT`] tool. Older project TypeScripts have no LSP mode.

use std::{
    path::{Path, PathBuf},
    process::Command,
};

use crate::{pinned::Tool, resolve::ToolDirs};

/// The pinned TypeScript tool's name.
pub const TYPESCRIPT: &str = "typescript";

/// A JavaScript runtime.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Runtime {
    Node,
    Deno,
    Bun,
}

impl Runtime {
    pub const ALL: [Self; 3] = [Self::Node, Self::Deno, Self::Bun];

    /// The executable name.
    pub fn executable(self) -> &'static str {
        match self {
            Self::Node => "node",
            Self::Deno => "deno",
            Self::Bun => "bun",
        }
    }

    /// The name IntelliJ shows.
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Node => "Node.js",
            Self::Deno => "Deno",
            Self::Bun => "Bun",
        }
    }

    /// The runtime on `dirs`' `PATH`.
    pub fn find(self, dirs: &ToolDirs) -> Option<PathBuf> {
        dirs.find_on_path(self.executable())
    }
}

/// An interpreter found on the machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Interpreter {
    runtime: Runtime,
    path: PathBuf,
    version: Option<String>,
}

impl Interpreter {
    pub fn runtime(&self) -> Runtime {
        self.runtime
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// `26.4.0`, when `--version` answered.
    pub fn version(&self) -> Option<&str> {
        self.version.as_deref()
    }
}

/// The Node.js, Deno and Bun interpreters on `PATH`, with their versions.
/// Blocking: it runs each with `--version`.
pub fn interpreters(dirs: &ToolDirs) -> Vec<Interpreter> {
    Runtime::ALL
        .into_iter()
        .filter_map(|runtime| {
            let path = runtime.find(dirs)?;
            let version = Command::new(&path)
                .arg("--version")
                .output()
                .ok()
                .filter(|out| out.status.success())
                .and_then(|out| parse_version(&String::from_utf8_lossy(&out.stdout)));
            Some(Interpreter {
                runtime,
                path,
                version,
            })
        })
        .collect()
}

/// The version in `--version` output: `v26.4.0`, `deno 2.9.9 (…)`, `1.4.5`.
fn parse_version(output: &str) -> Option<String> {
    output
        .split_whitespace()
        .map(|word| word.trim_start_matches('v'))
        .find(|word| word.starts_with(|c: char| c.is_ascii_digit()))
        .map(str::to_owned)
}

/// Whether `root` is a Deno project.
pub fn is_deno_project(root: &Path) -> bool {
    ["deno.json", "deno.jsonc"]
        .iter()
        .any(|name| root.join(name).is_file())
}

/// Whether `root` uses Bun as its package manager (it has Bun's lockfile).
pub fn is_bun_project(root: &Path) -> bool {
    ["bun.lock", "bun.lockb"]
        .iter()
        .any(|name| root.join(name).is_file())
}

/// Where a TypeScript server comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TsOrigin {
    /// The project's `node_modules/typescript`.
    Project,
    /// The pinned tool.
    Pinned,
}

/// A TypeScript language server command line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TsServer {
    origin: TsOrigin,
    /// The `node_modules/typescript` package directory.
    package: PathBuf,
    command: PathBuf,
    args: Vec<String>,
}

impl TsServer {
    pub fn origin(&self) -> TsOrigin {
        self.origin
    }

    pub fn package(&self) -> &Path {
        &self.package
    }

    pub fn command(&self) -> &Path {
        &self.command
    }

    pub fn args(&self) -> &[String] {
        &self.args
    }
}

/// The language server for a JavaScript/TypeScript project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JsServer {
    /// `deno lsp`, with the Deno executable.
    Deno(PathBuf),
    TypeScript(TsServer),
    /// The project needs Deno, which is not installed.
    MissingDeno,
    /// The pinned TypeScript is not installed (and the project has no
    /// usable one).
    MissingTypeScript(&'static Tool),
}

/// The server for the project at `root`. Blocking (file checks).
pub fn js_server(root: &Path, dirs: &ToolDirs) -> JsServer {
    if is_deno_project(root) {
        return match Runtime::Deno.find(dirs) {
            Some(deno) => JsServer::Deno(deno),
            None => JsServer::MissingDeno,
        };
    }
    let tool = crate::tool(TYPESCRIPT).expect("TypeScript is pinned");
    match typescript_server(root, dirs) {
        Some(server) => JsServer::TypeScript(server),
        None => JsServer::MissingTypeScript(tool),
    }
}

/// The TypeScript server for `root`: the project's TypeScript 7+, else the
/// pinned one. Blocking.
pub fn typescript_server(root: &Path, dirs: &ToolDirs) -> Option<TsServer> {
    if let Some(server) = server_in(&root.join("node_modules"), TsOrigin::Project, dirs) {
        return Some(server);
    }
    let tool = crate::tool(TYPESCRIPT)?;
    let installed = dirs.installed(tool)?;
    server_in(&installed.join("node_modules"), TsOrigin::Pinned, dirs)
}

/// The server of the TypeScript in `node_modules`, when it is 7 or later:
/// its native executable, else `node bin/tsc`.
fn server_in(node_modules: &Path, origin: TsOrigin, dirs: &ToolDirs) -> Option<TsServer> {
    let package = node_modules.join("typescript");
    let manifest = std::fs::read_to_string(package.join("package.json")).ok()?;
    let manifest: serde_json::Value = serde_json::from_str(&manifest).ok()?;
    let major: u32 = manifest["version"]
        .as_str()?
        .split('.')
        .next()?
        .parse()
        .ok()?;
    if major < 7 {
        log::info!(
            "{} is TypeScript {major}, which has no LSP mode",
            package.display()
        );
        return None;
    }
    let lsp_args = ["--lsp".to_owned(), "--stdio".to_owned()];
    let native = crate::host_platform().ok().map(|platform| {
        let exe = if cfg!(windows) { "tsc.exe" } else { "tsc" };
        node_modules
            .join("@typescript")
            .join(format!("typescript-{platform}"))
            .join("lib")
            .join(exe)
    });
    if let Some(native) = native.filter(|exe| exe.is_file()) {
        return Some(TsServer {
            origin,
            package,
            command: native,
            args: lsp_args.to_vec(),
        });
    }
    let node = Runtime::Node.find(dirs)?;
    let script = package.join("bin").join("tsc");
    Some(TsServer {
        origin,
        package,
        command: node,
        args: [script.to_string_lossy().into_owned()]
            .into_iter()
            .chain(lsp_args)
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typescript_package(node_modules: &Path, version: &str) {
        let package = node_modules.join("typescript");
        std::fs::create_dir_all(package.join("bin")).unwrap();
        std::fs::write(
            package.join("package.json"),
            format!(r#"{{"name":"typescript","version":"{version}"}}"#),
        )
        .unwrap();
        std::fs::write(package.join("bin/tsc"), "").unwrap();
        let platform = crate::host_platform().unwrap();
        let lib = node_modules.join(format!("@typescript/typescript-{platform}/lib"));
        std::fs::create_dir_all(&lib).unwrap();
        std::fs::write(lib.join("tsc"), "").unwrap();
    }

    #[test]
    fn project_typescript_wins_over_the_pinned_one() {
        let temp = tempfile::tempdir().unwrap();
        let user = temp.path().join("tools");
        let pinned = user
            .join("typescript")
            .join(crate::tool(TYPESCRIPT).unwrap().version);
        typescript_package(&pinned.join("node_modules"), "7.1.2");
        std::fs::write(pinned.join(".installed"), "").unwrap();
        let dirs = ToolDirs::new(None, Some(user), None);

        let project = temp.path().join("project");
        std::fs::create_dir_all(&project).unwrap();
        let server = typescript_server(&project, &dirs).unwrap();
        assert_eq!(server.origin(), TsOrigin::Pinned);
        assert!(server.command().starts_with(&pinned));
        assert_eq!(server.args(), ["--lsp", "--stdio"]);

        // A TypeScript 5 project has no LSP mode: the pinned one is used.
        typescript_package(&project.join("node_modules"), "5.9.3");
        assert_eq!(
            typescript_server(&project, &dirs).unwrap().origin(),
            TsOrigin::Pinned
        );

        typescript_package(&project.join("node_modules"), "7.0.0");
        let server = typescript_server(&project, &dirs).unwrap();
        assert_eq!(server.origin(), TsOrigin::Project);
        assert!(server.command().starts_with(project.join("node_modules")));

        // Nothing installed and no project TypeScript.
        let bare = temp.path().join("bare");
        std::fs::create_dir_all(&bare).unwrap();
        assert!(matches!(
            js_server(&bare, &ToolDirs::new(None, None, None)),
            JsServer::MissingTypeScript(_)
        ));
    }

    #[test]
    fn deno_projects_use_deno_lsp() {
        let temp = tempfile::tempdir().unwrap();
        let bin = temp.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("deno"), "").unwrap();
        std::fs::write(temp.path().join("deno.jsonc"), "{}").unwrap();
        assert!(is_deno_project(temp.path()));
        let path = std::env::join_paths([&bin]).unwrap();
        assert_eq!(
            js_server(temp.path(), &ToolDirs::new(None, None, Some(path))),
            JsServer::Deno(bin.join("deno"))
        );
        assert_eq!(
            js_server(temp.path(), &ToolDirs::new(None, None, None)),
            JsServer::MissingDeno
        );
    }

    #[test]
    fn versions_parse() {
        assert_eq!(parse_version("v26.4.0\n").as_deref(), Some("26.4.0"));
        assert_eq!(
            parse_version("deno 2.9.9 (stable, release, x86_64)\nv8 14").as_deref(),
            Some("2.9.9")
        );
        assert_eq!(parse_version("1.4.5").as_deref(), Some("1.4.5"));
    }
}
