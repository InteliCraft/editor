//! Integration tests against the TypeScript/JavaScript language servers:
//! TypeScript 7's `tsc --lsp --stdio` (pull diagnostics) for a Node project
//! and `deno lsp` for a Deno project.
//!
//! Each test is skipped, with a message, when its server is not installed
//! (`cargo xtask setup-tools typescript`; Deno on `PATH`).

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use futures::StreamExt as _;
use lang_api::{Capability, DocumentId, DocumentSnapshot, DocumentVersion, LanguageService};
use lang_lsp::{LanguageServer, LspLanguageService, LspServerConfig};
use lsp_types::{HoverContents, MarkedString, Position};
use serde_json::json;
use toolchain::{
    ToolDirs,
    js::{Runtime, typescript_compiler},
};

async fn deadline<T>(what: &str, future: impl std::future::Future<Output = T>) -> T {
    smol::future::or(async { Some(future.await) }, async {
        smol::Timer::after(Duration::from_secs(60)).await;
        None
    })
    .await
    .unwrap_or_else(|| panic!("timed out waiting for {what}"))
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn hover_text(contents: &HoverContents) -> String {
    match contents {
        HoverContents::Markup(markup) => markup.value.clone(),
        HoverContents::Scalar(MarkedString::String(text)) => text.clone(),
        HoverContents::Scalar(MarkedString::LanguageString(code)) => code.value.clone(),
        HoverContents::Array(parts) => parts
            .iter()
            .map(|part| match part {
                MarkedString::String(text) => text.clone(),
                MarkedString::LanguageString(code) => code.value.clone(),
            })
            .collect::<Vec<_>>()
            .join("\n"),
    }
}

/// Opens `file` on `config`'s server at `root`, waits for an error on line
/// 5 (`const count: number = "three"`), and hovers `greet`.
fn diagnostics_and_hover(config: LspServerConfig, root: &Path, file: &Path) {
    let text = std::fs::read_to_string(file).unwrap();
    smol::block_on(async {
        let started = LanguageServer::spawn(config, root).expect("the server starts");
        let (server, io, events) = started.into_parts();
        let io = smol::spawn(io);
        deadline("initialize", server.initialize()).await.unwrap();
        eprintln!("server: {:?}", server.server_info());

        let service = Arc::new(LspLanguageService::new(server.clone()));
        assert!(service.supports(Capability::Hover));
        assert!(service.supports(Capability::DocumentSymbols));
        let pump_service = service.clone();
        let pump = smol::spawn(async move {
            while let Ok(event) = events.recv().await {
                pump_service.handle_event(&event);
            }
        });

        let mut diagnostics = service.subscribe_diagnostics().unwrap();
        let document = DocumentId::from_path(file).unwrap();
        service
            .open_document(&DocumentSnapshot::new(
                document.clone(),
                "typescript".into(),
                DocumentVersion::INITIAL,
                text,
            ))
            .unwrap();

        let errors = deadline("diagnostics", async {
            loop {
                let batch = diagnostics.next().await.unwrap();
                if batch.document() == &document
                    && batch.diagnostics().iter().any(|d| d.range.start.line == 4)
                {
                    return batch;
                }
            }
        })
        .await;
        let messages: Vec<_> = errors
            .diagnostics()
            .iter()
            .map(|d| d.message.as_str())
            .collect();
        eprintln!("diagnostics: {messages:?}");
        assert!(
            messages
                .iter()
                .any(|m| m.contains("not assignable to type 'number'")),
            "{messages:?}"
        );

        let hover = deadline("hover", service.hover(&document, Position::new(0, 18)))
            .await
            .unwrap()
            .expect("a hover");
        let hover = hover_text(&hover.contents);
        eprintln!("hover: {hover}");
        assert!(hover.contains("greet(name: string): string"), "{hover}");

        let symbols = deadline("symbols", service.document_symbols(&document))
            .await
            .unwrap();
        assert!(symbols.is_some());

        if server.id() == "typescript" {
            // The plugin asks for literal argument names under the unified
            // js/ts section. The fixture contains greet("world") on line 6.
            assert!(service.supports(Capability::InlayHints));
            let range = lsp_types::Range::new(Position::default(), Position::new(6, 0));
            let hints = deadline("inlay hints", service.inlay_hints(&document, range))
                .await
                .unwrap();
            assert!(
                hints.iter().any(|hint| hint.position.line == 5),
                "expected an argument hint at greet(\"world\"), got {hints:?}"
            );
        }

        deadline("shutdown", server.shutdown()).await;
        deadline("exit", io).await;
        deadline("pump", pump).await;
    });
}

#[test]
fn typescript_server_in_a_node_project() {
    let root = fixture("node-project");
    let Some(compiler) = typescript_compiler(&root, &ToolDirs::detect()) else {
        eprintln!("skipped: TypeScript is not installed");
        return;
    };
    let config = LspServerConfig::new("typescript", compiler.command())
        .args(compiler.args())
        .args(["--lsp", "--stdio"])
        .settings(json!({
            "js/ts": {
                "suggest": { "autoImports": true },
                "inlayHints": {
                    "parameterNames": { "enabled": "literals" },
                    "variableTypes": { "enabled": true },
                    "functionLikeReturnTypes": { "enabled": true }
                }
            }
        }));
    diagnostics_and_hover(config, &root, &root.join("src/main.ts"));
}

#[test]
fn deno_lsp_in_a_deno_project() {
    let root = fixture("deno-project");
    let Some(deno) = Runtime::Deno.find(&ToolDirs::detect()) else {
        eprintln!("skipped: Deno is not installed");
        return;
    };
    let options = json!({ "enable": true, "lint": true });
    let config = LspServerConfig::new("deno", deno)
        .args(["lsp"])
        .initialization_options(options.clone())
        .settings(json!({ "deno": options }));
    diagnostics_and_hover(config, &root, &root.join("main.ts"));
}
