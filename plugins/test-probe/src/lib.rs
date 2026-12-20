//! Test fixture for the plugin host's sandbox tests. Each action probes one
//! boundary and reports what happened as a notification titled with the
//! probe name, so the host test can assert on it. Not a sample to copy.

use plugin_sdk::{
    Plugin, PluginContext,
    actions::Action,
    downloads::{self, ArchiveKind, Download},
    events::{self, EditorEvent, EditorEventKind},
    menus::{self, Menu, MenuAnchor, MenuPlacement},
    notifications::Notification,
};

struct Probe {
    project_root: Option<String>,
    /// Language servers registered by `probe.lsp`, for unique ids.
    lsp_servers: u32,
}

/// The download the `download-*` settings describe.
fn configured_download() -> Download {
    let setting = |key: &str| plugin_sdk::settings::get_string(key).unwrap_or_default();
    let mut download = Download::new(setting("download-url"), setting("download-dest"))
        .unpack(match setting("download-unpack").as_str() {
            "gzip" => ArchiveKind::Gzip,
            "tar-gzip" => ArchiveKind::TarGzip,
            "zip" => ArchiveKind::Zip,
            _ => ArchiveKind::None,
        })
        .title("Downloading the probe file");
    if let Some(hash) = plugin_sdk::settings::get_string("download-sha256") {
        download = download.sha256(hash);
    }
    download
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
            ("probe.subscribe", "Probe: Subscribe to Editor Events"),
            (
                "probe.subscribe-active",
                "Probe: Subscribe to Active Editor",
            ),
            ("probe.unsubscribe", "Probe: Unsubscribe"),
            ("probe.menu", "Probe: Add to Menus"),
            ("probe.unmenu", "Probe: Remove from Menus"),
            (
                "probe.menu-foreign",
                "Probe: Add a Foreign Action to a Menu",
            ),
            ("probe.schema", "Probe: Read Schema Settings"),
            ("probe.queries", "Probe: Register Queries"),
            ("probe.schema-bad", "Probe: Write a Bad Schema Setting"),
            ("probe.spawn", "Probe: Spawn the Configured Process"),
            ("probe.download", "Probe: Start the Configured Download"),
            (
                "probe.download-cancel",
                "Probe: Start and Cancel a Download",
            ),
            ("probe.lsp", "Probe: Register a Language Server"),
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
        Ok(Self {
            project_root,
            lsp_servers: 0,
        })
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
            "probe.subscribe" => report(
                id,
                describe(
                    events::subscribe(&[
                        EditorEventKind::DocumentOpened,
                        EditorEventKind::DocumentChanged,
                        EditorEventKind::DocumentSaved,
                        EditorEventKind::ActiveEditorChanged,
                    ]),
                    |()| String::new(),
                ),
            ),
            "probe.subscribe-active" => report(
                id,
                describe(
                    events::subscribe(&[EditorEventKind::ActiveEditorChanged]),
                    |()| String::new(),
                ),
            ),
            "probe.unsubscribe" => {
                events::unsubscribe(&[
                    EditorEventKind::DocumentOpened,
                    EditorEventKind::DocumentChanged,
                    EditorEventKind::DocumentSaved,
                    EditorEventKind::ActiveEditorChanged,
                ]);
                report(id, "ok: ");
            }
            "probe.menu" => {
                let tools = menus::add_action(
                    "probe.env",
                    MenuPlacement {
                        menu: Menu::ToolsMenu,
                        anchor: MenuAnchor::After("SaveFileAsTemplate".into()),
                    },
                );
                let editor = menus::add_action(
                    "probe.settings",
                    MenuPlacement {
                        menu: Menu::EditorPopupMenu,
                        anchor: MenuAnchor::First,
                    },
                );
                let project = menus::add_action(
                    "probe.env",
                    MenuPlacement {
                        menu: Menu::ProjectViewPopupMenu,
                        anchor: MenuAnchor::Last,
                    },
                );
                report(
                    id,
                    describe(tools.and(editor).and(project), |()| String::new()),
                );
            }
            "probe.unmenu" => report(
                id,
                describe(menus::remove_action("probe.env", Menu::ToolsMenu), |()| {
                    String::new()
                }),
            ),
            "probe.menu-foreign" => report(
                id,
                describe(
                    menus::add_action(
                        "ShowSettings",
                        MenuPlacement {
                            menu: Menu::ToolsMenu,
                            anchor: MenuAnchor::Last,
                        },
                    ),
                    |()| String::new(),
                ),
            ),
            "probe.schema" => report(
                id,
                format!(
                    "mode={} limit={} keys={}",
                    plugin_sdk::settings::get("mode").unwrap_or_default(),
                    plugin_sdk::settings::get("limit").unwrap_or_default(),
                    plugin_sdk::settings::keys().join(",")
                ),
            ),
            "probe.queries" => {
                use plugin_sdk::language::Queries;
                let outcome = |queries: Queries| describe(queries.register(), |()| String::new());
                report(
                    id,
                    [
                        outcome(Queries::new("")),
                        outcome(Queries::new("probe")),
                        outcome(Queries::new("probe").outline("../outside.scm")),
                        outcome(Queries::new("probe").outline("plugin.toml")),
                        outcome(Queries::new("nowhere").folds("plugin.toml")),
                    ]
                    .join(" | "),
                )
            }
            // The `spawn` setting: the command, then one argument per line.
            "probe.spawn" => {
                let lines = plugin_sdk::settings::get_string("spawn").unwrap_or_default();
                let mut parts = lines.lines();
                let command = parts.next().unwrap_or_default();
                let args: Vec<&str> = parts.collect();
                report(
                    id,
                    describe(plugin_sdk::process::run(command, &args), |output| {
                        String::from_utf8_lossy(&output.stdout).into_owned()
                    }),
                );
            }
            "probe.download" => report(
                id,
                describe(configured_download().start(), |_| "started".to_owned()),
            ),
            "probe.download-cancel" => report(
                id,
                describe(configured_download().start(), |download| {
                    downloads::cancel(download);
                    "cancelled".to_owned()
                }),
            ),
            "probe.lsp" => {
                self.lsp_servers += 1;
                let command = plugin_sdk::settings::get_string("lsp-command").unwrap_or_default();
                let server = plugin_sdk::language::LspServer::new(
                    format!("probe-server-{}", self.lsp_servers),
                    "probe",
                    command,
                );
                report(id, describe(server.register(), |()| String::new()));
            }
            "probe.schema-bad" => report(
                id,
                describe(plugin_sdk::settings::set("limit", "99"), |()| String::new()),
            ),
            _ => {}
        }
    }

    fn on_event(&mut self, event: EditorEvent) {
        let line = match event {
            EditorEvent::DocumentOpened(doc) => format!("opened {} {}", doc.document, doc.text),
            EditorEvent::DocumentChanged(doc) => format!("changed {} {}", doc.document, doc.text),
            EditorEvent::DocumentSaved(doc) => format!("saved {} {}", doc.document, doc.text),
            EditorEvent::ActiveEditorChanged(document) => {
                format!("active {}", document.unwrap_or_default())
            }
        };
        report("event", line);
    }

    fn on_download_finished(&mut self, _id: u64, outcome: Result<&str, &str>) {
        report(
            "download-finished",
            match outcome {
                Ok(path) => format!("ok: {path}"),
                Err(error) => format!("error: {error}"),
            },
        );
    }

    fn on_settings_changed(&mut self, key: &str, value: Option<&str>) {
        report(
            "settings-changed",
            format!("{key}={}", value.unwrap_or("<removed>")),
        );
    }
}

plugin_sdk::export_plugin!(Probe);
