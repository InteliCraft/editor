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
    StartedServer, attach_to_editor, rpc::pipe::pipe, testing::run_fake_server,
};
use lsp_types::{CompletionContext, CompletionResponse, CompletionTriggerKind, Uri};

fn fake_config() -> LspServerConfig {
    LspServerConfig::new("fake", "unused").request_timeout(None)
}

/// A launcher-shaped function that wires a client to an in-process server.
fn launch_in_memory(config: &LspServerConfig, root: &Path) -> anyhow::Result<StartedServer> {
    let (client_writer, server_reader) = pipe();
    let (server_writer, client_reader) = pipe();
    let started =
        LanguageServer::from_transport(config.clone(), root, client_reader, client_writer);
    let (server, client_io, events) = started.into_parts();
    Ok(StartedServer::new(
        server,
        Box::pin(async move {
            let (_, exit) =
                futures::future::join(client_io, run_fake_server(server_reader, server_writer))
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

    // Dropping the attachment closes the document, clearing its diagnostics.
    drop(attachment);
    window.run_until_parked();
    let manager_service = manager
        .read_with(cx, |manager, _| manager.service(&key))
        .unwrap();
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
