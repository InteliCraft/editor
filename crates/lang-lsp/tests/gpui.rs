//! GPUI context tests: the editor bridge and the server manager, against the
//! fake server running in-process over memory pipes.

use std::{cell::RefCell, path::Path, rc::Rc, str::FromStr, sync::Arc};

use gpui_kit::{
    AppContext as _, Entity, EntityInputHandler as _, TestAppContext, VisualTestContext,
    base::input::{EditorState, RopeExt as _},
};
use lang_api::{DocumentId, LanguageService};
use lang_lsp::{
    LanguageServer, LspManagerEvent, LspServerConfig, LspServerManager, ServerKey, ServerStatus,
    StartedServer, attach_to_editor,
    rpc::pipe::pipe,
    testing::{FakeServerOptions, run_fake_server_with},
};
use lsp_types::{CompletionContext, CompletionResponse, CompletionTriggerKind, Uri};

fn fake_config() -> LspServerConfig {
    LspServerConfig::new("fake", "unused").request_timeout(None)
}

/// A launcher-shaped function that wires a client to an in-process server.
fn launch_in_memory(config: &LspServerConfig, root: &Path) -> anyhow::Result<StartedServer> {
    launch_in_memory_with(config, root, FakeServerOptions::default())
}

/// [`launch_in_memory`] with the fake server's `options`.
fn launch_in_memory_with(
    config: &LspServerConfig,
    root: &Path,
    options: FakeServerOptions,
) -> anyhow::Result<StartedServer> {
    let (client_writer, server_reader) = pipe();
    let (server_writer, client_reader) = pipe();
    let started =
        LanguageServer::from_transport(config.clone(), root, client_reader, client_writer);
    let (server, client_io, events) = started.into_parts();
    Ok(StartedServer::new(
        server,
        Box::pin(async move {
            let (_, exit) = futures::future::join(
                client_io,
                run_fake_server_with(server_reader, server_writer, options),
            )
            .await;
            exit.expect("fake server failed");
        }),
        events,
    ))
}

fn document() -> DocumentId {
    DocumentId::from_uri(Uri::from_str("file:///project/src/main.rs").unwrap())
}

fn editor(cx: &mut TestAppContext, text: &str) -> (Entity<EditorState>, VisualTestContext) {
    cx.update(gpui_kit::init);
    let window = cx.add_empty_window();
    let text = text.to_owned();
    let state =
        window.update(|window, cx| cx.new(|cx| EditorState::new(window, cx).default_value(text)));
    (state, window.clone())
}

#[gpui_kit::test]
async fn bridge_syncs_and_forwards_diagnostics(cx: &mut TestAppContext) {
    let (state, mut window) = editor(cx, "fn main() {\n    // TODO\n}\n");

    let manager = cx.new(|_| {
        let mut manager = LspServerManager::with_launcher(Arc::new(launch_in_memory));
        manager.register_config(fake_config());
        manager
    });
    let key = ServerKey::new("fake", "/project");
    let service = manager
        .update(cx, |manager, cx| manager.ensure_server(key.clone(), cx))
        .await
        .unwrap();
    let service: Arc<dyn LanguageService> = service;

    let attachment = window
        .update(|_, cx| attach_to_editor(&state, service.clone(), document(), "rust".into(), cx))
        .unwrap();
    window.run_until_parked();

    let diagnostics = |window: &mut VisualTestContext| {
        window.update(|_, cx| {
            state
                .read(cx)
                .diagnostics()
                .map(|set| {
                    set.iter()
                        .map(|entry| (entry.range.clone(), entry.message.to_string()))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        })
    };
    assert_eq!(
        diagnostics(&mut window),
        [(19..23, "TODO found".to_owned())]
    );

    // Typing goes out as an incremental change; the server answers with
    // diagnostics for the new version.
    window.update(|window, cx| {
        state.update(cx, |editor, cx| {
            editor.replace_text_in_range(Some(0..0), "// TODO\n", window, cx);
        })
    });
    window.run_until_parked();
    assert_eq!(attachment.version().get(), 1);
    assert_eq!(
        diagnostics(&mut window)
            .into_iter()
            .map(|(range, _)| range)
            .collect::<Vec<_>>(),
        [3..7, 27..31]
    );

    // Completion through the installed provider.
    let provider = window.update(|_, cx| state.read(cx).lsp().completion_provider.clone().unwrap());
    let completions = window.update(|window, cx| {
        let text = state.read(cx).text().clone();
        assert!(provider.is_completion_trigger(0, ".", cx));
        assert!(!provider.is_completion_trigger(0, " ", cx));
        provider.completions(
            &text,
            text.len(),
            CompletionContext {
                trigger_kind: CompletionTriggerKind::INVOKED,
                trigger_character: None,
            },
            window,
            cx,
        )
    });
    let Ok(CompletionResponse::List(list)) = completions.await else {
        panic!("expected a completion list");
    };
    assert_eq!(list.items[0].label, "alpha");

    // The code action edits the editor; the fake server then sees the new text.
    let code_actions = window.update(|_, cx| state.read(cx).lsp().code_action_providers.clone());
    assert_eq!(code_actions.len(), 1);
    let actions = window
        .update(|window, cx| code_actions[0].code_actions(state.clone(), 3..7, window, cx))
        .await
        .unwrap();
    assert_eq!(actions[0].title, "Replace TODO with DONE");
    window
        .update(|window, cx| {
            code_actions[0].perform_code_action(state.clone(), actions[0].clone(), true, window, cx)
        })
        .await
        .unwrap();
    window.run_until_parked();
    let text = window.update(|_, cx| state.read(cx).text().to_string());
    assert_eq!(text, "// DONE\nfn main() {\n    // TODO\n}\n");
    assert_eq!(diagnostics(&mut window).len(), 1);

    // Hover positions come back in editor coordinates.
    let hover_provider =
        window.update(|_, cx| state.read(cx).lsp().hover_provider.clone().unwrap());
    let hover = window
        .update(|window, cx| {
            let text = state.read(cx).text().clone();
            let offset = text.position_to_offset(&lsp_types::Position::new(1, 3));
            hover_provider.hover(&text, offset, window, cx)
        })
        .await
        .unwrap();
    assert!(hover.is_some());

    // A second view keeps the document open, with the same version.
    let split = window.update(|window, cx| {
        let other = cx.new(|cx| EditorState::new(window, cx).default_value(text));
        attachment.attach_view(&other, cx)
    });
    assert_eq!(split.version(), attachment.version());
    drop(attachment);
    window.run_until_parked();
    let manager_service = manager
        .read_with(cx, |manager, _| manager.service(&key))
        .unwrap();
    assert!(manager_service.diagnostics_for(&document()).is_some());
    drop(split);
    window.run_until_parked();
    assert!(manager_service.diagnostics_for(&document()).is_none());
}

#[gpui_kit::test]
async fn manager_tracks_progress_and_restarts_crashed_servers(cx: &mut TestAppContext) {
    let manager = cx.new(|_| {
        let mut manager = LspServerManager::with_launcher(Arc::new(launch_in_memory));
        manager.register_config(fake_config());
        manager
    });
    let events: Rc<RefCell<Vec<LspManagerEvent>>> = Rc::default();
    let recorded = events.clone();
    let _subscription = cx.update(|cx| {
        cx.subscribe(&manager, move |_, event: &LspManagerEvent, _| {
            recorded.borrow_mut().push(event.clone());
        })
    });

    let key = ServerKey::new("fake", "/project");
    // Two concurrent requests share one start.
    let first = manager.update(cx, |manager, cx| manager.ensure_server(key.clone(), cx));
    let second = manager.update(cx, |manager, cx| manager.ensure_server(key.clone(), cx));
    let service = first.await.unwrap();
    assert!(Arc::ptr_eq(&service, &second.await.unwrap()));
    cx.run_until_parked();
    assert_eq!(
        manager.read_with(cx, |manager, _| manager.status(&key)),
        Some(ServerStatus::Running)
    );

    let statuses = |events: &Vec<LspManagerEvent>| {
        events
            .iter()
            .filter_map(|event| match event {
                LspManagerEvent::StatusChanged { status, .. } => Some(status.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        statuses(&events.borrow()),
        [ServerStatus::Starting, ServerStatus::Running]
    );
    // The fake server reports "Indexing" begin and end after `initialized`.
    let progress_events = events
        .borrow()
        .iter()
        .filter(|event| matches!(event, LspManagerEvent::ProgressChanged(_)))
        .count();
    assert_eq!(progress_events, 2);
    assert!(
        manager
            .read_with(cx, |manager, _| manager.progress())
            .is_empty()
    );

    // Open a document, crash the server, and expect a restart that reopens
    // the document on the same service.
    let document = document();
    service
        .open_document(&lang_api::DocumentSnapshot::new(
            document.clone(),
            "rust".into(),
            lang_api::DocumentVersion::INITIAL,
            "// TODO",
        ))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        service
            .diagnostics_for(&document)
            .unwrap()
            .diagnostics()
            .len(),
        1
    );

    events.borrow_mut().clear();
    service
        .server()
        .connection()
        .notify_raw("fake/crash", serde_json::Value::Null)
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        statuses(&events.borrow()),
        [ServerStatus::Restarting, ServerStatus::Running]
    );
    let restarted = manager
        .read_with(cx, |manager, _| manager.service(&key))
        .unwrap();
    assert!(Arc::ptr_eq(&service, &restarted));
    assert!(service.server().is_running());
    // The reopened document was diagnosed again by the new server.
    assert_eq!(
        service
            .diagnostics_for(&document)
            .unwrap()
            .diagnostics()
            .len(),
        1
    );

    // A requested stop is not a crash.
    events.borrow_mut().clear();
    manager
        .update(cx, |manager, cx| manager.stop_server(&key, cx))
        .await;
    cx.run_until_parked();
    assert_eq!(
        statuses(&events.borrow()),
        [ServerStatus::Stopped, ServerStatus::Stopped]
    );
    assert!(
        manager
            .read_with(cx, |manager, _| manager.service(&key))
            .is_none()
    );
}

#[gpui_kit::test]
async fn unknown_configurations_fail(cx: &mut TestAppContext) {
    let manager = cx.new(|_| LspServerManager::new());
    let result = manager
        .update(cx, |manager, cx| {
            manager.ensure_server(ServerKey::new("missing", "/"), cx)
        })
        .await;
    assert!(result.is_err());
}

/// Starts the fake server with `options` through a manager and attaches
/// `state` to it.
async fn attach_with(
    cx: &mut TestAppContext,
    window: &mut VisualTestContext,
    state: &Entity<EditorState>,
    options: FakeServerOptions,
) -> (Arc<dyn LanguageService>, lang_lsp::EditorLspAttachment) {
    let manager = cx.new(|_| {
        let launcher = move |config: &LspServerConfig, root: &Path| {
            launch_in_memory_with(config, root, options.clone())
        };
        let mut manager = LspServerManager::with_launcher(Arc::new(launcher));
        manager.register_config(fake_config());
        manager
    });
    let key = ServerKey::new("fake", "/project");
    let service: Arc<dyn LanguageService> = manager
        .update(cx, |manager, cx| manager.ensure_server(key, cx))
        .await
        .unwrap();
    let attachment = window
        .update(|_, cx| attach_to_editor(state, service.clone(), document(), "rust".into(), cx))
        .unwrap();
    window.run_until_parked();
    // The manager owns the server task: keep it alive with the test.
    std::mem::forget(manager);
    (service, attachment)
}

#[gpui_kit::test]
async fn rename_is_retried_after_content_modified(cx: &mut TestAppContext) {
    let (state, mut window) = editor(cx, "fn old() {}\nfn main() { old(); }\n");
    let options = FakeServerOptions {
        rename: true,
        content_modified_once: vec![
            "textDocument/prepareRename".to_owned(),
            "textDocument/rename".to_owned(),
        ],
    };
    let (service, _attachment) = attach_with(cx, &mut window, &state, options).await;
    assert!(service.supports(lang_api::Capability::Rename));

    let position = lsp_types::Position::new(0, 4);
    let prepared = service.prepare_rename(&document(), position).await;
    assert!(
        matches!(prepared, Ok(Some(_))),
        "prepareRename is retried: {prepared:?}"
    );
    let edit = service
        .rename(&document(), position, "new".to_owned())
        .await
        .expect("rename is retried after ContentModified")
        .expect("an edit");
    let edits = edit.changes.unwrap().into_values().next().unwrap();
    assert_eq!(edits.len(), 2);
    assert!(edits.iter().all(|edit| edit.new_text == "new"));
}

#[gpui_kit::test]
async fn edit_events_older_than_the_synced_text_are_not_sent(cx: &mut TestAppContext) {
    let (state, mut window) = editor(cx, "fn main() {}\n");
    let (_service, attachment) =
        attach_with(cx, &mut window, &state, FakeServerOptions::default()).await;

    // Two edits, then a request syncs the text before their events are
    // delivered, as a rename does right after reverting the typed name.
    let synced = window.update(|window, cx| {
        state.update(cx, |editor, cx| {
            editor.replace_text_in_range(Some(0..0), "a", window, cx);
            editor.replace_text_in_range(Some(1..1), "b", window, cx);
        });
        let text = state.read(cx).text().clone();
        attachment.sync_text(&text);
        attachment.version()
    });
    window.run_until_parked();
    // The stale events send nothing after the synced text.
    assert_eq!(attachment.version(), synced);
}

#[gpui_kit::test]
async fn unregister_stops_every_root_and_cancels_pending_starts(cx: &mut TestAppContext) {
    let manager = cx.new(|_| {
        let mut manager = LspServerManager::with_launcher(Arc::new(launch_in_memory));
        manager.register_config(fake_config());
        manager.register_config(LspServerConfig::new("other", "unused"));
        manager
    });
    let mut servers = Vec::new();
    for root in ["/one", "/two"] {
        let key = ServerKey::new("fake", root);
        let service = manager
            .update(cx, |m, cx| m.ensure_server(key, cx))
            .await
            .unwrap();
        servers.push(service.server());
    }
    let pending = manager.update(cx, |manager, cx| {
        let pending = manager.ensure_server(ServerKey::new("fake", "/three"), cx);
        manager.unregister_config("fake", cx);
        pending
    });
    assert!(pending.await.is_err());
    cx.run_until_parked();
    assert!(servers.iter().all(|server| !server.is_running()));
    manager.read_with(cx, |manager, _| {
        assert!(manager.config("fake").is_none());
        assert!(manager.config("other").is_some());
        assert_eq!(manager.servers().count(), 0);
        assert!(manager.progress().is_empty());
    });
}

#[gpui_kit::test]
async fn manual_restart_keeps_open_documents_and_other_roots_running(cx: &mut TestAppContext) {
    let manager = cx.new(|_| {
        let mut manager = LspServerManager::with_launcher(Arc::new(launch_in_memory));
        manager.register_config(fake_config());
        manager
    });
    let selected = ServerKey::new("fake", "/project");
    let other = ServerKey::new("fake", "/other");
    let selected_service = manager
        .update(cx, |manager, cx| {
            manager.ensure_project_server(
                LspServerConfig::new("fake", "/project/bin/fake").request_timeout(None),
                selected.root(),
                cx,
            )
        })
        .await
        .unwrap();
    let other_service = manager
        .update(cx, |manager, cx| manager.ensure_server(other.clone(), cx))
        .await
        .unwrap();
    selected_service
        .open_document(&lang_api::DocumentSnapshot::new(
            document(),
            "rust".into(),
            lang_api::DocumentVersion::INITIAL,
            "// TODO",
        ))
        .unwrap();
    cx.run_until_parked();
    let original = selected_service.server();
    let untouched = other_service.server();
    original.stderr_log().push("only project".into());
    manager.read_with(cx, |manager, _| {
        assert!(
            manager
                .recent_log(&selected)
                .join("\n")
                .contains("only project")
        );
        assert!(
            !manager
                .recent_log(&other)
                .join("\n")
                .contains("only project")
        );
    });
    manager.update(cx, |manager, cx| {
        manager.restart_server(&selected, cx);
        assert_eq!(manager.status(&selected), Some(ServerStatus::Restarting));
        assert_eq!(manager.status(&other), Some(ServerStatus::Running));
    });
    cx.run_until_parked();
    manager.read_with(cx, |manager, _| {
        let running = manager.service(&selected).unwrap();
        assert!(Arc::ptr_eq(&running, &selected_service));
        assert!(!original.is_running());
        assert!(untouched.is_running());
        assert_eq!(
            running.server().server_info().unwrap().version.as_deref(),
            Some("1")
        );
        assert_eq!(
            manager.project_config(&selected).unwrap().command(),
            Path::new("/project/bin/fake")
        );
        assert_eq!(
            running
                .diagnostics_for(&document())
                .unwrap()
                .diagnostics()
                .len(),
            1
        );
    });
}
