//! Run configurations: what to run, and the project's list of them.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use ij_assets::{IconKey, icons};
use serde::{Deserialize, Serialize};

/// How many temporary configurations are kept, as IntelliJ's
/// `RunManagerConfig.DEFAULT_RECENT_LIMIT`.
pub const TEMPORARY_LIMIT: usize = 5;

/// A Cargo subcommand.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum CargoCommand {
    /// `cargo run`.
    #[default]
    Run,
    /// `cargo test`.
    Test,
    /// `cargo build`.
    Build,
    /// `cargo check`.
    Check,
    /// `cargo bench`.
    Bench,
}

impl CargoCommand {
    /// Every command, in the order the Edit Configurations form offers them.
    pub const ALL: [Self; 5] = [Self::Run, Self::Test, Self::Build, Self::Check, Self::Bench];

    /// The subcommand as typed after `cargo`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Run => "run",
            Self::Test => "test",
            Self::Build => "build",
            Self::Check => "check",
            Self::Bench => "bench",
        }
    }

    /// Parses a subcommand.
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|command| command.as_str() == text.trim())
    }
}

/// The target a Cargo command builds (`--bin`, `--lib`, …).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "name", rename_all = "lowercase")]
#[non_exhaustive]
pub enum CargoTarget {
    /// `--bin <name>`.
    Bin(String),
    /// `--example <name>`.
    Example(String),
    /// `--test <name>`: an integration test.
    Test(String),
    /// `--bench <name>`.
    Bench(String),
    /// `--lib`.
    Lib,
}

impl CargoTarget {
    /// The command line flags selecting the target.
    pub fn flags(&self) -> Vec<String> {
        match self {
            Self::Bin(name) => vec!["--bin".into(), name.clone()],
            Self::Example(name) => vec!["--example".into(), name.clone()],
            Self::Test(name) => vec!["--test".into(), name.clone()],
            Self::Bench(name) => vec!["--bench".into(), name.clone()],
            Self::Lib => vec!["--lib".into()],
        }
    }

    /// The target as the Edit Configurations form shows it: `bin inventory`,
    /// `lib`.
    pub fn display(&self) -> String {
        match self {
            Self::Bin(name) => format!("bin {name}"),
            Self::Example(name) => format!("example {name}"),
            Self::Test(name) => format!("test {name}"),
            Self::Bench(name) => format!("bench {name}"),
            Self::Lib => "lib".into(),
        }
    }

    /// Parses [`Self::display`]'s text. An empty text is no target.
    pub fn parse(text: &str) -> Option<Self> {
        let mut words = text.split_whitespace();
        let kind = words.next()?;
        let name = words.next().map(str::to_owned);
        match (kind, name) {
            ("lib", _) => Some(Self::Lib),
            ("bin", Some(name)) => Some(Self::Bin(name)),
            ("example", Some(name)) => Some(Self::Example(name)),
            ("test", Some(name)) => Some(Self::Test(name)),
            ("bench", Some(name)) => Some(Self::Bench(name)),
            _ => None,
        }
    }
}

/// A Cargo command configuration, as the Rust plugin's `CargoCommandConfiguration`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub struct CargoSettings {
    pub command: CargoCommand,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<CargoTarget>,
    /// Arguments to Cargo, after the target flags.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    /// The test name filter passed to libtest after `--`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test_filter: Option<String>,
    /// Whether the filter must match a test name exactly (`--exact`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub exact: bool,
}

impl CargoSettings {
    /// `cargo <command>` with no options.
    pub fn new(command: CargoCommand) -> Self {
        Self {
            command,
            ..Self::default()
        }
    }

    /// Sets the package (`--package`).
    pub fn package(mut self, package: impl Into<String>) -> Self {
        self.package = Some(package.into());
        self
    }

    /// Sets the target.
    pub fn target(mut self, target: CargoTarget) -> Self {
        self.target = Some(target);
        self
    }

    /// Sets the test filter; `exact` adds `--exact`.
    pub fn test_filter(mut self, filter: impl Into<String>, exact: bool) -> Self {
        self.test_filter = Some(filter.into());
        self.exact = exact;
        self
    }

    /// The arguments after `cargo`.
    pub fn command_line(&self) -> Vec<String> {
        let mut args = vec![self.command.as_str().to_owned()];
        if let Some(package) = &self.package {
            args.push("--package".into());
            args.push(package.clone());
        }
        if let Some(target) = &self.target {
            args.extend(target.flags());
        }
        args.extend(self.args.iter().cloned());
        if let Some(filter) = &self.test_filter {
            args.push("--".into());
            args.push(filter.clone());
            if self.exact {
                args.push("--exact".into());
            }
        }
        args
    }
}

/// A shell script configuration: `<interpreter> -c <script>`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ShellSettings {
    /// The interpreter, `/bin/sh` by default.
    pub interpreter: PathBuf,
    /// The script text.
    pub script: String,
}

impl ShellSettings {
    /// `/bin/sh -c <script>`.
    pub fn new(script: impl Into<String>) -> Self {
        Self {
            interpreter: PathBuf::from("/bin/sh"),
            script: script.into(),
        }
    }
}

/// A JavaScript runtime command:
/// `<runtime> [command] <runtime args> <script> <args>`, as IntelliJ's
/// Node.js (`NodeJsRunConfiguration`), Deno and Bun configurations run.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub struct JsSettings {
    /// The runtime's subcommand: `run`, `test` or `task` for Deno and Bun;
    /// none for Node.js.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// The file to run (relative to the working directory), or the
    /// package script or task name.
    pub script: String,
    /// Options to the runtime, before the script (`--inspect`, `-A`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runtime_args: Vec<String>,
    /// Arguments to the script.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    /// The interpreter; the runtime on `PATH` when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interpreter: Option<PathBuf>,
}

impl JsSettings {
    /// Runs `script` with no subcommand (Node.js).
    pub fn script(script: impl Into<String>) -> Self {
        Self {
            script: script.into(),
            ..Self::default()
        }
    }

    /// `<command> <script>` (Deno and Bun).
    pub fn command(command: impl Into<String>, script: impl Into<String>) -> Self {
        Self {
            command: Some(command.into()),
            script: script.into(),
            ..Self::default()
        }
    }

    /// Sets the runtime options.
    pub fn runtime_args<I: IntoIterator<Item = S>, S: Into<String>>(mut self, args: I) -> Self {
        self.runtime_args = args.into_iter().map(Into::into).collect();
        self
    }

    /// Sets the script arguments.
    pub fn args<I: IntoIterator<Item = S>, S: Into<String>>(mut self, args: I) -> Self {
        self.args = args.into_iter().map(Into::into).collect();
        self
    }

    /// The arguments after the runtime executable.
    pub fn command_line(&self) -> Vec<String> {
        self.command
            .iter()
            .cloned()
            .chain(self.runtime_args.iter().cloned())
            .chain((!self.script.is_empty()).then(|| self.script.clone()))
            .chain(self.args.iter().cloned())
            .collect()
    }

    /// Whether it runs tests (`deno test`, `bun test`, `node --test`).
    pub fn is_test(&self) -> bool {
        self.command.as_deref() == Some("test") || self.runtime_args.iter().any(|a| a == "--test")
    }
}

/// An npm script (IntelliJ's `NpmRunConfiguration`):
/// `npm run <script> -- <args>`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub struct NpmSettings {
    /// The `package.json` script.
    pub script: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    /// The package manager; `npm` on `PATH` when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package_manager: Option<PathBuf>,
}

impl NpmSettings {
    /// `npm run <script>`.
    pub fn new(script: impl Into<String>) -> Self {
        Self {
            script: script.into(),
            ..Self::default()
        }
    }

    /// The arguments after `npm`.
    pub fn command_line(&self) -> Vec<String> {
        let mut args = vec!["run".to_owned(), self.script.clone()];
        if !self.args.is_empty() {
            args.push("--".into());
            args.extend(self.args.iter().cloned());
        }
        args
    }
}

/// The kind of a configuration and its kind-specific settings.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
#[non_exhaustive]
pub enum ConfigurationKind {
    /// A Cargo command.
    Cargo(CargoSettings),
    /// A shell script.
    ShellScript(ShellSettings),
    /// A Node.js script.
    #[serde(rename = "nodejs")]
    NodeJs(JsSettings),
    /// A Deno command (`deno run`, `deno test`, `deno task`).
    Deno(JsSettings),
    /// A Bun command (`bun run`, `bun test`).
    Bun(JsSettings),
    /// An npm script.
    Npm(NpmSettings),
}

impl ConfigurationKind {
    /// The configuration type's name, as the Edit Configurations tree groups
    /// them.
    pub fn type_name(&self) -> &'static str {
        match self {
            Self::Cargo(_) => CARGO_TYPE,
            Self::ShellScript(_) => SHELL_SCRIPT_TYPE,
            Self::NodeJs(_) => NODE_JS_TYPE,
            Self::Deno(_) => DENO_TYPE,
            Self::Bun(_) => BUN_TYPE,
            Self::Npm(_) => NPM_TYPE,
        }
    }

    /// The JavaScript runtime settings of a Node.js, Deno or Bun
    /// configuration.
    pub fn js_settings(&self) -> Option<&JsSettings> {
        match self {
            Self::NodeJs(settings) | Self::Deno(settings) | Self::Bun(settings) => Some(settings),
            _ => None,
        }
    }

    /// Whether it runs JavaScript (Node.js, Deno, Bun or npm).
    pub fn is_javascript(&self) -> bool {
        matches!(
            self,
            Self::NodeJs(_) | Self::Deno(_) | Self::Bun(_) | Self::Npm(_)
        )
    }
}

/// The name of the Cargo configuration type.
pub const CARGO_TYPE: &str = "Cargo";
/// The name of the Shell Script configuration type.
pub const SHELL_SCRIPT_TYPE: &str = "Shell Script";
/// The name of the Node.js configuration type.
pub const NODE_JS_TYPE: &str = "Node.js";
/// The name of the Deno configuration type.
pub const DENO_TYPE: &str = "Deno";
/// The name of the Bun configuration type.
pub const BUN_TYPE: &str = "Bun";
/// The name of the npm configuration type.
pub const NPM_TYPE: &str = "npm";
/// Every configuration type, in the order the Add menu offers them.
pub const CONFIGURATION_TYPES: [&str; 6] = [
    CARGO_TYPE,
    SHELL_SCRIPT_TYPE,
    NODE_JS_TYPE,
    DENO_TYPE,
    BUN_TYPE,
    NPM_TYPE,
];

/// One environment variable.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub struct EnvVar {
    pub name: String,
    pub value: String,
}

impl EnvVar {
    /// `name=value`.
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            value: value.into(),
        }
    }
}

/// Environment variables as IntelliJ's field shows them: `A=1;B=2`.
pub fn env_display(env: &[EnvVar]) -> String {
    env.iter()
        .map(|var| format!("{}={}", var.name, var.value))
        .collect::<Vec<_>>()
        .join(";")
}

/// Parses [`env_display`]'s text; entries without `=` are skipped.
pub fn parse_env(text: &str) -> Vec<EnvVar> {
    text.split(';')
        .filter_map(|entry| {
            let (name, value) = entry.split_once('=')?;
            let name = name.trim();
            (!name.is_empty()).then(|| EnvVar::new(name, value))
        })
        .collect()
}

/// A run configuration (`RunConfiguration`): its name, what it runs, and
/// the environment it runs in.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub struct RunConfiguration {
    pub name: String,
    #[serde(flatten)]
    pub kind: ConfigurationKind,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub env: Vec<EnvVar>,
    /// Relative paths are resolved against the project root, which is also
    /// the default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub working_dir: Option<PathBuf>,
}

impl RunConfiguration {
    /// A Cargo configuration.
    pub fn cargo(name: impl Into<String>, settings: CargoSettings) -> Self {
        Self::new(name, ConfigurationKind::Cargo(settings))
    }

    /// A shell script configuration.
    pub fn shell(name: impl Into<String>, settings: ShellSettings) -> Self {
        Self::new(name, ConfigurationKind::ShellScript(settings))
    }

    /// A configuration of `kind`, run in the project root.
    pub fn new(name: impl Into<String>, kind: ConfigurationKind) -> Self {
        Self {
            name: name.into(),
            kind,
            env: Vec::new(),
            working_dir: None,
        }
    }

    /// Adds an environment variable.
    pub fn env(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.push(EnvVar::new(name, value));
        self
    }

    /// Sets the working directory.
    pub fn working_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.working_dir = Some(dir.into());
        self
    }

    /// The configuration type's icon (`ConfigurationType.getIcon`).
    pub fn icon(&self) -> IconKey {
        match &self.kind {
            ConfigurationKind::Cargo(settings) if settings.command == CargoCommand::Test => {
                icons::run_configurations::JUNIT
            }
            ConfigurationKind::Cargo(_) => icons::run_configurations::APPLICATION,
            ConfigurationKind::ShellScript(_) => icons::file_types::SHELL,
            ConfigurationKind::NodeJs(settings)
            | ConfigurationKind::Deno(settings)
            | ConfigurationKind::Bun(settings)
                if settings.is_test() =>
            {
                icons::run_configurations::JUNIT
            }
            ConfigurationKind::NodeJs(settings)
            | ConfigurationKind::Deno(settings)
            | ConfigurationKind::Bun(settings)
                if is_typescript_file(&settings.script) =>
            {
                icons::file_types::TYPE_SCRIPT
            }
            ConfigurationKind::NodeJs(_)
            | ConfigurationKind::Deno(_)
            | ConfigurationKind::Bun(_)
            | ConfigurationKind::Npm(_) => icons::file_types::JAVA_SCRIPT,
        }
    }

    /// Whether the process runs on a pty, its stdout and stderr one
    /// stream: shell scripts, as IntelliJ runs them
    /// (`ShRunConfigurationProfileState` with a `PtyCommandLine` and a
    /// `TerminalExecutionConsole`). Cargo runs keep stderr apart.
    pub fn runs_on_pty(&self) -> bool {
        matches!(self.kind, ConfigurationKind::ShellScript(_))
    }

    /// Whether this is a Cargo test configuration, whose output feeds the
    /// test tree.
    pub fn is_cargo_test(&self) -> bool {
        matches!(&self.kind, ConfigurationKind::Cargo(settings) if settings.command == CargoCommand::Test)
    }

    /// Whether it runs the same thing as `other`, whatever their names.
    pub fn runs_same_as(&self, other: &Self) -> bool {
        self.kind == other.kind && self.env == other.env && self.working_dir == other.working_dir
    }

    /// The process to start for the project at `root`. Every run gets
    /// `CARGO_TERM_COLOR=always`, as the console understands colors.
    pub fn spec(&self, root: &Path) -> process::Spec {
        let cwd = match &self.working_dir {
            Some(dir) if dir.is_absolute() => dir.clone(),
            Some(dir) => root.join(dir),
            None => root.to_path_buf(),
        };
        let spec = match &self.kind {
            ConfigurationKind::Cargo(settings) => {
                process::Spec::new("cargo").args(settings.command_line())
            }
            ConfigurationKind::ShellScript(settings) => {
                process::Spec::new(&settings.interpreter).args(["-c", settings.script.as_str()])
            }
            ConfigurationKind::NodeJs(settings) => {
                js_spec(settings, "node").args(settings.command_line())
            }
            ConfigurationKind::Deno(settings) => {
                js_spec(settings, "deno").args(settings.command_line())
            }
            ConfigurationKind::Bun(settings) => {
                js_spec(settings, "bun").args(settings.command_line())
            }
            ConfigurationKind::Npm(settings) => {
                let npm = settings
                    .package_manager
                    .clone()
                    .unwrap_or_else(|| PathBuf::from("npm"));
                process::Spec::new(npm).args(settings.command_line())
            }
        };
        let spec = spec.cwd(cwd).env("CARGO_TERM_COLOR", "always");
        // The console understands colors; runtimes off a terminal need to
        // be told.
        let spec = if self.kind.is_javascript() {
            spec.env("FORCE_COLOR", "1")
        } else {
            spec
        };
        self.env
            .iter()
            .fold(spec, |spec, var| spec.env(&var.name, &var.value))
    }
}

fn js_spec(settings: &JsSettings, runtime: &str) -> process::Spec {
    let interpreter = settings
        .interpreter
        .clone()
        .unwrap_or_else(|| PathBuf::from(runtime));
    process::Spec::new(interpreter)
}

/// Whether `script` names a TypeScript file.
pub(crate) fn is_typescript_file(script: &str) -> bool {
    [".ts", ".tsx", ".mts", ".cts"]
        .iter()
        .any(|ext| script.ends_with(ext))
}

/// The run configurations of one project, as the Run widget and the Edit
/// Configurations dialog show them, and as they are saved.
///
/// - Permanent configurations stay until removed.
/// - Temporary ones come from the gutter and the editor context; the
///   [`TEMPORARY_LIMIT`] most recent are kept, as IntelliJ keeps them.
/// - One configuration, by name, is selected.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunConfigurations {
    #[serde(default, rename = "configuration")]
    permanent: Vec<RunConfiguration>,
    #[serde(default)]
    temporary: Vec<RunConfiguration>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    selected: Option<String>,
    /// Whether the Cargo configurations were detected once; detection does
    /// not bring back the ones the user removed.
    #[serde(default)]
    detected: bool,
}

impl RunConfigurations {
    /// An empty list.
    pub fn new() -> Self {
        Self::default()
    }

    /// Permanent configurations, then temporary ones.
    pub fn all(&self) -> impl Iterator<Item = &RunConfiguration> {
        self.permanent.iter().chain(&self.temporary)
    }

    /// The permanent configurations.
    pub fn permanent(&self) -> &[RunConfiguration] {
        &self.permanent
    }

    /// The temporary configurations, oldest first.
    pub fn temporary(&self) -> &[RunConfiguration] {
        &self.temporary
    }

    /// The configuration called `name`.
    pub fn get(&self, name: &str) -> Option<&RunConfiguration> {
        self.all().find(|config| config.name == name)
    }

    /// Whether `name` is a temporary configuration.
    pub fn is_temporary(&self, name: &str) -> bool {
        self.temporary.iter().any(|config| config.name == name)
    }

    /// The selected configuration.
    pub fn selected(&self) -> Option<&RunConfiguration> {
        self.selected.as_deref().and_then(|name| self.get(name))
    }

    /// Selects the configuration called `name`; `false` when there is none.
    pub fn select(&mut self, name: &str) -> bool {
        let exists = self.get(name).is_some();
        if exists {
            self.selected = Some(name.to_owned());
        }
        exists
    }

    /// Adds or replaces (by name) a permanent configuration. A temporary
    /// one of the same name becomes permanent.
    pub fn add(&mut self, config: RunConfiguration) {
        self.temporary.retain(|other| other.name != config.name);
        match self
            .permanent
            .iter_mut()
            .find(|other| other.name == config.name)
        {
            Some(slot) => *slot = config,
            None => self.permanent.push(config),
        }
        self.ensure_selection();
    }

    /// Removes the configuration called `name`.
    pub fn remove(&mut self, name: &str) {
        self.permanent.retain(|config| config.name != name);
        self.temporary.retain(|config| config.name != name);
        if self.selected.as_deref() == Some(name) {
            self.selected = None;
        }
        self.ensure_selection();
    }

    /// Replaces the permanent configurations, as the Edit Configurations
    /// dialog applies its edits, keeping the selection when it survives.
    pub fn set_permanent(&mut self, configs: Vec<RunConfiguration>) {
        self.temporary
            .retain(|temporary| !configs.iter().any(|config| config.name == temporary.name));
        self.permanent = configs;
        if self.selected().is_none() {
            self.selected = None;
        }
        self.ensure_selection();
    }

    /// The configuration a context run uses: an existing one that runs the
    /// same thing, or `config` added as a temporary configuration. It
    /// becomes the selected one. Returns the name of the configuration.
    pub fn use_temporary(&mut self, config: RunConfiguration) -> String {
        let existing = self
            .all()
            .find(|other| other.runs_same_as(&config))
            .map(|other| other.name.clone());
        if let Some(name) = existing {
            // A temporary one moves to the most recent end.
            if let Some(ix) = self.temporary.iter().position(|other| other.name == name) {
                let config = self.temporary.remove(ix);
                self.temporary.push(config);
            }
            self.selected = Some(name.clone());
            return name;
        }
        let name = self.unique_name(&config.name);
        self.temporary.push(RunConfiguration {
            name: name.clone(),
            ..config
        });
        while self.temporary.len() > TEMPORARY_LIMIT {
            self.temporary.remove(0);
        }
        self.selected = Some(name.clone());
        name
    }

    /// Adds the detected configurations the first time only.
    pub fn add_detected(&mut self, configs: impl IntoIterator<Item = RunConfiguration>) -> bool {
        if self.detected {
            return false;
        }
        self.detected = true;
        for config in configs {
            if self.get(&config.name).is_none() {
                self.permanent.push(config);
            }
        }
        self.ensure_selection();
        true
    }

    /// `name`, or `name (2)` and so on when taken.
    pub fn unique_name(&self, name: &str) -> String {
        if self.get(name).is_none() {
            return name.to_owned();
        }
        (2..)
            .map(|n| format!("{name} ({n})"))
            .find(|candidate| self.get(candidate).is_none())
            .expect("an unused name")
    }

    fn ensure_selection(&mut self) {
        if self.selected().is_none() {
            let first = self.all().next().map(|config| config.name.clone());
            self.selected = first;
        }
    }

    /// Reads the list saved at `file`; empty when there is none.
    pub fn load(file: &Path) -> Result<Self> {
        match std::fs::read_to_string(file) {
            Ok(text) => {
                toml::from_str(&text).with_context(|| format!("parsing {}", file.display()))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error).with_context(|| format!("reading {}", file.display())),
        }
    }

    /// Writes the list to `file`.
    pub fn save(&self, file: &Path) -> Result<()> {
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        let text = toml::to_string(self).context("serializing the run configurations")?;
        std::fs::write(file, text).with_context(|| format!("writing {}", file.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_config() -> RunConfiguration {
        RunConfiguration::cargo(
            "Test tests::adds",
            CargoSettings::new(CargoCommand::Test)
                .package("inventory")
                .target(CargoTarget::Bin("inventory".into()))
                .test_filter("tests::adds", true),
        )
        .env("RUST_LOG", "debug")
        .working_dir("sub")
    }

    #[test]
    fn cargo_command_lines() {
        let config = test_config();
        let spec = config.spec(Path::new("/p"));
        assert_eq!(
            spec.display(),
            "cargo test --package inventory --bin inventory -- tests::adds --exact"
        );
        assert_eq!(spec.cwd.as_deref(), Some(Path::new("/p/sub")));
        assert!(
            spec.env
                .contains(&("CARGO_TERM_COLOR".into(), "always".into()))
        );
        assert!(spec.env.contains(&("RUST_LOG".into(), "debug".into())));
        let shell = RunConfiguration::shell("s", ShellSettings::new("echo hi"));
        assert_eq!(
            shell.spec(Path::new("/p")).display(),
            "/bin/sh -c \"echo hi\""
        );
    }

    #[test]
    fn persistence_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("nested/run.toml");
        let mut list = RunConfigurations::new();
        list.add(RunConfiguration::cargo(
            "Run inventory",
            CargoSettings::new(CargoCommand::Run).package("inventory"),
        ));
        list.add(RunConfiguration::shell(
            "Hello",
            ShellSettings::new("echo hello"),
        ));
        list.use_temporary(test_config());
        list.add_detected([]);
        list.save(&file).unwrap();
        let loaded = RunConfigurations::load(&file).unwrap();
        assert_eq!(loaded, list);
        assert_eq!(loaded.selected().unwrap().name, "Test tests::adds");
        assert!(loaded.is_temporary("Test tests::adds"));
        assert_eq!(
            RunConfigurations::load(&dir.path().join("missing.toml")).unwrap(),
            RunConfigurations::new()
        );
    }

    #[test]
    fn temporary_configurations_are_reused_and_capped() {
        let mut list = RunConfigurations::new();
        let first = list.use_temporary(test_config());
        assert_eq!(list.use_temporary(test_config()), first);
        assert_eq!(list.temporary().len(), 1);
        for n in 0..TEMPORARY_LIMIT + 2 {
            list.use_temporary(RunConfiguration::shell(
                format!("s{n}"),
                ShellSettings::new(format!("echo {n}")),
            ));
        }
        assert_eq!(list.temporary().len(), TEMPORARY_LIMIT);
        assert!(list.get(&first).is_none());
        assert_eq!(
            list.selected().unwrap().name,
            format!("s{}", TEMPORARY_LIMIT + 1)
        );
    }

    #[test]
    fn detection_runs_once() {
        let mut list = RunConfigurations::new();
        let run = RunConfiguration::cargo("Run a", CargoSettings::new(CargoCommand::Run));
        assert!(list.add_detected([run.clone()]));
        assert_eq!(list.selected().unwrap().name, "Run a");
        list.remove("Run a");
        assert!(!list.add_detected([run]));
        assert!(list.selected().is_none());
    }

    #[test]
    fn form_texts_parse_back() {
        let target = CargoTarget::Example("demo".into());
        assert_eq!(CargoTarget::parse(&target.display()), Some(target));
        assert_eq!(CargoTarget::parse("lib"), Some(CargoTarget::Lib));
        assert_eq!(CargoTarget::parse(""), None);
        let env = vec![EnvVar::new("A", "1"), EnvVar::new("B", "x=y")];
        assert_eq!(parse_env(&env_display(&env)), env);
        assert_eq!(CargoCommand::parse(" test "), Some(CargoCommand::Test));
    }
}
