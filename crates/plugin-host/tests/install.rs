//! Installing, updating and uninstalling packages without a restart, and
//! the decisions kept in `plugin-state.toml`.
//!
//! Most packages here carry a placeholder component: these tests are about
//! the files and the saved state, and such a plugin fails to start, which
//! is enough to tell "started" from "left disabled". The test that loads a
//! real component skips when the sample plugins cannot be built.

use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::OnceLock,
    time::Duration,
};

use futures::{FutureExt as _, StreamExt as _, channel::mpsc::UnboundedReceiver};
use gpui_kit::{AppContext as _, Entity, TestAppContext};
use plugin_host::testing::{manifest, package_zip, sha256_hex, write_file, zip_bytes};
use plugin_host::{
    ExpectedDigest, InstallError, PermissionGrant, PluginError, PluginEvent, PluginHostConfig,
    PluginManager, PluginStatus, STAGING_DIR_NAME, stage_dir, stage_zip,
};

const PLACEHOLDER: &[u8] = b"not a component";
const PROCESS: &str = "[capabilities]\nprocess = true\n";

struct Fixture {
    _tmp: tempfile::TempDir,
    plugins_dir: PathBuf,
    state_file: PathBuf,
    downloads: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let plugins_dir = tmp.path().join("plugins");
        let downloads = tmp.path().join("downloads");
        std::fs::create_dir_all(&plugins_dir).unwrap();
        std::fs::create_dir_all(&downloads).unwrap();
        Self {
            state_file: tmp.path().join("config").join("plugin-state.toml"),
            plugins_dir,
            downloads,
            _tmp: tmp,
        }
    }

    fn config(&self) -> PluginHostConfig {
        PluginHostConfig::new()
            .with_plugins_dir(&self.plugins_dir)
            .with_state_file(&self.state_file)
    }

    fn manager(&self, cx: &mut TestAppContext) -> Entity<PluginManager> {
        cx.update(|cx| {
            actions::init(cx);
            cx.new(|cx| PluginManager::new(self.config(), cx))
        })
    }

    fn zip(&self, name: &str, bytes: &[u8]) -> PathBuf {
        write_file(&self.downloads, name, bytes)
    }

    /// Stages and installs a package from `bytes`.
    fn install(
        &self,
        manager: &Entity<PluginManager>,
        bytes: &[u8],
        cx: &mut TestAppContext,
    ) -> plugin_host::InstallOutcome {
        let archive = self.zip("package.zip", bytes);
        let staged = stage_zip(&archive, &self.plugins_dir, None, None).unwrap();
        let outcome = manager
            .update(cx, |manager, cx| manager.install(staged, cx))
            .unwrap();
        cx.run_until_parked();
        outcome
    }

    fn staging_is_empty(&self) -> bool {
        let staging = self.plugins_dir.join(STAGING_DIR_NAME);
        std::fs::read_dir(&staging).map_or(true, |mut entries| entries.next().is_none())
    }
}

fn status(manager: &Entity<PluginManager>, id: &str, cx: &mut TestAppContext) -> PluginStatus {
    manager.read_with(cx, |manager, _| {
        manager.plugin(id).unwrap().status().clone()
    })
}

#[gpui_kit::test]
fn install_update_and_uninstall_from_zip(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let fixture = Fixture::new();
    let manager = fixture.manager(cx);

    let v1 = package_zip("hello", "1.0.0", "", PLACEHOLDER, &[("old.txt", b"v1")]);
    let outcome = fixture.install(&manager, &v1, cx);
    assert_eq!(outcome.plugin_id().as_ref(), "hello");
    assert_eq!(outcome.previous_version(), None);
    assert_eq!(outcome.permission(), None);
    let package = fixture.plugins_dir.join("hello");
    assert!(package.join("plugin.toml").is_file());
    assert!(package.join("old.txt").is_file());
    manager.read_with(cx, |manager, _| {
        assert!(manager.is_installed("hello"));
        assert_eq!(
            manager
                .plugin("hello")
                .unwrap()
                .manifest()
                .version()
                .to_string(),
            "1.0.0"
        );
    });
    // Started without a restart (the placeholder then fails to compile).
    assert_ne!(status(&manager, "hello", cx), PluginStatus::Disabled);

    let v2 = package_zip("hello", "2.0.0", "", PLACEHOLDER, &[("new.txt", b"v2")]);
    let outcome = fixture.install(&manager, &v2, cx);
    assert_eq!(
        outcome
            .previous_version()
            .map(ToString::to_string)
            .as_deref(),
        Some("1.0.0")
    );
    assert!(
        !package.join("old.txt").exists(),
        "the old version's files are gone"
    );
    assert!(package.join("new.txt").is_file());
    manager.read_with(cx, |manager, _| {
        assert_eq!(
            manager
                .plugin("hello")
                .unwrap()
                .manifest()
                .version()
                .to_string(),
            "2.0.0"
        );
        assert_eq!(manager.plugins().count(), 1);
    });
    assert!(fixture.staging_is_empty());

    manager
        .update(cx, |manager, cx| manager.uninstall("hello", cx))
        .unwrap();
    assert!(!package.exists());
    assert!(manager.read_with(cx, |manager, _| manager.plugin("hello").is_none()));
    assert!(fixture.staging_is_empty());
    assert_eq!(
        manager.update(cx, |manager, cx| manager.uninstall("hello", cx)),
        Err(PluginError::UnknownPlugin("hello".into()))
    );
}

#[gpui_kit::test]
fn development_packages_cannot_be_uninstalled(cx: &mut TestAppContext) {
    let fixture = Fixture::new();
    let dev = fixture.downloads.join("dev");
    std::fs::create_dir_all(&dev).unwrap();
    std::fs::write(dev.join("plugin.toml"), manifest("dev", "0.1.0", "")).unwrap();
    std::fs::write(dev.join("plugin.wasm"), PLACEHOLDER).unwrap();
    let manager = cx.update(|cx| {
        actions::init(cx);
        cx.new(|cx| PluginManager::new(fixture.config().with_dev_dir(&dev), cx))
    });
    manager.update(cx, |manager, cx| manager.discover(cx));
    assert_eq!(
        manager.update(cx, |manager, cx| manager.uninstall("dev", cx)),
        Err(PluginError::NotInstalled("dev".into()))
    );
    assert!(dev.join("plugin.toml").is_file());

    // A directory installs as a copy ("Install Plugin from Disk…" on a
    // dev build).
    let staged = stage_dir(&dev, &fixture.plugins_dir).unwrap();
    assert_eq!(staged.manifest().id(), "dev");
}

#[test]
fn size_and_digest_mismatches_are_rejected() {
    let fixture = Fixture::new();
    let bytes = package_zip("hello", "1.0.0", "", PLACEHOLDER, &[]);
    let archive = fixture.zip("hello.zip", &bytes);
    let digest = sha256_hex(&bytes);

    let wrong_size = ExpectedDigest::new(bytes.len() as u64 + 1, digest.clone());
    assert!(matches!(
        stage_zip(&archive, &fixture.plugins_dir, Some(&wrong_size), None),
        Err(InstallError::SizeMismatch { .. })
    ));
    let wrong_digest = ExpectedDigest::new(bytes.len() as u64, "00".repeat(32));
    assert!(matches!(
        stage_zip(&archive, &fixture.plugins_dir, Some(&wrong_digest), None),
        Err(InstallError::DigestMismatch { .. })
    ));
    let right = ExpectedDigest::new(bytes.len() as u64, digest.to_uppercase());
    let staged = stage_zip(&archive, &fixture.plugins_dir, Some(&right), Some("hello")).unwrap();
    assert_eq!(staged.manifest().id(), "hello");
    assert!(matches!(
        stage_zip(&archive, &fixture.plugins_dir, Some(&right), Some("other")),
        Err(InstallError::WrongPlugin { .. })
    ));
    drop(staged);
    assert!(
        fixture.staging_is_empty(),
        "rejected and dropped packages leave nothing"
    );
}

#[test]
fn archives_escaping_the_package_are_rejected() {
    let fixture = Fixture::new();
    let manifest = manifest("evil", "1.0.0", "");
    for name in ["../evil.txt", "queries/../../evil.txt", "/tmp/evil.txt"] {
        let bytes = zip_bytes(&[
            ("plugin.toml", manifest.as_bytes()),
            ("plugin.wasm", PLACEHOLDER),
            (name, b"gotcha"),
        ]);
        let archive = fixture.zip("evil.zip", &bytes);
        assert!(
            matches!(
                stage_zip(&archive, &fixture.plugins_dir, None, None),
                Err(InstallError::UnsafePath(_))
            ),
            "{name} must be rejected"
        );
    }
    assert!(!fixture.plugins_dir.join("evil.txt").exists());
    assert!(
        !fixture
            .plugins_dir
            .parent()
            .unwrap()
            .join("evil.txt")
            .exists()
    );
    assert!(fixture.staging_is_empty());

    let no_manifest = zip_bytes(&[("plugin.wasm", PLACEHOLDER)]);
    let archive = fixture.zip("empty.zip", &no_manifest);
    assert!(matches!(
        stage_zip(&archive, &fixture.plugins_dir, None, None),
        Err(InstallError::Manifest(_))
    ));
    let garbage = fixture.zip("garbage.zip", b"not a zip");
    assert!(matches!(
        stage_zip(&garbage, &fixture.plugins_dir, None, None),
        Err(InstallError::Archive(_))
    ));
}

#[gpui_kit::test]
fn the_enabled_state_survives_a_restart(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let fixture = Fixture::new();
    let manager = fixture.manager(cx);
    fixture.install(
        &manager,
        &package_zip("on", "1.0.0", "", PLACEHOLDER, &[]),
        cx,
    );
    fixture.install(
        &manager,
        &package_zip("off", "1.0.0", "", PLACEHOLDER, &[]),
        cx,
    );
    manager
        .update(cx, |manager, cx| manager.set_enabled("off", false, cx))
        .unwrap();
    assert_eq!(status(&manager, "off", cx), PluginStatus::Disabled);
    drop(manager);

    let state = std::fs::read_to_string(&fixture.state_file).unwrap();
    assert!(state.contains("[plugins.off]"), "{state}");
    assert!(
        !state.contains("[plugins.on]"),
        "enabled is the default: {state}"
    );

    // A new session.
    let manager = fixture.manager(cx);
    manager.update(cx, |manager, cx| manager.start(cx));
    cx.run_until_parked();
    assert_eq!(status(&manager, "off", cx), PluginStatus::Disabled);
    assert_ne!(status(&manager, "on", cx), PluginStatus::Disabled);
    manager.read_with(cx, |manager, _| {
        assert!(!manager.is_enabled_by_user("off"));
        assert!(manager.is_enabled_by_user("on"));
    });

    // An update keeps the user's choice.
    fixture.install(
        &manager,
        &package_zip("off", "1.1.0", "", PLACEHOLDER, &[]),
        cx,
    );
    assert_eq!(status(&manager, "off", cx), PluginStatus::Disabled);
}

#[gpui_kit::test]
fn a_process_grant_persists_and_a_denied_one_stays_denied(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let fixture = Fixture::new();
    let manager = fixture.manager(cx);

    let outcome = fixture.install(
        &manager,
        &package_zip("runner", "1.0.0", PROCESS, PLACEHOLDER, &[]),
        cx,
    );
    let request = outcome.permission().expect("process asks the user").clone();
    assert!(request.capabilities().wants_process());
    assert!(!request.is_update());
    assert!(manager.read_with(cx, |manager, _| manager.needs_permission("runner")));
    manager
        .update(cx, |manager, cx| {
            manager.resolve_permission(&request, true, cx)
        })
        .unwrap();

    let outcome = fixture.install(
        &manager,
        &package_zip("denied", "1.0.0", PROCESS, PLACEHOLDER, &[]),
        cx,
    );
    let request = outcome.permission().unwrap().clone();
    manager
        .update(cx, |manager, cx| {
            manager.resolve_permission(&request, false, cx)
        })
        .unwrap();
    // Denying `process` keeps the plugin running without it.
    assert_ne!(status(&manager, "denied", cx), PluginStatus::Disabled);
    drop(manager);

    let manager = fixture.manager(cx);
    manager.update(cx, |manager, cx| manager.start(cx));
    manager.read_with(cx, |manager, _| {
        assert_eq!(
            manager.process_grant("runner"),
            Some(PermissionGrant::Granted)
        );
        assert_eq!(
            manager.process_grant("denied"),
            Some(PermissionGrant::Denied)
        );
        assert!(!manager.needs_permission("denied"));
    });
    // Updating with the same capabilities asks nothing; the denial stands.
    let outcome = fixture.install(
        &manager,
        &package_zip("denied", "1.0.1", PROCESS, PLACEHOLDER, &[]),
        cx,
    );
    assert_eq!(outcome.permission(), None);
    assert_eq!(
        manager.read_with(cx, |manager, _| manager.process_grant("denied")),
        Some(PermissionGrant::Denied)
    );
}

#[gpui_kit::test]
fn an_update_that_asks_for_more_asks_again(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let fixture = Fixture::new();
    let manager = fixture.manager(cx);
    let outcome = fixture.install(
        &manager,
        &package_zip("grows", "1.0.0", "", PLACEHOLDER, &[]),
        cx,
    );
    assert_eq!(outcome.permission(), None);

    let more = "[[capabilities.fs]]\nroot = \"project\"\naccess = \"read\"\n";
    let outcome = fixture.install(
        &manager,
        &package_zip("grows", "1.1.0", more, PLACEHOLDER, &[]),
        cx,
    );
    let request = outcome
        .permission()
        .expect("a new fs root is asked about")
        .clone();
    assert!(request.is_update());
    assert!(!request.capabilities().wants_process());
    // Denying a capability that cannot be withheld on its own disables the
    // plugin.
    manager
        .update(cx, |manager, cx| {
            manager.resolve_permission(&request, false, cx)
        })
        .unwrap();
    assert_eq!(status(&manager, "grows", cx), PluginStatus::Disabled);
    assert!(!manager.read_with(cx, |manager, _| manager.is_enabled_by_user("grows")));

    let process = format!("{PROCESS}{more}");
    let outcome = fixture.install(
        &manager,
        &package_zip("grows", "1.2.0", &process, PLACEHOLDER, &[]),
        cx,
    );
    assert!(outcome.permission().unwrap().capabilities().wants_process());
}

const RULES: &str = "[[capabilities.process]]\ncommand = \"git\"\nargs = [\"status\", \"**\"]\n\n\
     [[capabilities.process]]\ncommand = \"cargo\"\n\n\
     [[capabilities.download]]\nhost = \"github.com\"\npath = \"/owner/repo/releases/**\"\n";

fn v03(id: &str, version: &str, capabilities: &str) -> Vec<u8> {
    let manifest = manifest(id, version, capabilities).replace("api = \"0.1\"", "api = \"0.3\"");
    zip_bytes(&[
        ("plugin.toml", manifest.as_bytes()),
        ("plugin.wasm", PLACEHOLDER),
    ])
}

#[gpui_kit::test]
fn rules_are_granted_one_by_one_and_the_answers_survive_a_restart(cx: &mut TestAppContext) {
    use plugin_host::CapabilityRule;

    cx.executor().allow_parking();
    let fixture = Fixture::new();
    let manager = fixture.manager(cx);
    let outcome = fixture.install(&manager, &v03("ruled", "1.0.0", RULES), cx);
    let request = outcome.permission().expect("rules ask the user").clone();
    let rules = request.rules();
    assert_eq!(
        rules
            .iter()
            .map(CapabilityRule::summary)
            .collect::<Vec<_>>(),
        [
            "git status **",
            "cargo **",
            "https://github.com/owner/repo/releases/**"
        ]
    );
    manager.read_with(cx, |manager, _| {
        assert!(manager.needs_permission("ruled"));
        assert!(
            manager
                .permissions("ruled")
                .iter()
                .all(|(_, grant)| grant.is_none())
        );
    });
    // Allow git and the download, not cargo.
    let allowed = [rules[0].clone(), rules[2].clone()];
    manager
        .update(cx, |manager, cx| {
            manager.resolve_permission_rules(&request, true, &allowed, cx)
        })
        .unwrap();
    let expected = [
        Some(PermissionGrant::Granted),
        Some(PermissionGrant::Denied),
        Some(PermissionGrant::Granted),
    ];
    let grants = |manager: &Entity<PluginManager>, cx: &mut TestAppContext| {
        manager.read_with(cx, |manager, _| {
            manager
                .permissions("ruled")
                .into_iter()
                .map(|(_, grant)| grant)
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(grants(&manager, cx), expected);
    assert!(!manager.read_with(cx, |manager, _| manager.needs_permission("ruled")));
    drop(manager);

    // A new session reads the same answers.
    let manager = fixture.manager(cx);
    manager.update(cx, |manager, cx| manager.start(cx));
    assert_eq!(grants(&manager, cx), expected);
    let state = std::fs::read_to_string(&fixture.state_file).unwrap();
    assert!(state.contains("[[plugins.ruled.process]]"), "{state}");
    assert!(state.contains("[[plugins.ruled.download]]"), "{state}");

    // An update with the same rules asks nothing; one with a new rule asks
    // again and keeps the answers given.
    let outcome = fixture.install(&manager, &v03("ruled", "1.0.1", RULES), cx);
    assert_eq!(outcome.permission(), None);
    let more =
        format!("{RULES}\n[[capabilities.download]]\nhost = \"example.com\"\npath = \"/**\"\n");
    let outcome = fixture.install(&manager, &v03("ruled", "1.1.0", &more), cx);
    let request = outcome.permission().expect("a new rule asks again");
    assert!(request.is_update());
    let mut expected = expected.to_vec();
    expected.push(None);
    assert_eq!(grants(&manager, cx), expected);
    assert!(manager.read_with(cx, |manager, _| manager.needs_permission("ruled")));

    // A version that drops a rule forgets its answer.
    let fewer = "[[capabilities.process]]\ncommand = \"cargo\"\n";
    fixture.install(&manager, &v03("ruled", "1.2.0", fewer), cx);
    assert_eq!(grants(&manager, cx), [Some(PermissionGrant::Denied)]);
    let state = std::fs::read_to_string(&fixture.state_file).unwrap();
    assert!(!state.contains("git"), "{state}");
    assert!(!state.contains("github.com"), "{state}");
}

#[gpui_kit::test]
fn the_old_process_grant_is_the_any_rule_and_is_confirmed_on_update(cx: &mut TestAppContext) {
    use plugin_host::CapabilityRule;

    cx.executor().allow_parking();
    let fixture = Fixture::new();
    // What a version before per-rule grants saved.
    std::fs::create_dir_all(fixture.state_file.parent().unwrap()).unwrap();
    std::fs::write(
        &fixture.state_file,
        "[plugins.legacy]\nprocess = \"granted\"\n\n[plugins.refused]\nprocess = \"denied\"\n",
    )
    .unwrap();
    for id in ["legacy", "refused"] {
        let package = fixture.plugins_dir.join(id);
        std::fs::create_dir_all(&package).unwrap();
        write_file(
            &package,
            "plugin.toml",
            manifest(id, "1.0.0", PROCESS).as_bytes(),
        );
        write_file(&package, "plugin.wasm", PLACEHOLDER);
    }
    let manager = fixture.manager(cx);
    manager.update(cx, |manager, cx| manager.start(cx));
    manager.read_with(cx, |manager, _| {
        for (id, grant) in [
            ("legacy", PermissionGrant::Granted),
            ("refused", PermissionGrant::Denied),
        ] {
            let permissions = manager.permissions(id);
            assert_eq!(permissions.len(), 1);
            assert!(
                matches!(&permissions[0].0, CapabilityRule::Process(rule) if rule.is_any()),
                "{permissions:?}"
            );
            assert_eq!(permissions[0].1, Some(grant));
            assert_eq!(manager.process_grant(id), Some(grant));
            assert!(!manager.needs_permission(id));
        }
    });

    // The next update of a plugin allowed to run anything asks again.
    let outcome = fixture.install(
        &manager,
        &package_zip("legacy", "1.0.1", PROCESS, PLACEHOLDER, &[]),
        cx,
    );
    let request = outcome
        .permission()
        .expect("run-anything is confirmed again");
    assert!(request.is_update());
    assert!(manager.read_with(cx, |manager, _| manager.needs_permission("legacy")));
    // An update that names its commands asks about those instead.
    let outcome = fixture.install(&manager, &v03("legacy", "2.0.0", RULES), cx);
    assert_eq!(outcome.permission().unwrap().rules().len(), 3);
    // A refusal stands.
    let outcome = fixture.install(
        &manager,
        &package_zip("refused", "1.0.1", PROCESS, PLACEHOLDER, &[]),
        cx,
    );
    assert_eq!(outcome.permission(), None);
}

// The real thing: a sample component installed from a zip runs at once, and
// an update replaces it while the IDE keeps running.

const WASM_TARGET: &str = "wasm32-wasip2";

fn built_hello_component() -> Option<&'static Path> {
    static BUILT: OnceLock<Option<PathBuf>> = OnceLock::new();
    BUILT
        .get_or_init(|| {
            let libdir = Command::new("rustc")
                .args(["--print", "target-libdir", "--target", WASM_TARGET])
                .output()
                .ok()
                .map(|output| PathBuf::from(String::from_utf8_lossy(&output.stdout).trim()));
            if !libdir.is_some_and(|dir| dir.is_dir()) {
                eprintln!("SKIPPED: the {WASM_TARGET} target is not installed");
                return None;
            }
            let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins");
            let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
            let status = Command::new(cargo)
                .args([
                    "build",
                    "--release",
                    "--target",
                    WASM_TARGET,
                    "-p",
                    "hello-toolwindow",
                ])
                .arg("--manifest-path")
                .arg(workspace.join("Cargo.toml"))
                .env_remove("RUSTFLAGS")
                .env_remove("CARGO_ENCODED_RUSTFLAGS")
                .env_remove("CARGO_TARGET_DIR")
                .env_remove("CARGO_BUILD_TARGET")
                .status()
                .expect("cannot run cargo");
            assert!(status.success(), "building the sample plugin failed");
            Some(workspace.join("target/wasm32-wasip2/release/hello_toolwindow.wasm"))
        })
        .as_deref()
}

#[gpui_kit::test]
async fn a_real_plugin_installs_and_updates_without_a_restart(cx: &mut TestAppContext) {
    let Some(component) = built_hello_component() else {
        return;
    };
    cx.executor().allow_parking();
    let fixture = Fixture::new();
    let manager = fixture.manager(cx);
    let component = std::fs::read(component).unwrap();
    let sample_manifest = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/hello-toolwindow/plugin.toml"),
    )
    .unwrap();
    assert!(sample_manifest.contains("api = \"0.3\""));
    let package = |version: &str| {
        let manifest = sample_manifest.replacen(
            &sample_manifest
                .lines()
                .find(|line| line.starts_with("version"))
                .unwrap()
                .to_owned(),
            &format!("version = \"{version}\""),
            1,
        );
        zip_bytes(&[
            ("plugin.toml", manifest.as_bytes()),
            ("plugin.wasm", &component),
        ])
    };

    let mut events = cx.events(&manager);
    fixture.install(&manager, &package("1.0.0"), cx);
    wait_active(&mut events).await;
    assert!(manager.read_with(cx, |manager, _| manager.tool_windows().count() > 0));

    fixture.install(&manager, &package("1.1.0"), cx);
    wait_active(&mut events).await;
    manager.read_with(cx, |manager, _| {
        assert_eq!(
            manager
                .plugin("hello-toolwindow")
                .unwrap()
                .manifest()
                .version()
                .to_string(),
            "1.1.0"
        );
        assert!(manager.tool_windows().count() > 0);
    });
}

/// Waits for the sample plugin to become active, failing on an error or
/// after two minutes.
async fn wait_active(events: &mut UnboundedReceiver<PluginEvent>) {
    let (expired, mut timeout) = futures::channel::oneshot::channel::<()>();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(120));
        let _ = expired.send(());
    });
    loop {
        let event = futures::select_biased! {
            event = events.next().fuse() => event.expect("the manager was dropped"),
            _ = (&mut timeout).fuse() => panic!("timed out waiting for the plugin to start"),
        };
        if let PluginEvent::StatusChanged { plugin_id, status } = event
            && plugin_id == "hello-toolwindow"
        {
            match status {
                PluginStatus::Active => return,
                PluginStatus::Failed(reason) => panic!("the plugin failed: {reason}"),
                _ => {}
            }
        }
    }
}
