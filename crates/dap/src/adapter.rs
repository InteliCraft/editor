//! The adapter registry: what Intelicraft knows about each debug adapter.
//!
//! An [`AdapterDescriptor`] says how to start an adapter and how to turn a
//! [`LaunchSpec`] into the adapter's own `launch` arguments. Descriptors
//! live in an [`AdapterRegistry`]; [`ToolLocator`] finds the directory an
//! adapter was installed into.

use std::{
    collections::HashMap,
    fmt,
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Result, bail};
use process::Spec;
use serde_json::{Map, Value, json};
use smol::channel::Receiver;

use crate::session::{RequestKind, Session, SessionEvent, Spawner, Transport};

/// What to debug, before an adapter gives it its own shape.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LaunchSpec {
    /// Whether the debuggee is started or joined.
    pub request: RequestKind,
    /// The executable or script.
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    /// Variables set on top of the inherited environment.
    pub env: Vec<(String, String)>,
    pub stop_on_entry: bool,
    /// Members merged into the adapter's arguments last, overriding what
    /// the descriptor built (`runtimeExecutable`, `sourceLanguages`, …).
    pub extra: Map<String, Value>,
}

impl LaunchSpec {
    /// Launches `program`.
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            ..Self::default()
        }
    }

    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }

    pub fn cwd(mut self, cwd: impl Into<PathBuf>) -> Self {
        self.cwd = Some(cwd.into());
        self
    }

    pub fn env(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.push((name.into(), value.into()));
        self
    }

    pub fn stop_on_entry(mut self, stop: bool) -> Self {
        self.stop_on_entry = stop;
        self
    }

    /// Sets one member of the adapter's arguments directly.
    pub fn extra(mut self, name: impl Into<String>, value: impl Into<Value>) -> Self {
        self.extra.insert(name.into(), value.into());
        self
    }

    /// The environment as a JSON object.
    pub fn env_object(&self) -> Value {
        Value::Object(
            self.env
                .iter()
                .map(|(name, value)| (name.clone(), Value::String(value.clone())))
                .collect(),
        )
    }
}

type StartFn = Arc<dyn Fn(Option<&Path>) -> Result<Transport> + Send + Sync>;
type LaunchFn = Arc<dyn Fn(&LaunchSpec) -> Value + Send + Sync>;

/// One debug adapter: its ids, how to start it and how to launch with it.
///
/// ```
/// use dap::{AdapterDescriptor, LaunchSpec, TcpPort, Transport};
/// use serde_json::json;
///
/// let node = AdapterDescriptor::new("js-debug", "JavaScript Debugger", "pwa-node")
///     .tool("js-debug")
///     .on_start(|tool| {
///         let server = tool.unwrap().join("js-debug/src/dapDebugServer.js");
///         Ok(Transport::Tcp {
///             spec: Some(process::Spec::new("node").arg(server).arg("${port}")),
///             host: "127.0.0.1".into(),
///             port: TcpPort::Choose,
///         })
///     })
///     .on_launch(|spec| json!({ "type": "pwa-node", "program": spec.program, "args": spec.args }));
/// let arguments = node.launch_arguments(&LaunchSpec::new("/p/main.js"));
/// assert_eq!(arguments["program"], "/p/main.js");
/// ```
#[derive(Clone)]
pub struct AdapterDescriptor {
    id: String,
    name: String,
    adapter_id: String,
    tool: Option<String>,
    start: StartFn,
    launch: LaunchFn,
}

impl fmt::Debug for AdapterDescriptor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AdapterDescriptor")
            .field("id", &self.id)
            .field("adapter_id", &self.adapter_id)
            .field("tool", &self.tool)
            .finish_non_exhaustive()
    }
}

impl AdapterDescriptor {
    /// An adapter known as `id` in the registry, shown as `name`, that
    /// initializes with the DAP `adapterID` `adapter_id`. Until
    /// [`on_start`](Self::on_start) and [`on_launch`](Self::on_launch) are
    /// given it cannot start, and it launches with [`default_launch`].
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        adapter_id: impl Into<String>,
    ) -> Self {
        let id = id.into();
        let missing = id.clone();
        Self {
            id,
            name: name.into(),
            adapter_id: adapter_id.into(),
            tool: None,
            start: Arc::new(move |_| bail!("the adapter {missing} has no way to start")),
            launch: Arc::new(default_launch),
        }
    }

    /// The directory under the tools directories this adapter is installed
    /// into (`cargo xtask setup-tools <tool>`). The directory found is what
    /// [`on_start`](Self::on_start) receives; an adapter without a tool
    /// (one on `PATH`, or in this process) receives `None`.
    pub fn tool(mut self, tool: impl Into<String>) -> Self {
        self.tool = Some(tool.into());
        self
    }

    /// How to reach the adapter, given its tool directory.
    pub fn on_start(
        mut self,
        start: impl Fn(Option<&Path>) -> Result<Transport> + Send + Sync + 'static,
    ) -> Self {
        self.start = Arc::new(start);
        self
    }

    /// The adapter's own `launch`/`attach` arguments for a [`LaunchSpec`].
    /// The spec's `extra` members are merged over the result.
    pub fn on_launch(
        mut self,
        launch: impl Fn(&LaunchSpec) -> Value + Send + Sync + 'static,
    ) -> Self {
        self.launch = Arc::new(launch);
        self
    }

    /// The registry key.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The name shown to the user.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The `adapterID` sent in `initialize`.
    pub fn adapter_id(&self) -> &str {
        &self.adapter_id
    }

    /// The tool directory name, if the adapter is an installed tool.
    pub fn tool_name(&self) -> Option<&str> {
        self.tool.as_deref()
    }

    /// How to reach the adapter installed in `tool_dir`.
    pub fn transport(&self, tool_dir: Option<&Path>) -> Result<Transport> {
        (self.start)(tool_dir)
    }

    /// The `launch`/`attach` arguments for `spec`.
    pub fn launch_arguments(&self, spec: &LaunchSpec) -> Value {
        let mut arguments = (self.launch)(spec);
        if let Value::Object(arguments) = &mut arguments {
            for (name, value) in &spec.extra {
                arguments.insert(name.clone(), value.clone());
            }
        }
        arguments
    }

    /// Finds the adapter with `locator`, starts it and initializes a
    /// session. [`StartError::NotInstalled`] when its tool is nowhere.
    pub async fn start(
        &self,
        locator: &ToolLocator,
        spawner: Spawner,
    ) -> Result<(Session, Receiver<SessionEvent>), StartError> {
        let tool_dir = match &self.tool {
            Some(tool) => Some(
                locator
                    .locate(tool)
                    .ok_or_else(|| StartError::NotInstalled {
                        adapter: self.name.clone(),
                        tool: tool.clone(),
                    })?,
            ),
            None => None,
        };
        let transport = self
            .transport(tool_dir.as_deref())
            .map_err(StartError::Failed)?;
        Session::start(transport, self.adapter_id.clone(), spawner)
            .await
            .map_err(StartError::Failed)
    }
}

/// The arguments most adapters understand: `program`, `args`, `cwd`, `env`
/// and `stopOnEntry`.
pub fn default_launch(spec: &LaunchSpec) -> Value {
    let mut arguments = json!({
        "program": spec.program,
        "args": spec.args,
        "stopOnEntry": spec.stop_on_entry,
    });
    if let Some(cwd) = &spec.cwd {
        arguments["cwd"] = json!(cwd);
    }
    if !spec.env.is_empty() {
        arguments["env"] = spec.env_object();
    }
    arguments
}

/// Why an adapter did not start.
#[derive(Debug)]
pub enum StartError {
    /// The adapter's tool is not installed: the "Debugger is not
    /// configured" case.
    NotInstalled { adapter: String, tool: String },
    /// It is installed but did not start or initialize.
    Failed(anyhow::Error),
}

impl fmt::Display for StartError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotInstalled { adapter, tool } => write!(
                f,
                "{adapter} is not installed. Run `cargo xtask setup-tools {tool}`."
            ),
            Self::Failed(error) => write!(f, "{error:#}"),
        }
    }
}

impl std::error::Error for StartError {}

/// The id of the built-in CodeLLDB adapter.
pub const CODELLDB: &str = "codelldb";

/// CodeLLDB: Rust (and C/C++) over stdio. It loads rustc's LLDB formatters
/// itself, so `Vec` and `String` show their contents.
pub fn codelldb() -> AdapterDescriptor {
    AdapterDescriptor::new(CODELLDB, "CodeLLDB", "lldb")
        .tool(CODELLDB)
        .on_start(|tool| {
            let Some(tool) = tool else {
                bail!("CodeLLDB is not installed");
            };
            let name = if cfg!(windows) {
                "codelldb.exe"
            } else {
                "codelldb"
            };
            let adapter = tool.join("extension").join("adapter").join(name);
            if !adapter.is_file() {
                bail!("{} is missing", adapter.display());
            }
            Ok(Transport::Stdio(Spec::new(adapter)))
        })
        .on_launch(|spec| {
            let mut arguments = default_launch(spec);
            arguments["type"] = json!("lldb");
            arguments["sourceLanguages"] = json!(["rust"]);
            // The debuggee's output arrives as `output` events.
            arguments["terminal"] = json!("console");
            arguments
        })
}

/// The adapters by id, in registration order.
#[derive(Clone, Debug, Default)]
pub struct AdapterRegistry {
    adapters: Vec<AdapterDescriptor>,
}

impl AdapterRegistry {
    /// An empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// A registry with the built-in adapters: [`codelldb`].
    pub fn builtin() -> Self {
        let mut registry = Self::new();
        registry.register(codelldb());
        registry
    }

    /// Adds `descriptor`, replacing the one with the same id.
    pub fn register(&mut self, descriptor: AdapterDescriptor) {
        match self.adapters.iter_mut().find(|a| a.id == descriptor.id) {
            Some(existing) => *existing = descriptor,
            None => self.adapters.push(descriptor),
        }
    }

    /// The adapter registered as `id`.
    pub fn get(&self, id: &str) -> Option<&AdapterDescriptor> {
        self.adapters.iter().find(|adapter| adapter.id == id)
    }

    /// Every adapter, in registration order.
    pub fn iter(&self) -> impl Iterator<Item = &AdapterDescriptor> {
        self.adapters.iter()
    }
}

/// Finds installed tools. The order, per tool: the path set in Settings,
/// then `.cache/tools/<name>/current` of a development checkout, then
/// `<data dir>/intelicraft/tools/<name>/current`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ToolLocator {
    overrides: HashMap<String, PathBuf>,
    tool_dirs: Vec<PathBuf>,
}

impl ToolLocator {
    /// A locator that finds nothing until directories are added.
    pub fn empty() -> Self {
        Self::default()
    }

    /// The locator of a running Intelicraft: the development checkout's
    /// `.cache/tools` (found above the current directory and, in debug
    /// builds, above this crate), then `user_tools` (the user data
    /// directory's `tools`).
    pub fn standard(user_tools: Option<PathBuf>) -> Self {
        let mut locator = Self::empty();
        let mut starts = Vec::new();
        if cfg!(debug_assertions) {
            starts.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")));
        }
        if let Ok(cwd) = std::env::current_dir() {
            starts.push(cwd);
        }
        for start in starts {
            if let Some(found) = start
                .ancestors()
                .map(|dir| dir.join(".cache").join("tools"))
                .find(|dir| dir.is_dir())
            {
                locator = locator.tool_dir(found);
            }
        }
        if let Some(user_tools) = user_tools {
            locator = locator.tool_dir(user_tools);
        }
        locator
    }

    /// Adds a directory holding `<name>/current` tool installations,
    /// searched after those added before.
    pub fn tool_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        let dir = dir.into();
        if !self.tool_dirs.contains(&dir) {
            self.tool_dirs.push(dir);
        }
        self
    }

    /// Sets (or with `None` clears) the Settings path of `tool`: the
    /// installation directory itself.
    pub fn set_override(&mut self, tool: impl Into<String>, path: Option<PathBuf>) {
        let tool = tool.into();
        match path {
            Some(path) => {
                self.overrides.insert(tool, path);
            }
            None => {
                self.overrides.remove(&tool);
            }
        }
    }

    /// The installation directory of `tool`, if it exists anywhere.
    pub fn locate(&self, tool: &str) -> Option<PathBuf> {
        self.overrides
            .get(tool)
            .cloned()
            .into_iter()
            .chain(
                self.tool_dirs
                    .iter()
                    .map(|dir| dir.join(tool).join("current")),
            )
            .find(|dir| dir.is_dir())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codelldb_launches_rust_programs() {
        let spec = LaunchSpec::new("/p/target/debug/demo")
            .args(["--flag"])
            .cwd("/p")
            .env("RUST_BACKTRACE", "1")
            .extra("stopOnEntry", true);
        let arguments = codelldb().launch_arguments(&spec);
        assert_eq!(
            arguments,
            json!({
                "type": "lldb",
                "program": "/p/target/debug/demo",
                "args": ["--flag"],
                "cwd": "/p",
                "env": { "RUST_BACKTRACE": "1" },
                "stopOnEntry": true,
                "sourceLanguages": ["rust"],
                "terminal": "console",
            })
        );
    }

    #[test]
    fn the_registry_replaces_by_id() {
        let mut registry = AdapterRegistry::builtin();
        assert_eq!(registry.get(CODELLDB).unwrap().adapter_id(), "lldb");
        registry.register(AdapterDescriptor::new(CODELLDB, "Other", "other"));
        registry.register(AdapterDescriptor::new("js-debug", "JavaScript", "pwa-node"));
        let ids: Vec<_> = registry.iter().map(AdapterDescriptor::id).collect();
        assert_eq!(ids, [CODELLDB, "js-debug"]);
        assert_eq!(registry.get(CODELLDB).unwrap().name(), "Other");
        assert!(registry.get("missing").is_none());
    }

    #[test]
    fn tools_are_found_in_order() {
        let root = std::env::temp_dir().join(format!("dap-locator-{}", std::process::id()));
        let dev = root.join("dev");
        let user = root.join("user");
        let custom = root.join("custom");
        std::fs::create_dir_all(dev.join("codelldb/current")).unwrap();
        std::fs::create_dir_all(user.join("codelldb/current")).unwrap();
        std::fs::create_dir_all(user.join("js-debug/current")).unwrap();
        std::fs::create_dir_all(&custom).unwrap();

        let mut locator = ToolLocator::empty().tool_dir(&dev).tool_dir(&user);
        assert_eq!(
            locator.locate("codelldb"),
            Some(dev.join("codelldb/current"))
        );
        assert_eq!(
            locator.locate("js-debug"),
            Some(user.join("js-debug/current"))
        );
        assert_eq!(locator.locate("bun-vscode"), None);
        locator.set_override("codelldb", Some(custom.clone()));
        assert_eq!(locator.locate("codelldb"), Some(custom));
        // A Settings path that is gone falls back to the installed tool.
        locator.set_override("codelldb", Some(root.join("gone")));
        assert_eq!(
            locator.locate("codelldb"),
            Some(dev.join("codelldb/current"))
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_missing_tool_is_not_installed() {
        smol::block_on(async {
            let spawner: Spawner = Arc::new(|future| smol::spawn(future).detach());
            let error = codelldb()
                .start(&ToolLocator::empty(), spawner)
                .await
                .unwrap_err();
            assert_eq!(
                error.to_string(),
                "CodeLLDB is not installed. Run `cargo xtask setup-tools codelldb`."
            );
        });
    }
}
