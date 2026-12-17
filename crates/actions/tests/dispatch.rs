//! Installs the real Linux keymap and checks that keystrokes reach registered
//! action handlers through GPUI's dispatch.

use std::{cell::RefCell, rc::Rc};

use actions::{
    ActionRegistry, ActiveKeymap, KeymapLibrary, LINUX_DEFAULT_KEYMAP, RunAction,
    handle_run_action, install_keymap,
};
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AppContext, Bounds, Context, FocusHandle, IntoElement, Render, TestAppContext, Window,
    WindowBounds, WindowOptions, div, prelude::*, px, size,
};

/// A stand-in for the workspace root: owns focus and routes `RunAction`.
struct Workspace {
    focus: FocusHandle,
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("workspace")
            .size_full()
            .track_focus(&self.focus)
            .on_action(handle_run_action)
    }
}

#[test]
fn xwin_keymap_skips_few_shortcuts() {
    let library = KeymapLibrary::bundled().unwrap();
    let keymap = library.resolve(LINUX_DEFAULT_KEYMAP).unwrap();
    // Conversion is pure, so count it without a GPUI app.
    let mut keyboard = 0;
    let mut unsupported = Vec::new();
    for (id, shortcuts) in keymap.entries() {
        for shortcut in shortcuts {
            match shortcut {
                actions::Shortcut::Keyboard(k) => match k.to_gpui() {
                    Ok(_) => keyboard += 1,
                    Err(error) => unsupported.push(format!("{id}: {error}")),
                },
                actions::Shortcut::Mouse(_) => unsupported.push(format!("{id}: mouse")),
                _ => {}
            }
        }
    }
    for line in &unsupported {
        println!("skipped: {line}");
    }
    println!(
        "{keyboard} keyboard shortcuts convert, {} skipped",
        unsupported.len()
    );
    assert!(
        keyboard > 400,
        "only {keyboard} keyboard shortcuts converted"
    );
    // Every keyboard shortcut converts; only mouse shortcuts are skipped.
    assert!(unsupported.iter().all(|line| line.ends_with(": mouse")));
    assert!(unsupported.len() <= 20, "{} skipped", unsupported.len());
}

#[gpui_kit::test]
async fn keystroke_dispatches_run_action_to_handler(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        actions::init(cx);
    });

    let ran: Rc<RefCell<Vec<&'static str>>> = Rc::default();
    cx.update(|cx| {
        let registry = ActionRegistry::global_mut(cx);
        for id in ["GotoAction", "ReformatCode", "GotoFile"] {
            let ran = ran.clone();
            registry.on_run(id, move |_, _| ran.borrow_mut().push(id));
        }

        let library = KeymapLibrary::bundled().unwrap();
        let keymap = library.resolve(LINUX_DEFAULT_KEYMAP).unwrap();
        let report = install_keymap(&keymap, cx);
        for warning in report.skipped() {
            println!("skipped: {warning}");
        }
        assert!(report.binding_count() > 400);
        assert_eq!(report.double_modifier_count(), 2);
        assert!(report.skipped().len() <= 20, "{:?}", report.skipped());
        assert_eq!(
            ActiveKeymap::get(cx)
                .map(|k| k.name().to_string())
                .as_deref(),
            Some(LINUX_DEFAULT_KEYMAP)
        );
    });

    let (handle, workspace) = cx
        .update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Default::default(),
                        size(px(640.), px(480.)),
                    ))),
                    ..Default::default()
                },
                cx,
                |_, cx| {
                    cx.new(|cx| Workspace {
                        focus: cx.focus_handle(),
                    })
                },
            )
        })
        .await
        .expect("open test window");

    cx.update_window(handle, |_, window, cx| {
        let focus = workspace.read(cx).focus.clone();
        window.focus(&focus, cx);
        window.render_frame(cx);

        window.press("ctrl-shift-a", cx);
        window.press("ctrl-alt-l", cx);
        window.press("ctrl-shift-n", cx);
        // Bound in the keymap, but no handler is registered: nothing runs.
        window.press("alt-enter", cx);
    })
    .unwrap();
    cx.run_until_parked();

    assert_eq!(*ran.borrow(), ["GotoAction", "ReformatCode", "GotoFile"]);

    // Views dispatch the same action directly, e.g. from a menu item.
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_action(Box::new(RunAction::new("GotoAction")), cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(ran.borrow().last(), Some(&"GotoAction"));
    assert_eq!(ran.borrow().len(), 4);
}
