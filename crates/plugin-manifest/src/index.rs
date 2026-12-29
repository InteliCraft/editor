//! The wire format of the marketplace's `index.json`.
//!
//! The marketplace server writes it and the editor reads it; both use these
//! types. Schema 1 came from the GitHub Pages index of the `InteliCraft/plugins`
//! registry; schema 2 (the marketplace server) adds ratings, install counts,
//! the counted download URL and build provenance. A schema-1 index reads as
//! schema 2 with those fields empty. The format is documented in
//! `docs/marketplace-api.md`.
//!
//! Unknown fields are ignored, so a reader keeps working when a writer adds
//! fields without bumping the schema.

use serde::{Deserialize, Serialize};

use crate::manifest::{EditorAccess, FsAccess, FsRootKind};

/// The newest index schema these types describe.
pub const INDEX_SCHEMA: u32 = 2;

/// The whole `index.json`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct IndexDocument {
    /// The format version; a reader refuses one newer than it knows.
    pub schema: u32,
    /// When the index was built (RFC 3339).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generated: Option<String>,
    #[serde(default)]
    pub plugins: Vec<IndexPlugin>,
}

/// One plugin.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct IndexPlugin {
    /// The id, as in `plugin.toml`.
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The GitHub repository, `owner/name`.
    pub repo: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub homepage: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    /// Whether the owner is a verified publisher.
    #[serde(default)]
    pub verified: bool,
    /// The repository's GitHub stars.
    #[serde(default)]
    pub stars: u64,
    /// Installs across all versions. Schema 1 called it `downloads` and
    /// counted GitHub asset downloads.
    #[serde(default, alias = "downloads")]
    pub installs: u64,
    /// The users' rating (schema 2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rating: Option<Rating>,
    /// When the newest version was published (RFC 3339).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated: Option<String>,
    /// The README, markdown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub readme: Option<String>,
    /// The icon: the text of the package's `icon.svg`, not a URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default)]
    pub versions: Vec<IndexVersion>,
}

/// The average of the users' 1–5 star ratings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Rating {
    /// The mean, 1.0–5.0; 0.0 when nobody rated.
    pub average: f64,
    /// How many users rated.
    pub count: u64,
}

/// One release of a plugin.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct IndexVersion {
    /// Semver, without a leading `v`.
    pub version: String,
    /// The plugin API it was built against (`"0.3"`).
    pub api: String,
    /// The release asset on GitHub.
    pub url: String,
    /// Where to fetch it so the install is counted: a server URL that
    /// redirects to [`url`](Self::url) (schema 2). Readers check the
    /// SHA-256 either way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_url: Option<String>,
    /// The asset's SHA-256, hex.
    pub sha256: String,
    /// The asset's size in bytes.
    pub size: u64,
    /// Installs of this version (schema 2).
    #[serde(default)]
    pub installs: u64,
    /// When it was published (RFC 3339).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published: Option<String>,
    #[serde(default)]
    pub prerelease: bool,
    #[serde(default)]
    pub capabilities: IndexCapabilities,
    #[serde(default)]
    pub grammars: Vec<Grammar>,
    /// Whether the asset has a GitHub build-provenance attestation.
    #[serde(default)]
    pub attested: bool,
    /// Who built it, from the CI run that published it (schema 2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<Provenance>,
}

/// The CI run that built and published a release.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Provenance {
    /// The repository that ran the workflow, `owner/name`.
    pub repo: String,
    /// The workflow, `owner/name/.github/workflows/x.yml@refs/tags/v1.0.0`.
    pub workflow: String,
    /// The commit it built.
    pub commit: String,
    /// The run's page on GitHub.
    pub run_url: String,
}

/// What a release asks for, as its manifest says.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexCapabilities {
    #[serde(default)]
    pub editor: EditorAccess,
    /// Whether it may run processes at all. With
    /// [`process_rules`](Self::process_rules) empty or absent, any process.
    #[serde(default)]
    pub process: bool,
    /// The processes it may run (API 0.3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process_rules: Option<Vec<IndexProcessRule>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub download: Vec<IndexDownloadRule>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fs: Vec<IndexFsRequest>,
}

/// A process a plugin may run: a command and argument globs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexProcessRule {
    pub command: String,
    #[serde(default = "any_args")]
    pub args: Vec<String>,
}

fn any_args() -> Vec<String> {
    vec!["**".to_owned()]
}

/// A URL a plugin may have the host download: a host and a path glob.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexDownloadRule {
    pub host: String,
    #[serde(default = "any_path")]
    pub path: String,
}

fn any_path() -> String {
    "/**".to_owned()
}

/// A directory a plugin asks for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexFsRequest {
    pub root: FsRootKind,
    pub access: FsAccess,
}

/// A tree-sitter grammar built into a release: where its source is and
/// under which licence, as the package's `grammars/<name>.toml` records.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Grammar {
    /// The grammar's name, as in `[grammars.<name>]`.
    pub name: String,
    /// The git repository of its source.
    pub repository: String,
    /// The commit it was built from.
    pub rev: String,
    /// The subdirectory of the repository holding the grammar.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The licence of its source, an SPDX expression.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
}

impl Grammar {
    /// The grammar's name, as in `[grammars.<name>]`.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The git repository of its source.
    pub fn repository(&self) -> &str {
        &self.repository
    }

    /// The commit it was built from.
    pub fn rev(&self) -> &str {
        &self.rev
    }

    /// The subdirectory of the repository holding the grammar.
    pub fn path(&self) -> Option<&str> {
        self.path.as_deref()
    }

    /// The licence of its source, an SPDX expression; `None` when the
    /// package was not packed by the publish action or `plugin-pack`.
    pub fn license(&self) -> Option<&str> {
        self.license.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_1_reads_downloads_as_installs() {
        let doc: IndexDocument = serde_json::from_str(
            r#"{"schema": 1, "plugins": [{"id": "a", "repo": "o/a", "downloads": 7,
                "versions": [{"version": "1.0.0", "api": "0.1", "url": "u",
                              "sha256": "ab", "size": 1}]}]}"#,
        )
        .unwrap();
        let plugin = &doc.plugins[0];
        assert_eq!(plugin.installs, 7);
        assert_eq!(plugin.rating, None);
        assert_eq!(plugin.versions[0].download_url, None);
        assert_eq!(plugin.versions[0].provenance, None);
    }

    #[test]
    fn schema_2_round_trips() {
        let doc = IndexDocument {
            schema: INDEX_SCHEMA,
            generated: Some("2026-12-29T00:00:00Z".into()),
            plugins: vec![IndexPlugin {
                id: "a".into(),
                repo: "o/a".into(),
                installs: 3,
                rating: Some(Rating {
                    average: 4.5,
                    count: 2,
                }),
                versions: vec![IndexVersion {
                    version: "1.0.0".into(),
                    api: "0.3".into(),
                    url: "https://github.com/o/a/releases/download/v1.0.0/a-1.0.0.zip".into(),
                    download_url: Some(
                        "https://plugins.intelicraft.dev/v1/download/a/1.0.0".into(),
                    ),
                    sha256: "ab".into(),
                    size: 1,
                    installs: 3,
                    capabilities: IndexCapabilities {
                        editor: EditorAccess::Read,
                        process: true,
                        process_rules: Some(vec![IndexProcessRule {
                            command: "uname".into(),
                            args: vec!["-sm".into()],
                        }]),
                        download: vec![IndexDownloadRule {
                            host: "github.com".into(),
                            path: "/o/**".into(),
                        }],
                        fs: vec![IndexFsRequest {
                            root: FsRootKind::Data,
                            access: FsAccess::ReadWrite,
                        }],
                    },
                    attested: true,
                    provenance: Some(Provenance {
                        repo: "o/a".into(),
                        workflow: "o/a/.github/workflows/release.yml@refs/tags/v1.0.0".into(),
                        commit: "0123".into(),
                        run_url: "https://github.com/o/a/actions/runs/1".into(),
                    }),
                    ..IndexVersion::default()
                }],
                ..IndexPlugin::default()
            }],
        };
        let text = serde_json::to_string(&doc).unwrap();
        assert!(
            text.contains(r#""root":"data","access":"read-write""#),
            "{text}"
        );
        assert!(text.contains(r#""editor":"read""#), "{text}");
        assert_eq!(serde_json::from_str::<IndexDocument>(&text).unwrap(), doc);
    }
}
