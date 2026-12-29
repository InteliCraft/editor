//! Matching the capability rules of a manifest: which commands a
//! `[[capabilities.process]]` rule lets a plugin run and which URLs a
//! `[[capabilities.download]]` rule lets the host fetch for it.

use std::{
    path::{Component, Path, PathBuf},
    sync::{Arc, RwLock},
};

use crate::manifest::{DownloadRule, ProcessRule};

/// The prefix of a path under the plugin's data directory, in process rules
/// and in the commands a plugin gives.
pub(crate) const DATA_PREFIX: &str = "$data/";

/// One rule a plugin's manifest asks the user to allow.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum CapabilityRule {
    /// A process the plugin may run.
    Process(ProcessRule),
    /// URLs the host may download for the plugin.
    Download(DownloadRule),
}

impl CapabilityRule {
    /// The rule as the manifest writes it, on one line: `git status **` or
    /// `https://github.com/owner/repo/**`.
    pub fn summary(&self) -> String {
        match self {
            Self::Process(rule) => {
                let mut line = rule.command().to_owned();
                for arg in rule.args() {
                    line.push(' ');
                    line.push_str(arg);
                }
                line
            }
            Self::Download(rule) => format!("https://{}{}", rule.host(), rule.path()),
        }
    }
}

/// The rules of a plugin the user allowed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct GrantedRules {
    pub process: Vec<ProcessRule>,
    pub download: Vec<DownloadRule>,
}

/// The granted rules of a running plugin, shared between the UI thread,
/// which changes them when the user does, and the plugin's threads, which
/// read them on every spawn and every download request: a revoked rule
/// stops applying at once.
#[derive(Clone, Debug, Default)]
pub(crate) struct SharedGrants(Arc<RwLock<GrantedRules>>);

impl SharedGrants {
    pub fn set(&self, rules: GrantedRules) {
        *self.0.write().unwrap_or_else(|error| error.into_inner()) = rules;
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, GrantedRules> {
        self.0.read().unwrap_or_else(|error| error.into_inner())
    }

    pub fn has_process(&self) -> bool {
        !self.read().process.is_empty()
    }

    pub fn allows_process(&self, command: &str, args: &[String], data_dir: Option<&Path>) -> bool {
        self.read()
            .process
            .iter()
            .any(|rule| rule.matches(command, args, data_dir))
    }

    pub fn allows_download(&self, host: &str, path: &str) -> bool {
        self.read()
            .download
            .iter()
            .any(|rule| rule.matches(host, path))
    }
}

/// Whether `text` matches `pattern`: `?` is one character, `*` any run of
/// characters other than `separator`, `**` any run at all.
pub(crate) fn glob_matches(pattern: &str, text: &str, separator: Option<char>) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    glob_from(&pattern, &text, separator)
}

fn glob_from(pattern: &[char], text: &[char], separator: Option<char>) -> bool {
    let Some((&first, rest)) = pattern.split_first() else {
        return text.is_empty();
    };
    match first {
        '*' => {
            let crosses = rest.first() == Some(&'*');
            let rest = if crosses { &rest[1..] } else { rest };
            // `/**/` also matches a single separator: `a/**/b` covers `a/b`.
            if crosses
                && let Some(separator) = separator
                && rest.first() == Some(&separator)
                && glob_from(&rest[1..], text, Some(separator))
            {
                return true;
            }
            for taken in 0..=text.len() {
                if glob_from(rest, &text[taken..], separator) {
                    return true;
                }
                if taken < text.len() && !crosses && Some(text[taken]) == separator {
                    break;
                }
            }
            false
        }
        '?' => text
            .split_first()
            .is_some_and(|(&c, tail)| Some(c) != separator && glob_from(rest, tail, separator)),
        literal => text
            .split_first()
            .is_some_and(|(&c, tail)| c == literal && glob_from(rest, tail, separator)),
    }
}

/// `path` without `.` and `..` components, when it is absolute and never
/// climbs above its root.
fn normalized_absolute(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() {
        return None;
    }
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(_) | Component::RootDir => out.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => return None,
            Component::Normal(part) => out.push(part),
        }
    }
    Some(out)
}

/// The path of `command` relative to the plugin's data directory, with `/`
/// separators, when it names a file inside it (links followed).
pub(crate) fn data_relative(command: &Path, data_dir: &Path) -> Option<String> {
    let normalized = normalized_absolute(command)?;
    let root = data_dir.canonicalize().ok()?;
    // An existing file is judged by where it really is; a missing one by
    // its spelling, so the error the plugin gets is "not found".
    let real = normalized.canonicalize().unwrap_or(normalized);
    let relative = real.strip_prefix(&root).ok()?;
    let parts: Vec<String> = relative
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect();
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// Replaces a leading `$data/` of `command` by the data directory.
pub(crate) fn expand_data(command: &str, data_dir: Option<&Path>) -> Option<PathBuf> {
    let relative = command.strip_prefix(DATA_PREFIX)?;
    Some(data_dir?.join(relative))
}

/// Matching for [`ProcessRule`], which `plugin-manifest` defines without
/// the host's path handling.
pub(crate) trait ProcessRuleMatch {
    /// Whether the rule lets the plugin run `command` with `args`.
    /// `command` is what the plugin asked for, with `$data/` already
    /// expanded: a plain name is matched by name (it is looked up on `PATH`
    /// when run, never by its resolved path), anything else as a path.
    fn matches(&self, command: &str, args: &[String], data_dir: Option<&Path>) -> bool;
}

impl ProcessRuleMatch for ProcessRule {
    fn matches(&self, command: &str, args: &[String], data_dir: Option<&Path>) -> bool {
        matches_command(self, command, data_dir) && matches_args(self, args)
    }
}

fn matches_command(rule: &ProcessRule, command: &str, data_dir: Option<&Path>) -> bool {
    let rule = rule.command();
    if rule == "*" {
        return true;
    }
    if let Some(pattern) = rule.strip_prefix(DATA_PREFIX) {
        return data_dir
            .and_then(|data_dir| data_relative(Path::new(command), data_dir))
            .is_some_and(|relative| glob_matches(pattern, &relative, Some('/')));
    }
    if rule.starts_with('/') {
        return normalized_absolute(Path::new(command)).is_some_and(|path| path == Path::new(rule));
    }
    rule == command
}

fn matches_args(rule: &ProcessRule, args: &[String]) -> bool {
    let patterns = rule.args();
    let (fixed, rest_allowed) = match patterns.split_last() {
        Some((last, fixed)) if last == "**" => (fixed, true),
        _ => (patterns, false),
    };
    if args.len() < fixed.len() || (!rest_allowed && args.len() != fixed.len()) {
        return false;
    }
    fixed
        .iter()
        .zip(args)
        .all(|(pattern, arg)| glob_matches(pattern, arg, None))
}

/// Matching for [`DownloadRule`].
pub(crate) trait DownloadRuleMatch {
    /// Whether the rule covers `https://<host><path>`.
    fn matches(&self, host: &str, path: &str) -> bool;
}

impl DownloadRuleMatch for DownloadRule {
    fn matches(&self, host: &str, path: &str) -> bool {
        let path = if path.is_empty() { "/" } else { path };
        self.host().eq_ignore_ascii_case(host) && glob_matches(self.path(), path, Some('/'))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|arg| (*arg).to_owned()).collect()
    }

    #[test]
    fn globs_respect_the_separator() {
        assert!(glob_matches("/a/*/c", "/a/b/c", Some('/')));
        assert!(!glob_matches("/a/*/c", "/a/b/x/c", Some('/')));
        assert!(glob_matches("/a/**", "/a/b/x/c", Some('/')));
        assert!(glob_matches("/a/**/c", "/a/c", Some('/')));
        assert!(glob_matches("/a/**/c", "/a/b/x/c", Some('/')));
        assert!(glob_matches("/**", "/", Some('/')));
        assert!(glob_matches("*.gz", "tool.gz", Some('/')));
        assert!(!glob_matches("*.gz", "dir/tool.gz", Some('/')));
        assert!(glob_matches("--out=*", "--out=a/b", None));
        assert!(glob_matches("v?", "v1", None));
        assert!(!glob_matches("v?", "v10", None));
        assert!(!glob_matches("abc", "abd", None));
    }

    #[test]
    fn process_rules_match_the_command_by_name_and_the_arguments() {
        let rule = ProcessRule::new("git", args(&["status", "--porcelain=*"]));
        assert!(rule.matches("git", &args(&["status", "--porcelain=v1"]), None));
        assert!(!rule.matches("git", &args(&["status"]), None));
        assert!(!rule.matches("git", &args(&["status", "--porcelain=v1", "x"]), None));
        assert!(!rule.matches("git", &args(&["push", "--porcelain=v1"]), None));
        // By name, not by where the name resolves.
        assert!(!rule.matches("/usr/bin/git", &args(&["status", "--porcelain=v1"]), None));
        assert!(!rule.matches("gitk", &args(&["status", "--porcelain=v1"]), None));

        let rest = ProcessRule::new("cargo", args(&["metadata", "**"]));
        assert!(rest.matches("cargo", &args(&["metadata"]), None));
        assert!(rest.matches("cargo", &args(&["metadata", "--format-version", "1"]), None));
        assert!(!rest.matches("cargo", &args(&["build"]), None));

        let none = ProcessRule::new("date", Vec::new());
        assert!(none.matches("date", &[], None));
        assert!(!none.matches("date", &args(&["-u"]), None));

        assert!(ProcessRule::any().matches("anything", &args(&["at", "all"]), None));
        assert!(ProcessRule::any().matches("/bin/sh", &[], None));

        let absolute = ProcessRule::new("/usr/bin/env", args(&["**"]));
        assert!(absolute.matches("/usr/bin/env", &[], None));
        assert!(absolute.matches("/usr/./bin/env", &[], None));
        assert!(!absolute.matches("/usr/bin/../bin/env", &[], None));
        assert!(!absolute.matches("env", &[], None));
    }

    #[test]
    fn data_rules_match_only_files_inside_the_data_directory() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        std::fs::create_dir_all(data.join("bin")).unwrap();
        std::fs::write(data.join("bin/tool"), "").unwrap();
        std::fs::write(tmp.path().join("outside"), "").unwrap();
        let rule = ProcessRule::new("$data/bin/*", args(&["**"]));
        let path = |path: &Path| path.to_string_lossy().into_owned();

        assert!(rule.matches(&path(&data.join("bin/tool")), &[], Some(&data)));
        assert!(rule.matches(&path(&data.join("bin/missing")), &[], Some(&data)));
        assert!(!rule.matches(&path(&data.join("other/tool")), &[], Some(&data)));
        assert!(!rule.matches(&path(&data.join("bin/sub/tool")), &[], Some(&data)));
        assert!(!rule.matches(&path(&data.join("bin/../../outside")), &[], Some(&data)));
        assert!(!rule.matches(&path(&tmp.path().join("outside")), &[], Some(&data)));
        assert!(!rule.matches("tool", &[], Some(&data)));
        assert!(!rule.matches(&path(&data.join("bin/tool")), &[], None));

        // A link out of the data directory is judged by its target.
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(tmp.path().join("outside"), data.join("bin/link")).unwrap();
            assert!(!rule.matches(&path(&data.join("bin/link")), &[], Some(&data)));
        }
    }

    #[test]
    fn download_rules_match_the_host_exactly_and_the_path_by_glob() {
        let rule = DownloadRule::new("github.com", "/rust-lang/rust-analyzer/releases/**");
        assert!(rule.matches(
            "github.com",
            "/rust-lang/rust-analyzer/releases/download/2026-01-01/ra.gz"
        ));
        assert!(rule.matches("GitHub.com", "/rust-lang/rust-analyzer/releases/x"));
        assert!(!rule.matches("github.com", "/rust-lang/other/releases/x"));
        assert!(!rule.matches("evil.github.com", "/rust-lang/rust-analyzer/releases/x"));
        assert!(!rule.matches(
            "github.com.evil.example",
            "/rust-lang/rust-analyzer/releases/x"
        ));
        assert!(DownloadRule::new("example.com", "/**").matches("example.com", ""));
    }

    #[test]
    fn rules_summarize_on_one_line() {
        assert_eq!(
            CapabilityRule::Process(ProcessRule::new("git", args(&["status", "**"]))).summary(),
            "git status **"
        );
        assert_eq!(
            CapabilityRule::Download(DownloadRule::new("github.com", "/a/**")).summary(),
            "https://github.com/a/**"
        );
    }
}
