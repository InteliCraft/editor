//! A download the host makes for a plugin shows in the project window's
//! status bar, in the progress slot, with the title the plugin gave it.
//!
//! Uses the `test-probe` sample component, built for `wasm32-wasip2` on
//! first use; without that target the test says so and passes.

use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, TestAppContext};
use intelicraft::{AppOptions, Intelicraft, Storage};
use plugin_host::{PluginHostConfig, PluginStatus};

const WASM_TARGET: &str = "wasm32-wasip2";
const TIMEOUT: Duration = Duration::from_secs(120);

fn plugins_workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins")
}

/// The probe's component, or `None` when the wasm target is not installed.
fn probe_component() -> Option<PathBuf> {
    let libdir = Command::new("rustc")
        .args(["--print", "target-libdir", "--target", WASM_TARGET])
        .output()
        .ok()
        .map(|output| PathBuf::from(String::from_utf8_lossy(&output.stdout).trim()));
    if !libdir.is_some_and(|dir| dir.is_dir()) {
        eprintln!(
            "SKIPPED: the {WASM_TARGET} target is not installed; \
             run `rustup target add {WASM_TARGET}` to run the plugin tests"
        );
        return None;
    }
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let status = Command::new(cargo)
        .args(["build", "--release", "--target", WASM_TARGET])
        .args(["--package", "test-probe", "--manifest-path"])
        .arg(plugins_workspace().join("Cargo.toml"))
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("CARGO_BUILD_TARGET")
        .status()
        .expect("cannot run cargo");
    assert!(status.success(), "building the probe plugin failed");
    Some(
        plugins_workspace()
            .join("target")
            .join(WASM_TARGET)
            .join("release/test_probe.wasm"),
    )
}

/// A server that sends a large file a few bytes at a time until the client
/// hangs up; returns its port.
fn slow_server() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let mut request = [0u8; 4096];
        let _ = stream.read(&mut request);
        let _ = stream.write_all(
            b"HTTP/1.1 200 OK\r\nContent-Length: 100000000\r\nConnection: close\r\n\r\n",
        );
        while stream.write_all(&[0u8; 1024]).is_ok() {
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    port
}

#[gpui_kit::test]
async fn a_plugin_download_shows_in_the_status_bar(cx: &mut TestAppContext) {
    let Some(component) = probe_component() else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let root = base.join("sample");
    std::fs::create_dir_all(&root).unwrap();
    let state = base.join("state");
    // The probe, asking to download from this machine.
    let package = state.join("plugins/test-probe");
    std::fs::create_dir_all(&package).unwrap();
    let manifest =
        std::fs::read_to_string(plugins_workspace().join("test-probe/plugin.toml")).unwrap();
    std::fs::write(
        package.join("plugin.toml"),
        format!("{manifest}\n[[capabilities.download]]\nhost = \"127.0.0.1\"\n"),
    )
    .unwrap();
    std::fs::copy(component, package.join("plugin.wasm")).unwrap();

    cx.executor().allow_parking();
    let config = PluginHostConfig::new()
        .with_plugins_dir(state.join("plugins"))
        .with_state_file(state.join("plugin-state.toml"))
        .with_data_dir(state.join("plugin-data"))
        .with_settings_dir(state.join("plugin-settings"))
        .with_downloads_granted("test-probe");
    let options = AppOptions::in_memory()
        .with_storage(Storage::Dir(state.clone()))
        .with_plugins(config);
    cx.update(|cx| {
        intelicraft::init_foundation(cx).unwrap();
        intelicraft::init(options, cx);
    });
    let manager = cx.read(|cx| Intelicraft::plugins(cx).unwrap().manager().clone());
    let opened = cx.update(|cx| intelicraft::open_project(&root, cx));
    let (window, _workspace) = opened.await.expect("open the project window");
    let session = cx.read(|cx| Intelicraft::session(window, cx).unwrap());

    // Real threads do the work: look again every few milliseconds.
    let deadline = Instant::now() + TIMEOUT;
    let wait = async |cx: &mut TestAppContext,
                      what: &str,
                      done: &mut dyn FnMut(&mut TestAppContext) -> bool| {
        loop {
            cx.run_until_parked();
            if done(cx) {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            let (tick, ticked) = futures::channel::oneshot::channel::<()>();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(20));
                let _ = tick.send(());
            });
            let _ = ticked.await;
        }
    };
    wait(cx, "the probe to start", &mut |cx| {
        manager.read_with(cx, |manager, _| {
            let status = manager.plugin("test-probe").unwrap().status().clone();
            assert!(!matches!(status, PluginStatus::Failed(_)), "{status:?}");
            status == PluginStatus::Active
        })
    })
    .await;
    assert_eq!(
        session.read_with(cx, |session, cx| session.progress_text(cx)),
        None
    );

    let port = slow_server();
    manager.update(cx, |manager, cx| {
        let url = format!("http://127.0.0.1:{port}/big");
        manager
            .set_setting("test-probe", "download-url", Some(url.into()), cx)
            .unwrap();
        manager
            .set_setting("test-probe", "download-dest", Some("big".into()), cx)
            .unwrap();
        assert!(manager.run_plugin_action("test-probe", "probe.download"));
    });
    let mut shown = None;
    wait(cx, "the download in the status bar", &mut |cx| {
        shown = session.read_with(cx, |session, cx| session.progress_text(cx));
        // Once the server's answer is in, the size is known.
        shown.as_ref().is_some_and(|text| text.ends_with('%'))
    })
    .await;
    assert_eq!(shown.unwrap(), "Downloading the probe file 0%");

    // The slot's cancel button cancels it, which clears the slot.
    assert!(session.read_with(cx, |session, cx| session.progress_is_cancellable(cx)));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click(intelicraft::PROGRESS_CANCEL, cx);
    })
    .unwrap();
    wait(cx, "the slot to clear", &mut |cx| {
        session
            .read_with(cx, |session, cx| session.progress_text(cx))
            .is_none()
    })
    .await;
    assert!(!state.join("plugin-data/test-probe/big").exists());
}
