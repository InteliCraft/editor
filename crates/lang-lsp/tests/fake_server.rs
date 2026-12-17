//! End-to-end tests against the fake language server running as a real
//! subprocess over stdio. The test binary re-executes itself with
//! `LANG_LSP_FAKE_SERVER=1` to become the server, so this file has its own
//! `main` (`harness = false`): the default harness would print to stdout and
//! corrupt the protocol stream.

use std::{path::PathBuf, str::FromStr, time::Duration};

use futures::StreamExt as _;
use lang_api::{
    Capability, DocumentChange, DocumentId, DocumentSnapshot, DocumentVersion, LanguageService,
};
use lang_lsp::{
    LanguageServer, LspLanguageService, LspServerConfig, ServerEvent, testing::run_fake_server,
};
use lsp_types::{
    CompletionResponse, HoverContents, MarkupContent, Position, Range,
    TextDocumentContentChangeEvent, Uri,
};

const SERVER_ENV: &str = "LANG_LSP_FAKE_SERVER";

fn main() {
    if std::env::var_os(SERVER_ENV).is_some() {
        let stdin = smol::Unblock::new(std::io::stdin());
        let stdout = smol::Unblock::new(std::io::stdout());
        let exit = smol::block_on(run_fake_server(stdin, stdout)).expect("fake server failed");
        std::process::exit(match exit {
            lang_lsp::testing::FakeServerExit::Clean => 0,
            lang_lsp::testing::FakeServerExit::Crashed => 3,
        });
    }

    let tests: [(&str, fn()); 2] = [
        ("subprocess_lifecycle", subprocess_lifecycle),
        ("crash_is_detected", crash_is_detected),
    ];
    let filter = std::env::args().skip(1).find(|arg| !arg.starts_with('-'));
    let mut ran = 0;
    for (name, test) in tests {
        if filter
            .as_deref()
            .is_some_and(|filter| !name.contains(filter))
        {
            continue;
        }
        eprintln!("test {name} ...");
        test();
        eprintln!("test {name} ... ok");
        ran += 1;
    }
    eprintln!("test result: ok. {ran} passed");
}

fn config() -> LspServerConfig {
    LspServerConfig::new("fake", std::env::current_exe().unwrap())
        .env(SERVER_ENV, "1")
        .request_timeout(Some(Duration::from_secs(10)))
}

fn root() -> PathBuf {
    std::env::temp_dir()
}

fn document() -> DocumentId {
    DocumentId::from_uri(Uri::from_str("file:///tmp/fake/main.rs").unwrap())
}

/// Await `future`, failing the test after a generous deadline.
async fn deadline<T>(future: impl std::future::Future<Output = T>) -> T {
    smol::future::or(async { Some(future.await) }, async {
        smol::Timer::after(Duration::from_secs(20)).await;
        None
    })
    .await
    .expect("timed out")
}

fn subprocess_lifecycle() {
    smol::block_on(async {
        let started = LanguageServer::spawn(config(), &root()).unwrap();
        let (server, io, events) = started.into_parts();
        let io = smol::spawn(io);
        deadline(server.initialize()).await.unwrap();
        assert_eq!(server.server_info().unwrap().name, "fake-lsp");

        let service = std::sync::Arc::new(LspLanguageService::new(server.clone()));
        assert!(service.supports(Capability::Completion));
        assert!(service.supports(Capability::SemanticTokensRange));
        assert!(!service.supports(Capability::Rename));
        assert_eq!(service.completion_trigger_characters(), ["."]);

        // Route server events to the service, and keep the rest.
        let (others_tx, others) = smol::channel::unbounded();
        let pump_service = service.clone();
        let pump = smol::spawn(async move {
            while let Ok(event) = events.recv().await {
                pump_service.handle_event(&event);
                let _ = others_tx.send(event).await;
            }
        });

        let mut diagnostics = service.subscribe_diagnostics().unwrap();
        let doc = document();
        service
            .open_document(&DocumentSnapshot::new(
                doc.clone(),
                "rust".into(),
                DocumentVersion::INITIAL,
                "fn main() {\n    // TODO: 🦀 TODO\n}\n",
            ))
            .unwrap();
        let batch = deadline(diagnostics.next()).await.unwrap();
        assert_eq!(batch.document(), &doc);
        assert_eq!(batch.version(), Some(DocumentVersion::INITIAL));
        let ranges: Vec<_> = batch.diagnostics().iter().map(|d| d.range).collect();
        // The second TODO follows a crab, which is two UTF-16 units.
        assert_eq!(
            ranges,
            [
                Range::new(Position::new(1, 7), Position::new(1, 11)),
                Range::new(Position::new(1, 16), Position::new(1, 20)),
            ]
        );

        // Incremental change replacing the first TODO.
        let version = DocumentVersion::INITIAL.next();
        service
            .change_document(
                &doc,
                &DocumentChange::new(
                    version,
                    vec![TextDocumentContentChangeEvent {
                        range: Some(Range::new(Position::new(1, 7), Position::new(1, 11))),
                        range_length: None,
                        text: "DONE".into(),
                    }],
                    "fn main() {\n    // DONE: 🦀 TODO\n}\n",
                ),
            )
            .unwrap();
        let batch = deadline(diagnostics.next()).await.unwrap();
        assert_eq!(batch.version(), Some(version));
        assert_eq!(batch.diagnostics().len(), 1);
        assert_eq!(batch.diagnostics()[0].range.start, Position::new(1, 16));
        assert!(
            service
                .change_document(&doc, &DocumentChange::full(version, ""))
                .is_err(),
            "stale versions are rejected"
        );

        let completion = deadline(service.completion(&doc, Position::new(2, 0), None))
            .await
            .unwrap();
        let Some(CompletionResponse::List(list)) = completion else {
            panic!("expected a completion list, got {completion:?}");
        };
        let labels: Vec<_> = list.items.iter().map(|item| item.label.as_str()).collect();
        assert_eq!(labels, ["alpha", "line2"]);

        let hover = deadline(service.hover(&doc, Position::new(0, 3)))
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            hover.contents,
            HoverContents::Markup(MarkupContent { ref value, .. }) if value == "**hover** 0:3"
        ));

        // Unsupported methods come back as errors, not hangs.
        let rename = deadline(service.rename(&doc, Position::new(0, 0), "x".into())).await;
        assert!(rename.is_err());

        service.close_document(&doc).unwrap();
        let cleared = deadline(diagnostics.next()).await.unwrap();
        assert!(cleared.diagnostics().is_empty());

        deadline(server.shutdown()).await;
        let mut saw_progress = false;
        let exit = loop {
            match deadline(others.recv()).await.unwrap() {
                ServerEvent::Progress(_) => saw_progress = true,
                ServerEvent::Exited(exit) => break exit,
                _ => {}
            }
        };
        assert!(saw_progress, "progress from initialized was forwarded");
        assert!(exit.was_requested());
        assert_eq!(exit.status().and_then(|status| status.code()), Some(0));
        deadline(io).await;
        deadline(pump).await;
        assert!(!server.is_running());
    });
}

fn crash_is_detected() {
    smol::block_on(async {
        let started = LanguageServer::spawn(config(), &root()).unwrap();
        let (server, io, events) = started.into_parts();
        let io = smol::spawn(io);
        deadline(server.initialize()).await.unwrap();
        let pending =
            server
                .connection()
                .request_raw("textDocument/never", serde_json::Value::Null, None);
        server
            .connection()
            .notify_raw("fake/crash", serde_json::Value::Null)
            .unwrap();
        assert!(deadline(pending).await.is_err());
        let exit = loop {
            if let ServerEvent::Exited(exit) = deadline(events.recv()).await.unwrap() {
                break exit;
            }
        };
        assert!(!exit.was_requested());
        assert_eq!(exit.status().and_then(|status| status.code()), Some(3));
        deadline(io).await;
    });
}
