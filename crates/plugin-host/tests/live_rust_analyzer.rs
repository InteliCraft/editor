//! The real download: the lang-rust sample, on a machine without
//! rust-analyzer, fetches the latest release from GitHub through the host
//! and registers it as the Rust language server. Needs the network, so it
//! is ignored by default:
//!
//!     cargo test -p plugin-host --test live_rust_analyzer -- --ignored
//!
//! Kept in its own test binary because it narrows `PATH` for the whole
//! process, so that rust-analyzer is not found.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::{AppContext as _, TestAppContext};
use plugin_host::{
    InMemoryEditorHost, PluginHostConfig, PluginManager, PluginStatus, RecordingLanguageHost,
};

const WASM_TARGET: &str = "wasm32-wasip2";
const TIMEOUT: Duration = Duration::from_secs(300);

fn plugins_workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins")
}

#[gpui_kit::test]
#[ignore = "needs the network and GitHub's rust-analyzer releases"]
fn lang_rust_downloads_rust_analyzer_from_github(cx: &mut TestAppContext) {
    if !cfg!(any(target_os = "linux", target_os = "macos")) {
        eprintln!("SKIPPED: the plugin offers rust-analyzer downloads on Linux and macOS only");
        return;
    }
    cx.executor().allow_parking();

    // Build the plugin before narrowing PATH: cargo needs the real one.
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let status = Command::new(cargo)
        .args(["build", "--release", "--target", WASM_TARGET])
        .args(["--package", "lang-rust", "--manifest-path"])
        .arg(plugins_workspace().join("Cargo.toml"))
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("CARGO_BUILD_TARGET")
        .status()
        .expect("cannot run cargo");
    assert!(status.success(), "building lang-rust failed");
    let component = plugins_workspace()
        .join("target")
        .join(WASM_TARGET)
        .join("release/lang_rust.wasm");

    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let plugins_dir = base.join("plugins");
    let data_dir = base.join("data");
    plugin_pack::testing::sample_package("lang-rust", Some(&component), &[])
        .expect("the lang-rust package")
        .write_dir(&plugins_dir.join("lang-rust"))
        .unwrap();

    // A PATH with `uname` and nothing else: rust-analyzer is "not installed".
    let bin = base.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let uname = ["/usr/bin/uname", "/bin/uname"]
        .into_iter()
        .find(|path| Path::new(path).exists())
        .expect("uname");
    std::os::unix::fs::symlink(uname, bin.join("uname")).unwrap();
    // SAFETY: this binary runs this one test, and sets PATH before any
    // plugin thread starts.
    unsafe { std::env::set_var("PATH", &bin) };

    let config = PluginHostConfig::new()
        .with_plugins_dir(&plugins_dir)
        .with_data_dir(&data_dir)
        .with_state_file(base.join("plugin-state.toml"))
        .with_process_granted("lang-rust")
        .with_downloads_granted("lang-rust");
    let language = Rc::new(RecordingLanguageHost::new());
    cx.update(actions::init);
    let manager = cx.new(|cx| {
        let mut manager = PluginManager::new(config, cx);
        manager.set_editor_host(Rc::new(InMemoryEditorHost::new()));
        manager.set_language_host(language.clone());
        manager.discover(cx);
        manager
    });
    manager
        .update(cx, |manager, cx| manager.enable("lang-rust", cx))
        .unwrap();

    // While the download runs the plugin registers nothing; when it ends it
    // registers the downloaded file.
    let started = Instant::now();
    let mut saw_download = false;
    let command = loop {
        cx.run_until_parked();
        let status = manager.read_with(cx, |manager, _| {
            saw_download |= manager.downloads().count() > 0;
            manager
                .plugin("lang-rust")
                .map(|plugin| plugin.status().clone())
        });
        if let Some(PluginStatus::Failed(reason)) = status {
            panic!("lang-rust failed: {reason}");
        }
        if let Some(server) = language.lsp_servers().first() {
            break server.command().to_string();
        }
        assert!(
            started.elapsed() < TIMEOUT,
            "no language server after {TIMEOUT:?}"
        );
        std::thread::sleep(Duration::from_millis(200));
    };
    eprintln!("registered {command} after {:?}", started.elapsed());

    assert!(saw_download, "the host never showed a download");
    let expected = data_dir.join("lang-rust/rust-analyzer/rust-analyzer");
    assert_eq!(
        Path::new(&command),
        expected,
        "the downloaded file is the server"
    );
    let output = Command::new(&expected)
        .arg("--version")
        .output()
        .expect("the downloaded rust-analyzer runs");
    let version = String::from_utf8_lossy(&output.stdout);
    eprintln!("{}", version.trim());
    assert!(output.status.success() && version.starts_with("rust-analyzer "));
}
