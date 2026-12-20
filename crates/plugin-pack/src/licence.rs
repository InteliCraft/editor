//! The licence of a grammar's source, and whether a plugin may ship it.
//!
//! A grammar is compiled into the package, so its licence must allow that
//! without conditions the marketplace cannot keep: only the licences of
//! [`ALLOWED`] pass, as in Zed's extension registry.
//!
//! The licence is what the source declares (`tree-sitter.json`,
//! `package.json` or `Cargo.toml`, the grammar's directory before the
//! repository root), else what its licence files are recognised as. A
//! licence file recognised as something the declaration does not name
//! fails too.

use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};

/// The SPDX identifiers a grammar may have.
pub const ALLOWED: &[&str] = &[
    "MIT",
    "Apache-2.0",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "ISC",
    "Zlib",
    "Unlicense",
];

/// A grammar's licence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Licence {
    /// An SPDX expression, such as `MIT`.
    pub expression: String,
    /// The licence files found, to ship next to the built grammar.
    pub files: Vec<PathBuf>,
}

/// Finds the licence of the grammar in `checkout` (its sources in the
/// subdirectory `path`, if any) and fails unless it is allowed.
pub fn check(checkout: &Path, path: Option<&str>) -> Result<Licence> {
    let mut dirs = Vec::new();
    if let Some(path) = path {
        dirs.push(checkout.join(path));
    }
    dirs.push(checkout.to_path_buf());

    let declared = dirs.iter().find_map(|dir| declared_licence(dir));
    let files = dirs
        .iter()
        .map(|dir| licence_files(dir))
        .find(|files| !files.is_empty())
        .unwrap_or_default();
    let mut detected: Vec<&str> = Vec::new();
    for file in &files {
        let text = fs::read(file).with_context(|| format!("reading {}", file.display()))?;
        if let Some(id) = identify(&String::from_utf8_lossy(&text))
            && !detected.contains(&id)
        {
            detected.push(id);
        }
    }
    detected.sort_unstable();

    let expression = match declared {
        Some(declared) => {
            if !is_allowed_expression(&declared)? {
                bail!(
                    "the grammar's licence `{declared}` is not allowed (allowed: {})",
                    ALLOWED.join(", ")
                );
            }
            let lower = declared.to_ascii_lowercase();
            for id in &detected {
                if !is_allowed_id(id) && !lower.contains(&id.to_ascii_lowercase()) {
                    bail!(
                        "the grammar declares `{declared}` but ships a {id} licence file (allowed: {})",
                        ALLOWED.join(", ")
                    );
                }
            }
            declared
        }
        None => {
            if detected.is_empty() {
                bail!(
                    "the grammar has no recognisable licence: no `license` in tree-sitter.json, package.json or Cargo.toml and no known LICENSE file (allowed: {})",
                    ALLOWED.join(", ")
                );
            }
            if let Some(id) = detected.iter().find(|id| !is_allowed_id(id)) {
                bail!(
                    "the grammar's licence {id} is not allowed (allowed: {})",
                    ALLOWED.join(", ")
                );
            }
            detected.join(" AND ")
        }
    };
    Ok(Licence { expression, files })
}

/// The `license` of the first metadata file in `dir` that has one.
fn declared_licence(dir: &Path) -> Option<String> {
    let json = |file: &str, pointer: &str| -> Option<String> {
        let text = fs::read_to_string(dir.join(file)).ok()?;
        let value: serde_json::Value = serde_json::from_str(&text).ok()?;
        Some(value.pointer(pointer)?.as_str()?.trim().to_owned())
    };
    let cargo = || -> Option<String> {
        let text = fs::read_to_string(dir.join("Cargo.toml")).ok()?;
        let value: toml::Value = toml::from_str(&text).ok()?;
        Some(
            value
                .get("package")?
                .get("license")?
                .as_str()?
                .trim()
                .to_owned(),
        )
    };
    json("tree-sitter.json", "/metadata/license")
        .or_else(|| json("package.json", "/license"))
        .or_else(cargo)
        .filter(|licence| !licence.is_empty())
}

/// `LICENSE*`, `LICENCE*`, `COPYING*` and `UNLICENSE*` files of `dir`,
/// by name.
fn licence_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| {
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().to_ascii_uppercase())
                .unwrap_or_default();
            path.is_file()
                && ["LICENSE", "LICENCE", "COPYING", "UNLICENSE"]
                    .iter()
                    .any(|prefix| name.starts_with(prefix))
        })
        .collect();
    files.sort();
    files
}

/// The licence a licence file's text is, by its characteristic wording:
/// an identifier of [`ALLOWED`], or a name for a licence that is not.
pub fn identify(text: &str) -> Option<&'static str> {
    let text = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    let has = |phrase: &str| text.contains(phrase);
    if has("gnu affero general public license") {
        Some("AGPL")
    } else if has("gnu lesser general public license") {
        Some("LGPL")
    } else if has("gnu general public license") {
        Some("GPL")
    } else if has("mozilla public license") {
        Some("MPL")
    } else if has("eclipse public license") {
        Some("EPL")
    } else if has("creative commons") {
        Some("CC")
    } else if has("apache license") && has("version 2.0") {
        Some("Apache-2.0")
    } else if has("permission is hereby granted, free of charge, to any person obtaining a copy") {
        Some("MIT")
    } else if has("permission to use, copy, modify, and")
        && has("distribute this software for any purpose with or without fee is hereby granted")
    {
        Some("ISC")
    } else if has("this is free and unencumbered software released into the public domain") {
        Some("Unlicense")
    } else if has("redistribution and use in source and binary forms") {
        if has("all advertising materials") {
            Some("BSD-4-Clause")
        } else if has("neither the name") {
            Some("BSD-3-Clause")
        } else {
            Some("BSD-2-Clause")
        }
    } else if has("without any express or implied warranty")
        && has("altered source versions must be plainly marked")
    {
        Some("Zlib")
    } else {
        None
    }
}

fn is_allowed_id(id: &str) -> bool {
    ALLOWED
        .iter()
        .any(|allowed| allowed.eq_ignore_ascii_case(id))
}

/// Whether an SPDX expression can be satisfied with allowed licences
/// only: one side of an `OR`, both sides of an `AND`. `A/B` reads as
/// `A OR B`; a licence `WITH` an exception is not allowed.
pub fn is_allowed_expression(expression: &str) -> Result<bool> {
    let spaced = expression
        .replace('(', " ( ")
        .replace(')', " ) ")
        .replace('/', " OR ");
    let tokens: Vec<&str> = spaced.split_whitespace().collect();
    let mut at = 0;
    let allowed = parse_or(&tokens, &mut at)
        .with_context(|| format!("`{expression}` is not an SPDX licence expression"))?;
    if at != tokens.len() {
        bail!("`{expression}` is not an SPDX licence expression");
    }
    Ok(allowed)
}

fn parse_or(tokens: &[&str], at: &mut usize) -> Result<bool> {
    let mut allowed = parse_and(tokens, at)?;
    while tokens
        .get(*at)
        .is_some_and(|t| t.eq_ignore_ascii_case("OR"))
    {
        *at += 1;
        allowed |= parse_and(tokens, at)?;
    }
    Ok(allowed)
}

fn parse_and(tokens: &[&str], at: &mut usize) -> Result<bool> {
    let mut allowed = parse_one(tokens, at)?;
    while tokens
        .get(*at)
        .is_some_and(|t| t.eq_ignore_ascii_case("AND"))
    {
        *at += 1;
        allowed &= parse_one(tokens, at)?;
    }
    Ok(allowed)
}

fn parse_one(tokens: &[&str], at: &mut usize) -> Result<bool> {
    let is_word = |token: &str| {
        !["(", ")", "OR", "AND", "WITH"]
            .iter()
            .any(|reserved| reserved.eq_ignore_ascii_case(token))
    };
    match tokens.get(*at).copied() {
        Some("(") => {
            *at += 1;
            let allowed = parse_or(tokens, at)?;
            if tokens.get(*at).copied() != Some(")") {
                bail!("unbalanced parentheses");
            }
            *at += 1;
            Ok(allowed)
        }
        Some(id) if is_word(id) => {
            *at += 1;
            let mut allowed = is_allowed_id(id);
            if tokens
                .get(*at)
                .is_some_and(|t| t.eq_ignore_ascii_case("WITH"))
            {
                if !tokens.get(*at + 1).copied().is_some_and(is_word) {
                    bail!("WITH needs an exception");
                }
                *at += 2;
                allowed = false;
            }
            Ok(allowed)
        }
        _ => bail!("a licence identifier is missing"),
    }
}
