//! Test fixture for the plugin host's sandbox tests. Each action probes one
//! boundary and reports what happened as a notification titled with the
//! probe name, so the host test can assert on it. Not a sample to copy.

use plugin_sdk::{Plugin, PluginContext, actions::Action, notifications::Notification};

struct Probe {
    project_root: Option<String>,
}

fn report(probe: &str, outcome: impl Into<String>) {
    Notification::info(probe, outcome).show();
}

fn describe<T>(result: Result<T, plugin_sdk::HostError>, ok: impl FnOnce(T) -> String) -> String {
    match result {
        Ok(value) => format!("ok: {}", ok(value)),
        Err(error) => format!("error: {error}"),
    }
}

impl Plugin for Probe {
    fn activate(context: &PluginContext) -> Result<Self, String> {
        if plugin_sdk::settings::get("fail-activation").is_some() {
            return Err("activation refused by setting".to_owned());
        }
        for (id, text) in [
            ("probe.spin", "Probe: Spin Forever"),
            ("probe.panic", "Probe: Panic"),
            ("probe.fs-inside", "Probe: Read Inside Root"),
            ("probe.fs-outside", "Probe: Read Outside Root"),
            ("probe.fs-escape", "Probe: Read Through Dot-Dot"),
            ("probe.wasi-outside", "Probe: WASI Read Outside Root"),
            ("probe.wasi-inside", "Probe: WASI Read Inside Root"),
            ("probe.process", "Probe: Spawn Process"),
            ("probe.editor", "Probe: Read Editor"),
            ("probe.editor-write", "Probe: Edit Document"),
            ("probe.settings", "Probe: Settings Round Trip"),
            ("probe.memory", "Probe: Allocate Too Much"),
            ("probe.env", "Probe: Environment"),
        ] {
            Action::new(id, text).register()?;
        }
        let project_root = context
            .capabilities
            .fs_roots
            .iter()
            .find(|root| root.kind == plugin_sdk::FsRootKind::Project)
            .map(|root| root.host_path.clone());
        println!("probe activated");
        Ok(Self { project_root })
    }

    fn on_action(&mut self, id: &str) {
        let root = self.project_root.clone().unwrap_or_default();
        match id {
            "probe.spin" => {
                let mut n = 0u64;
                loop {
                    n = std::hint::black_box(n.wrapping_add(1));
                }
            }
            "probe.panic" => panic!("probe panic"),
            "probe.fs-inside" => report(
                id,
                describe(
                    plugin_sdk::fs::read_text(&format!("{root}/hello.txt")),
                    |text| text,
                ),
            ),
            "probe.fs-outside" => report(
                id,
                describe(plugin_sdk::fs::read_text("/etc/hostname"), |text| text),
            ),
            "probe.fs-escape" => report(
                id,
                describe(
                    plugin_sdk::fs::read_text(&format!("{root}/../secret.txt")),
                    |text| text,
                ),
            ),
            "probe.wasi-inside" => report(
                id,
                match std::fs::read_to_string("/project/hello.txt") {
                    Ok(text) => format!("ok: {text}"),
                    Err(error) => format!("error: {error}"),
                },
            ),
            "probe.wasi-outside" => report(
                id,
                match std::fs::read_to_string("/project/../secret.txt")
                    .or_else(|_| std::fs::read_to_string("/etc/hostname"))
                {
                    Ok(text) => format!("ok: {text}"),
                    Err(error) => format!("error: {error}"),
                },
            ),
            "probe.process" => report(
                id,
                describe(plugin_sdk::process::run("echo", &["hi"]), |output| {
                    String::from_utf8_lossy(&output.stdout).into_owned()
                }),
            ),
            "probe.editor" => {
                let outcome = plugin_sdk::editor::active_document().and_then(|document| {
                    let document = document.unwrap_or_default();
                    plugin_sdk::editor::read_text(&document)
                });
                report(id, describe(outcome, |text| text));
            }
            "probe.editor-write" => {
                let outcome = plugin_sdk::editor::active_document().and_then(|document| {
                    plugin_sdk::editor::apply_edits(&document.unwrap_or_default(), &[])
                });
                report(id, describe(outcome, |()| String::new()));
            }
            "probe.settings" => {
                let previous = plugin_sdk::settings::get("count");
                let next = previous
                    .as_deref()
                    .and_then(|json| json.parse::<u32>().ok())
                    .unwrap_or(0)
                    + 1;
                let outcome = plugin_sdk::settings::set("count", &next.to_string());
                report(id, describe(outcome, |()| next.to_string()));
            }
            "probe.memory" => {
                let mut hoard: Vec<Vec<u8>> = Vec::new();
                loop {
                    hoard.push(vec![1u8; 16 << 20]);
                    std::hint::black_box(&hoard);
                }
            }
            "probe.env" => report(
                id,
                format!(
                    "vars={} args={}",
                    std::env::vars().count(),
                    std::env::args().count()
                ),
            ),
            _ => {}
        }
    }

    fn on_settings_changed(&mut self, key: &str, value: Option<&str>) {
        report(
            "settings-changed",
            format!("{key}={}", value.unwrap_or("<removed>")),
        );
    }
}

plugin_sdk::export_plugin!(Probe);
