//! Where children run. Natively they run as asked, with the login shell's
//! toolchain variables ([`crate::host_env`]) added. Inside a Flatpak they
//! run on the host, because the user's shell, compilers, language servers
//! and git live there: piped children through `flatpak-spawn --host`, and
//! pty children through the bundled `host-spawn`, which gives the host
//! process a real controlling terminal (job control, resizing).

use std::{
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
    sync::OnceLock,
};

use crate::Spec;

/// The sandbox Intelicraft runs in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sandbox {
    None,
    Flatpak,
}

/// The sandbox of this process, detected once.
pub fn sandbox() -> Sandbox {
    static SANDBOX: OnceLock<Sandbox> = OnceLock::new();
    *SANDBOX.get_or_init(|| detect(Path::new("/.flatpak-info")))
}

fn detect(flatpak_info: &Path) -> Sandbox {
    if flatpak_info.exists() {
        Sandbox::Flatpak
    } else {
        Sandbox::None
    }
}

/// From the Flatpak runtime. By full path, because the child's `PATH` is the
/// host's.
pub(crate) const FLATPAK_SPAWN: &str = "/usr/bin/flatpak-spawn";
/// Bundled by the manifest (`packaging/flatpak/`).
pub(crate) const HOST_SPAWN: &str = "/app/bin/host-spawn";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Piped,
    Pty,
}

/// The command line that really starts a [`Spec`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Invocation {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    /// Set on the started process, after `env_remove`.
    pub env: Vec<(OsString, OsString)>,
    pub env_remove: Vec<OsString>,
    pub cwd: Option<PathBuf>,
}

/// What the AppImage runtime sets for the app itself. Children must not
/// inherit them: another AppImage started from the IDE's terminal would
/// take the IDE's for its own.
pub(crate) const APPIMAGE_VARS: [&str; 4] = ["APPDIR", "APPIMAGE", "ARGV0", "OWD"];

/// How to start `spec` in `sandbox`, adding `host_env` (the login shell's
/// variables) under the spec's own and removing `strip` from what the
/// child inherits.
pub(crate) fn invocation(
    spec: &Spec,
    kind: Kind,
    sandbox: Sandbox,
    host_env: &[(OsString, OsString)],
    strip: &[&str],
) -> Invocation {
    let env: Vec<(OsString, OsString)> = host_env
        .iter()
        .filter(|(key, _)| {
            !spec.env_remove.contains(key) && !spec.env.iter().any(|(own, _)| own == key)
        })
        .chain(&spec.env)
        .cloned()
        .collect();
    match (sandbox, kind) {
        (Sandbox::None, _) => Invocation {
            program: spec.program.clone(),
            args: spec.args.clone(),
            env_remove: spec
                .env_remove
                .iter()
                .cloned()
                .chain(
                    strip
                        .iter()
                        .map(OsString::from)
                        .filter(|key| !env.iter().any(|(set, _)| set == key)),
                )
                .collect(),
            env,
            cwd: spec.cwd.clone(),
        },
        (Sandbox::Flatpak, Kind::Piped) => {
            let mut args: Vec<OsString> = vec!["--host".into(), "--watch-bus".into()];
            if let Some(cwd) = &spec.cwd {
                args.push(joined("--directory=", cwd.as_os_str()));
            }
            for (key, value) in &env {
                let mut arg = joined("--env=", key);
                arg.push("=");
                arg.push(value);
                args.push(arg);
            }
            for key in &spec.env_remove {
                args.push(joined("--unset-env=", key));
            }
            args.push("--".into());
            args.push(spec.program.clone().into_os_string());
            args.extend(spec.args.iter().cloned());
            Invocation {
                program: FLATPAK_SPAWN.into(),
                args,
                ..Invocation::default()
            }
        }
        (Sandbox::Flatpak, Kind::Pty) => {
            // host-spawn passes the variables it is told to name from its
            // own environment, and cannot unset any: `env -u` does that.
            let names = env
                .iter()
                .map(|(key, _)| key.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join(",");
            let mut args: Vec<OsString> = vec!["-pty".into()];
            if let Some(cwd) = &spec.cwd {
                args.push("-cwd".into());
                args.push(cwd.clone().into_os_string());
            }
            args.push("-env".into());
            args.push(names.into());
            args.push("--".into());
            if !spec.env_remove.is_empty() {
                args.push("env".into());
                for key in &spec.env_remove {
                    args.push("-u".into());
                    args.push(key.clone());
                }
                args.push("--".into());
            }
            args.push(spec.program.clone().into_os_string());
            args.extend(spec.args.iter().cloned());
            Invocation {
                program: HOST_SPAWN.into(),
                args,
                env,
                ..Invocation::default()
            }
        }
    }
}

fn joined(prefix: &str, value: &OsStr) -> OsString {
    let mut joined = OsString::from(prefix);
    joined.push(value);
    joined
}

/// Where the sandbox sees a host path: `/usr`, `/etc` and friends sit
/// under `/run/host`; everything else (home, `/opt`, `/mnt`) is shared at
/// the same path with `--filesystem=host`.
pub(crate) fn visible_path(path: &Path, sandbox: Sandbox) -> PathBuf {
    const UNDER_RUN_HOST: [&str; 6] = ["/usr", "/etc", "/bin", "/sbin", "/lib", "/lib64"];
    if sandbox == Sandbox::Flatpak && UNDER_RUN_HOST.iter().any(|prefix| path.starts_with(prefix)) {
        Path::new("/run/host").join(path.strip_prefix("/").unwrap_or(path))
    } else {
        path.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(text: &str) -> OsString {
        text.into()
    }

    fn spec() -> Spec {
        Spec::new("cargo")
            .args(["build", "--release"])
            .env("TERM", "xterm-256color")
            .env_remove("RUSTFLAGS")
            .cwd("/home/me/project")
    }

    fn host_env() -> Vec<(OsString, OsString)> {
        vec![
            (os("PATH"), os("/home/me/.cargo/bin:/usr/bin")),
            (os("TERM"), os("dumb")),
            (os("RUSTFLAGS"), os("-Cfoo")),
        ]
    }

    #[test]
    fn natively_the_login_variables_go_under_the_specs() {
        let run = invocation(&spec(), Kind::Piped, Sandbox::None, &host_env(), &[]);
        assert_eq!(run.program, PathBuf::from("cargo"));
        assert_eq!(run.args, [os("build"), os("--release")]);
        // The spec's TERM wins and its removed RUSTFLAGS stays removed.
        assert_eq!(
            run.env,
            [
                (os("PATH"), os("/home/me/.cargo/bin:/usr/bin")),
                (os("TERM"), os("xterm-256color")),
            ]
        );
        assert_eq!(run.env_remove, [os("RUSTFLAGS")]);
        assert_eq!(run.cwd, Some(PathBuf::from("/home/me/project")));
    }

    #[test]
    fn appimage_variables_are_not_inherited() {
        let spec = Spec::new("sh").env("OWD", "/kept/because/asked");
        let run = invocation(&spec, Kind::Pty, Sandbox::None, &[], &APPIMAGE_VARS);
        assert_eq!(run.env_remove, [os("APPDIR"), os("APPIMAGE"), os("ARGV0")]);
        assert_eq!(run.env, [(os("OWD"), os("/kept/because/asked"))]);
    }

    #[test]
    fn in_flatpak_piped_children_run_through_flatpak_spawn() {
        let run = invocation(&spec(), Kind::Piped, Sandbox::Flatpak, &host_env(), &[]);
        assert_eq!(run.program, PathBuf::from("/usr/bin/flatpak-spawn"));
        assert_eq!(
            run.args,
            [
                "--host",
                "--watch-bus",
                "--directory=/home/me/project",
                "--env=PATH=/home/me/.cargo/bin:/usr/bin",
                "--env=TERM=xterm-256color",
                "--unset-env=RUSTFLAGS",
                "--",
                "cargo",
                "build",
                "--release",
            ]
            .map(os)
        );
        assert!(run.env.is_empty() && run.env_remove.is_empty() && run.cwd.is_none());
    }

    #[test]
    fn in_flatpak_pty_children_run_through_host_spawn() {
        let run = invocation(&spec(), Kind::Pty, Sandbox::Flatpak, &host_env(), &[]);
        assert_eq!(run.program, PathBuf::from("/app/bin/host-spawn"));
        assert_eq!(
            run.args,
            [
                "-pty",
                "-cwd",
                "/home/me/project",
                "-env",
                "PATH,TERM",
                "--",
                "env",
                "-u",
                "RUSTFLAGS",
                "--",
                "cargo",
                "build",
                "--release",
            ]
            .map(os)
        );
        // host-spawn reads the named variables from its own environment.
        assert_eq!(run.env.len(), 2);
        assert_eq!(run.env[1], (os("TERM"), os("xterm-256color")));
    }

    #[test]
    fn host_system_paths_are_under_run_host_in_flatpak() {
        let git = Path::new("/usr/bin/git");
        assert_eq!(visible_path(git, Sandbox::None), git);
        assert_eq!(
            visible_path(git, Sandbox::Flatpak),
            Path::new("/run/host/usr/bin/git")
        );
        let cargo = Path::new("/home/me/.cargo/bin/cargo");
        assert_eq!(visible_path(cargo, Sandbox::Flatpak), cargo);
        // A prefix of a path component is not a match.
        let user = Path::new("/usrlocal/bin/x");
        assert_eq!(visible_path(user, Sandbox::Flatpak), user);
    }

    #[test]
    fn flatpak_is_detected_by_its_info_file() {
        let dir = std::env::temp_dir().join(format!("process-detect-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let info = dir.join(".flatpak-info");
        assert_eq!(detect(&info), Sandbox::None);
        std::fs::write(&info, "[Application]\nname=dev.intelicraft.Intelicraft\n").unwrap();
        assert_eq!(detect(&info), Sandbox::Flatpak);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
