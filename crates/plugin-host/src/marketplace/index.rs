//! `index.json`: the plugins the marketplace offers.
//!
//! The wire format is [`plugin_manifest::index`], shared with the
//! marketplace server and documented in `docs/marketplace-api.md`. Schema 1
//! (the GitHub Pages index) and schema 2 (the server) both read; unknown
//! fields are ignored and a newer `schema` is refused with
//! [`IndexError::UnsupportedSchema`].

use std::cmp::Reverse;

use plugin_manifest::index::{
    Grammar, IndexDocument, IndexPlugin, IndexVersion, Provenance, Rating,
};
use semver::Version;
use serde::Deserialize;

use crate::manifest::{
    DownloadRule, FsRequest, ProcessRule, RequestedCapabilities, is_api_supported,
};

/// The newest index schema this client reads.
pub use plugin_manifest::index::INDEX_SCHEMA;

/// A grammar built into a release, as the index lists it.
pub type MarketplaceGrammar = Grammar;

/// The users' rating of a plugin: the average of 1–5 stars and how many
/// rated.
pub type MarketplaceRating = Rating;

/// The CI run that built and published a release.
pub type MarketplaceProvenance = Provenance;

/// Where plugins have their pages on the website; people rate them there.
const WEBSITE_PLUGINS_URL: &str = "https://intelicraft.dev/plugins";

/// Where the marketplace index is published.
pub const DEFAULT_INDEX_URL: &str = "https://intelicraft.github.io/plugins/index.json";

/// Why an index could not be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IndexError {
    /// Not JSON, or not the expected shape.
    Malformed(String),
    /// The index uses a newer format than this build understands.
    UnsupportedSchema(u32),
}

impl std::fmt::Display for IndexError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Malformed(message) => write!(f, "the plugin index is malformed: {message}"),
            Self::UnsupportedSchema(schema) => write!(
                f,
                "the plugin repository uses index format {schema}, which this version of \
                 Intelicraft cannot read; update Intelicraft to browse it"
            ),
        }
    }
}

impl std::error::Error for IndexError {}

/// The parsed `index.json`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MarketplaceIndex {
    generated: Option<String>,
    plugins: Vec<MarketplacePlugin>,
}

impl MarketplaceIndex {
    /// Parses index text, refusing a schema newer than [`INDEX_SCHEMA`].
    pub fn parse(text: &str) -> Result<Self, IndexError> {
        #[derive(Deserialize)]
        struct Schema {
            schema: u32,
        }
        let schema: Schema =
            serde_json::from_str(text).map_err(|error| IndexError::Malformed(error.to_string()))?;
        if schema.schema > INDEX_SCHEMA {
            return Err(IndexError::UnsupportedSchema(schema.schema));
        }
        let raw: IndexDocument =
            serde_json::from_str(text).map_err(|error| IndexError::Malformed(error.to_string()))?;
        Ok(Self {
            generated: raw.generated,
            plugins: raw
                .plugins
                .into_iter()
                .map(MarketplacePlugin::from_raw)
                .collect(),
        })
    }

    /// When the index was built, as written (RFC 3339).
    pub fn generated(&self) -> Option<&str> {
        self.generated.as_deref()
    }

    /// Every plugin, in index order.
    pub fn plugins(&self) -> &[MarketplacePlugin] {
        &self.plugins
    }

    /// One plugin by id.
    pub fn plugin(&self, id: &str) -> Option<&MarketplacePlugin> {
        self.plugins.iter().find(|plugin| plugin.id == id)
    }

    /// The plugins matching `query`, in its order.
    pub fn search(&self, query: &SearchQuery) -> Vec<&MarketplacePlugin> {
        let mut found: Vec<&MarketplacePlugin> = self
            .plugins
            .iter()
            .filter(|plugin| query.matches(plugin))
            .collect();
        query.sort(&mut found);
        found
    }
}

/// One plugin of the index.
#[derive(Clone, Debug, PartialEq)]
pub struct MarketplacePlugin {
    id: String,
    name: String,
    description: String,
    repo: String,
    homepage: Option<String>,
    tags: Vec<String>,
    verified: bool,
    stars: u64,
    installs: u64,
    rating: Option<Rating>,
    updated: Option<String>,
    readme: Option<String>,
    icon: Option<String>,
    versions: Vec<MarketplaceVersion>,
}

impl MarketplacePlugin {
    fn from_raw(raw: IndexPlugin) -> Self {
        let mut versions: Vec<MarketplaceVersion> = raw
            .versions
            .into_iter()
            .filter_map(MarketplaceVersion::from_raw)
            .collect();
        versions.sort_by(|a, b| b.version.cmp(&a.version));
        Self {
            name: raw.name.unwrap_or_else(|| raw.id.clone()),
            id: raw.id,
            description: raw.description.unwrap_or_default(),
            repo: raw.repo,
            homepage: raw.homepage,
            tags: raw.tags,
            verified: raw.verified,
            stars: raw.stars,
            installs: raw.installs,
            rating: raw.rating,
            updated: raw.updated,
            readme: raw.readme,
            icon: raw.icon,
            versions,
        }
    }

    /// The plugin id, as in `plugin.toml`.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The display name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The one-paragraph description.
    pub fn description(&self) -> &str {
        &self.description
    }

    /// The GitHub repository, `owner/name`.
    pub fn repo(&self) -> &str {
        &self.repo
    }

    /// The repository's page.
    pub fn repo_url(&self) -> String {
        format!("https://github.com/{}", self.repo)
    }

    /// The repository's issue tracker.
    pub fn issues_url(&self) -> String {
        format!("https://github.com/{}/issues", self.repo)
    }

    /// The plugin's page on intelicraft.dev, where signed-in users rate it.
    pub fn rating_url(&self) -> String {
        format!("{WEBSITE_PLUGINS_URL}/{}", self.id)
    }

    /// The homepage, or else the repository's page.
    pub fn homepage(&self) -> String {
        self.homepage.clone().unwrap_or_else(|| self.repo_url())
    }

    /// The registry's tags.
    pub fn tags(&self) -> &[String] {
        &self.tags
    }

    /// Whether the publisher is verified by the registry maintainers.
    pub fn is_verified(&self) -> bool {
        self.verified
    }

    /// The repository's GitHub stars.
    pub fn stars(&self) -> u64 {
        self.stars
    }

    /// Installs of every version, added up. A schema-1 index counts
    /// downloads of the release assets instead.
    pub fn installs(&self) -> u64 {
        self.installs
    }

    /// The users' rating; `None` while nobody has rated the plugin, and
    /// from an index without ratings.
    pub fn rating(&self) -> Option<MarketplaceRating> {
        self.rating.filter(|rating| rating.count > 0)
    }

    /// When the newest stable version was published (RFC 3339).
    pub fn updated(&self) -> Option<&str> {
        self.updated.as_deref()
    }

    /// The README of the newest stable version, Markdown.
    pub fn readme(&self) -> Option<&str> {
        self.readme.as_deref()
    }

    /// The icon, SVG text.
    pub fn icon(&self) -> Option<&str> {
        self.icon.as_deref()
    }

    /// Every version, newest first.
    pub fn versions(&self) -> &[MarketplaceVersion] {
        &self.versions
    }

    /// One version by its semantic version.
    pub fn version(&self, version: &Version) -> Option<&MarketplaceVersion> {
        self.versions
            .iter()
            .find(|candidate| &candidate.version == version)
    }

    /// The newest version this host can run; pre-releases only when asked.
    pub fn latest(&self, include_prereleases: bool) -> Option<&MarketplaceVersion> {
        self.versions
            .iter()
            .find(|version| version.is_supported() && (include_prereleases || !version.prerelease))
    }

    /// The newest stable version newer than `installed` that this host can
    /// run.
    pub fn update_for(&self, installed: &Version) -> Option<&MarketplaceVersion> {
        self.latest(false)
            .filter(|latest| latest.version() > installed)
    }
}

/// One release of a plugin.
#[derive(Clone, Debug, PartialEq)]
pub struct MarketplaceVersion {
    version: Version,
    api: String,
    url: String,
    download_url: Option<String>,
    sha256: String,
    size: u64,
    installs: u64,
    published: Option<String>,
    prerelease: bool,
    capabilities: RequestedCapabilities,
    grammars: Vec<MarketplaceGrammar>,
    attested: bool,
    provenance: Option<Provenance>,
}

impl MarketplaceVersion {
    fn from_raw(raw: IndexVersion) -> Option<Self> {
        let version = Version::parse(&raw.version).ok()?;
        let capabilities = RequestedCapabilities::from_parts(
            raw.capabilities
                .fs
                .into_iter()
                .map(|request| FsRequest::new(request.root, request.access))
                .collect(),
            raw.capabilities.editor,
            // `process_rules` came with API 0.3; `process` alone is an
            // older index, or a plugin that asks for any process.
            match raw.capabilities.process_rules {
                Some(rules) if !rules.is_empty() => rules
                    .into_iter()
                    .map(|rule| ProcessRule::new(rule.command, rule.args))
                    .collect(),
                _ if raw.capabilities.process => vec![ProcessRule::any()],
                _ => Vec::new(),
            },
            raw.capabilities
                .download
                .into_iter()
                .map(|rule| DownloadRule::new(rule.host, rule.path))
                .collect(),
        );
        Some(Self {
            version,
            api: raw.api,
            url: raw.url,
            download_url: raw.download_url,
            sha256: raw.sha256.to_ascii_lowercase(),
            size: raw.size,
            installs: raw.installs,
            published: raw.published,
            prerelease: raw.prerelease,
            capabilities,
            grammars: raw.grammars,
            attested: raw.attested,
            provenance: raw.provenance,
        })
    }

    /// The plugin's version.
    pub fn version(&self) -> &Version {
        &self.version
    }

    /// The plugin API it was built against (`"0.1"`).
    pub fn api(&self) -> &str {
        &self.api
    }

    /// Whether this host runs it.
    pub fn is_supported(&self) -> bool {
        is_api_supported(&self.api)
    }

    /// The release asset.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// The asset's SHA-256, lowercase hex.
    pub fn sha256(&self) -> &str {
        &self.sha256
    }

    /// The asset's size in bytes.
    pub fn size(&self) -> u64 {
        self.size
    }

    /// When it was published (RFC 3339).
    pub fn published(&self) -> Option<&str> {
        self.published.as_deref()
    }

    /// Whether GitHub marks the release as a pre-release.
    pub fn is_prerelease(&self) -> bool {
        self.prerelease
    }

    /// What the plugin asks for.
    pub fn capabilities(&self) -> &RequestedCapabilities {
        &self.capabilities
    }

    /// The grammars built into the package.
    pub fn grammars(&self) -> &[MarketplaceGrammar] {
        &self.grammars
    }

    /// Whether the asset has a build provenance attestation.
    pub fn is_attested(&self) -> bool {
        self.attested
    }

    /// Where to fetch the asset so the install is counted (schema 2); the
    /// SHA-256 is checked all the same.
    pub fn download_url(&self) -> Option<&str> {
        self.download_url.as_deref()
    }

    /// Installs of this version (schema 2).
    pub fn installs(&self) -> u64 {
        self.installs
    }

    /// The CI run that built and published it (schema 2).
    pub fn provenance(&self) -> Option<&MarketplaceProvenance> {
        self.provenance.as_ref()
    }
}

/// How the marketplace list is ordered.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SortBy {
    /// Best rated first (the default): by the average, then by how many
    /// rated; plugins nobody rated come last, most GitHub stars first.
    #[default]
    Rating,
    /// Most installs first.
    Installs,
    /// By name, A to Z.
    Name,
    /// Most recently updated first.
    Updated,
}

impl SortBy {
    /// Every order, as the search options list them.
    pub const ALL: [Self; 4] = [Self::Rating, Self::Installs, Self::Name, Self::Updated];

    /// The `/sortBy:` value.
    pub fn keyword(self) -> &'static str {
        match self {
            Self::Rating => "rating",
            Self::Installs => "installs",
            Self::Name => "name",
            Self::Updated => "updated",
        }
    }

    /// The order's name in the search options.
    pub fn label(self) -> &'static str {
        match self {
            Self::Rating => "Rating",
            Self::Installs => "Installs",
            Self::Name => "Name",
            Self::Updated => "Updated",
        }
    }

    /// The order `text` names: a [`keyword`](Self::keyword), or `stars` and
    /// `downloads`, as rating and installs were called before index
    /// schema 2.
    fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|sort| sort.keyword().eq_ignore_ascii_case(text))
            .or_else(|| match text.to_ascii_lowercase().as_str() {
                "stars" => Some(Self::Rating),
                "downloads" => Some(Self::Installs),
                _ => None,
            })
    }
}

/// A marketplace search: free text plus `/tag:x` and `/sortBy:y` options,
/// as IntelliJ's plugin search field takes them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchQuery {
    text: String,
    tags: Vec<String>,
    sort: SortBy,
}

impl SearchQuery {
    /// Parses the search field. Unknown options are kept as text.
    pub fn parse(input: &str) -> Self {
        let mut query = Self::default();
        let mut words = Vec::new();
        for word in input.split_whitespace() {
            if let Some(tag) = word.strip_prefix("/tag:") {
                let tag = tag.trim_matches('"');
                if !tag.is_empty() {
                    query.tags.push(tag.to_lowercase());
                }
            } else if let Some(sort) = word.strip_prefix("/sortBy:").and_then(SortBy::parse) {
                query.sort = sort;
            } else {
                words.push(word);
            }
        }
        query.text = words.join(" ").to_lowercase();
        query
    }

    /// The free text, lowercase.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The `/tag:` filters, lowercase.
    pub fn tags(&self) -> &[String] {
        &self.tags
    }

    /// The order.
    pub fn sort_by(&self) -> SortBy {
        self.sort
    }

    /// Whether `plugin` passes the text and tag filters.
    pub fn matches(&self, plugin: &MarketplacePlugin) -> bool {
        let tags_match = self.tags.iter().all(|wanted| {
            plugin
                .tags
                .iter()
                .any(|tag| tag.eq_ignore_ascii_case(wanted))
        });
        tags_match && self.matches_text([plugin.name(), plugin.id(), plugin.description()])
    }

    /// Whether any of `fields` contains the free text (case-insensitive).
    pub fn matches_text<'a>(&self, fields: impl IntoIterator<Item = &'a str>) -> bool {
        self.text.is_empty()
            || fields
                .into_iter()
                .any(|field| field.to_lowercase().contains(&self.text))
    }

    fn sort(&self, plugins: &mut [&MarketplacePlugin]) {
        match self.sort {
            SortBy::Rating => plugins.sort_by(|a, b| {
                let key = |plugin: &MarketplacePlugin| {
                    let rating = plugin.rating();
                    (
                        rating.map_or(0.0, |rating| rating.average),
                        rating.map_or(0, |rating| rating.count),
                        plugin.stars,
                    )
                };
                let (a, b) = (key(a), key(b));
                b.0.total_cmp(&a.0).then(b.1.cmp(&a.1)).then(b.2.cmp(&a.2))
            }),
            SortBy::Installs => plugins.sort_by_key(|plugin| Reverse(plugin.installs)),
            SortBy::Name => plugins.sort_by_key(|plugin| plugin.name.to_lowercase()),
            // RFC 3339 timestamps in UTC sort as text.
            SortBy::Updated => plugins.sort_by(|a, b| b.updated.cmp(&a.updated)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const INDEX: &str = r#"{
        "schema": 1,
        "generated": "2026-12-18T12:17:00Z",
        "future-field": true,
        "plugins": [
            {"id": "a", "name": "Alpha", "repo": "o/a", "tags": ["lang"], "stars": 3,
             "downloads": 50, "updated": "2026-01-01T00:00:00Z", "versions": [
                {"version": "1.0.0", "api": "0.1", "url": "https://github.com/o/a/1.zip",
                 "sha256": "AB", "size": 1, "capabilities": {"process": true,
                 "fs": [{"root": "project", "access": "read"}]}},
                {"version": "1.1.0-beta.1", "api": "0.1", "url": "u", "sha256": "", "size": 1,
                 "prerelease": true},
                {"version": "2.0.0", "api": "9.0", "url": "u", "sha256": "", "size": 1}
                ,{"version": "0.9.0", "api": "0.3", "url": "u", "sha256": "", "size": 1,
                 "capabilities": {"editor": "read", "process": true,
                  "process_rules": [{"command": "rust-analyzer"},
                                    {"command": "$data/bin/*", "args": ["--version"], "later": 1}],
                  "download": [{"host": "github.com", "path": "/rust-lang/**"},
                               {"host": "example.com"}]},
                 "grammars": [{"name": "xml", "repository": "https://github.com/t/xml",
                               "rev": "4b64dd3a03ec002258d6268d712fd93716d6ab57", "path": "xml",
                               "license": "MIT", "toolchain": "wasi-sdk-35.0"}]}
             ]},
            {"id": "b", "name": "beta", "repo": "o/b", "stars": 9, "downloads": 5,
             "updated": "2026-06-01T00:00:00Z", "versions": []}
        ]
    }"#;

    #[test]
    fn parses_and_picks_versions() {
        let index = MarketplaceIndex::parse(INDEX).unwrap();
        let alpha = index.plugin("a").unwrap();
        assert_eq!(alpha.versions()[0].version(), &Version::new(2, 0, 0));
        assert_eq!(
            alpha.latest(false).unwrap().version(),
            &Version::new(1, 0, 0)
        );
        assert_eq!(
            alpha.latest(true).unwrap().version().to_string(),
            "1.1.0-beta.1"
        );
        let stable = alpha.latest(false).unwrap();
        assert!(stable.capabilities().wants_process());
        assert_eq!(stable.sha256(), "ab");
        assert!(alpha.update_for(&Version::new(0, 9, 0)).is_some());
        assert!(alpha.update_for(&Version::new(1, 0, 0)).is_none());
    }

    #[test]
    fn reads_rules_and_grammars() {
        let index = MarketplaceIndex::parse(INDEX).unwrap();
        let alpha = index.plugin("a").unwrap();
        let version = alpha.version(&Version::new(0, 9, 0)).unwrap();
        let capabilities = version.capabilities();
        assert_eq!(
            capabilities.process_rules(),
            [
                ProcessRule::new("rust-analyzer", vec!["**".into()]),
                ProcessRule::new("$data/bin/*", vec!["--version".into()]),
            ]
        );
        assert_eq!(
            capabilities.download_rules(),
            [
                DownloadRule::new("github.com", "/rust-lang/**"),
                DownloadRule::new("example.com", "/**"),
            ]
        );
        let grammar = &version.grammars()[0];
        assert_eq!(grammar.name(), "xml");
        assert_eq!(grammar.repository(), "https://github.com/t/xml");
        assert_eq!(grammar.rev(), "4b64dd3a03ec002258d6268d712fd93716d6ab57");
        assert_eq!(grammar.path(), Some("xml"));
        assert_eq!(grammar.license(), Some("MIT"));

        // An index from before the rules: `process` alone is any process.
        let old = alpha.version(&Version::new(1, 0, 0)).unwrap();
        assert_eq!(old.capabilities().process_rules(), [ProcessRule::any()]);
        assert!(old.capabilities().download_rules().is_empty());
        assert!(old.grammars().is_empty());
    }

    #[test]
    fn refuses_newer_schemas() {
        assert_eq!(
            MarketplaceIndex::parse(r#"{"schema": 3, "plugins": "anything"}"#),
            Err(IndexError::UnsupportedSchema(3))
        );
    }

    #[test]
    fn reads_schema_2_ratings_installs_and_provenance() {
        let index = MarketplaceIndex::parse(
            r#"{"schema": 2, "plugins": [{"id": "a", "repo": "o/a", "installs": 4,
                "rating": {"average": 4.5, "count": 2}, "versions": [
                {"version": "1.0.0", "api": "0.3", "url": "https://github.com/o/a/1.zip",
                 "download_url": "https://plugins.intelicraft.dev/v1/download/a/1.0.0",
                 "sha256": "AB", "size": 1, "installs": 4, "attested": true,
                 "provenance": {"repo": "o/a", "workflow": "o/a/.github/workflows/r.yml@refs/tags/v1.0.0",
                                "commit": "0123", "run_url": "https://github.com/o/a/actions/runs/1"}}]}]}"#,
        )
        .unwrap();
        let plugin = index.plugin("a").unwrap();
        assert_eq!(plugin.installs(), 4);
        assert_eq!(plugin.rating_url(), "https://intelicraft.dev/plugins/a");
        let rating = plugin.rating().unwrap();
        assert_eq!((rating.average, rating.count), (4.5, 2));
        let version = &plugin.versions()[0];
        assert_eq!(
            version.download_url(),
            Some("https://plugins.intelicraft.dev/v1/download/a/1.0.0")
        );
        assert_eq!(version.installs(), 4);
        assert_eq!(version.provenance().unwrap().commit, "0123");
        // Schema 1 has none of it.
        let old = MarketplaceIndex::parse(INDEX).unwrap();
        assert_eq!(old.plugin("a").unwrap().rating(), None);
        assert_eq!(old.plugin("a").unwrap().versions()[0].download_url(), None);
    }

    #[test]
    fn search_filters_and_sorts() {
        let index = MarketplaceIndex::parse(INDEX).unwrap();
        let ids = |query: &str| -> Vec<String> {
            index
                .search(&SearchQuery::parse(query))
                .iter()
                .map(|plugin| plugin.id().to_owned())
                .collect()
        };
        // Nobody rated in a schema-1 index: the GitHub stars order it.
        assert_eq!(ids(""), ["b", "a"]);
        assert_eq!(ids("/sortBy:rating"), ["b", "a"]);
        assert_eq!(ids("/sortBy:installs"), ["a", "b"]);
        // What the orders were called before schema 2.
        assert_eq!(ids("/sortBy:downloads"), ["a", "b"]);
        assert_eq!(ids("/sortBy:stars"), ["b", "a"]);
        assert_eq!(ids("/sortBy:Installs"), ["a", "b"]);
        assert_eq!(ids("/sortBy:name"), ["a", "b"]);
        assert_eq!(ids("/sortBy:updated"), ["b", "a"]);
        assert_eq!(ids("/tag:lang"), ["a"]);
        assert_eq!(ids("BET"), ["b"]);
    }

    #[test]
    fn sorts_by_rating_then_count_with_the_unrated_last() {
        let plugin = |id: &str, rating: Option<(f64, u64)>, stars: u64, installs: u64| {
            let mut plugin = serde_json::json!({
                "id": id, "repo": format!("o/{id}"), "stars": stars, "installs": installs,
                "versions": [],
            });
            if let Some((average, count)) = rating {
                plugin["rating"] = serde_json::json!({"average": average, "count": count});
            }
            plugin
        };
        let index = serde_json::json!({"schema": 2, "plugins": [
            plugin("unrated", None, 900, 5),
            plugin("good-few", Some((4.5, 2)), 1, 70),
            plugin("fair", Some((3.0, 400)), 50, 9000),
            plugin("good-many", Some((4.5, 31)), 0, 60),
            // An average without raters is not a rating.
            plugin("empty", Some((5.0, 0)), 2, 1),
        ]});
        let index = MarketplaceIndex::parse(&index.to_string()).unwrap();
        let ids = |query: &str| -> Vec<String> {
            index
                .search(&SearchQuery::parse(query))
                .iter()
                .map(|plugin| plugin.id().to_owned())
                .collect()
        };
        let by_rating = ["good-many", "good-few", "fair", "unrated", "empty"];
        assert_eq!(ids(""), by_rating);
        assert_eq!(ids("/sortBy:rating"), by_rating);
        assert_eq!(ids("/sortBy:stars"), by_rating);
        let by_installs = ["fair", "good-few", "good-many", "unrated", "empty"];
        assert_eq!(ids("/sortBy:installs"), by_installs);
        assert_eq!(ids("/sortBy:downloads"), by_installs);
        assert_eq!(SearchQuery::parse("x").sort_by(), SortBy::Rating);
        assert_eq!(
            SearchQuery::parse("/sortBy:downloads").sort_by(),
            SortBy::Installs
        );
        assert_eq!(index.plugin("empty").unwrap().rating(), None);
        // An unknown order stays text, as before.
        assert_eq!(SearchQuery::parse("/sortBy:size").text(), "/sortby:size");
    }
}
