//! The `intelicraft` binary: parses the command line and starts the
//! application composed in the library.

mod mcp;

use std::path::PathBuf;

use gpui_kit::TaskExt as _;
use intelicraft::AppOptions;

const USAGE: &str = "\
usage: intelicraft [OPTIONS] [PATH]

Opens the folder PATH as a project. Without PATH, shows the Welcome screen.

options:
      --mcp                serve read-only IDE metadata over stdio when enabled
      --plugins-dev <DIR>  also load the plugin package in DIR (repeatable);
                           the INTELICRAFT_PLUGINS_DEV variable lists more
  -h, --help               print this help
  -V, --version            print the version

environment (AppImage only):
  INTELICRAFT_NO_SETTLE=1   do not move the AppImage to ~/Applications
  INTELICRAFT_NO_UPDATES=1  do not look for updates";

/// The command line.
#[derive(Debug, Default, PartialEq, Eq)]
struct Args {
    project: Option<PathBuf>,
    plugin_dev_dirs: Vec<PathBuf>,
}

/// What the command line asks for.
#[derive(Debug, PartialEq, Eq)]
enum Command {
    Mcp,
    Run(Args),
    Help,
    Version,
}

fn parse_args(args: impl IntoIterator<Item = std::ffi::OsString>) -> Result<Command, String> {
    let mut parsed = Args::default();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--mcp") => return Ok(Command::Mcp),
            Some("-h" | "--help") => return Ok(Command::Help),
            Some("-V" | "--version") => return Ok(Command::Version),
            Some("--plugins-dev") => {
                let dir = args.next().ok_or("--plugins-dev needs a directory")?;
                parsed.plugin_dev_dirs.push(dir.into());
            }
            Some(flag) if flag.starts_with('-') && flag.len() > 1 => {
                return Err(format!("unknown option {flag}"));
            }
            _ if parsed.project.is_some() => {
                return Err("only one project path can be given".to_owned());
            }
            _ => parsed.project = Some(arg.into()),
        }
    }
    Ok(Command::Run(parsed))
}

fn main() {
    let args = match parse_args(std::env::args_os().skip(1)) {
        Ok(Command::Run(args)) => args,
        Ok(Command::Mcp) => {
            if let Err(error) = mcp::run() {
                eprintln!("intelicraft: {error}");
                std::process::exit(1);
            }
            return;
        }
        Ok(Command::Help) => {
            println!("{USAGE}");
            return;
        }
        Ok(Command::Version) => {
            println!("intelicraft {}", env!("CARGO_PKG_VERSION"));
            return;
        }
        Err(error) => {
            eprintln!("intelicraft: {error}\n{USAGE}");
            std::process::exit(2);
        }
    };

    // A freshly downloaded AppImage moves to ~/Applications and goes on as
    // that copy; this only returns when there was nothing to do, or when
    // it could not be done.
    if let Err(error) = self_update::settle(env!("CARGO_PKG_VERSION"), std::env::args_os().skip(1))
    {
        eprintln!("intelicraft: staying where it was started: {error:#}");
    }

    // Started from the desktop menu (or in a Flatpak), the shell rc files'
    // PATH is missing: read it from the login shell while the window opens.
    if process::login_env_wanted(std::io::IsTerminal::is_terminal(&std::io::stdin())) {
        process::start_login_env_capture();
    }

    let mut options = AppOptions::for_user();
    let from_env = std::env::var_os("INTELICRAFT_PLUGINS_DEV");
    let env_dirs = from_env
        .iter()
        .flat_map(std::env::split_paths)
        .filter(|dir| !dir.as_os_str().is_empty());
    for dir in env_dirs.chain(args.plugin_dev_dirs) {
        options = options.with_plugin_dev_dir(dir);
    }

    gpui_kit::application()
        .with_assets(ij_assets::IjAssets)
        .run(move |cx| {
            if let Err(error) = intelicraft::init_foundation(cx) {
                eprintln!("intelicraft: failed to initialize: {error:#}");
                cx.quit();
                return;
            }
            // `INTELICRAFT_TRACE_KEYS=1` (or Advanced Settings) prints
            // each keystroke and the action it ran; see `settings_sync`.
            intelicraft::init(options, cx);

            // Closing the last window ends the application.
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            match args.project {
                Some(root) => intelicraft::open_project(root, cx).detach_and_log_err(cx),
                None => intelicraft::open_welcome(cx).detach_and_log_err(cx),
            }
        });
    // The windows are closed: an AppImage's downloaded update takes its
    // place for the next launch.
    intelicraft::install_update_on_exit();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Command, String> {
        parse_args(args.iter().map(Into::into))
    }

    #[test]
    fn no_arguments_show_the_welcome_screen() {
        assert_eq!(parse(&[]), Ok(Command::Run(Args::default())));
    }

    #[test]
    fn a_path_opens_a_project() {
        assert_eq!(
            parse(&["--plugins-dev", "/dev/hello", "/work/app"]),
            Ok(Command::Run(Args {
                project: Some("/work/app".into()),
                plugin_dev_dirs: vec!["/dev/hello".into()],
            }))
        );
    }

    #[test]
    fn bad_arguments_are_reported() {
        assert!(parse(&["--plugins-dev"]).is_err());
        assert!(parse(&["--frobnicate"]).is_err());
        assert!(parse(&["/a", "/b"]).is_err());
        assert_eq!(parse(&["--help"]), Ok(Command::Help));
        assert_eq!(parse(&["-V"]), Ok(Command::Version));
    }
}
