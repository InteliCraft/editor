//! File watching: raw `notify` events and their coalescing into
//! [`VfsEvent`]s.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use notify::EventKind;
use notify::event::{ModifyKind, RenameMode};

/// How long the watcher waits after a change for more changes before it
/// reports the batch. IntelliJ's VFS refresh coalesces file events the same
/// way before it fires `VFileEvent`s.
pub const WATCH_DEBOUNCE: Duration = Duration::from_millis(100);

/// A change on disk, after coalescing.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum VfsEvent {
    /// A file or folder appeared.
    Created(PathBuf),
    /// A file or folder disappeared.
    Removed(PathBuf),
    /// A file's contents or metadata changed.
    Changed(PathBuf),
    /// A file or folder was renamed or moved.
    Renamed {
        /// The old path.
        from: PathBuf,
        /// The new path.
        to: PathBuf,
    },
    /// A directory listing was loaded or reloaded; its children are
    /// available from [`Vfs::entries`](crate::Vfs::entries).
    Listed(PathBuf),
}

impl VfsEvent {
    /// The paths the event touches.
    pub fn paths(&self) -> Vec<&PathBuf> {
        match self {
            Self::Created(path)
            | Self::Removed(path)
            | Self::Changed(path)
            | Self::Listed(path) => {
                vec![path]
            }
            Self::Renamed { from, to } => vec![from, to],
        }
    }
}

/// One uncoalesced change, as a watcher reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RawChange {
    /// `path` was created.
    Created(PathBuf),
    /// `path` was removed.
    Removed(PathBuf),
    /// `path` was modified.
    Modified(PathBuf),
    /// The first path was renamed to the second.
    Renamed(PathBuf, PathBuf),
}

/// Translates a `notify` event into raw changes.
pub fn raw_changes(event: notify::Event) -> Vec<RawChange> {
    let mut paths = event.paths.into_iter();
    match event.kind {
        EventKind::Create(_) => paths.map(RawChange::Created).collect(),
        EventKind::Remove(_) => paths.map(RawChange::Removed).collect(),
        EventKind::Modify(ModifyKind::Name(RenameMode::Both)) => {
            match (paths.next(), paths.next()) {
                (Some(from), Some(to)) => vec![RawChange::Renamed(from, to)],
                (Some(path), None) => vec![existence_change(path)],
                _ => Vec::new(),
            }
        }
        EventKind::Modify(ModifyKind::Name(RenameMode::From)) => {
            paths.map(RawChange::Removed).collect()
        }
        EventKind::Modify(ModifyKind::Name(RenameMode::To)) => {
            paths.map(RawChange::Created).collect()
        }
        EventKind::Modify(ModifyKind::Name(_)) => paths.map(existence_change).collect(),
        EventKind::Modify(_) | EventKind::Any | EventKind::Other => {
            paths.map(RawChange::Modified).collect()
        }
        EventKind::Access(_) => Vec::new(),
    }
}

/// A rename half whose direction is unknown: whether the path exists says.
fn existence_change(path: PathBuf) -> RawChange {
    if path.exists() {
        RawChange::Created(path)
    } else {
        RawChange::Removed(path)
    }
}

/// The net state of one path over a batch.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Net {
    /// Did not exist before, exists now.
    Created,
    /// Existed before, does not now.
    Removed,
    /// Existed before and now.
    Changed,
    /// Exists now; it was the path in the payload before.
    MovedFrom(PathBuf),
    /// Existed before and moved away; the move is reported at its target.
    MovedAway,
}

/// Coalesces a batch of raw changes into the smallest equivalent list of
/// events, in the order paths were first touched:
///
/// - create then delete cancels out; delete then create is a change;
/// - repeated modifications are one change, and a modification of a path
///   created or renamed in the batch is folded into that event;
/// - renames chain (`a → b → c` is `a → c`), and a rename of a path created
///   in the batch is a creation of the target.
pub fn coalesce(changes: impl IntoIterator<Item = RawChange>) -> Vec<VfsEvent> {
    let mut order: Vec<PathBuf> = Vec::new();
    let mut net: HashMap<PathBuf, Net> = HashMap::new();
    let mut set = |path: PathBuf, state: Option<Net>, net: &mut HashMap<PathBuf, Net>| match state {
        Some(state) => {
            if !net.contains_key(&path) && !order.contains(&path) {
                order.push(path.clone());
            }
            net.insert(path, state);
        }
        None => {
            net.remove(&path);
        }
    };
    for change in changes {
        match change {
            RawChange::Created(path) => {
                let state = match net.get(&path) {
                    None => Net::Created,
                    Some(Net::Removed) => Net::Changed,
                    Some(Net::MovedAway) => Net::Created,
                    Some(other) => other.clone(),
                };
                set(path, Some(state), &mut net);
            }
            RawChange::Modified(path) => {
                if !net.contains_key(&path) {
                    set(path, Some(Net::Changed), &mut net);
                }
            }
            RawChange::Removed(path) => match net.get(&path).cloned() {
                None | Some(Net::Changed) => set(path, Some(Net::Removed), &mut net),
                Some(Net::Created) => set(path, None, &mut net),
                Some(Net::MovedFrom(origin)) => {
                    set(path, None, &mut net);
                    set(origin, Some(Net::Removed), &mut net);
                }
                Some(Net::Removed | Net::MovedAway) => {}
            },
            RawChange::Renamed(from, to) => {
                if from == to {
                    continue;
                }
                let origin = match net.get(&from).cloned() {
                    None | Some(Net::Changed) => Some(from.clone()),
                    Some(Net::MovedFrom(origin)) => Some(origin),
                    Some(Net::Created | Net::Removed | Net::MovedAway) => None,
                };
                set(from.clone(), None, &mut net);
                match origin {
                    Some(origin) if origin == to => set(to, Some(Net::Changed), &mut net),
                    Some(origin) => {
                        set(origin.clone(), Some(Net::MovedAway), &mut net);
                        set(to, Some(Net::MovedFrom(origin)), &mut net);
                    }
                    None => set(to, Some(Net::Created), &mut net),
                }
            }
        }
    }
    order
        .into_iter()
        .filter_map(|path| {
            let state = net.remove(&path)?;
            match state {
                Net::Created => Some(VfsEvent::Created(path)),
                Net::Removed => Some(VfsEvent::Removed(path)),
                Net::Changed => Some(VfsEvent::Changed(path)),
                Net::MovedFrom(from) => Some(VfsEvent::Renamed { from, to: path }),
                Net::MovedAway => None,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(name: &str) -> PathBuf {
        PathBuf::from(format!("/w/{name}"))
    }

    #[test]
    fn create_then_delete_cancels_and_modifications_fold() {
        let events = coalesce([
            RawChange::Created(p("a")),
            RawChange::Modified(p("a")),
            RawChange::Modified(p("b")),
            RawChange::Modified(p("b")),
            RawChange::Created(p("c")),
            RawChange::Removed(p("c")),
        ]);
        assert_eq!(
            events,
            [VfsEvent::Created(p("a")), VfsEvent::Changed(p("b"))]
        );
    }

    #[test]
    fn delete_then_create_is_a_change() {
        // Editors save by writing a temp file and renaming it over the original.
        let events = coalesce([RawChange::Removed(p("a")), RawChange::Created(p("a"))]);
        assert_eq!(events, [VfsEvent::Changed(p("a"))]);
    }

    #[test]
    fn renames_chain_and_absorb_creation() {
        let events = coalesce([
            RawChange::Renamed(p("a"), p("b")),
            RawChange::Modified(p("b")),
            RawChange::Renamed(p("b"), p("c")),
            RawChange::Created(p("new")),
            RawChange::Renamed(p("new"), p("newer")),
        ]);
        assert_eq!(
            events,
            [
                VfsEvent::Renamed {
                    from: p("a"),
                    to: p("c")
                },
                VfsEvent::Created(p("newer")),
            ]
        );
        let back = coalesce([
            RawChange::Renamed(p("a"), p("b")),
            RawChange::Renamed(p("b"), p("a")),
        ]);
        assert_eq!(back, [VfsEvent::Changed(p("a"))]);
        let gone = coalesce([
            RawChange::Renamed(p("a"), p("b")),
            RawChange::Removed(p("b")),
        ]);
        assert_eq!(gone, [VfsEvent::Removed(p("a"))]);
    }
}
