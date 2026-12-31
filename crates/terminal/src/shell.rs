//! What a terminal tab runs: the user's shell, with Ghostty's terminfo and
//! shell integration.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use ghostty_vt::{shell_integration, terminfo};
use gpui_kit::{App, Global};
use process::Spec;

/// What a terminal runs and where.
///
/// ```no_run
/// use terminal::TerminalOptions;
///
/// let options = TerminalOptions::new("/home/me/project").program("/bin/sh");
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TerminalOptions {
    cwd: Option<PathBuf>,
    program: Option<PathBuf>,
    args: Vec<OsString>,
    env: Vec<(OsString, OsString)>,
}

impl TerminalOptions {
    /// The default shell, started in `cwd`.
    pub fn new(cwd: impl Into<PathBuf>) -> Self {
        Self {
            cwd: Some(cwd.into()),
            ..Self::default()
        }
    }

    /// Runs `program` instead of `$SHELL`.
    pub fn program(mut self, program: impl Into<PathBuf>) -> Self {
        self.program = Some(program.into());
        self
    }

    /// Adds an argument for the program.
    pub fn arg(mut self, arg: impl Into<OsString>) -> Self {
        self.args.push(arg.into());
        self
    }

    /// Sets an environment variable of the program.
    pub fn env(mut self, key: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }

    /// Starts in `cwd` instead.
    pub fn with_cwd(mut self, cwd: impl Into<PathBuf>) -> Self {
        self.cwd = Some(cwd.into());
        self
    }

    /// The working directory.
    pub fn cwd(&self) -> Option<&Path> {
        self.cwd.as_deref()
    }

    /// The process to start: the program (or [`default_shell`]) with the
    /// terminal's environment.
    pub(crate) fn spec(&self, cx: &App) -> Spec {
        let program = self
            .program
            .clone()
            .or_else(|| {
                cx.try_global::<ShellOverride>()
                    .map(|shell| shell.0.clone())
            })
            .unwrap_or_else(default_shell);
        self.spec_for(program)
    }

    fn spec_for(&self, program: PathBuf) -> Spec {
        let shell = shell_name(&program);
        let mut spec = Spec::new(&program).args(&self.args);
        if let Some(cwd) = &self.cwd {
            spec = spec.cwd(cwd);
        }
        let lookup = |key: &str| std::env::var_os(key);
        for (key, value) in terminal_env(terminfo::dir().ok().as_deref()) {
            spec = spec.env(key, value);
        }
        // Only a shell started without arguments of its own is integrated.
        if self.args.is_empty()
            && let Ok(resources) = shell_integration::resources_dir()
        {
            let integration = integration(&shell, &resources, &lookup);
            spec = spec.args(&integration.args);
            for (key, value) in integration.env {
                spec = spec.env(key, value);
            }
        }
        for (key, value) in &self.env {
            spec = spec.env(key, value);
        }
        spec
    }
}

/// A shell for every terminal that names none, instead of `$SHELL`. Tests
/// use it to run `/bin/sh`.
struct ShellOverride(PathBuf);

impl Global for ShellOverride {}

/// Makes every terminal that names no program run `shell` instead of
/// `$SHELL`.
pub fn set_default_shell(shell: impl Into<PathBuf>, cx: &mut App) {
    cx.set_global(ShellOverride(shell.into()));
}

/// The login shell's `$SHELL` (the host's, inside a Flatpak), else
/// `$SHELL`, or `/bin/sh`.
pub fn default_shell() -> PathBuf {
    process::host_env()
        .iter()
        .find(|(key, _)| key == "SHELL")
        .map(|(_, value)| value.clone())
        .or_else(|| std::env::var_os("SHELL"))
        .filter(|shell| !shell.is_empty())
        .map_or_else(|| PathBuf::from("/bin/sh"), PathBuf::from)
}

fn shell_name(program: &Path) -> String {
    program
        .file_name()
        .map(|name| name.to_string_lossy().trim_start_matches('-').to_string())
        .unwrap_or_default()
}

/// `TERM` and friends. With Ghostty's terminfo database the terminal is
/// `xterm-ghostty`; without it, `xterm-256color`.
pub(crate) fn terminal_env(terminfo: Option<&Path>) -> Vec<(OsString, OsString)> {
    let mut env: Vec<(OsString, OsString)> = Vec::new();
    match terminfo {
        Some(dir) => {
            env.push(("TERM".into(), terminfo::TERM.into()));
            env.push(("TERMINFO".into(), dir.into()));
        }
        None => env.push(("TERM".into(), "xterm-256color".into())),
    }
    env.push(("COLORTERM".into(), "truecolor".into()));
    env.push(("TERM_PROGRAM".into(), "Intelicraft".into()));
    env.push((
        "TERM_PROGRAM_VERSION".into(),
        env!("CARGO_PKG_VERSION").into(),
    ));
    env
}

/// Extra arguments and environment that load Ghostty's shell integration.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Integration {
    pub(crate) args: Vec<OsString>,
    pub(crate) env: Vec<(OsString, OsString)>,
}

/// How Ghostty injects its integration into `shell` (bash, zsh or fish;
/// `src/termio/shell_integration.zig` upstream). `resources` is
/// `GHOSTTY_RESOURCES_DIR`; `lookup` reads the parent environment.
pub(crate) fn integration(
    shell: &str,
    resources: &Path,
    lookup: &dyn Fn(&str) -> Option<OsString>,
) -> Integration {
    let scripts = resources.join("shell-integration");
    let mut result = Integration::default();
    let mut set = |key: &str, value: OsString| result.env.push((key.into(), value));
    match shell {
        "bash" => {
            // Bash in POSIX mode sources `$ENV`; the script undoes the mode
            // and sources the usual startup files itself.
            if let Some(env) = lookup("ENV") {
                set("GHOSTTY_BASH_ENV", env);
            }
            set("ENV", scripts.join("bash/ghostty.bash").into());
            set("GHOSTTY_BASH_INJECT", "1".into());
            if lookup("HISTFILE").is_none()
                && let Some(home) = lookup("HOME")
            {
                // POSIX mode would default to `~/.sh_history`.
                set("HISTFILE", Path::new(&home).join(".bash_history").into());
                set("GHOSTTY_BASH_UNEXPORT_HISTFILE", "1".into());
            }
            result.args.push("--posix".into());
        }
        "zsh" => {
            if let Some(zdotdir) = lookup("ZDOTDIR") {
                set("GHOSTTY_ZSH_ZDOTDIR", zdotdir);
            }
            set("ZDOTDIR", scripts.join("zsh").into());
        }
        "fish" => {
            let mut dirs = OsString::from(&scripts);
            dirs.push(":");
            dirs.push(
                lookup("XDG_DATA_DIRS")
                    .filter(|dirs| !dirs.is_empty())
                    .unwrap_or_else(|| "/usr/local/share:/usr/share".into()),
            );
            set("XDG_DATA_DIRS", dirs);
            set("GHOSTTY_SHELL_INTEGRATION_XDG_DIR", scripts.into());
        }
        _ => return result,
    }
    result
        .env
        .push(("GHOSTTY_RESOURCES_DIR".into(), resources.into()));
    // Prompt marks (always on) and window titles; the cursor shape and the
    // sudo wrapper stay the user's.
    result
        .env
        .push(("GHOSTTY_SHELL_FEATURES".into(), "title".into()));
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value<'a>(env: &'a [(OsString, OsString)], key: &str) -> Option<&'a str> {
        env.iter()
            .find(|(name, _)| name == key)
            .and_then(|(_, value)| value.to_str())
    }

    #[test]
    fn term_falls_back_without_terminfo() {
        let with = terminal_env(Some(Path::new("/cache/terminfo")));
        assert_eq!(value(&with, "TERM"), Some("xterm-ghostty"));
        assert_eq!(value(&with, "TERMINFO"), Some("/cache/terminfo"));
        assert_eq!(value(&with, "COLORTERM"), Some("truecolor"));
        assert_eq!(value(&with, "TERM_PROGRAM"), Some("Intelicraft"));
        let without = terminal_env(None);
        assert_eq!(value(&without, "TERM"), Some("xterm-256color"));
        assert_eq!(value(&without, "TERMINFO"), None);
    }

    #[test]
    fn integration_per_shell() {
        let resources = Path::new("/res");
        let lookup = |key: &str| match key {
            "HOME" => Some(OsString::from("/home/me")),
            "ZDOTDIR" => Some(OsString::from("/home/me/.zsh")),
            _ => None,
        };
        let bash = integration("bash", resources, &lookup);
        assert_eq!(bash.args, ["--posix"]);
        assert_eq!(
            value(&bash.env, "ENV"),
            Some("/res/shell-integration/bash/ghostty.bash")
        );
        assert_eq!(value(&bash.env, "GHOSTTY_BASH_INJECT"), Some("1"));
        assert_eq!(value(&bash.env, "HISTFILE"), Some("/home/me/.bash_history"));

        let zsh = integration("zsh", resources, &lookup);
        assert!(zsh.args.is_empty());
        assert_eq!(
            value(&zsh.env, "ZDOTDIR"),
            Some("/res/shell-integration/zsh")
        );
        assert_eq!(
            value(&zsh.env, "GHOSTTY_ZSH_ZDOTDIR"),
            Some("/home/me/.zsh")
        );

        let fish = integration("fish", resources, &lookup);
        assert_eq!(
            value(&fish.env, "XDG_DATA_DIRS"),
            Some("/res/shell-integration:/usr/local/share:/usr/share")
        );
        assert_eq!(value(&fish.env, "GHOSTTY_RESOURCES_DIR"), Some("/res"));

        assert_eq!(
            integration("sh", resources, &lookup),
            Integration::default()
        );
        assert_eq!(shell_name(Path::new("/usr/bin/-zsh")), "zsh");
    }

    /// Starts the machine's own shell with the integration and prints what
    /// it reports. Run by hand: `cargo test -p terminal user_shell -- --ignored --nocapture`.
    #[test]
    #[ignore = "depends on the machine's shell and its startup files"]
    fn user_shell_reports_prompt_and_directory() {
        use crate::core::{Colors, Kind};
        use crate::engine::{Command, Engine, EngineEvent, Launch};
        let spec = TerminalOptions::new(std::env::temp_dir()).spec_for(default_shell());
        println!("{}", spec.display());
        let engine = Engine::spawn(Launch {
            spec: Some(spec),
            kind: Kind::Terminal,
            cols: 80,
            rows: 10,
            colors: Colors::test(),
        });
        engine.send(Command::Write(b"echo integr''ated\r".to_vec()));
        let events = engine.events();
        let frame = smol::block_on(smol::future::or(
            async {
                loop {
                    if let Some(frame) = engine.take_frame()
                        && frame.text().contains("\nintegrated\n")
                        && frame.at_prompt
                    {
                        break Some(frame);
                    }
                    if !matches!(
                        events.recv().await,
                        Ok(EngineEvent::Frame | EngineEvent::Bell)
                    ) {
                        break engine.take_frame();
                    }
                }
            },
            async {
                smol::Timer::after(std::time::Duration::from_secs(10)).await;
                engine.take_frame()
            },
        ))
        .expect("a frame");
        println!(
            "title={:?} pwd={:?} at_prompt={}\n{}",
            frame.title,
            frame.pwd,
            frame.at_prompt,
            frame.text()
        );
        assert!(frame.at_prompt, "the shell marks its prompt (OSC 133)");
        assert!(
            !frame.pwd.is_empty(),
            "the shell reports its directory (OSC 7)"
        );
    }
}
