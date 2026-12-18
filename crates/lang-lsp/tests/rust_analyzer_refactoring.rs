//! Rename across two files and call hierarchy against a real
//! `rust-analyzer` on `PATH`.
//!
//! Run with `cargo test -p lang-lsp --test rust_analyzer_refactoring -- --ignored`.
//! When `rust-analyzer` is the rustup proxy and the pinned toolchain lacks
//! the component, run the test binary itself with `RUSTUP_TOOLCHAIN` unset
//! (cargo sets it for the tests it runs).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use lang_api::{Capability, DocumentId, DocumentSnapshot, DocumentVersion, LanguageService};
use lang_lsp::{LanguageServer, LspLanguageService, LspServerConfig};
use lsp_types::{DocumentChanges, Position, Uri, WorkspaceEdit};

async fn deadline<T>(what: &str, future: impl std::future::Future<Output = T>) -> T {
    smol::future::or(async { Some(future.await) }, async {
        smol::Timer::after(Duration::from_secs(180)).await;
        None
    })
    .await
    .unwrap_or_else(|| panic!("timed out waiting for {what}"))
}

const MAIN: &str = "mod math;\n\nfn main() {\n    let sum = math::add(1, 2);\n    println!(\"{sum}\");\n}\n";
const MATH: &str = "pub fn add(a: i32, b: i32) -> i32 {\n    a + b\n}\n";

fn scratch_project() -> PathBuf {
    let root = std::env::temp_dir().join(format!("lang-lsp-ra-refactor-{}", std::process::id()));
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"scratch\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    std::fs::write(root.join("src/main.rs"), MAIN).unwrap();
    std::fs::write(root.join("src/math.rs"), MATH).unwrap();
    root
}

/// The files a workspace edit changes.
fn edited_uris(edit: &WorkspaceEdit) -> Vec<Uri> {
    let mut uris: Vec<Uri> = edit
        .changes
        .as_ref()
        .map(|changes| changes.keys().cloned().collect())
        .unwrap_or_default();
    match &edit.document_changes {
        Some(DocumentChanges::Edits(edits)) => {
            uris.extend(edits.iter().map(|edit| edit.text_document.uri.clone()))
        }
        Some(DocumentChanges::Operations(operations)) => {
            uris.extend(operations.iter().filter_map(|operation| match operation {
                lsp_types::DocumentChangeOperation::Edit(edit) => {
                    Some(edit.text_document.uri.clone())
                }
                lsp_types::DocumentChangeOperation::Op(_) => None,
            }))
        }
        None => {}
    }
    uris.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    uris.dedup();
    uris
}

#[test]
#[ignore = "needs rust-analyzer on PATH"]
fn rust_analyzer_renames_across_files_and_lists_callers() {
    let root = scratch_project();
    let main = root.join("src/main.rs");
    let math = root.join("src/math.rs");

    smol::block_on(async {
        let config = LspServerConfig::new("rust-analyzer", "rust-analyzer")
            .root_markers(["Cargo.toml"])
            .request_timeout(Some(Duration::from_secs(120)));
        let started = LanguageServer::spawn(config, &root).expect("rust-analyzer starts");
        let (server, io, events) = started.into_parts();
        let io = smol::spawn(io);
        deadline("initialize", server.initialize()).await.unwrap();

        let service = Arc::new(LspLanguageService::new(server.clone()));
        assert!(service.supports(Capability::Rename));
        assert!(service.supports(Capability::CallHierarchy));
        let pump_service = service.clone();
        let pump = smol::spawn(async move {
            while let Ok(event) = events.recv().await {
                pump_service.handle_event(&event);
            }
        });

        let main_document = DocumentId::from_path(&main).unwrap();
        let math_document = DocumentId::from_path(&math).unwrap();
        for (document, text) in [(&main_document, MAIN), (&math_document, MATH)] {
            service
                .open_document(&DocumentSnapshot::new(
                    document.clone(),
                    "rust".into(),
                    DocumentVersion::INITIAL,
                    text,
                ))
                .unwrap();
        }

        // `add` in `pub fn add`; rust-analyzer answers once the crate is
        // loaded, so ask until it does.
        let add = Position::new(0, 8);
        let edit = deadline("rename", async {
            loop {
                if let Ok(Some(edit)) = service
                    .rename(&math_document, add, "sum_of".to_owned())
                    .await
                    && edited_uris(&edit).len() == 2
                {
                    return edit;
                }
                smol::Timer::after(Duration::from_millis(500)).await;
            }
        })
        .await;
        assert_eq!(
            edited_uris(&edit),
            [
                main_document.uri().clone(),
                math_document.uri().clone()
            ]
        );

        let items = deadline("prepare call hierarchy", async {
            loop {
                if let Ok(items) = service.prepare_call_hierarchy(&math_document, add).await
                    && !items.is_empty()
                {
                    return items;
                }
                smol::Timer::after(Duration::from_millis(500)).await;
            }
        })
        .await;
        assert_eq!(items[0].name, "add");
        let callers = deadline("incoming calls", service.incoming_calls(items[0].clone()))
            .await
            .unwrap();
        let names: Vec<&str> = callers.iter().map(|call| call.from.name.as_str()).collect();
        assert_eq!(names, ["main"]);

        deadline("shutdown", server.shutdown()).await;
        deadline("exit", io).await;
        deadline("pump", pump).await;
    });
    let _ = std::fs::remove_dir_all(&root);
}
