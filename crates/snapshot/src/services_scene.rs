//! The `services` scene: the Services tool window over the references'
//! frame, after the "hello" Shell Script configuration exited and a Cargo
//! run is still going. No IntelliJ capture yet.

use gpui_kit::{AnyView, App, Focusable as _, Window};
use run::{CargoCommand, CargoSettings, Output, RunConfiguration, SERVICES_TOOL_WINDOW};

use crate::run_console_scene::reference_frame;

pub fn build(window: &mut Window, cx: &mut App) -> AnyView {
    let frame = reference_frame(window, cx);
    let runs = frame.session.read(cx).run_controller().clone();
    let hello = runs
        .read(cx)
        .configurations()
        .get("hello")
        .cloned()
        .expect("the references' configuration");
    let cargo = RunConfiguration::cargo(
        "Run inventory",
        CargoSettings::new(CargoCommand::Run).package("inventory"),
    );
    runs.update(cx, |runs, cx| {
        runs.add_configuration(cargo.clone(), cx);
        runs.play(
            cargo,
            vec![Output::Stderr(
                b"\x1b[1m\x1b[32m   Compiling\x1b[0m inventory v0.1.0\r\n".to_vec(),
            )],
            window,
            cx,
        );
        let id = runs.play(
            hello,
            vec![
                Output::Stdout(b"hello\r\noops\r\n".to_vec()),
                Output::Exited(Some(3)),
            ],
            window,
            cx,
        );
        runs.select_run(id, cx);
    });
    let tool_windows = frame.workspace.read(cx).tool_windows().clone();
    tool_windows.update(cx, |manager, cx| {
        manager.activate(SERVICES_TOOL_WINDOW, window, cx);
    });
    let focus = frame.readme.read(cx).focus_handle(cx);
    window.defer(cx, move |window, cx| window.focus(&focus, cx));
    frame.workspace.into()
}
