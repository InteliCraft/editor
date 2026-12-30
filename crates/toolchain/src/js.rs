//! JavaScript runtimes and discovery of project-local or pinned compilers.

use std::path::{Path, PathBuf};

use crate::{pinned::Tool, resolve::ToolDirs};

/// The pinned TypeScript compiler's name.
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
            let version = process::Spec::new(&path)
                .arg("--version")
                .std_command()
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

/// Whether `root` uses Bun as its package manager (it has Bun's lockfile).
pub fn is_bun_project(root: &Path) -> bool {
    ["bun.lock", "bun.lockb"]
        .iter()
        .any(|name| root.join(name).is_file())
}

/// Where a compiler comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompilerOrigin {
    /// The project's `node_modules/typescript`.
    Project,
    /// The pinned tool.
    Pinned,
}

/// An executable and any arguments that precede the caller's flags.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Compiler {
    origin: CompilerOrigin,
    /// The `node_modules/typescript` package directory.
    package: PathBuf,
    command: PathBuf,
    args: Vec<String>,
}

impl Compiler {
    pub fn origin(&self) -> CompilerOrigin {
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

/// Resolve a compiler requested by a plugin. Only known tool and program
/// pairs can use project-local discovery.
pub fn compiler(
    tool: &str,
    program: &Path,
    root: &Path,
    dirs: &ToolDirs,
) -> Result<Option<Compiler>, &'static Tool> {
    compiler_in_locations(tool, program, root, dirs, None)
}

/// Resolve the built-in TypeScript command with optional restrictions on
/// local discovery. An empty allowlist always uses the pinned compiler.
/// Project and compiler paths are resolved before checking containment,
/// so a symlink outside a selected directory cannot expand the allowlist.
pub fn compiler_in_locations(
    tool: &str,
    program: &Path,
    root: &Path,
    dirs: &ToolDirs,
    trusted_locations: Option<&[PathBuf]>,
) -> Result<Option<Compiler>, &'static Tool> {
    if tool != TYPESCRIPT || program != Path::new("tsc") {
        return Ok(None);
    }
    let compiler = match trusted_locations {
        None => typescript_compiler(root, dirs),
        Some(locations) => {
            let trusted = |path: &Path| {
                path.canonicalize().is_ok_and(|path| {
                    locations
                        .iter()
                        .any(|folder| folder.is_absolute() && path.starts_with(folder))
                })
            };
            let modules = root.join("node_modules");
            let local = if trusted(root) && trusted(&modules.join("typescript/package.json")) {
                compiler_in(&modules, CompilerOrigin::Project, dirs).filter(|compiler| {
                    let executable = compiler
                        .args
                        .first()
                        .map(Path::new)
                        .unwrap_or(&compiler.command);
                    trusted(executable)
                })
            } else {
                None
            };
            local.or_else(|| pinned_compiler(dirs))
        }
    };
    compiler
        .map(Some)
        .ok_or_else(|| crate::tool(TYPESCRIPT).expect("TypeScript is pinned"))
}

/// Prefer the project's TypeScript 7+, then the pinned compiler. Blocking.
pub fn typescript_compiler(root: &Path, dirs: &ToolDirs) -> Option<Compiler> {
    if let Some(compiler) = compiler_in(&root.join("node_modules"), CompilerOrigin::Project, dirs) {
        return Some(compiler);
    }
    pinned_compiler(dirs)
}

fn pinned_compiler(dirs: &ToolDirs) -> Option<Compiler> {
    let tool = crate::tool(TYPESCRIPT)?;
    let installed = dirs.installed(tool)?;
    compiler_in(
        &installed.join("node_modules"),
        CompilerOrigin::Pinned,
        dirs,
    )
}

/// The compiler of the TypeScript in `node_modules`, when it is 7 or later:
/// its native executable, else `node bin/tsc`.
fn compiler_in(node_modules: &Path, origin: CompilerOrigin, dirs: &ToolDirs) -> Option<Compiler> {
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
    let native = crate::host_platform().ok().map(|platform| {
        let exe = if cfg!(windows) { "tsc.exe" } else { "tsc" };
        node_modules
            .join("@typescript")
            .join(format!("typescript-{platform}"))
            .join("lib")
            .join(exe)
    });
    if let Some(native) = native.filter(|exe| exe.is_file()) {
        return Some(Compiler {
            origin,
            package,
            command: native,
            args: Vec::new(),
        });
    }
    let node = Runtime::Node.find(dirs)?;
    let script = package.join("bin").join("tsc");
    if !script.is_file() {
        return None;
    }
    Some(Compiler {
        origin,
        package,
        command: node,
        args: vec![script.to_string_lossy().into_owned()],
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
        let compiler = typescript_compiler(&project, &dirs).unwrap();
        assert_eq!(compiler.origin(), CompilerOrigin::Pinned);
        assert!(compiler.command().starts_with(&pinned));
        assert!(compiler.args().is_empty());

        // A TypeScript 5 project has no LSP mode: the pinned one is used.
        typescript_package(&project.join("node_modules"), "5.9.3");
        assert_eq!(
            typescript_compiler(&project, &dirs).unwrap().origin(),
            CompilerOrigin::Pinned
        );

        typescript_package(&project.join("node_modules"), "7.0.0");
        let compiler = typescript_compiler(&project, &dirs).unwrap();
        assert_eq!(compiler.origin(), CompilerOrigin::Project);
        assert!(compiler.command().starts_with(project.join("node_modules")));

        let restricted = |folders: &[PathBuf]| {
            compiler_in_locations(TYPESCRIPT, Path::new("tsc"), &project, &dirs, Some(folders))
                .unwrap()
                .unwrap()
                .origin()
        };
        assert_eq!(restricted(&[]), CompilerOrigin::Pinned);
        assert_eq!(
            restricted(&[project.canonicalize().unwrap()]),
            CompilerOrigin::Project
        );
        assert_eq!(
            restricted(&[temp.path().join("proj")]),
            CompilerOrigin::Pinned
        );
        #[cfg(unix)]
        {
            let modules = project.join("node_modules");
            let outside = temp.path().join("outside");
            std::fs::rename(&modules, &outside).unwrap();
            std::os::unix::fs::symlink(&outside, &modules).unwrap();
            assert_eq!(
                restricted(&[project.canonicalize().unwrap()]),
                CompilerOrigin::Pinned
            );
        }
    }

    #[test]
    fn only_a_known_tool_and_command_can_request_a_compiler() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = ToolDirs::default();
        let lookup = |tool, program: &str| compiler(tool, Path::new(program), temp.path(), &dirs);
        assert!(lookup("unknown", "tsc").unwrap().is_none());
        assert!(lookup(TYPESCRIPT, "other").unwrap().is_none());
        assert_eq!(lookup(TYPESCRIPT, "tsc").unwrap_err().name, TYPESCRIPT);
        typescript_package(&temp.path().join("node_modules"), "7.0.0");
        assert_eq!(
            lookup(TYPESCRIPT, "tsc").unwrap().unwrap().origin(),
            CompilerOrigin::Project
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
