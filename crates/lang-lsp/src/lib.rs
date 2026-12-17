//! Language Server Protocol client for Intelicraft.
//!
//! Layers, bottom up:
//!
//! - [`framing`]: `Content-Length` framing, incremental and allocation-light.
//! - [`rpc`]: JSON-RPC 2.0 [`Connection`] with request correlation,
//!   cancellation (`$/cancelRequest`), timeouts and server→client requests.
//! - [`server`]: [`LanguageServer`] lifecycle (spawn, `initialize`, shutdown),
//!   client capabilities and the handling of server→client requests.
//! - [`service`]: [`LspLanguageService`], the `lang_api::LanguageService`
//!   implementation with document sync.
//! - [`manager`]: [`LspServerManager`], the GPUI entity that starts servers per
//!   (configuration, root), restarts crashed ones, and emits diagnostics,
//!   progress and status as [`LspManagerEvent`]s.
//! - [`bridge`]: gpui-base editor provider adapters and [`attach_to_editor`].
//!
//! All I/O runs in futures that callers spawn on GPUI's background executor;
//! the transport is smol-based (GPUI's own runtime family), with no tokio.

pub mod bridge;
pub mod framing;
pub mod manager;
pub mod rpc;
pub mod server;
pub mod service;
#[cfg(feature = "test-support")]
pub mod testing;

pub use bridge::{
    EditorLspAttachment, SEMANTIC_TOKEN_MODIFIERS, SEMANTIC_TOKEN_PREFIX, apply_text_edits,
    attach_to_editor, parse_semantic_token_name, semantic_token_name,
};
pub use manager::{
    LspManagerEvent, LspServerManager, ProgressState, ServerKey, ServerLauncher, ServerStatus,
};
pub use rpc::{Connection, IncomingMessage, RequestId, ResponseError, RpcError};
pub use server::{
    ApplyEditRequest, LanguageServer, LspServerConfig, RestartPolicy, ServerEvent, ServerExit,
    ServerIo, StartedServer, StderrLog,
};
pub use service::LspLanguageService;
