//! Builds a `[grammars.<name>]` declaration into `<name>.wasm`.
//!
//! The grammar's repository is fetched at the declared commit (that commit
//! only), its licence is checked ([`crate::licence`]), and `src/parser.c`
//! with `src/scanner.c` (when there is one) is compiled by the pinned
//! wasi-sdk clang with the flags of `tree-sitter build --wasm`. The module
//! imports its libc from the host's tree-sitter WebAssembly runtime.
//!
//! Results are cached in `<cache>/grammars/`, keyed by repository, commit,
//! path and toolchain; a cached grammar needs neither network nor clang.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};

use crate::{licence, toolchain};

/// One `[grammars.<name>]` table of a manifest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrammarSource {
    /// The grammar's name; the parser exports `tree_sitter_<name>`.
    pub name: String,
    /// An `https://` git repository.
    pub repository: String,
    /// The full commit hash.
    pub rev: String,
    /// The subdirectory holding `src/parser.c`, when not the root.
    pub path: Option<String>,
}

/// A built grammar: the files that go into the package's `grammars/`.
#[derive(Clone, Debug)]
pub struct BuiltGrammar {
    /// The grammar's name.
    pub name: String,
    /// The licence found in the source, an SPDX expression.
    pub licence: String,
    /// `<name>.wasm`, `<name>.toml` (repository, rev, path, licence,
    /// toolchain) and `<name>.LICENSE` when the source has licence files.
    pub files: Vec<PathBuf>,
}

impl BuiltGrammar {
    /// The compiled grammar, `<name>.wasm`.
    pub fn wasm(&self) -> &Path {
        &self.files[0]
    }
}

impl GrammarSource {
    fn validate(&self) -> Result<()> {
        let name_ok = !self.name.is_empty()
            && self
                .name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
        if !name_ok {
            bail!(
                "grammar name `{}` must be letters, digits, - or _",
                self.name
            );
        }
        if !self.repository.starts_with("https://") {
            bail!(
                "grammar `{}`: the repository must be an https:// URL",
                self.name
            );
        }
        if self.rev.len() != 40 || !self.rev.bytes().all(|b| b.is_ascii_hexdigit()) {
            bail!("grammar `{}`: `rev` must be a full commit hash", self.name);
        }
        if let Some(path) = &self.path {
            crate::package::relative_path(path)
                .with_context(|| format!("grammar `{}`: path", self.name))?;
        }
        Ok(())
    }

    /// The C symbol the parser exports.
    fn symbol(&self) -> String {
        format!("tree_sitter_{}", self.name.replace('-', "_"))
    }

    fn cache_dir(&self, cache: &Path) -> PathBuf {
        let mut hasher = Sha256::new();
        for part in [
            self.repository.as_str(),
            self.rev.as_str(),
            self.path.as_deref().unwrap_or(""),
            &toolchain::name(),
        ] {
            hasher.update(part.as_bytes());
            hasher.update([0]);
        }
        let key = toolchain::hex(&hasher.finalize()[..8]);
        cache
            .join("grammars")
            .join(format!("{}-{}-{key}", self.name, &self.rev[..12]))
    }
}

/// Builds `source`, or returns it from `<cache>/grammars/`.
pub fn build(cache: &Path, source: &GrammarSource) -> Result<BuiltGrammar> {
    source.validate()?;
    let out = source.cache_dir(cache);
    if let Some(built) = read_built(&out, source) {
        return Ok(built);
    }
    let work = cache
        .join("grammars")
        .join(format!(".work-{}-{}", source.name, std::process::id()));
    if work.exists() {
        fs::remove_dir_all(&work)?;
    }
    let result = (|| {
        let checkout = work.join("src");
        fetch(&checkout, source)?;
        let staged = work.join("out");
        build_from_checkout(&checkout, source, cache, &staged)?;
        if !out.exists() {
            // Another process may have finished the same grammar first.
            fs::rename(&staged, &out).ok();
        }
        read_built(&out, source)
            .with_context(|| format!("{} is incomplete after the build", out.display()))
    })();
    fs::remove_dir_all(&work).ok();
    result.with_context(|| format!("building the grammar `{}`", source.name))
}

/// Builds `source` from sources already on disk into `out`: the licence
/// check first, then the compile. `checkout` is the repository's root.
pub fn build_from_checkout(
    checkout: &Path,
    source: &GrammarSource,
    cache: &Path,
    out: &Path,
) -> Result<BuiltGrammar> {
    source.validate()?;
    let licence = licence::check(checkout, source.path.as_deref())?;
    let src = match &source.path {
        Some(path) => checkout.join(path),
        None => checkout.to_path_buf(),
    }
    .join("src");
    let parser = src.join("parser.c");
    let parser_text = fs::read_to_string(&parser)
        .with_context(|| format!("the grammar has no {}", display_in(&parser, checkout)))?;
    let symbol = source.symbol();
    if !parser_text.contains(&format!("{symbol}(")) {
        bail!(
            "{} does not define {symbol}: the table must be named after the grammar",
            display_in(&parser, checkout)
        );
    }
    let mut sources = vec!["parser.c"];
    if src.join("scanner.c").is_file() {
        sources.push("scanner.c");
    } else if src.join("scanner.cc").is_file() || src.join("scanner.cpp").is_file() {
        bail!("the grammar has a C++ scanner, which cannot be built for WebAssembly");
    }

    fs::create_dir_all(out)?;
    let wasm = out.join(format!("{}.wasm", source.name));
    let clang = toolchain::clang(cache)?;
    // The flags of `tree-sitter build --wasm`, run in `src/` with relative
    // file names so the output does not depend on where the checkout is.
    let output = Command::new(&clang)
        .current_dir(&src)
        .arg("-o")
        .arg(&wasm)
        .args(["-fPIC", "-shared", "-Os"])
        .arg(format!("-Wl,--export={symbol}"))
        .args([
            "-Wl,--allow-undefined",
            "-Wl,--no-entry",
            "-nostdlib",
            "-fno-exceptions",
            "-fvisibility=hidden",
            "-I",
            ".",
        ])
        .args(&sources)
        .output()
        .with_context(|| format!("running {}", clang.display()))?;
    if !output.status.success() {
        bail!(
            "compiling the grammar failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    let mut info = toml::Table::new();
    info.insert("repository".into(), source.repository.clone().into());
    info.insert("rev".into(), source.rev.clone().into());
    if let Some(path) = &source.path {
        info.insert("path".into(), path.clone().into());
    }
    info.insert("license".into(), licence.expression.clone().into());
    info.insert("toolchain".into(), toolchain::name().into());
    fs::write(
        out.join(format!("{}.toml", source.name)),
        toml::to_string(&info)?,
    )?;

    if !licence.files.is_empty() {
        let mut text = Vec::new();
        for (index, file) in licence.files.iter().enumerate() {
            if licence.files.len() > 1 {
                if index > 0 {
                    text.extend_from_slice(b"\n");
                }
                let name = file.file_name().unwrap_or_default().to_string_lossy();
                text.extend_from_slice(format!("==== {name} ====\n").as_bytes());
            }
            text.extend_from_slice(&fs::read(file)?);
        }
        fs::write(out.join(format!("{}.LICENSE", source.name)), text)?;
    }
    read_built(out, source).context("the build wrote no grammar")
}

/// The grammar in `dir`, when it holds a finished build of `source`.
fn read_built(dir: &Path, source: &GrammarSource) -> Option<BuiltGrammar> {
    let wasm = dir.join(format!("{}.wasm", source.name));
    let info_path = dir.join(format!("{}.toml", source.name));
    let info: toml::Table = toml::from_str(&fs::read_to_string(&info_path).ok()?).ok()?;
    let licence = info.get("license")?.as_str()?.to_owned();
    if !wasm.is_file() {
        return None;
    }
    let mut files = vec![wasm, info_path];
    let licence_text = dir.join(format!("{}.LICENSE", source.name));
    if licence_text.is_file() {
        files.push(licence_text);
    }
    Some(BuiltGrammar {
        name: source.name.clone(),
        licence,
        files,
    })
}

/// Fetches exactly the declared commit into `checkout`.
fn fetch(checkout: &Path, source: &GrammarSource) -> Result<()> {
    fs::create_dir_all(checkout)?;
    let git = |args: &[&str]| -> Result<String> {
        let output = Command::new("git")
            .current_dir(checkout)
            .env("GIT_TERMINAL_PROMPT", "0")
            .args(args)
            .output()
            .with_context(|| format!("running git {args:?}"))?;
        if !output.status.success() {
            bail!(
                "git {} failed: {}",
                args.join(" "),
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    };
    git(&["init", "--quiet"])?;
    git(&["remote", "add", "origin", &source.repository])?;
    git(&["fetch", "--quiet", "--depth=1", "origin", &source.rev])
        .with_context(|| format!("fetching {} at {}", source.repository, source.rev))?;
    git(&[
        "-c",
        "advice.detachedHead=false",
        "checkout",
        "--quiet",
        "FETCH_HEAD",
    ])?;
    let head = git(&["rev-parse", "HEAD"])?;
    if !head.eq_ignore_ascii_case(&source.rev) {
        bail!("fetched {head} instead of {}", source.rev);
    }
    Ok(())
}

fn display_in(path: &Path, root: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}
