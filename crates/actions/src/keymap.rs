//! IntelliJ keymap files: parsing and inheritance.

use std::{collections::HashMap, fmt};

use anyhow::{Context as _, bail};
use gpui_kit::SharedString;
use indexmap::IndexMap;
use quick_xml::{
    XmlVersion,
    events::{BytesStart, Event},
    reader::Reader,
};

use crate::{ActionId, ModifierKey, Shortcut};

/// The keymap IntelliJ selects by default on Linux.
pub const LINUX_DEFAULT_KEYMAP: &str = "Default for XWin";

const BUNDLED: [&str; 4] = [
    include_str!("../../../assets/ij/keymaps/$default.xml"),
    include_str!("../../../assets/ij/keymaps/Default for XWin.xml"),
    include_str!("../../../assets/ij/keymaps/Default for GNOME.xml"),
    include_str!("../../../assets/ij/keymaps/Default for KDE.xml"),
];

/// A shortcut that was dropped, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShortcutWarning {
    keymap: SharedString,
    action_id: ActionId,
    message: String,
}

impl ShortcutWarning {
    pub(crate) fn new(
        keymap: impl Into<SharedString>,
        action_id: ActionId,
        message: impl Into<String>,
    ) -> Self {
        Self {
            keymap: keymap.into(),
            action_id,
            message: message.into(),
        }
    }

    /// The keymap the shortcut came from.
    pub fn keymap(&self) -> &SharedString {
        &self.keymap
    }

    /// The action the shortcut was bound to.
    pub fn action_id(&self) -> &ActionId {
        &self.action_id
    }

    /// Why the shortcut was dropped.
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for ShortcutWarning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}: {}", self.keymap, self.action_id, self.message)
    }
}

/// One keymap file as written: its own entries, not yet merged with its parent.
///
/// An entry replaces the parent's shortcuts for that action wholesale, and an
/// entry with no shortcuts removes them, as in IntelliJ's `KeymapImpl`.
#[derive(Clone, Debug)]
pub struct Keymap {
    name: SharedString,
    parent: Option<SharedString>,
    entries: IndexMap<ActionId, Vec<Shortcut>>,
    warnings: Vec<ShortcutWarning>,
}

impl Keymap {
    /// Parses an IntelliJ keymap XML document.
    ///
    /// Malformed documents are errors. A shortcut whose keystroke cannot be
    /// parsed is skipped with a [`ShortcutWarning`], as IntelliJ skips it.
    pub fn parse(xml: &str) -> anyhow::Result<Self> {
        let mut reader = Reader::from_str(xml);
        reader.config_mut().trim_text(true);

        let mut keymap: Option<Keymap> = None;
        let mut action: Option<(ActionId, Vec<Shortcut>)> = None;
        loop {
            let event = reader.read_event().context("reading keymap XML")?;
            let (start, is_empty) = match &event {
                Event::Start(start) => (start, false),
                Event::Empty(start) => (start, true),
                Event::End(end) => {
                    if end.name().as_ref() == b"action"
                        && let (Some(keymap), Some((id, shortcuts))) = (&mut keymap, action.take())
                    {
                        keymap.entries.insert(id, shortcuts);
                    }
                    continue;
                }
                Event::Eof => break,
                _ => continue,
            };
            match start.name().as_ref() {
                b"keymap" => {
                    if keymap.is_some() {
                        bail!("nested <keymap> element");
                    }
                    keymap = Some(Keymap {
                        name: required(start, "name")?.into(),
                        parent: attribute(start, "parent")?.map(Into::into),
                        entries: IndexMap::new(),
                        warnings: Vec::new(),
                    });
                }
                b"action" => {
                    let keymap = keymap.as_mut().context("<action> outside <keymap>")?;
                    let id = ActionId::from(required(start, "id")?);
                    if is_empty {
                        keymap.entries.insert(id, Vec::new());
                    } else {
                        action = Some((id, Vec::new()));
                    }
                }
                name
                @ (b"keyboard-shortcut" | b"keyboard-gesture-shortcut" | b"mouse-shortcut") => {
                    let keymap = keymap.as_mut().context("shortcut outside <keymap>")?;
                    let (id, shortcuts) = action.as_mut().context("shortcut outside <action>")?;
                    let parsed = match name {
                        b"keyboard-shortcut" => Shortcut::keyboard(
                            &required(start, "first-keystroke")?,
                            attribute(start, "second-keystroke")?.as_deref(),
                        ),
                        b"keyboard-gesture-shortcut" => Shortcut::gesture(
                            &required(start, "keystroke")?,
                            &required(start, "modifier")?,
                        ),
                        _ => Shortcut::mouse(&required(start, "keystroke")?),
                    };
                    match parsed {
                        Ok(shortcut) => shortcuts.push(shortcut),
                        Err(error) => keymap.warnings.push(ShortcutWarning::new(
                            keymap.name.clone(),
                            id.clone(),
                            error.to_string(),
                        )),
                    }
                }
                other => bail!("unknown element <{}>", String::from_utf8_lossy(other)),
            }
        }
        keymap.context("no <keymap> element")
    }

    /// The keymap's name, for example `"Default for XWin"`.
    pub fn name(&self) -> &SharedString {
        &self.name
    }

    /// The name of the keymap this one derives from.
    pub fn parent(&self) -> Option<&SharedString> {
        self.parent.as_ref()
    }

    /// This keymap's own shortcuts for `id`: `None` when it inherits from the
    /// parent, an empty slice when it removes the parent's shortcuts.
    pub fn shortcuts(&self, id: &str) -> Option<&[Shortcut]> {
        self.entries.get(id).map(Vec::as_slice)
    }

    /// This keymap's own entries in document order.
    pub fn entries(&self) -> impl Iterator<Item = (&ActionId, &[Shortcut])> {
        self.entries.iter().map(|(id, s)| (id, s.as_slice()))
    }

    /// Shortcuts that were skipped while parsing.
    pub fn warnings(&self) -> &[ShortcutWarning] {
        &self.warnings
    }
}

fn attribute(start: &BytesStart<'_>, name: &str) -> anyhow::Result<Option<String>> {
    let Some(attribute) = start.try_get_attribute(name)? else {
        return Ok(None);
    };
    Ok(Some(
        attribute
            .normalized_value(XmlVersion::Implicit1_0)?
            .into_owned(),
    ))
}

fn required(start: &BytesStart<'_>, name: &str) -> anyhow::Result<String> {
    attribute(start, name)?.with_context(|| {
        format!(
            "<{}> is missing attribute {name:?}",
            String::from_utf8_lossy(start.name().as_ref())
        )
    })
}

/// The keymaps available by name, used to resolve inheritance.
#[derive(Clone, Debug, Default)]
pub struct KeymapLibrary {
    keymaps: HashMap<SharedString, Keymap>,
}

impl KeymapLibrary {
    /// An empty library.
    pub fn new() -> Self {
        Self::default()
    }

    /// The keymaps bundled with IntelliJ for Linux: `$default`,
    /// `Default for XWin`, `Default for GNOME` and `Default for KDE`.
    pub fn bundled() -> anyhow::Result<Self> {
        let mut library = Self::new();
        for xml in BUNDLED {
            library.insert(Keymap::parse(xml)?);
        }
        Ok(library)
    }

    /// Adds a keymap, replacing one with the same name.
    pub fn insert(&mut self, keymap: Keymap) -> Option<Keymap> {
        self.keymaps.insert(keymap.name.clone(), keymap)
    }

    /// The keymap called `name`.
    pub fn get(&self, name: &str) -> Option<&Keymap> {
        self.keymaps.get(name)
    }

    /// The names of all keymaps, sorted.
    pub fn names(&self) -> Vec<&SharedString> {
        let mut names: Vec<_> = self.keymaps.keys().collect();
        names.sort();
        names
    }

    /// Merges the keymap called `name` with its ancestors.
    ///
    /// Walking from the root ancestor down, each keymap's entry for an action
    /// replaces everything inherited for it; an empty entry removes it. This
    /// matches `KeymapImpl.getShortcutList`, which returns the keymap's own
    /// list when it has one and asks the parent otherwise.
    pub fn resolve(&self, name: &str) -> anyhow::Result<ResolvedKeymap> {
        let mut chain = Vec::new();
        let mut next = Some(name);
        while let Some(current) = next {
            let keymap = self
                .get(current)
                .with_context(|| format!("unknown keymap {current:?}"))?;
            if chain.iter().any(|k: &&Keymap| k.name == keymap.name) {
                bail!("keymap inheritance cycle through {current:?}");
            }
            chain.push(keymap);
            next = keymap.parent.as_deref();
        }

        let mut shortcuts: IndexMap<ActionId, Vec<Shortcut>> = IndexMap::new();
        let mut warnings = Vec::new();
        for keymap in chain.iter().rev() {
            for (id, own) in &keymap.entries {
                if own.is_empty() {
                    shortcuts.shift_remove(id);
                } else {
                    // `insert` keeps an inherited entry's position.
                    shortcuts.insert(id.clone(), own.clone());
                }
            }
            warnings.extend(keymap.warnings.iter().cloned());
        }
        Ok(ResolvedKeymap {
            name: chain[0].name.clone(),
            shortcuts,
            warnings,
        })
    }
}

/// A keymap merged with its ancestors: the shortcuts in effect.
#[derive(Clone, Debug)]
pub struct ResolvedKeymap {
    name: SharedString,
    shortcuts: IndexMap<ActionId, Vec<Shortcut>>,
    warnings: Vec<ShortcutWarning>,
}

impl ResolvedKeymap {
    /// The name of the keymap that was resolved.
    pub fn name(&self) -> &SharedString {
        &self.name
    }

    /// The shortcuts in effect for `id`, empty when it has none.
    pub fn shortcuts(&self, id: &str) -> &[Shortcut] {
        self.shortcuts.get(id).map_or(&[], Vec::as_slice)
    }

    /// Every action with shortcuts, root keymap's order first.
    pub fn entries(&self) -> impl Iterator<Item = (&ActionId, &[Shortcut])> {
        self.shortcuts.iter().map(|(id, s)| (id, s.as_slice()))
    }

    /// The actions bound to a double press of `key`, in keymap order.
    pub fn double_modifier_actions(&self, key: ModifierKey) -> impl Iterator<Item = &ActionId> {
        let gesture = Shortcut::DoubleModifier(key);
        self.shortcuts
            .iter()
            .filter(move |(_, shortcuts)| shortcuts.contains(&gesture))
            .map(|(id, _)| id)
    }

    /// Shortcuts skipped while parsing any keymap in the inheritance chain.
    pub fn warnings(&self) -> &[ShortcutWarning] {
        &self.warnings
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::display_shortcut;

    fn gpui_strings(keymap: &ResolvedKeymap, id: &str) -> Vec<String> {
        keymap
            .shortcuts(id)
            .iter()
            .filter_map(|s| match s {
                Shortcut::Keyboard(k) => Some(k.to_gpui().unwrap()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn bundled_parents_match_upstream() {
        let library = KeymapLibrary::bundled().unwrap();
        assert_eq!(
            library.names(),
            [
                "$default",
                "Default for GNOME",
                "Default for KDE",
                "Default for XWin"
            ]
        );
        assert_eq!(library.get("$default").unwrap().parent(), None);
        assert_eq!(
            library
                .get(LINUX_DEFAULT_KEYMAP)
                .unwrap()
                .parent()
                .map(|p| p.as_ref()),
            Some("$default")
        );
        for derived in ["Default for GNOME", "Default for KDE"] {
            assert_eq!(
                library.get(derived).unwrap().parent().map(|p| p.as_ref()),
                Some(LINUX_DEFAULT_KEYMAP)
            );
        }
    }

    #[test]
    fn resolves_xwin_spot_checks() {
        let library = KeymapLibrary::bundled().unwrap();
        let xwin = library.resolve(LINUX_DEFAULT_KEYMAP).unwrap();
        assert_eq!(gpui_strings(&xwin, "GotoAction"), ["ctrl-shift-a"]);
        assert_eq!(gpui_strings(&xwin, "GotoFile"), ["ctrl-shift-n"]);
        assert_eq!(gpui_strings(&xwin, "ReformatCode"), ["ctrl-alt-l"]);
        assert_eq!(gpui_strings(&xwin, "ShowIntentionActions"), ["alt-enter"]);
        assert_eq!(
            xwin.shortcuts("SearchEverywhere"),
            [Shortcut::DoubleModifier(ModifierKey::Shift)]
        );
        assert_eq!(
            display_shortcut(&xwin.shortcuts("SearchEverywhere")[0]),
            "Double Shift"
        );
        assert_eq!(
            xwin.double_modifier_actions(ModifierKey::Shift)
                .map(ActionId::as_str)
                .collect::<Vec<_>>(),
            ["SearchEverywhere"]
        );
        assert_eq!(
            xwin.double_modifier_actions(ModifierKey::Control)
                .map(ActionId::as_str)
                .collect::<Vec<_>>(),
            ["RunAnything"]
        );
        // XWin's own entries override $default.
        assert_eq!(gpui_strings(&xwin, "FileChooser.GoToRoot"), ["ctrl-/"]);
        assert_eq!(
            gpui_strings(&xwin, "SurroundWith"),
            ["ctrl-alt-shift-b", "ctrl-alt-t"]
        );
        // Two-stroke shortcuts survive inheritance.
        assert!(
            xwin.entries()
                .flat_map(|(_, s)| s)
                .any(|s| matches!(s, Shortcut::Keyboard(k) if k.second().is_some()))
        );
        assert!(xwin.warnings().is_empty(), "{:?}", xwin.warnings());
    }

    #[test]
    fn kde_overrides_xwin() {
        let library = KeymapLibrary::bundled().unwrap();
        let kde = library.resolve("Default for KDE").unwrap();
        assert_eq!(gpui_strings(&kde, "ReformatCode"), ["alt-shift-l"]);
        assert_eq!(gpui_strings(&kde, "GotoAction"), ["ctrl-shift-a"]);
    }

    #[test]
    fn child_entry_replaces_or_removes_parent_shortcuts() {
        let parent = Keymap::parse(
            r#"<keymap name="base" version="1">
                 <action id="Keep"><keyboard-shortcut first-keystroke="control K"/></action>
                 <action id="Remove"><keyboard-shortcut first-keystroke="control R"/></action>
                 <action id="Replace">
                   <keyboard-shortcut first-keystroke="control P"/>
                   <keyboard-shortcut first-keystroke="control Q"/>
                 </action>
               </keymap>"#,
        )
        .unwrap();
        let child = Keymap::parse(
            r#"<keymap name="child" parent="base" version="1">
                 <action id="Remove"/>
                 <action id="Replace"><keyboard-shortcut first-keystroke="alt P"/></action>
                 <action id="Added"><keyboard-shortcut first-keystroke="alt A"/></action>
               </keymap>"#,
        )
        .unwrap();
        assert_eq!(child.shortcuts("Remove"), Some(&[][..]));
        assert_eq!(child.shortcuts("Keep"), None);

        let mut library = KeymapLibrary::new();
        library.insert(parent);
        library.insert(child);
        let resolved = library.resolve("child").unwrap();
        assert_eq!(gpui_strings(&resolved, "Keep"), ["ctrl-k"]);
        assert!(resolved.shortcuts("Remove").is_empty());
        assert_eq!(gpui_strings(&resolved, "Replace"), ["alt-p"]);
        assert_eq!(gpui_strings(&resolved, "Added"), ["alt-a"]);
        let order: Vec<_> = resolved.entries().map(|(id, _)| id.as_str()).collect();
        assert_eq!(order, ["Keep", "Replace", "Added"]);
    }

    #[test]
    fn unparseable_shortcuts_become_warnings() {
        let keymap = Keymap::parse(
            r#"<keymap name="bad">
                 <action id="A">
                   <keyboard-shortcut first-keystroke="hyper A"/>
                   <keyboard-shortcut first-keystroke="control A"/>
                 </action>
               </keymap>"#,
        )
        .unwrap();
        assert_eq!(keymap.shortcuts("A").unwrap().len(), 1);
        assert_eq!(keymap.warnings().len(), 1);
        assert_eq!(keymap.warnings()[0].action_id().as_str(), "A");
    }

    #[test]
    fn rejects_malformed_documents() {
        assert!(Keymap::parse("<nothing/>").is_err());
        assert!(Keymap::parse(r#"<keymap name="x"><bogus/></keymap>"#).is_err());
        assert!(Keymap::parse(r#"<keymap><action id="A"/></keymap>"#).is_err());

        let mut library = KeymapLibrary::new();
        library.insert(Keymap::parse(r#"<keymap name="a" parent="b"/>"#).unwrap());
        library.insert(Keymap::parse(r#"<keymap name="b" parent="a"/>"#).unwrap());
        assert!(library.resolve("a").is_err());
        assert!(library.resolve("missing").is_err());
    }
}
