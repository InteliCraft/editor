//! A Debug Adapter Protocol client.
//!
//! | Item | What it is |
//! | --- | --- |
//! | [`types`] | The DAP requests, responses and events as serde types. |
//! | [`Client`] | The message layer: requests with typed responses, events, reverse requests. |
//! | [`Transport`] | How to reach an adapter: stdio of a spawned process, TCP, or in-process streams. |
//! | [`Session`] | One initialized connection. It answers `startDebugging` (child sessions) and `runInTerminal` itself. |
//! | [`AdapterDescriptor`], [`AdapterRegistry`] | What Intelicraft knows about each adapter: how to start it, how to launch with it. |
//! | [`ToolLocator`] | Where installed adapters are: Settings path, `.cache/tools`, the user data directory. |
//!
//! The crate does not depend on GPUI: every future that must run in the
//! background goes through a [`Spawner`] the caller provides.
//!
//! ```no_run
//! # async fn demo() -> anyhow::Result<()> {
//! use std::sync::Arc;
//! use dap::types::{ConfigurationDone, Event, SetBreakpoints, SetBreakpointsArguments, Source, SourceBreakpoint};
//! use dap::{LaunchSpec, SessionEvent, Spawner, ToolLocator};
//!
//! let spawner: Spawner = Arc::new(|future| smol::spawn(future).detach());
//! let adapter = dap::codelldb();
//! let (session, events) = adapter.start(&ToolLocator::standard(None), spawner).await?;
//! let spec = LaunchSpec::new("/project/target/debug/demo").cwd("/project");
//! let launched = session.launch(spec.request, adapter.launch_arguments(&spec));
//! while let Ok(event) = events.recv().await {
//!     match event {
//!         SessionEvent::Event(Event::Initialized) => {
//!             session
//!                 .request::<SetBreakpoints>(SetBreakpointsArguments {
//!                     source: Source::path("/project/src/main.rs"),
//!                     breakpoints: vec![SourceBreakpoint::line(4)],
//!                     source_modified: false,
//!                 })
//!                 .await?;
//!             session.request::<ConfigurationDone>(None).await?;
//!         }
//!         SessionEvent::Event(Event::Stopped(stopped)) => println!("stopped: {}", stopped.reason),
//!         SessionEvent::Closed => break,
//!         _ => {}
//!     }
//! }
//! launched.await?;
//! # Ok(()) }
//! ```

mod adapter;
mod client;
mod framing;
mod session;
#[cfg(feature = "test-support")]
pub mod testing;
pub mod types;

pub use adapter::{
    AdapterDescriptor, AdapterRegistry, CODELLDB, LaunchSpec, StartError, ToolLocator, codelldb,
    default_launch,
};
pub use client::{Client, ClientIo, DapError, Incoming, pipe};
pub use framing::{FrameDecoder, FramingError, MAX_FRAME_LEN, encode_frame};
pub use session::{
    BoxReader, BoxWriter, Connector, RequestKind, Session, SessionEvent, Spawner, TcpPort,
    Transport,
};
