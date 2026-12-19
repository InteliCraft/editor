//! The keymap model: custom keymaps written as IntelliJ keymap XML and read
//! back, plugin keymaps and plugin action defaults in the manager, and
//! swapping the bound keymap.

use std::{cell::RefCell, rc::Rc};

use actions::{
    ActionRegistry, ActionSpec, ActiveKeymap, DefaultShortcuts, KeyStroke, KeyboardShortcut,
    Keymap, KeymapKind, KeymapLibrary, KeymapManager, LINUX_DEFAULT_KEYMAP, Shortcut,
    display_shortcut, handle_run_action, install_active_keymap, install_keymap,
};
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AppContext, Bounds, Context, FocusHandle, IntoElement, KeyBinding, Render, TestAppContext,
    Window, WindowBounds, WindowOptions, div, prelude::*, px, size,
};

fn keyboard(text: &str) -> Shortcut {
    Shortcut::Keyboard(KeyboardShortcut::parse(text).unwrap())
}

fn shown(keymap: &actions::ResolvedKeymap, id: &str) -> Vec<String> {
    keymap.shortcuts(id).iter().map(display_shortcut).collect()
}

#[test]
fn custom_keymap_round_trips_through_xml() {
    let mut keymap = Keymap::new("KDE copy", Some("Default for KDE".into()));
    keymap.set_shortcuts(
        "GotoAction",
        vec![keyboard("ctrl shift A"), keyboard("ctrl K, ctrl A")],
    );
    keymap.set_shortcuts("ReformatCode", Vec::new());
    keymap.set_shortcuts(
        "SearchEverywhere",
        vec![Shortcut::DoubleModifier(actions::ModifierKey::Control)],
    );
    keymap.set_shortcuts(
        "EditorCloneCaretBelow",
        vec![Shortcut::mouse("alt shift button1").unwrap()],
    );
    keymap.set_shortcuts("Weird\"Id<&>", vec![keyboard("alt BACK_SPACE")]);

    let xml = keymap.to_xml();
    assert!(xml.starts_with("<keymap version=\"1\" name=\"KDE copy\" parent=\"Default for KDE\">"));
    assert!(
        xml.contains("<keyboard-shortcut first-keystroke=\"shift ctrl A\" />"),
        "{xml}"
    );
    assert!(
        xml.contains("first-keystroke=\"ctrl K\" second-keystroke=\"ctrl A\""),
        "{xml}"
    );
    assert!(xml.contains("<action id=\"ReformatCode\" />"), "{xml}");
    // Sorted by action id, as IntelliJ writes them.
    assert!(xml.find("EditorCloneCaretBelow").unwrap() < xml.find("GotoAction").unwrap());

    let back = Keymap::parse(&xml).unwrap();
    assert!(back.same_content(&keymap), "{xml}");
    assert!(back.warnings().is_empty());

    // It resolves against its bundled parent: the own entry replaces, the
    // empty one removes, the rest is inherited.
    let mut library = KeymapLibrary::bundled().unwrap();
    library.insert(back);
    let resolved = library.resolve("KDE copy").unwrap();
    assert_eq!(
        shown(&resolved, "GotoAction"),
        ["Ctrl+Shift+A", "Ctrl+K, Ctrl+A"]
    );
    assert!(resolved.shortcuts("ReformatCode").is_empty());
    assert_eq!(shown(&resolved, "GotoFile"), ["Ctrl+Shift+N"]);
}

#[test]
fn plugin_action_defaults_yield_to_keymap_entries() {
    let defaults = DefaultShortcuts::parse(
        "hello.greet",
        Some("ctrl alt H"),
        [("Default for KDE", "ctrl alt shift H")],
    )
    .unwrap();
    let mut library = KeymapLibrary::bundled().unwrap();
    library.add_defaults(defaults);

    // The per-keymap entry wins over the plain shortcut, in that keymap and
    // in keymaps derived from it.
    let kde = library.resolve("Default for KDE").unwrap();
    assert_eq!(shown(&kde, "hello.greet"), ["Ctrl+Alt+Shift+H"]);
    let xwin = library.resolve(LINUX_DEFAULT_KEYMAP).unwrap();
    assert_eq!(shown(&xwin, "hello.greet"), ["Ctrl+Alt+H"]);
    library.insert(Keymap::new("KDE copy", Some("Default for KDE".into())));
    let copy = library.resolve("KDE copy").unwrap();
    assert_eq!(shown(&copy, "hello.greet"), ["Ctrl+Alt+Shift+H"]);

    // The user's own entry wins over both, even an empty one.
    let mut custom = Keymap::new("KDE copy", Some("Default for KDE".into()));
    custom.set_shortcuts("hello.greet", vec![keyboard("ctrl G")]);
    library.insert(custom);
    assert_eq!(
        shown(&library.resolve("KDE copy").unwrap(), "hello.greet"),
        ["Ctrl+G"]
    );
    let mut removed = Keymap::new("KDE copy", Some("Default for KDE".into()));
    removed.set_shortcuts("hello.greet", Vec::new());
    library.insert(removed);
    assert!(
        library
            .resolve("KDE copy")
            .unwrap()
            .shortcuts("hello.greet")
            .is_empty()
    );
}

#[test]
fn plugin_keymaps_come_and_go_with_their_plugin() {
    let dir = tempfile::tempdir().unwrap();
    let mut manager = KeymapManager::new("Default for KDE").unwrap();
    assert!(manager.load_config(dir.path()).is_empty());

    let vscode = Keymap::parse(
        r#"<keymap version="1" name="VS Code-ish" parent="$default">
             <action id="GotoFile"><keyboard-shortcut first-keystroke="ctrl P"/></action>
           </keymap>"#,
    )
    .unwrap();
    let defaults =
        DefaultShortcuts::parse("hello.greet", Some("ctrl alt H"), std::iter::empty()).unwrap();
    assert!(
        manager
            .add_plugin("vscodeish", vec![vscode], vec![defaults])
            .is_empty()
    );
    assert_eq!(
        manager.kind("VS Code-ish"),
        Some(&KeymapKind::Plugin("vscodeish".into()))
    );
    assert!(
        manager
            .keymaps()
            .iter()
            .any(|info| info.name() == "VS Code-ish")
    );

    // A plugin keymap cannot take a bundled name.
    let clash = Keymap::new("Default for KDE", None);
    assert_eq!(
        manager.add_plugin("other", vec![clash], Vec::new()).len(),
        1
    );
    assert_eq!(manager.kind("Default for KDE"), Some(&KeymapKind::Bundled));

    // Defaults bind only while their action is registered.
    let registered = |id: &str| id == "hello.greet";
    let resolved = manager.resolve_active(registered).unwrap();
    assert_eq!(shown(&resolved, "hello.greet"), ["Ctrl+Alt+H"]);
    assert!(
        manager
            .resolve_active(|_| false)
            .unwrap()
            .shortcuts("hello.greet")
            .is_empty()
    );

    // The plugin keymap is chosen and saved; a user keymap derives from it.
    let mut custom = Keymap::new("VS Code-ish copy", Some("VS Code-ish".into()));
    custom.set_shortcuts("GotoClass", vec![keyboard("ctrl T")]);
    manager
        .apply(vec![custom], "VS Code-ish copy".into())
        .unwrap();
    assert_eq!(manager.active_name(), "VS Code-ish copy");
    let resolved = manager.resolve_active(registered).unwrap();
    assert_eq!(shown(&resolved, "GotoFile"), ["Ctrl+P"]);
    assert_eq!(shown(&resolved, "GotoClass"), ["Ctrl+T"]);

    // Disabling the plugin takes its keymap and defaults away; the keymap
    // in effect falls back to the desktop default, the choice is kept.
    assert!(manager.remove_plugin("vscodeish"));
    assert!(manager.keymap("VS Code-ish").is_none());
    assert_eq!(manager.active_name(), "Default for KDE");
    assert_eq!(
        manager.preferred_name().map(|n| n.as_ref()),
        Some("VS Code-ish copy")
    );
    assert!(
        manager
            .resolve_active(registered)
            .unwrap()
            .shortcuts("hello.greet")
            .is_empty()
    );

    // A restart reads the user keymap and the choice back.
    let mut restarted = KeymapManager::new("Default for KDE").unwrap();
    assert!(restarted.load_config(dir.path()).is_empty());
    assert_eq!(
        restarted.kind("VS Code-ish copy"),
        Some(&KeymapKind::Custom)
    );
    assert_eq!(
        restarted.preferred_name().map(|n| n.as_ref()),
        Some("VS Code-ish copy")
    );
    assert!(dir.path().join("keymaps/VS Code-ish copy.xml").is_file());
    assert!(
        std::fs::read_to_string(dir.path().join("keymap.xml"))
            .unwrap()
            .contains("<active_keymap name=\"VS Code-ish copy\" />")
    );

    // Deleting a user keymap deletes its file.
    restarted
        .apply(Vec::new(), "Default for KDE".into())
        .unwrap();
    assert!(!dir.path().join("keymaps/VS Code-ish copy.xml").exists());
    assert!(
        restarted
            .apply(vec![Keymap::new(" ", None)], "x".into())
            .is_err()
    );
    assert!(
        restarted
            .apply(vec![Keymap::new("Default for KDE", None)], "x".into())
            .is_err()
    );
}

#[test]
fn conflicts_follow_intellij() {
    let library = KeymapLibrary::bundled().unwrap();
    let xwin = library.resolve(LINUX_DEFAULT_KEYMAP).unwrap();
    let goto_file = KeyboardShortcut::parse("ctrl shift N").unwrap();
    let conflicts = xwin.conflicts("GotoAction", &goto_file);
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].0.as_str(), "GotoFile");
    // The action itself is not a conflict.
    assert!(xwin.conflicts("GotoFile", &goto_file).is_empty());
    // A first stroke conflicts with the two-stroke shortcuts it starts.
    let stroke = KeyStroke::parse("ctrl MULTIPLY").unwrap();
    let prefix = KeyboardShortcut::new(stroke, None);
    assert!(!xwin.conflicts("GotoAction", &prefix).is_empty());
}

/// A stand-in for the workspace root: owns focus and routes `RunAction`.
struct Root {
    focus: FocusHandle,
}

impl Render for Root {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("root")
            .size_full()
            .track_focus(&self.focus)
            .on_action(handle_run_action)
    }
}

gpui_kit::actions!(keymaps_test, [Other]);

#[gpui_kit::test]
async fn switching_keymaps_keeps_other_bindings(cx: &mut TestAppContext) {
    let ran: Rc<RefCell<Vec<String>>> = Rc::default();
    let dir = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        gpui_kit::init(cx);
        actions::init(cx);
        let library = KeymapLibrary::bundled().unwrap();
        install_keymap(&library.resolve("Default for KDE").unwrap(), cx);
        cx.bind_keys([KeyBinding::new("ctrl-alt-o", Other, None)]);
        let registry = ActionRegistry::global_mut(cx);
        for id in ["GotoAction", "ReformatCode", "hello.greet"] {
            let ran = ran.clone();
            registry.on_run(id, move |_, _| ran.borrow_mut().push(id.to_string()));
        }
        let mut manager = KeymapManager::new("Default for KDE").unwrap();
        manager.load_config(dir.path());
        cx.set_global(manager);
    });
    let other_ran = Rc::new(RefCell::new(0));
    let (handle, root) = cx
        .update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Default::default(),
                        size(px(320.), px(240.)),
                    ))),
                    ..Default::default()
                },
                cx,
                |_, cx| {
                    cx.new(|cx| Root {
                        focus: cx.focus_handle(),
                    })
                },
            )
        })
        .await
        .unwrap();
    {
        let other_ran = other_ran.clone();
        cx.update(|cx| {
            cx.on_action(move |_: &Other, _| *other_ran.borrow_mut() += 1);
        });
    }

    // The user's keymap moves Reformat Code to Ctrl+Alt+R.
    cx.update(|cx| {
        let mut custom = Keymap::new("KDE copy", Some("Default for KDE".into()));
        custom.set_shortcuts("ReformatCode", vec![keyboard("ctrl alt R")]);
        cx.global_mut::<KeymapManager>()
            .apply(vec![custom], "KDE copy".into())
            .unwrap();
        install_active_keymap(cx).unwrap();
        assert_eq!(ActiveKeymap::get(cx).unwrap().name(), "KDE copy");
    });
    cx.update_window(handle, |_, window, cx| {
        let focus = root.read(cx).focus.clone();
        window.focus(&focus, cx);
        window.render_frame(cx);
        window.press("ctrl-alt-r", cx);
        window.press("alt-shift-l", cx);
        window.press("ctrl-alt-o", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(*ran.borrow(), ["ReformatCode"]);
    assert_eq!(*other_ran.borrow(), 1);

    // A plugin action's default binds once the action is registered.
    cx.update(|cx| {
        let defaults =
            DefaultShortcuts::parse("hello.greet", Some("ctrl alt H"), std::iter::empty()).unwrap();
        cx.global_mut::<KeymapManager>()
            .add_plugin("hello", Vec::new(), vec![defaults]);
        ActionRegistry::global_mut(cx).register(ActionSpec::new("hello.greet", "Greet"));
        install_active_keymap(cx).unwrap();
    });
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.press("ctrl-alt-h", cx);
        window.press("ctrl-alt-o", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(*ran.borrow(), ["ReformatCode", "hello.greet"]);
    assert_eq!(*other_ran.borrow(), 2);
}

#[test]
fn sample_keymap_plugin_resolves_without_conflicts() {
    let xml = include_str!("../../../plugins/keymap-vscodeish/keymaps/VSCode-ish.xml");
    let keymap = Keymap::parse(xml).unwrap();
    assert_eq!(keymap.name(), "VSCode-ish");
    assert_eq!(
        keymap.parent().map(|p| p.as_ref()),
        Some(LINUX_DEFAULT_KEYMAP)
    );
    assert!(keymap.warnings().is_empty(), "{:?}", keymap.warnings());
    let own: Vec<_> = keymap
        .entries()
        .map(|(id, shortcuts)| (id.clone(), shortcuts.to_vec()))
        .collect();

    let mut manager = KeymapManager::new("Default for KDE").unwrap();
    assert!(
        manager
            .add_plugin("keymap-vscodeish", vec![keymap], Vec::new())
            .is_empty()
    );
    manager.set_preferred("VSCode-ish");
    let resolved = manager.resolve_active(|_| false).unwrap();
    assert_eq!(resolved.name(), "VSCode-ish");
    assert_eq!(shown(&resolved, "GotoFile"), ["Ctrl+P"]);
    assert_eq!(
        shown(&resolved, "CommentByLineComment"),
        ["Ctrl+/", "Ctrl+K, Ctrl+C"]
    );
    // Inherited from the parent.
    assert_eq!(
        shown(&resolved, "$Copy"),
        shown(
            &manager
                .library(|_| false)
                .resolve(LINUX_DEFAULT_KEYMAP)
                .unwrap(),
            "$Copy"
        )
    );
    // The sample leaves no two actions on one of its shortcuts, but for
    // the actions of other contexts (the file chooser, the diff viewer, the
    // terminal), which share keystrokes in IntelliJ's own keymaps too.
    let elsewhere = ["FileChooser.", "Diff.", "Compare.", "SendEOF"];
    let mut conflicts = Vec::new();
    for (id, shortcuts) in own {
        for shortcut in shortcuts {
            if let Shortcut::Keyboard(keyboard) = &shortcut {
                for (other, _) in resolved.conflicts(&id, keyboard) {
                    if elsewhere.iter().any(|prefix| other.starts_with(prefix)) {
                        continue;
                    }
                    conflicts.push(format!("{id} {}: {other}", display_shortcut(&shortcut)));
                }
            }
        }
    }
    assert!(conflicts.is_empty(), "{conflicts:#?}");
}

#[test]
fn plugin_keymap_with_an_unknown_parent_is_skipped() {
    let mut manager = KeymapManager::new("Default for KDE").unwrap();
    let problems = manager.add_plugin(
        "orphan",
        vec![Keymap::new("Orphan", Some("No Such Keymap".into()))],
        Vec::new(),
    );
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(manager.keymap("Orphan").is_none());
    assert!(!manager.has_plugin("orphan"));
}
