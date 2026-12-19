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

use crate::{ActionId, KeyboardShortcut, ModifierKey, Shortcut};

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

    /// An empty keymap called `name` that inherits everything from
    /// `parent`, as `KeymapImpl.deriveKeymap` makes a copy of a bundled one.
    pub fn new(name: impl Into<SharedString>, parent: Option<SharedString>) -> Self {
        Self {
            name: name.into(),
            parent,
            entries: IndexMap::new(),
            warnings: Vec::new(),
        }
    }

    /// Renames the keymap.
    pub fn set_name(&mut self, name: impl Into<SharedString>) {
        self.name = name.into();
    }

    /// Changes the keymap it derives from.
    pub fn set_parent(&mut self, parent: Option<SharedString>) {
        self.parent = parent;
    }

    /// Gives `id` its own shortcuts, replacing what it inherits; an empty
    /// list removes the inherited ones.
    pub fn set_shortcuts(&mut self, id: impl Into<ActionId>, shortcuts: Vec<Shortcut>) {
        self.entries.insert(id.into(), shortcuts);
    }

    /// Drops this keymap's own entry for `id`, so it inherits again
    /// (`KeymapImpl.clearOwnActionsId`). Returns whether there was one.
    pub fn clear_shortcuts(&mut self, id: &str) -> bool {
        self.entries.shift_remove(id).is_some()
    }

    /// Drops every own entry (`KeymapImpl.clearOwnActionsIds`).
    pub fn clear_all_shortcuts(&mut self) {
        self.entries.clear();
    }

    /// Whether this keymap has any entry of its own.
    pub fn has_own_entries(&self) -> bool {
        !self.entries.is_empty()
    }

    /// Whether the two keymaps have the same name, parent and own entries,
    /// whatever their order.
    pub fn same_content(&self, other: &Keymap) -> bool {
        self.name == other.name
            && self.parent == other.parent
            && self.entries.len() == other.entries.len()
            && self
                .entries
                .iter()
                .all(|(id, shortcuts)| other.entries.get(id) == Some(shortcuts))
    }

    /// The keymap as IntelliJ writes a keymap file (`KeymapImpl.writeScheme`):
    /// a `<keymap>` with its name and parent, then its own entries sorted by
    /// action id.
    pub fn to_xml(&self) -> String {
        let mut out = String::from("<keymap version=\"1\"");
        push_attribute(&mut out, "name", &self.name);
        if let Some(parent) = &self.parent {
            push_attribute(&mut out, "parent", parent);
        }
        if self.entries.is_empty() {
            out.push_str(" />\n");
            return out;
        }
        out.push_str(">\n");
        let mut ids: Vec<&ActionId> = self.entries.keys().collect();
        ids.sort();
        for id in ids {
            let shortcuts = &self.entries[id.as_str()];
            out.push_str("  <action");
            push_attribute(&mut out, "id", id.as_str());
            if shortcuts.is_empty() {
                out.push_str(" />\n");
                continue;
            }
            out.push_str(">\n");
            for shortcut in shortcuts {
                let (element, attributes) = shortcut.xml_element();
                out.push_str("    <");
                out.push_str(element);
                for (name, value) in attributes {
                    push_attribute(&mut out, name, &value);
                }
                out.push_str(" />\n");
            }
            out.push_str("  </action>\n");
        }
        out.push_str("</keymap>\n");
        out
    }
}

fn push_attribute(out: &mut String, name: &str, value: &str) {
    out.push(' ');
    out.push_str(name);
    out.push_str("=\"");
    out.push_str(&quick_xml::escape::escape(value));
    out.push('"');
}

/// The default shortcuts a plugin declares for one of its actions
/// (`[[actions]]` in `plugin.toml`, IntelliJ's `<keyboard-shortcut>` in an
/// `<action>` of `plugin.xml`).
///
/// They count as entries of the bundled keymaps: a per-keymap entry belongs
/// to that keymap, the plain shortcut to the root keymap. So a keymap's own
/// entry for the action, a user's customisation included, wins over them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DefaultShortcuts {
    id: ActionId,
    shortcuts: Vec<Shortcut>,
    keymaps: IndexMap<SharedString, Vec<Shortcut>>,
}

impl DefaultShortcuts {
    /// No shortcuts yet for `id`.
    pub fn new(id: impl Into<ActionId>) -> Self {
        Self {
            id: id.into(),
            shortcuts: Vec::new(),
            keymaps: IndexMap::new(),
        }
    }

    /// Parses a manifest entry: the plain shortcut and the per-keymap ones,
    /// in [`KeyboardShortcut::parse`] syntax.
    pub fn parse<'a>(
        id: &str,
        shortcut: Option<&str>,
        keymaps: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Result<Self, crate::ShortcutError> {
        let mut defaults = Self::new(ActionId::from(id.to_owned()));
        if let Some(shortcut) = shortcut {
            defaults
                .shortcuts
                .push(Shortcut::Keyboard(KeyboardShortcut::parse(shortcut)?));
        }
        for (keymap, shortcut) in keymaps {
            defaults
                .keymaps
                .entry(SharedString::from(keymap.to_owned()))
                .or_default()
                .push(Shortcut::Keyboard(KeyboardShortcut::parse(shortcut)?));
        }
        Ok(defaults)
    }

    /// Adds a shortcut for every keymap without its own.
    pub fn with_shortcut(mut self, shortcut: Shortcut) -> Self {
        self.shortcuts.push(shortcut);
        self
    }

    /// Adds a shortcut for the keymap `keymap` and the ones derived from it.
    pub fn with_keymap_shortcut(
        mut self,
        keymap: impl Into<SharedString>,
        shortcut: Shortcut,
    ) -> Self {
        self.keymaps
            .entry(keymap.into())
            .or_default()
            .push(shortcut);
        self
    }

    /// The action.
    pub fn id(&self) -> &ActionId {
        &self.id
    }

    /// The shortcuts for keymaps without their own.
    pub fn shortcuts(&self) -> &[Shortcut] {
        &self.shortcuts
    }

    /// The shortcuts for the keymap `name`, if it has its own.
    pub fn for_keymap(&self, name: &str) -> Option<&[Shortcut]> {
        self.keymaps.get(name).map(Vec::as_slice)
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
    defaults: IndexMap<ActionId, DefaultShortcuts>,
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

    /// The keymap called `name`, mutably.
    pub fn get_mut(&mut self, name: &str) -> Option<&mut Keymap> {
        self.keymaps.get_mut(name)
    }

    /// Removes the keymap called `name`.
    pub fn remove(&mut self, name: &str) -> Option<Keymap> {
        self.keymaps.remove(name)
    }

    /// Every keymap, in no particular order.
    pub fn keymaps(&self) -> impl Iterator<Item = &Keymap> {
        self.keymaps.values()
    }

    /// Adds the default shortcuts of a plugin action, replacing earlier ones
    /// for the same action. [`resolve`](Self::resolve) applies them.
    pub fn add_defaults(&mut self, defaults: DefaultShortcuts) {
        self.defaults.insert(defaults.id.clone(), defaults);
    }

    /// The plugin actions' default shortcuts.
    pub fn defaults(&self) -> impl Iterator<Item = &DefaultShortcuts> {
        self.defaults.values()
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
        // A plugin action's defaults: the nearest keymap with its own entry
        // wins; else the nearest per-keymap default; else the plain one.
        for defaults in self.defaults.values() {
            let id = defaults.id.as_str();
            let mut chosen = Some(defaults.shortcuts.as_slice());
            for keymap in &chain {
                if keymap.entries.contains_key(id) {
                    chosen = None;
                    break;
                }
                if let Some(own) = defaults.for_keymap(&keymap.name) {
                    chosen = Some(own);
                    break;
                }
            }
            if let Some(own) = chosen.filter(|own| !own.is_empty()) {
                shortcuts.insert(defaults.id.clone(), own.to_vec());
            }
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

    /// The other actions whose keyboard shortcuts conflict with giving
    /// `shortcut` to `action_id`, with those shortcuts, in keymap order
    /// (`KeymapImpl.getConflicts`). `EditorX` does not conflict with `$X`,
    /// which IntelliJ binds as one action.
    pub fn conflicts(
        &self,
        action_id: &str,
        shortcut: &KeyboardShortcut,
    ) -> Vec<(ActionId, Vec<KeyboardShortcut>)> {
        let twin = action_id
            .strip_prefix("Editor")
            .map(|rest| format!("${rest}"));
        self.shortcuts
            .iter()
            .filter(|(id, _)| id.as_str() != action_id && twin.as_deref() != Some(id.as_str()))
            .filter_map(|(id, shortcuts)| {
                let conflicting: Vec<KeyboardShortcut> = shortcuts
                    .iter()
                    .filter_map(|s| match s {
                        Shortcut::Keyboard(k) if k.conflicts_with(shortcut) => Some(k.clone()),
                        _ => None,
                    })
                    .collect();
                (!conflicting.is_empty()).then(|| (id.clone(), conflicting))
            })
            .collect()
    }

    /// The actions bound to `shortcut` exactly, in keymap order.
    pub fn actions_for(&self, shortcut: &Shortcut) -> impl Iterator<Item = &ActionId> {
        self.shortcuts
            .iter()
            .filter(move |(_, shortcuts)| shortcuts.contains(shortcut))
            .map(|(id, _)| id)
    }
}

/// IntelliJ's display name of a keymap (`DefaultKeymap.getKeymapPresentableName`):
/// `$default` is "Windows", the Linux keymaps are "XWin", "GNOME" and "KDE";
/// other keymaps show their name.
pub fn keymap_presentable_name(name: &str) -> SharedString {
    match name {
        "$default" => "Windows".into(),
        "Default for GNOME" => "GNOME".into(),
        "Default for KDE" => "KDE".into(),
        LINUX_DEFAULT_KEYMAP => "XWin".into(),
        other => SharedString::from(other.to_owned()),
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
            "Shift Shift"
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
