//! Integration test against a real `rust-analyzer` on `PATH`.
//!
//! Run with `cargo test -p lang-lsp --test rust_analyzer -- --ignored`.

use std::{path::PathBuf, sync::Arc, time::Duration};

use futures::StreamExt as _;
use lang_api::{Capability, DocumentId, DocumentSnapshot, DocumentVersion, LanguageService};
use lang_lsp::{LanguageServer, LspLanguageService, LspServerConfig};
use lsp_types::Position;

async fn deadline<T>(what: &str, future: impl std::future::Future<Output = T>) -> T {
    smol::future::or(async { Some(future.await) }, async {
        smol::Timer::after(Duration::from_secs(180)).await;
        None
    })
    .await
    .unwrap_or_else(|| panic!("timed out waiting for {what}"))
}

fn scratch_project() -> PathBuf {
    let root = std::env::temp_dir().join(format!("lang-lsp-ra-{}", std::process::id()));
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"scratch\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    root
}

#[test]
#[ignore = "needs rust-analyzer on PATH"]
fn rust_analyzer_round_trip() {
    let root = scratch_project();
    let main = root.join("src/main.rs");
    let text =
        "fn main() {\n    let answer: u32 = \"not a number\";\n    println!(\"{answer}\");\n}\n";
    std::fs::write(&main, text).unwrap();

    smol::block_on(async {
        let config = LspServerConfig::new("rust-analyzer", "rust-analyzer")
            .root_markers(["Cargo.toml"])
            .request_timeout(Some(Duration::from_secs(120)));
        let started = LanguageServer::spawn(config, &root).expect("rust-analyzer starts");
        let (server, io, events) = started.into_parts();
        let io = smol::spawn(io);
        deadline("initialize", server.initialize()).await.unwrap();
        eprintln!("server: {:?}", server.server_info());

        let service = Arc::new(LspLanguageService::new(server.clone()));
        assert!(service.supports(Capability::Completion));
        assert!(service.supports(Capability::Hover));
        let pump_service = service.clone();
        let pump = smol::spawn(async move {
            while let Ok(event) = events.recv().await {
                pump_service.handle_event(&event);
            }
        });

        let mut diagnostics = service.subscribe_diagnostics().unwrap();
        let document = DocumentId::from_path(&main).unwrap();
        service
            .open_document(&DocumentSnapshot::new(
                document.clone(),
                "rust".into(),
                DocumentVersion::INITIAL,
                text,
            ))
            .unwrap();

        let errors = deadline("diagnostics", async {
            loop {
                let batch = diagnostics.next().await.unwrap();
                if batch.document() == &document && !batch.diagnostics().is_empty() {
                    return batch;
                }
            }
        })
        .await;
        eprintln!(
            "diagnostics: {:?}",
            errors
                .diagnostics()
                .iter()
                .map(|d| (&d.message, d.range))
                .collect::<Vec<_>>()
        );

        let hover = deadline("hover", service.hover(&document, Position::new(1, 9)))
            .await
            .unwrap();
        eprintln!("hover: {hover:?}");
        assert!(hover.is_some());

        let symbols = deadline("symbols", service.document_symbols(&document))
            .await
            .unwrap();
        assert!(symbols.is_some());

        deadline("shutdown", server.shutdown()).await;
        deadline("exit", io).await;
        deadline("pump", pump).await;
    });
    let _ = std::fs::remove_dir_all(&root);
}
