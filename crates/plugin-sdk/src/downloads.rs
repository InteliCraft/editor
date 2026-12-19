//! Files the host downloads for the plugin (API 0.3).
//!
//! Plugins have no network access. They ask the host to fetch a file from a
//! URL their granted `[[capabilities.download]]` rules allow; the host
//! checks the hash, unpacks it into the plugin's `data` root, and reports
//! the outcome through [`Plugin::on_download_finished`](crate::Plugin).
//!
//! ```ignore
//! Download::new(url, "rust-analyzer/bin")
//!     .sha256(hash)
//!     .unpack(ArchiveKind::Gzip)
//!     .title("Downloading rust-analyzer")
//!     .start()?;
//! ```

use crate::HostResult;
use crate::bindings::intelicraft::plugin::downloads as host;
pub use crate::bindings::intelicraft::plugin::types::{ArchiveKind, DownloadRequest};

/// Builder for a download.
#[derive(Clone, Debug)]
pub struct Download {
    request: DownloadRequest,
}

impl Download {
    /// Downloads `url` to `dest`, a path relative to the plugin's `data`
    /// root, kept as downloaded.
    pub fn new(url: impl Into<String>, dest: impl Into<String>) -> Self {
        let url = url.into();
        Self {
            request: DownloadRequest {
                title: format!("Downloading {url}"),
                url,
                sha256: None,
                dest: dest.into(),
                unpack: ArchiveKind::None,
            },
        }
    }

    /// The lowercase hex SHA-256 the downloaded bytes must have.
    pub fn sha256(mut self, hash: impl Into<String>) -> Self {
        self.request.sha256 = Some(hash.into());
        self
    }

    /// How to unpack the download into `dest`.
    pub fn unpack(mut self, kind: ArchiveKind) -> Self {
        self.request.unpack = kind;
        self
    }

    /// The text of the IDE's background-task indicator.
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.request.title = title.into();
        self
    }

    /// The record sent to the host.
    pub fn request(&self) -> &DownloadRequest {
        &self.request
    }

    /// Starts the download and returns its id.
    pub fn start(self) -> HostResult<u64> {
        host::start(&self.request)
    }
}

/// Cancels a running download; its outcome is then an error.
pub fn cancel(id: u64) {
    host::cancel(id);
}
