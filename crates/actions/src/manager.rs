//! [`KeymapManager`]: the keymaps the application offers and the one in
//! effect, as IntelliJ's `KeymapManagerImpl` keeps them.
//!
//! Three kinds of keymaps live side by side: the bundled ones, the ones
//! plugins ship (`[[keymaps]]`), and the user's own, which are IntelliJ
//! keymap files in `<config>/keymaps/<name>.xml`. The user's choice of
//! keymap is kept in `<config>/keymap.xml`, the file IntelliJ keeps it in.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, bail};
use gpui_kit::{App, Global, SharedString};
use indexmap::IndexMap;
use quick_xml::events::Event;
use quick_xml::reader::Reader;

use crate::keymap::keymap_presentable_name;
use crate::{
    ActionRegistry, DefaultShortcuts, InstallReport, Keymap, KeymapLibrary, ResolvedKeymap,
    replace_keymap,
};

/// Where a keymap comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum KeymapKind {
    /// One of IntelliJ's keymaps bundled with the application.
    Bundled,
    /// Shipped by the plugin with this id.
    Plugin(SharedString),
    /// The user's own, saved in the configuration directory. Only these can
    /// be edited, renamed and deleted.
    Custom,
}

/// A keymap as the Keymap settings page lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeymapInfo {
    name: SharedString,
    parent: Option<SharedString>,
    kind: KeymapKind,
}

impl KeymapInfo {
    /// The keymap's name.
    pub fn name(&self) -> &SharedString {
        &self.name
    }

    /// The keymap it derives from.
    pub fn parent(&self) -> Option<&SharedString> {
        self.parent.as_ref()
    }

    /// Where it comes from.
    pub fn kind(&self) -> &KeymapKind {
        &self.kind
    }

    /// The name IntelliJ shows (`Keymap.getPresentableName`).
    pub fn presentable_name(&self) -> SharedString {
        keymap_presentable_name(&self.name)
    }
}

/// The application's keymaps and the user's choice among them; a GPUI
/// global.
///
/// [`install_active_keymap`] resolves the keymap in effect and binds it.
/// Call it after anything here changes and after plugin actions come and
/// go, since a plugin action's default shortcuts bind only while the action
/// is registered.
pub struct KeymapManager {
    library: KeymapLibrary,
    kinds: HashMap<SharedString, KeymapKind>,
    plugin_defaults: IndexMap<SharedString, Vec<DefaultShortcuts>>,
    config_dir: Option<PathBuf>,
    custom_files: HashMap<SharedString, PathBuf>,
    default_name: SharedString,
    preferred: Option<SharedString>,
}

impl Global for KeymapManager {}

/// The file name IntelliJ gives a keymap called `name`
/// (`FileUtil.sanitizeFileName`): characters a file system rejects become
/// underscores.
pub fn keymap_file_name(name: &str) -> String {
    let stem: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    format!("{stem}.xml")
}

impl KeymapManager {
    /// The bundled keymaps, with `default_name` (one of them) in effect.
    pub fn new(default_name: impl Into<SharedString>) -> anyhow::Result<Self> {
        let library = KeymapLibrary::bundled()?;
        let default_name = default_name.into();
        if library.get(&default_name).is_none() {
            bail!("the default keymap {default_name:?} is not bundled");
        }
        let kinds = library
            .keymaps()
            .map(|keymap| (keymap.name().clone(), KeymapKind::Bundled))
            .collect();
        Ok(Self {
            library,
            kinds,
            plugin_defaults: IndexMap::new(),
            config_dir: None,
            custom_files: HashMap::new(),
            default_name,
            preferred: None,
        })
    }

    /// The manager global, if the application installed one.
    pub fn try_global(cx: &App) -> Option<&Self> {
        cx.try_global::<Self>()
    }

    /// Reads the user's keymaps from `<dir>/keymaps/*.xml` and their choice
    /// from `<dir>/keymap.xml`, and saves there from now on. Returns what
    /// could not be read.
    pub fn load_config(&mut self, dir: impl Into<PathBuf>) -> Vec<String> {
        let dir = dir.into();
        let mut problems = Vec::new();
        let keymaps_dir = dir.join("keymaps");
        let mut files: Vec<PathBuf> = std::fs::read_dir(&keymaps_dir)
            .map(|entries| {
                entries
                    .filter_map(|entry| entry.ok().map(|entry| entry.path()))
                    .filter(|path| path.extension().is_some_and(|ext| ext == "xml"))
                    .collect()
            })
            .unwrap_or_default();
        files.sort();
        for path in files {
            let keymap = std::fs::read_to_string(&path)
                .map_err(anyhow::Error::from)
                .and_then(|xml| Keymap::parse(&xml));
            match keymap {
                Ok(keymap) if self.kinds.contains_key(keymap.name()) => problems.push(format!(
                    "{}: a keymap called {:?} exists already",
                    path.display(),
                    keymap.name()
                )),
                Ok(keymap) => {
                    let name = keymap.name().clone();
                    self.kinds.insert(name.clone(), KeymapKind::Custom);
                    self.custom_files.insert(name, path);
                    self.library.insert(keymap);
                }
                Err(error) => problems.push(format!("{}: {error:#}", path.display())),
            }
        }
        match std::fs::read_to_string(dir.join("keymap.xml")) {
            Ok(xml) => match read_active_keymap(&xml) {
                Ok(active) => self.preferred = active,
                Err(error) => problems.push(format!("keymap.xml: {error:#}")),
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => problems.push(format!("keymap.xml: {error}")),
        }
        self.config_dir = Some(dir);
        problems
    }

    /// Adds the keymaps and action default shortcuts of the plugin
    /// `plugin_id`, replacing what it added before. A keymap whose name is
    /// taken is skipped; the returned messages say which.
    pub fn add_plugin(
        &mut self,
        plugin_id: impl Into<SharedString>,
        keymaps: Vec<Keymap>,
        defaults: Vec<DefaultShortcuts>,
    ) -> Vec<String> {
        let plugin_id = plugin_id.into();
        self.remove_plugin(&plugin_id);
        let mut problems = Vec::new();
        for keymap in keymaps {
            if self.kinds.contains_key(keymap.name()) {
                problems.push(format!(
                    "plugin {plugin_id}: a keymap called {:?} exists already",
                    keymap.name()
                ));
                continue;
            }
            self.kinds
                .insert(keymap.name().clone(), KeymapKind::Plugin(plugin_id.clone()));
            self.library.insert(keymap);
        }
        // A keymap whose parent is unknown cannot be selected.
        let unresolved: Vec<SharedString> = self
            .kinds
            .iter()
            .filter(|(name, kind)| {
                matches!(kind, KeymapKind::Plugin(id) if *id == plugin_id)
                    && self.library.resolve(name).is_err()
            })
            .map(|(name, _)| name.clone())
            .collect();
        for name in unresolved {
            let parent = self
                .library
                .remove(&name)
                .and_then(|keymap| keymap.parent().cloned())
                .unwrap_or_default();
            self.kinds.remove(&name);
            problems.push(format!(
                "plugin {plugin_id}: the keymap {name:?} derives from {parent:?}, which is not available"
            ));
        }
        if !defaults.is_empty() {
            self.plugin_defaults.insert(plugin_id, defaults);
        }
        problems
    }

    /// Whether a plugin declared default shortcuts for the action `id`.
    pub fn has_plugin_defaults(&self, id: &str) -> bool {
        self.plugin_defaults
            .values()
            .flatten()
            .any(|defaults| defaults.id().as_str() == id)
    }

    /// Whether the plugin `plugin_id` has added keymaps or default
    /// shortcuts.
    pub fn has_plugin(&self, plugin_id: &str) -> bool {
        self.plugin_defaults.contains_key(plugin_id)
            || self
                .kinds
                .values()
                .any(|kind| matches!(kind, KeymapKind::Plugin(id) if id == plugin_id))
    }

    /// Removes what the plugin `plugin_id` added. Returns whether it had
    /// added anything.
    pub fn remove_plugin(&mut self, plugin_id: &str) -> bool {
        let names: Vec<SharedString> = self
            .kinds
            .iter()
            .filter(|(_, kind)| matches!(kind, KeymapKind::Plugin(id) if id == plugin_id))
            .map(|(name, _)| name.clone())
            .collect();
        for name in &names {
            self.kinds.remove(name);
            self.library.remove(name);
        }
        let had_defaults = self.plugin_defaults.shift_remove(plugin_id).is_some();
        !names.is_empty() || had_defaults
    }

    /// Every keymap, in the order IntelliJ lists them (`keymapComparator`):
    /// grouped under the keymap each user keymap derives from, the default
    /// keymap's group first, then by presentable name.
    pub fn keymaps(&self) -> Vec<KeymapInfo> {
        let mut infos: Vec<KeymapInfo> = self
            .library
            .keymaps()
            .map(|keymap| KeymapInfo {
                name: keymap.name().clone(),
                parent: keymap.parent().cloned(),
                kind: self
                    .kinds
                    .get(keymap.name())
                    .cloned()
                    .unwrap_or(KeymapKind::Bundled),
            })
            .collect();
        sort_keymaps(&mut infos, &self.default_name);
        infos
    }

    /// Where the keymap `name` comes from.
    pub fn kind(&self, name: &str) -> Option<&KeymapKind> {
        self.kinds.get(name)
    }

    /// The keymap called `name`.
    pub fn keymap(&self, name: &str) -> Option<&Keymap> {
        self.library.get(name)
    }

    /// The user's keymaps.
    pub fn custom_keymaps(&self) -> Vec<Keymap> {
        let mut keymaps: Vec<Keymap> = self
            .library
            .keymaps()
            .filter(|keymap| self.kinds.get(keymap.name()) == Some(&KeymapKind::Custom))
            .cloned()
            .collect();
        keymaps.sort_by(|a, b| a.name().cmp(b.name()));
        keymaps
    }

    /// Every keymap with the default shortcuts of the plugin actions for
    /// which `registered` is true.
    pub fn library(&self, registered: impl Fn(&str) -> bool) -> KeymapLibrary {
        let mut library = self.library.clone();
        for defaults in self.plugin_defaults.values().flatten() {
            if registered(defaults.id().as_str()) {
                library.add_defaults(defaults.clone());
            }
        }
        library
    }

    /// The keymap the application selects when the user chose none, or the
    /// one they chose is gone.
    pub fn default_name(&self) -> &SharedString {
        &self.default_name
    }

    /// The keymap the user chose, whether or not it is available now.
    pub fn preferred_name(&self) -> Option<&SharedString> {
        self.preferred.as_ref()
    }

    /// The keymap in effect: the user's choice while it resolves (a plugin
    /// keymap goes away with its plugin), else the default one.
    pub fn active_name(&self) -> SharedString {
        self.preferred
            .clone()
            .filter(|name| self.library.resolve(name).is_ok())
            .unwrap_or_else(|| self.default_name.clone())
    }

    /// Makes `name` the user's choice, without saving it.
    pub fn set_preferred(&mut self, name: impl Into<SharedString>) {
        self.preferred = Some(name.into());
    }

    /// Replaces the user's keymaps with `custom` and chooses `active`, as
    /// the Keymap page's Apply does (`KeymapSchemeManager.apply`): writes
    /// the keymap files, deletes the ones of keymaps that are gone, and
    /// saves the choice. Names must be non-empty and unique.
    pub fn apply(&mut self, custom: Vec<Keymap>, active: SharedString) -> anyhow::Result<()> {
        let mut names = std::collections::HashSet::new();
        for keymap in &custom {
            if keymap.name().trim().is_empty() {
                bail!("All keymaps should have non empty names");
            }
            let taken = self
                .kinds
                .get(keymap.name())
                .is_some_and(|kind| *kind != KeymapKind::Custom);
            if taken || !names.insert(keymap.name().clone()) {
                bail!("All keymaps should have unique names");
            }
        }
        let old: Vec<SharedString> = self
            .kinds
            .iter()
            .filter(|(_, kind)| **kind == KeymapKind::Custom)
            .map(|(name, _)| name.clone())
            .collect();
        let previous: HashMap<SharedString, Keymap> = old
            .iter()
            .filter_map(|name| {
                self.kinds.remove(name);
                self.library
                    .remove(name)
                    .map(|keymap| (name.clone(), keymap))
            })
            .collect();
        let mut old_files = std::mem::take(&mut self.custom_files);
        let mut result = Ok(());
        for keymap in custom {
            let name = keymap.name().clone();
            if let Some(dir) = &self.config_dir {
                let path = dir.join("keymaps").join(keymap_file_name(&name));
                let unchanged = previous
                    .get(&name)
                    .is_some_and(|old| old.same_content(&keymap))
                    && old_files.get(&name) == Some(&path)
                    && path.exists();
                if !unchanged && let Err(error) = write_file(&path, &keymap.to_xml()) {
                    result = Err(error);
                }
                old_files.retain(|_, old| *old != path);
                self.custom_files.insert(name.clone(), path);
            }
            self.kinds.insert(name, KeymapKind::Custom);
            self.library.insert(keymap);
        }
        for path in old_files.values() {
            if let Err(error) = std::fs::remove_file(path)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                result =
                    Err(anyhow::Error::from(error).context(format!("deleting {}", path.display())));
            }
        }
        self.preferred = Some(active);
        if let Err(error) = self.save_choice() {
            result = Err(error);
        }
        result
    }

    /// Saves the user's choice in `<config>/keymap.xml`.
    fn save_choice(&self) -> anyhow::Result<()> {
        let (Some(dir), Some(name)) = (&self.config_dir, &self.preferred) else {
            return Ok(());
        };
        let xml = format!(
            "<application>\n  <component name=\"KeymapManager\">\n    <active_keymap name=\"{}\" />\n  </component>\n</application>\n",
            quick_xml::escape::escape(name.as_ref())
        );
        write_file(&dir.join("keymap.xml"), &xml)
    }

    /// Resolves the keymap in effect, with the default shortcuts of the
    /// plugin actions `registered` says exist.
    pub fn resolve_active(
        &self,
        registered: impl Fn(&str) -> bool,
    ) -> anyhow::Result<ResolvedKeymap> {
        let library = self.library(registered);
        library
            .resolve(&self.active_name())
            .or_else(|_| library.resolve(&self.default_name))
    }
}

fn write_file(path: &Path, contents: &str) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    std::fs::write(path, contents).with_context(|| format!("writing {}", path.display()))
}

/// The `name` of the `<active_keymap>` in IntelliJ's `keymap.xml`.
fn read_active_keymap(xml: &str) -> anyhow::Result<Option<SharedString>> {
    let mut reader = Reader::from_str(xml);
    loop {
        match reader.read_event()? {
            Event::Start(start) | Event::Empty(start)
                if start.name().as_ref() == b"active_keymap" =>
            {
                let name = start
                    .try_get_attribute("name")?
                    .context("<active_keymap> has no name")?
                    .normalized_value(quick_xml::XmlVersion::Implicit1_0)?
                    .into_owned();
                return Ok(Some(name.into()));
            }
            Event::Eof => return Ok(None),
            _ => {}
        }
    }
}

/// Sorts as `keymapComparator`: a user keymap goes with its parent; the
/// default keymap's group comes first, then groups by presentable name; in
/// a group the bundled or plugin keymap comes first, then the user's by
/// name.
fn sort_keymaps(infos: &mut [KeymapInfo], default_name: &str) {
    let group_of = |info: &KeymapInfo| -> SharedString {
        match (&info.kind, &info.parent) {
            (KeymapKind::Custom, Some(parent)) => parent.clone(),
            _ => info.name.clone(),
        }
    };
    let rank = |name: &SharedString| (name.as_ref() != default_name, keymap_presentable_name(name));
    infos.sort_by(|a, b| {
        let (group_a, group_b) = (group_of(a), group_of(b));
        rank(&group_a)
            .cmp(&rank(&group_b))
            .then_with(|| (a.kind == KeymapKind::Custom).cmp(&(b.kind == KeymapKind::Custom)))
            .then_with(|| keymap_presentable_name(&a.name).cmp(&keymap_presentable_name(&b.name)))
    });
}

/// Whether `id` is a registered action: it has a spec or a handler.
pub fn is_registered(id: &str, cx: &App) -> bool {
    cx.try_global::<ActionRegistry>()
        .is_some_and(|registry| registry.spec(id).is_some() || registry.has_handler(id))
}

/// Resolves the keymap in effect from the [`KeymapManager`] global and binds
/// it in place of the one bound before ([`replace_keymap`]). Does nothing
/// without the global.
pub fn install_active_keymap(cx: &mut App) -> Option<InstallReport> {
    let manager = cx.try_global::<KeymapManager>()?;
    let resolved = match manager.resolve_active(|id| is_registered(id, cx)) {
        Ok(resolved) => resolved,
        Err(error) => {
            log::warn!("cannot resolve the keymap: {error:#}");
            return None;
        }
    };
    Some(replace_keymap(&resolved, cx))
}
