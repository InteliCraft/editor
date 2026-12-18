//! The scripted fake adapter in the app's registry (feature
//! `test-support`), for tests and previews that need a debug session
//! without an installed adapter.

use std::sync::Arc;

use dap::testing::{FakeDebuggee, fake_descriptor};
use dap::{LaunchSpec, Spawner};
use gpui_kit::App;

use crate::DebugTarget;

/// Registers a fake adapter that debugs `debuggee` and returns the target
/// that starts it. Pass the target to
/// [`DebuggerController::start_session`](crate::DebuggerController::start_session).
pub fn fake_target(debuggee: FakeDebuggee, cx: &mut App) -> DebugTarget {
    let executor = cx.background_executor().clone();
    let spawner: Spawner = Arc::new(move |future| executor.spawn(future).detach());
    let spec = LaunchSpec::new(debuggee.source());
    let descriptor = fake_descriptor(debuggee, spawner);
    let id = descriptor.id().to_owned();
    crate::adapters(cx).register(descriptor);
    DebugTarget::new(id, spec)
}
