//! Document identity and versions shared by every language service.

use std::{
    path::{Path, PathBuf},
    str::FromStr,
    sync::Arc,
};

use anyhow::{Context as _, Result, anyhow};
use lsp_types::{TextDocumentContentChangeEvent, Uri};

use crate::LanguageId;

/// The identity of a text document: its URI, as LSP and plugins see it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DocumentId(Uri);

impl DocumentId {
    /// The document for an absolute file path (`file://` URI).
    pub fn from_path(path: &Path) -> Result<Self> {
        Ok(Self(path_to_uri(path)?))
    }

    pub fn from_uri(uri: Uri) -> Self {
        Self(uri)
    }

    pub fn uri(&self) -> &Uri {
        &self.0
    }

    pub fn into_uri(self) -> Uri {
        self.0
    }

    /// The file path, for `file://` documents.
    pub fn to_path(&self) -> Option<PathBuf> {
        uri_to_path(&self.0)
    }
}

impl From<Uri> for DocumentId {
    fn from(uri: Uri) -> Self {
        Self(uri)
    }
}

/// Convert an absolute path to a `file://` URI, percent-encoding as needed.
pub fn path_to_uri(path: &Path) -> Result<Uri> {
    let url = url::Url::from_file_path(path)
        .map_err(|()| anyhow!("not an absolute path: {}", path.display()))?;
    Uri::from_str(url.as_str()).with_context(|| format!("invalid URI {url}"))
}

/// Convert a `file://` URI back to a path. Other schemes give `None`.
pub fn uri_to_path(uri: &Uri) -> Option<PathBuf> {
    url::Url::parse(uri.as_str()).ok()?.to_file_path().ok()
}

/// A monotonically increasing document version, as sent with
/// `textDocument/didOpen` and `didChange`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DocumentVersion(i32);

impl DocumentVersion {
    /// The version a document is opened with.
    pub const INITIAL: Self = Self(0);

    pub fn new(version: i32) -> Self {
        Self(version)
    }

    pub fn get(self) -> i32 {
        self.0
    }

    /// The next version. Saturates instead of wrapping.
    pub fn next(self) -> Self {
        Self(self.0.saturating_add(1))
    }
}

impl Default for DocumentVersion {
    fn default() -> Self {
        Self::INITIAL
    }
}

/// A document as it is opened in a language service.
#[derive(Debug, Clone)]
pub struct DocumentSnapshot {
    id: DocumentId,
    language: LanguageId,
    version: DocumentVersion,
    text: Arc<str>,
}

impl DocumentSnapshot {
    pub fn new(
        id: DocumentId,
        language: LanguageId,
        version: DocumentVersion,
        text: impl Into<Arc<str>>,
    ) -> Self {
        Self {
            id,
            language,
            version,
            text: text.into(),
        }
    }

    pub fn id(&self) -> &DocumentId {
        &self.id
    }

    pub fn language(&self) -> &LanguageId {
        &self.language
    }

    pub fn version(&self) -> DocumentVersion {
        self.version
    }

    pub fn text(&self) -> &Arc<str> {
        &self.text
    }
}

/// One change to an open document. It carries both the incremental edits and
/// the resulting full text, so each service can sync the way its backend
/// prefers (LSP `TextDocumentSyncKind::INCREMENTAL` or `FULL`).
#[derive(Debug, Clone)]
pub struct DocumentChange {
    version: DocumentVersion,
    edits: Vec<TextDocumentContentChangeEvent>,
    text: Arc<str>,
}

impl DocumentChange {
    /// `edits` are applied in order, each against the text left by the
    /// previous one (LSP semantics). An edit without a range replaces the
    /// whole document. `text` is the document after all edits.
    pub fn new(
        version: DocumentVersion,
        edits: Vec<TextDocumentContentChangeEvent>,
        text: impl Into<Arc<str>>,
    ) -> Self {
        Self {
            version,
            edits,
            text: text.into(),
        }
    }

    /// A change that replaces the whole text.
    pub fn full(version: DocumentVersion, text: impl Into<Arc<str>>) -> Self {
        let text = text.into();
        Self {
            version,
            edits: vec![TextDocumentContentChangeEvent {
                range: None,
                range_length: None,
                text: text.to_string(),
            }],
            text,
        }
    }

    pub fn version(&self) -> DocumentVersion {
        self.version
    }

    pub fn edits(&self) -> &[TextDocumentContentChangeEvent] {
        &self.edits
    }

    pub fn text(&self) -> &Arc<str> {
        &self.text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn path_uri_round_trip() {
        let path = Path::new("/home/me/my project/ünï code#1.rs");
        let id = DocumentId::from_path(path).unwrap();
        assert_eq!(
            id.uri().as_str(),
            "file:///home/me/my%20project/%C3%BCn%C3%AF%20code%231.rs"
        );
        assert_eq!(id.to_path().unwrap(), path);
    }

    #[test]
    fn relative_paths_are_rejected() {
        assert!(DocumentId::from_path(Path::new("src/main.rs")).is_err());
    }

    #[test]
    fn non_file_uris_have_no_path() {
        let id = DocumentId::from_uri(Uri::from_str("untitled:Untitled-1").unwrap());
        assert_eq!(id.to_path(), None);
    }

    #[test]
    fn versions_increase() {
        let version = DocumentVersion::INITIAL.next().next();
        assert_eq!(version.get(), 2);
        assert!(version > DocumentVersion::INITIAL);
        assert_eq!(DocumentVersion::new(i32::MAX).next().get(), i32::MAX);
    }
}
