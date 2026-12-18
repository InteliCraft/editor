//! `git blame --porcelain`: who last changed each line of a file
//! (`GitFileAnnotation`, read by `GitAnnotationProvider`).

use std::collections::HashMap;

use super::model::CommitId;

/// The id git gives lines that are not committed yet.
const UNCOMMITTED: &str = "0000000000000000000000000000000000000000";

/// One commit that last changed some lines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlameCommit {
    id: CommitId,
    author: String,
    author_email: String,
    /// The author date, in seconds since the epoch.
    time: i64,
    summary: String,
}

impl BlameCommit {
    pub fn id(&self) -> &CommitId {
        &self.id
    }

    pub fn author(&self) -> &str {
        &self.author
    }

    pub fn author_email(&self) -> &str {
        &self.author_email
    }

    pub fn time(&self) -> i64 {
        self.time
    }

    pub fn summary(&self) -> &str {
        &self.summary
    }

    /// Whether this stands for local changes not committed yet.
    pub fn is_uncommitted(&self) -> bool {
        self.id.as_str() == UNCOMMITTED
    }
}

/// The annotation of one file: for each line (zero based), the commit that
/// last changed it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Blame {
    commits: Vec<BlameCommit>,
    /// Per line, an index into `commits`.
    lines: Vec<usize>,
}

impl Blame {
    /// Parses `git blame --porcelain` output.
    pub fn parse(porcelain: &str) -> Self {
        let mut blame = Blame::default();
        let mut index: HashMap<String, usize> = HashMap::new();
        let mut current: Option<usize> = None;
        let mut pending_lines: usize = 0;
        for line in porcelain.lines() {
            if let Some(_content) = line.strip_prefix('\t') {
                if let Some(commit) = current {
                    blame.lines.push(commit);
                }
                pending_lines = pending_lines.saturating_sub(1);
                continue;
            }
            let mut words = line.split(' ');
            let first = words.next().unwrap_or_default();
            if first.len() == 40 && first.bytes().all(|b| b.is_ascii_hexdigit()) {
                // `<sha> <orig line> <final line> [<group size>]`.
                let _orig = words.next();
                let _final = words.next();
                if let Some(size) = words.next().and_then(|n| n.parse::<usize>().ok()) {
                    pending_lines = size;
                }
                let ix = *index.entry(first.to_owned()).or_insert_with(|| {
                    blame.commits.push(BlameCommit {
                        id: CommitId::new(first),
                        author: String::new(),
                        author_email: String::new(),
                        time: 0,
                        summary: String::new(),
                    });
                    blame.commits.len() - 1
                });
                current = Some(ix);
                continue;
            }
            let Some(commit) = current.and_then(|ix| blame.commits.get_mut(ix)) else {
                continue;
            };
            let value = line[first.len()..].trim_start();
            match first {
                "author" => commit.author = value.to_owned(),
                "author-mail" => {
                    commit.author_email = value
                        .trim_start_matches('<')
                        .trim_end_matches('>')
                        .to_owned()
                }
                "author-time" => commit.time = value.parse().unwrap_or_default(),
                "summary" => commit.summary = value.to_owned(),
                _ => {}
            }
        }
        let _ = pending_lines;
        blame
    }

    /// The number of annotated lines.
    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    /// The commit of `line` (zero based).
    pub fn commit_of(&self, line: usize) -> Option<&BlameCommit> {
        self.commits.get(*self.lines.get(line)?)
    }

    /// Every commit, in the order of first appearance.
    pub fn commits(&self) -> &[BlameCommit] {
        &self.commits
    }

    /// The commits ordered from the newest to the oldest, uncommitted
    /// changes first (`GitFileAnnotation.getOrderedRevisions`).
    pub fn ordered_commits(&self) -> Vec<&BlameCommit> {
        let mut commits: Vec<&BlameCommit> = self.commits.iter().collect();
        commits.sort_by_key(|commit| (!commit.is_uncommitted(), std::cmp::Reverse(commit.time)));
        commits
    }
}

/// The author as the annotation column shows it: IntelliJ's default
/// "Names: Last Name" (`ShowShortenNames.getType`, `ShortNameType.LASTNAME`),
/// the last word of the name.
pub fn short_author(name: &str) -> &str {
    name.split_whitespace().next_back().unwrap_or(name)
}
