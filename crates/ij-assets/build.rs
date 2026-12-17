//! Generates the typed icon catalog from `assets/ij/icons/expui`.
//!
//! Every icon becomes a `pub const` [`IconKey`] in a module tree mirroring the
//! folders (`general/chevronDown.svg` becomes `icons::general::CHEVRON_DOWN`).
//! Variant selection (size fallback, dark fallback) is resolved here, so the
//! runtime lookup is a table index.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::{env, fs};

/// Sizes in the order of `IconSize` discriminants: `XSmall`, `Small`, `Toolbar`.
const SIZES: [u32; 3] = [14, 16, 20];
const BASE_SIZE: u32 = 16;
const ASSET_PREFIX: &str = "ij/icons/";

#[derive(Default)]
struct Variants {
    /// `(size, dark)` pairs that exist on disk.
    files: BTreeSet<(u32, bool)>,
}

impl Variants {
    fn has_size(&self, size: u32) -> bool {
        self.files.contains(&(size, false)) || self.files.contains(&(size, true))
    }

    /// The size whose file is drawn when `size` is requested. IntelliJ uses
    /// the `@WxH` custom version when present and scales the base icon
    /// otherwise (`loadIconCustomVersionOrScale`).
    fn resolve_size(&self, size: u32) -> u32 {
        [size, BASE_SIZE, 20, 14]
            .into_iter()
            .find(|candidate| self.has_size(*candidate))
            .expect("an icon has at least one file")
    }

    fn file(&self, name: &str, size: u32, dark: bool) -> String {
        let size = self.resolve_size(size);
        let dark = if self.files.contains(&(size, dark)) {
            dark
        } else {
            !dark
        };
        let mut path = format!("{ASSET_PREFIX}{name}");
        if size != BASE_SIZE {
            write!(path, "@{size}x{size}").unwrap();
        }
        if dark {
            path.push_str("_dark");
        }
        path.push_str(".svg");
        path
    }
}

#[derive(Default)]
struct Module {
    /// Folder path relative to the icon root, for docs.
    dir: String,
    icons: BTreeMap<String, String>,
    children: BTreeMap<String, Module>,
}

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let root = manifest.join("../../assets/ij/icons/expui");
    println!("cargo:rerun-if-changed={}", root.display());

    let mut icons: BTreeMap<String, Variants> = BTreeMap::new();
    collect(&root, &root, &mut icons);
    assert!(!icons.is_empty(), "no icons found in {}", root.display());

    let mut out = String::new();
    let mut tree = Module::default();
    for name in icons.keys() {
        let mut module = &mut tree;
        let mut segments: Vec<&str> = name.split('/').collect();
        let stem = segments.pop().unwrap();
        let mut dir_path = String::new();
        for dir in segments {
            if !dir_path.is_empty() {
                dir_path.push('/');
            }
            dir_path.push_str(dir);
            module = module.children.entry(module_ident(dir)).or_default();
            module.dir.clone_from(&dir_path);
        }
        let ident = const_ident(stem);
        if let Some(previous) = module.icons.insert(ident.clone(), name.clone()) {
            panic!("icons `{previous}` and `{name}` both map to `{ident}`");
        }
    }

    let mut entries = Vec::new();
    for (name, variants) in &icons {
        let paths: Vec<String> = SIZES
            .iter()
            .map(|size| {
                format!(
                    "[{:?}, {:?}]",
                    variants.file(name, *size, false),
                    variants.file(name, *size, true)
                )
            })
            .collect();
        let sizes = SIZES
            .iter()
            .enumerate()
            .filter(|(_, size)| variants.has_size(**size))
            .fold(0u8, |mask, (ix, _)| mask | (1 << ix));
        entries.push((
            name.clone(),
            format!(
                "crate::icon::IconKey::from_entry(&crate::icon::IconEntry {{ name: {name:?}, \
                 paths: [{}], sizes: {sizes} }})",
                paths.join(", ")
            ),
        ));
    }
    let entries: BTreeMap<String, String> = entries.into_iter().collect();

    writeln!(
        out,
        "/// Typed keys for every icon in the IntelliJ New UI (`expui`) set, one module per folder."
    )
    .unwrap();
    writeln!(out, "pub mod icons {{").unwrap();
    write_module(&mut out, &tree, &entries, &icons);
    writeln!(out, "}}").unwrap();

    // Sorted by name for binary search.
    writeln!(
        out,
        "pub(crate) static ALL_ICONS: [crate::icon::IconKey; {}] = [",
        icons.len()
    )
    .unwrap();
    for name in icons.keys() {
        writeln!(out, "    {},", const_path(name)).unwrap();
    }
    writeln!(out, "];").unwrap();

    let out_path = PathBuf::from(env::var("OUT_DIR").unwrap()).join("icons.rs");
    fs::write(out_path, out).unwrap();
}

fn write_module(
    out: &mut String,
    module: &Module,
    entries: &BTreeMap<String, String>,
    icons: &BTreeMap<String, Variants>,
) {
    for (ident, name) in &module.icons {
        let variants = &icons[name];
        let sizes: Vec<String> = SIZES
            .iter()
            .filter(|size| variants.has_size(**size))
            .map(|size| format!("{size}px"))
            .collect();
        let dark = if variants.files.iter().any(|(_, dark)| *dark) {
            "light and dark"
        } else {
            "light only"
        };
        writeln!(
            out,
            "/// `{name}`: {}, {dark}.\npub const {ident}: crate::icon::IconKey = {};",
            sizes.join(", "),
            entries[name]
        )
        .unwrap();
    }
    for (ident, child) in &module.children {
        writeln!(
            out,
            "/// Icons in the `{}` folder.\npub mod {ident} {{",
            child.dir
        )
        .unwrap();
        write_module(out, child, entries, icons);
        writeln!(out, "}}").unwrap();
    }
}

fn collect(root: &Path, dir: &Path, icons: &mut BTreeMap<String, Variants>) {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .unwrap_or_else(|err| panic!("read {}: {err}", dir.display()))
        .map(|entry| entry.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            collect(root, &path, icons);
            continue;
        }
        if path.extension().and_then(|ext| ext.to_str()) != Some("svg") {
            continue;
        }
        let relative = path.strip_prefix(root).unwrap();
        let relative = relative
            .to_str()
            .expect("icon paths are UTF-8")
            .replace('\\', "/");
        let mut stem = relative.strip_suffix(".svg").unwrap();
        let dark = match stem.strip_suffix("_dark") {
            Some(rest) => {
                stem = rest;
                true
            }
            None => false,
        };
        let mut size = BASE_SIZE;
        if let Some((rest, suffix)) = stem.rsplit_once('@') {
            let (width, height) = suffix
                .split_once('x')
                .unwrap_or_else(|| panic!("unexpected size suffix in {relative}"));
            assert_eq!(width, height, "non-square icon {relative}");
            size = width.parse().unwrap();
            assert!(SIZES.contains(&size), "unsupported icon size in {relative}");
            stem = rest;
        }
        icons
            .entry(stem.to_owned())
            .or_default()
            .files
            .insert((size, dark));
    }
}

/// Splits `camelCase`, `PascalCase`, acronyms (`profileCPU`) and `_` into words.
fn words(name: &str) -> Vec<String> {
    let chars: Vec<char> = name.chars().collect();
    let mut words = Vec::new();
    let mut current = String::new();
    for (ix, &ch) in chars.iter().enumerate() {
        if ch == '_' || ch == '-' || ch == '.' {
            if !current.is_empty() {
                words.push(std::mem::take(&mut current));
            }
            continue;
        }
        if ch.is_ascii_uppercase() && !current.is_empty() {
            let prev = chars[ix - 1];
            let next_lower = chars
                .get(ix + 1)
                .is_some_and(|next| next.is_ascii_lowercase());
            if prev.is_ascii_lowercase()
                || prev.is_ascii_digit()
                || (prev.is_ascii_uppercase() && next_lower)
            {
                words.push(std::mem::take(&mut current));
            }
        }
        current.push(ch);
    }
    if !current.is_empty() {
        words.push(current);
    }
    words
}

fn const_ident(stem: &str) -> String {
    let ident = words(stem)
        .iter()
        .map(|word| word.to_ascii_uppercase())
        .collect::<Vec<_>>()
        .join("_");
    if ident.starts_with(|ch: char| ch.is_ascii_digit()) {
        format!("_{ident}")
    } else {
        ident
    }
}

fn module_ident(dir: &str) -> String {
    let ident = words(dir)
        .iter()
        .map(|word| word.to_ascii_lowercase())
        .collect::<Vec<_>>()
        .join("_");
    match ident.as_str() {
        "type" | "mod" | "use" | "self" | "super" | "crate" | "move" | "ref" | "box" | "loop"
        | "match" | "impl" | "trait" | "struct" | "enum" | "fn" | "static" | "const" => {
            format!("r#{ident}")
        }
        _ => ident,
    }
}

fn const_path(name: &str) -> String {
    let mut segments: Vec<&str> = name.split('/').collect();
    let stem = segments.pop().unwrap();
    let mut path = String::from("icons::");
    for dir in segments {
        path.push_str(&module_ident(dir));
        path.push_str("::");
    }
    path.push_str(&const_ident(stem));
    path
}
