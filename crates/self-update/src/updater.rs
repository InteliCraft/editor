//! [`Updater`]: finds, fetches and installs newer releases of the AppImage.
//!
//! A release is used in three steps, so that a broken one never replaces
//! a working one:
//!
//! 1. **Ready**: the signed `latest.json` names a newer version; its
//!    AppImage is downloaded next to the state file, checked against the
//!    signed size and hash, and tried (`--version` must print that version
//!    within 30 s). It waits as `new.AppImage`.
//! 2. **Installed**: when the application exits (or the user restarts to
//!    update), the running AppImage is kept as `previous.AppImage` and
//!    `new.AppImage` replaces the file, by a rename: the running process
//!    keeps its own file to the end.
//! 3. **Left**, if the user asks: the previous AppImage is swapped back,
//!    and the version left is recorded as refused, so only "Check Now"
//!    brings it again.
//!
//! The state is `state.json` in the same folder,
//! `<data dir>/intelicraft/appimage/`.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context as _, Result, bail};
use semver::Version;
use serde::{Deserialize, Serialize};

use crate::NO_LAUNCHER;
use crate::files::{copy_executable, version_of, write_if_changed};
use crate::http::{Http, ProxyResolver, origin};
use crate::menu::sync_menu_entry;
use crate::release::{MAX_MANIFEST, MAX_SIGNATURE, RELEASES, Release, is_newer, is_update};

/// Where the newest release describes itself; `latest.json.sig` is beside
/// it.
pub const MANIFEST_URL: &str =
    "https://github.com/InteliCraft/editor/releases/latest/download/latest.json";

/// Names another `latest.json` to read, for testing. It must be signed
/// like the real one. When it is on this machine (`http://127.0.0.1:…`),
/// the AppImage may be downloaded from the same server too.
pub const UPDATES: &str = "INTELICRAFT_UPDATES";

/// Set to never look for updates.
pub const NO_UPDATES: &str = "INTELICRAFT_NO_UPDATES";

/// With the `test-key` feature: the base64 of the public key that signs
/// what [`UPDATES`] names.
#[cfg(feature = "test-key")]
pub const UPDATE_KEY: &str = "INTELICRAFT_UPDATE_KEY";

/// The public half of the key that signs releases. Its private half is a
/// secret of the release workflow.
const RELEASE_KEY: &[u8; 32] = include_bytes!("../../../packaging/appimage/update-key.pub");

/// Between two automatic checks, in seconds.
const CHECK_INTERVAL: u64 = 24 * 60 * 60;
/// How long a downloaded AppImage gets to say its version.
const TRIAL_LIMIT: Duration = Duration::from_secs(30);

const STATE_FILE: &str = "state.json";
const NEW_FILE: &str = "new.AppImage";
const PREVIOUS_FILE: &str = "previous.AppImage";
/// The AppImage being swapped out while going back.
const LEFT_FILE: &str = "left.AppImage";
/// A download under way is `download.<process id>.part`: two running
/// Intelicrafts do not write into each other's.
const DOWNLOAD_PREFIX: &str = "download.";
const DOWNLOAD_SUFFIX: &str = ".part";

/// What an [`Updater`] works with.
#[derive(Clone)]
pub struct Config {
    file: PathBuf,
    folder: PathBuf,
    menu: Option<PathBuf>,
    version: String,
    manifest_url: String,
    key: [u8; 32],
    prefixes: Vec<String>,
    checks: bool,
    proxy: Option<ProxyResolver>,
    start_args: Vec<OsString>,
}

impl Config {
    /// Updates the AppImage `file`, which is `version`, keeping the state
    /// and the downloads in `folder`. Writes no menu entry.
    pub fn new(file: impl Into<PathBuf>, folder: impl Into<PathBuf>, version: &str) -> Self {
        Self {
            file: file.into(),
            folder: folder.into(),
            menu: None,
            version: version.to_owned(),
            manifest_url: MANIFEST_URL.to_owned(),
            key: *RELEASE_KEY,
            prefixes: vec![RELEASES.to_owned()],
            checks: true,
            proxy: None,
            start_args: Vec::new(),
        }
    }

    /// The configuration of the user's AppImage `file`: state in
    /// `<data dir>/intelicraft/appimage/`, the menu entry in the data
    /// directory, and the [`UPDATES`] and [`NO_UPDATES`] variables obeyed.
    /// `None` without a data directory.
    pub fn for_user(file: impl Into<PathBuf>, version: &str) -> Option<Self> {
        let data = dirs::data_dir()?;
        let mut config =
            Self::new(file, data.join("intelicraft/appimage"), version).with_menu(data);
        if std::env::var_os(NO_UPDATES).is_some() {
            config = config.without_checks();
        }
        if let Ok(url) = std::env::var(UPDATES)
            && !url.is_empty()
        {
            config = config.with_manifest_url(url);
        }
        #[cfg(feature = "test-key")]
        if let Some(key) = std::env::var(UPDATE_KEY).ok().and_then(|text| {
            use base64::Engine as _;
            let bytes = base64::engine::general_purpose::STANDARD.decode(text.trim());
            <[u8; 32]>::try_from(bytes.ok()?).ok()
        }) {
            log::warn!("updates are checked against the key in {UPDATE_KEY}");
            config.key = key;
        }
        Some(config)
    }

    /// Reads `url` instead of [`MANIFEST_URL`]. Only for testing: a URL on
    /// this machine also allows downloads from that server, which a real
    /// release never needs.
    pub fn with_manifest_url(mut self, url: impl Into<String>) -> Self {
        self.manifest_url = url.into();
        if let Some(origin) = origin(&self.manifest_url)
            && origin.local
        {
            self.prefixes.push(origin.prefix);
        }
        self
    }

    /// Never contacts the network.
    pub fn without_checks(mut self) -> Self {
        self.checks = false;
        self
    }

    /// Keeps the menu entry under the data directory `data`
    /// (`~/.local/share`).
    pub fn with_menu(mut self, data: impl Into<PathBuf>) -> Self {
        self.menu = Some(data.into());
        self
    }

    /// Asks `proxy` which proxy a request to a URL goes through (`None`:
    /// directly). Without it, the environment's proxy variables are used.
    pub fn with_proxy(
        mut self,
        proxy: impl Fn(&str) -> Option<String> + Send + Sync + 'static,
    ) -> Self {
        self.proxy = Some(Arc::new(proxy));
        self
    }

    /// The arguments a restart gives the AppImage.
    pub fn with_start_args(mut self, args: impl IntoIterator<Item = OsString>) -> Self {
        self.start_args = args.into_iter().collect();
        self
    }

    #[cfg(test)]
    fn with_key(mut self, key: [u8; 32]) -> Self {
        self.key = key;
        self
    }
}

/// What `state.json` holds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Record {
    automatic: bool,
    in_menu: bool,
    /// When updates were last looked for, in seconds since 1970.
    checked: Option<u64>,
    /// The version downloaded and tried, waiting as `new.AppImage`.
    ready: Option<String>,
    /// The version kept as `previous.AppImage`.
    previous: Option<String>,
    /// The version the user went back from; not installed again by itself.
    refused: Option<String>,
}

impl Default for Record {
    fn default() -> Self {
        Self {
            automatic: true,
            in_menu: true,
            checked: None,
            ready: None,
            previous: None,
            refused: None,
        }
    }
}

#[derive(Default)]
struct Inside {
    record: Record,
    checking: bool,
    downloading: Option<u8>,
    problem: Option<String>,
}

/// What the updater knows, for the Updates page.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UpdateState {
    version: String,
    checks_enabled: bool,
    automatic: bool,
    in_menu: bool,
    checking: bool,
    checked: Option<u64>,
    downloading: Option<u8>,
    ready: Option<String>,
    previous: Option<String>,
    problem: Option<String>,
}

impl UpdateState {
    /// The running version.
    pub fn version(&self) -> &str {
        &self.version
    }

    /// Whether this process may look for updates at all ([`NO_UPDATES`]).
    pub fn checks_enabled(&self) -> bool {
        self.checks_enabled
    }

    /// "Check for updates automatically".
    pub fn automatic(&self) -> bool {
        self.automatic
    }

    /// "Show in the app menu".
    pub fn in_menu(&self) -> bool {
        self.in_menu
    }

    /// Whether a check or a download is under way.
    pub fn checking(&self) -> bool {
        self.checking
    }

    /// When updates were last looked for, in seconds since 1970.
    pub fn checked(&self) -> Option<u64> {
        self.checked
    }

    /// The percent of the new version downloaded so far.
    pub fn downloading(&self) -> Option<u8> {
        self.downloading
    }

    /// The version that is downloaded and starts with the next launch.
    pub fn ready(&self) -> Option<&str> {
        self.ready.as_deref()
    }

    /// The version that was replaced and can be gone back to.
    pub fn previous(&self) -> Option<&str> {
        self.previous.as_deref()
    }

    /// Why the last check, download or installation failed.
    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }
}

type Listener = Box<dyn Fn() + Send + Sync>;

/// Updates one AppImage file. Clones are the same updater.
///
/// [`Self::check`], [`Self::install_ready`], [`Self::restart_to_update`]
/// and [`Self::go_back`] block on the network or on file copies: call them
/// from a background thread. Only one of them works at a time.
#[derive(Clone)]
pub struct Updater(Arc<Inner>);

struct Inner {
    config: Config,
    /// The AppImage file as it was when this process read the state.
    started_as: Option<Identity>,
    http: Http,
    inside: Mutex<Inside>,
    /// Held while anything is downloaded or replaced.
    busy: Mutex<()>,
    listeners: Mutex<Vec<Listener>>,
}

/// Tells a file from the one that replaced it under the same name.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Identity {
    device: u64,
    inode: u64,
}

impl Identity {
    fn of(file: &Path) -> Option<Self> {
        use std::os::unix::fs::MetadataExt as _;
        let metadata = fs::metadata(file).ok()?;
        Some(Self {
            device: metadata.dev(),
            inode: metadata.ino(),
        })
    }
}

/// Removes the downloads that processes which no longer run left behind.
fn remove_abandoned_downloads(folder: &Path) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let owner = name.to_str().and_then(|name| {
            name.strip_prefix(DOWNLOAD_PREFIX)?
                .strip_suffix(DOWNLOAD_SUFFIX)
        });
        if let Some(owner) = owner
            && !Path::new("/proc").join(owner).exists()
        {
            fs::remove_file(entry.path()).ok();
        }
    }
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_secs())
}

impl Updater {
    /// Reads the state in the configuration's folder. What a previous
    /// session left half done is cleared away.
    pub fn open(config: Config) -> Self {
        let folder = &config.folder;
        let mut record: Record = fs::read(folder.join(STATE_FILE))
            .ok()
            .and_then(|json| serde_json::from_slice(&json).ok())
            .unwrap_or_default();
        remove_abandoned_downloads(folder);
        // The running version may be the one that was ready (installed on
        // exit, or by hand), or the one that was kept.
        let waiting = record
            .ready
            .as_deref()
            .is_some_and(|ready| is_newer(ready, &config.version))
            && folder.join(NEW_FILE).is_file();
        if !waiting {
            record.ready = None;
            fs::remove_file(folder.join(NEW_FILE)).ok();
        }
        let kept = record
            .previous
            .as_deref()
            .is_some_and(|previous| previous != config.version)
            && folder.join(PREVIOUS_FILE).is_file();
        if !kept {
            record.previous = None;
        }
        Self(Arc::new(Inner {
            http: Http::new(config.proxy.clone()),
            started_as: Identity::of(&config.file),
            config,
            inside: Mutex::new(Inside {
                record,
                ..Inside::default()
            }),
            busy: Mutex::default(),
            listeners: Mutex::default(),
        }))
    }

    /// The AppImage file.
    pub fn file(&self) -> &Path {
        &self.0.config.file
    }

    /// What the updater knows now.
    pub fn state(&self) -> UpdateState {
        let inside = locked(&self.0.inside);
        let Inside {
            record,
            checking,
            downloading,
            problem,
        } = &*inside;
        UpdateState {
            version: self.0.config.version.clone(),
            checks_enabled: self.0.config.checks,
            automatic: record.automatic,
            in_menu: record.in_menu,
            checking: *checking,
            checked: record.checked,
            downloading: *downloading,
            ready: record.ready.clone(),
            previous: record.previous.clone(),
            problem: problem.clone(),
        }
    }

    /// Calls `listener` after every change of [`Self::state`], on the
    /// thread that made it.
    pub fn on_change(&self, listener: impl Fn() + Send + Sync + 'static) {
        locked(&self.0.listeners).push(Box::new(listener));
    }

    /// Turns the automatic checks on or off.
    pub fn set_automatic(&self, on: bool) {
        self.change(|inside| inside.record.automatic = on);
        self.save();
    }

    /// Shows the AppImage in the menu of applications, or takes it out.
    pub fn set_in_menu(&self, on: bool) {
        self.change(|inside| inside.record.in_menu = on);
        self.save();
        self.sync_menu();
    }

    /// Brings the menu entry in line with "Show in the app menu" and with
    /// what AppImageLauncher lists.
    pub fn sync_menu(&self) {
        let Some(data) = &self.0.config.menu else {
            return;
        };
        let wanted = locked(&self.0.inside).record.in_menu;
        if let Err(error) = sync_menu_entry(data, &self.0.config.file, wanted) {
            log::warn!("the menu entry could not be updated: {error}");
        }
    }

    /// Runs [`Self::check`] when the automatic checks are on and the last
    /// one is a day old.
    pub fn check_if_due(&self) {
        let due = {
            let record = &locked(&self.0.inside).record;
            record.automatic
                && record
                    .checked
                    .is_none_or(|checked| now().saturating_sub(checked) >= CHECK_INTERVAL)
        };
        if due {
            self.check(false);
        }
    }

    /// Looks for a newer release and, when there is one, downloads and
    /// tries it; [`UpdateState::ready`] then names it. `asked`: the user
    /// wants it, even a version they went back from. Does nothing while
    /// another check or installation runs, or when checks are disabled.
    pub fn check(&self, asked: bool) {
        if !self.0.config.checks {
            return;
        }
        let Ok(_busy) = self.0.busy.try_lock() else {
            return;
        };
        self.change(|inside| (inside.checking, inside.problem) = (true, None));
        let fetched = self.fetch(asked);
        self.change(|inside| {
            match fetched {
                Ok(ready) => {
                    inside.record.checked = Some(now());
                    inside.record.ready = ready;
                }
                Err(error) => {
                    log::warn!("looking for an update: {error:#}");
                    inside.problem = Some(format!("{error:#}"));
                }
            }
            (inside.checking, inside.downloading) = (false, None);
        });
        self.save();
    }

    /// Puts the ready version in place of the AppImage, if there is one:
    /// for the end of the process. Returns whether it did. Skipped while a
    /// download runs; that one starts over next time.
    pub fn install_ready(&self) -> Result<bool> {
        let Ok(_busy) = self.0.busy.try_lock() else {
            return Ok(false);
        };
        // Another Intelicraft that was running has installed it already.
        if locked(&self.0.inside).record.ready.is_none() || self.replaced() {
            return Ok(false);
        }
        self.install().map(|()| true)
    }

    /// Installs the ready version and starts it. The caller then quits.
    pub fn restart_to_update(&self) -> Result<()> {
        self.switch(Self::install)
    }

    /// Swaps the previous version back, records the one left as refused,
    /// and starts the previous one. The caller then quits.
    pub fn go_back(&self) -> Result<()> {
        self.switch(Self::swap_back)
    }

    fn switch(&self, replace: fn(&Self) -> Result<()>) -> Result<()> {
        let switched = (|| {
            let Ok(_busy) = self.0.busy.try_lock() else {
                bail!("An update is being downloaded");
            };
            replace(self)?;
            self.start()
        })();
        if let Err(error) = &switched {
            log::warn!("switching to another version: {error:#}");
            self.change(|inside| inside.problem = Some(format!("{error:#}")));
        }
        switched
    }

    fn start(&self) -> Result<()> {
        let config = &self.0.config;
        crate::files::close_inherited_on_exec();
        Command::new(&config.file)
            .args(&config.start_args)
            .env(NO_LAUNCHER.0, NO_LAUNCHER.1)
            .stdin(Stdio::null())
            .spawn()
            .map(drop)
            .with_context(|| format!("{} could not be started", config.file.display()))
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.config.folder.join(name)
    }

    /// Whether the AppImage is no longer the file this process runs from:
    /// another running Intelicraft updated it, or the user replaced it.
    /// What this process knows about versions then no longer fits the file.
    fn replaced(&self) -> bool {
        Identity::of(&self.0.config.file) != self.0.started_as
    }

    fn check_not_replaced(&self) -> Result<()> {
        if self.replaced() {
            bail!(
                "Intelicraft was updated while it was running. Restart it to use the new version"
            );
        }
        Ok(())
    }

    fn change(&self, change: impl FnOnce(&mut Inside)) {
        change(&mut locked(&self.0.inside));
        for listener in locked(&self.0.listeners).iter() {
            listener();
        }
    }

    fn save(&self) {
        let json = serde_json::to_vec_pretty(&locked(&self.0.inside).record).unwrap_or_default();
        if let Err(error) = write_if_changed(&self.path(STATE_FILE), &json) {
            log::warn!("the state of updates could not be saved: {error}");
        }
    }

    fn release(&self) -> Result<Release> {
        let config = &self.0.config;
        let manifest = self.0.http.small(&config.manifest_url, MAX_MANIFEST)?;
        let signature = self
            .0
            .http
            .small(&format!("{}.sig", config.manifest_url), MAX_SIGNATURE)?;
        let prefixes: Vec<&str> = config.prefixes.iter().map(String::as_str).collect();
        Ok(Release::verified(
            &manifest,
            &signature,
            &config.key,
            &prefixes,
        )?)
    }

    /// The version that is ready after looking.
    fn fetch(&self, asked: bool) -> Result<Option<String>> {
        let config = &self.0.config;
        self.check_not_replaced()?;
        let release = self
            .release()
            .context("The latest version could not be looked up")?;
        let running = Version::parse(&config.version)
            .with_context(|| format!("This version, {}, has no order", config.version))?;
        let version = release.version().to_string();
        let Record { ready, refused, .. } = locked(&self.0.inside).record.clone();
        if !is_update(release.version(), &running) || (!asked && refused.as_ref() == Some(&version))
        {
            return Ok(None);
        }
        if ready.as_ref() == Some(&version) && self.path(NEW_FILE).is_file() {
            return Ok(ready);
        }
        // What waits is replaced, and no good if that fails half way.
        self.change(|inside| inside.record.ready = None);
        let asset = release
            .asset(std::env::consts::ARCH)
            .with_context(|| format!("Intelicraft {version} is not built for this computer"))?;
        fs::create_dir_all(&config.folder)?;
        let part = self.path(&format!(
            "{DOWNLOAD_PREFIX}{}{DOWNLOAD_SUFFIX}",
            std::process::id()
        ));
        let fetched = (|| {
            let mut progress = |percent| self.change(|inside| inside.downloading = Some(percent));
            self.0
                .http
                .download(
                    asset.url(),
                    &part,
                    asset.size(),
                    asset.sha256(),
                    &mut progress,
                )
                .with_context(|| format!("Intelicraft {version} could not be downloaded"))?;
            try_out(&part, &version).with_context(|| {
                format!(
                    "Intelicraft {version} does not start on this computer, so this version stays"
                )
            })?;
            fs::rename(&part, self.path(NEW_FILE))?;
            anyhow::Ok(())
        })();
        fs::remove_file(&part).ok();
        fetched?;
        log::info!("Intelicraft {version} is ready");
        Ok(Some(version))
    }

    fn install(&self) -> Result<()> {
        let config = &self.0.config;
        let ready = locked(&self.0.inside)
            .record
            .ready
            .clone()
            .context("There is no new version")?;
        self.check_not_replaced()?;
        let new = self.path(NEW_FILE);
        if !new.is_file() {
            bail!("The download of Intelicraft {ready} is gone");
        }
        copy_executable(&config.file, &self.path(PREVIOUS_FILE))
            .context("This version could not be kept")?;
        self.put(&new)?;
        fs::remove_file(&new).ok();
        let version = config.version.clone();
        self.change(|inside| {
            let record = &mut inside.record;
            (record.ready, record.previous, record.refused) = (None, Some(version), None);
        });
        self.save();
        log::info!("installed Intelicraft {ready}");
        Ok(())
    }

    fn swap_back(&self) -> Result<()> {
        let config = &self.0.config;
        let previous = locked(&self.0.inside)
            .record
            .previous
            .clone()
            .context("There is no version to go back to")?;
        self.check_not_replaced()?;
        if !self.path(PREVIOUS_FILE).is_file() {
            bail!("The copy of Intelicraft {previous} is gone");
        }
        let left = self.path(LEFT_FILE);
        copy_executable(&config.file, &left).context("This version could not be kept")?;
        self.put(&self.path(PREVIOUS_FILE))?;
        fs::rename(&left, self.path(PREVIOUS_FILE))?;
        fs::remove_file(self.path(NEW_FILE)).ok();
        let version = config.version.clone();
        self.change(|inside| {
            let record = &mut inside.record;
            // Going back twice leads to where it was: only a newer version
            // that was left is refused.
            let refused = is_newer(&version, &previous).then(|| version.clone());
            (record.ready, record.previous, record.refused) = (None, Some(version), refused);
        });
        self.save();
        log::info!("went back to Intelicraft {previous}");
        Ok(())
    }

    /// Replaces the AppImage with a copy of `new`.
    fn put(&self, new: &Path) -> Result<()> {
        let file = &self.0.config.file;
        copy_executable(new, file)
            .with_context(|| format!("Intelicraft cannot replace its file, {}", file.display()))
    }
}

/// Starts the downloaded file for as long as it takes to say its version.
fn try_out(file: &Path, version: &str) -> Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    fs::set_permissions(file, fs::Permissions::from_mode(0o755))?;
    let said = version_of(file, TRIAL_LIMIT)?;
    if said != version {
        bail!("it is version {said}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::os::unix::fs::PermissionsExt as _;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use ed25519_dalek::SigningKey;
    use serde_json::json;
    use sha2::{Digest as _, Sha256};

    use super::*;
    use crate::files::testing::{says, script};
    use crate::release::testing::sign;

    const RUNNING: &str = "1.0.0";

    /// How many unfinished downloads lie in `folder`.
    fn downloads(folder: &Path) -> usize {
        fs::read_dir(folder).map_or(0, |entries| {
            entries
                .flatten()
                .filter(|entry| {
                    entry
                        .file_name()
                        .to_string_lossy()
                        .ends_with(DOWNLOAD_SUFFIX)
                })
                .count()
        })
    }

    /// A local release server, an AppImage of [`RUNNING`] and its folder.
    struct Trial {
        home: tempfile::TempDir,
        server: Arc<tiny_http::Server>,
        files: Arc<Mutex<HashMap<String, Vec<u8>>>>,
        key: SigningKey,
    }

    impl Trial {
        fn new() -> Self {
            let server = Arc::new(tiny_http::Server::http("127.0.0.1:0").unwrap());
            let files: Arc<Mutex<HashMap<String, Vec<u8>>>> = Arc::default();
            let (serving, served) = (server.clone(), files.clone());
            std::thread::spawn(move || {
                for request in serving.incoming_requests() {
                    let body = locked(&served).get(request.url()).cloned();
                    let _ = match body {
                        Some(body) => request.respond(tiny_http::Response::from_data(body)),
                        None => request.respond(tiny_http::Response::empty(404)),
                    };
                }
            });
            let trial = Self {
                home: tempfile::tempdir().unwrap(),
                server,
                files,
                key: SigningKey::from_bytes(&[7; 32]),
            };
            script(&trial.file(), &says(RUNNING));
            trial
        }

        fn url(&self, path: &str) -> String {
            format!("http://{}{path}", self.server.server_addr())
        }

        fn file(&self) -> PathBuf {
            self.home.path().join("Applications/Intelicraft.AppImage")
        }

        fn folder(&self) -> PathBuf {
            self.home.path().join("data/intelicraft/appimage")
        }

        fn content(&self) -> String {
            fs::read_to_string(self.file()).unwrap()
        }

        fn serve(&self, path: &str, body: impl Into<Vec<u8>>) {
            locked(&self.files).insert(path.to_owned(), body.into());
        }

        /// Publishes `version` as the AppImage `content`, signed by
        /// `signer`.
        fn publish_signed(&self, version: &str, content: &str, signer: &SigningKey) {
            let sha256: String = Sha256::digest(content)
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect();
            let asset = json!({"url": self.url("/file"), "sha256": sha256, "size": content.len()});
            let manifest =
                json!({"version": version, "files": {std::env::consts::ARCH: asset}}).to_string();
            self.serve("/latest.json.sig", sign(signer, manifest.as_bytes()));
            self.serve("/latest.json", manifest);
            self.serve("/file", content);
        }

        fn publish(&self, version: &str) {
            self.publish_signed(version, &says(version), &self.key);
        }

        fn config(&self) -> Config {
            Config::new(self.file(), self.folder(), RUNNING)
                .with_manifest_url(self.url("/latest.json"))
                .with_key(self.key.verifying_key().to_bytes())
        }

        fn open(&self) -> Updater {
            Updater::open(self.config())
        }

        /// The state after a fresh process looked for updates.
        fn after_check(&self, asked: bool) -> UpdateState {
            let updater = self.open();
            updater.check(asked);
            updater.state()
        }
    }

    impl Drop for Trial {
        fn drop(&mut self) {
            self.server.unblock();
        }
    }

    #[test]
    fn a_newer_release_waits_is_installed_on_exit_and_can_be_left() {
        let trial = Trial::new();
        trial.publish("1.1.0");
        let updater = trial.open();
        let changes = Arc::new(AtomicUsize::new(0));
        let counted = changes.clone();
        updater.on_change(move || {
            counted.fetch_add(1, Ordering::SeqCst);
        });
        updater.check(false);
        let state = updater.state();
        assert_eq!(state.ready(), Some("1.1.0"));
        assert_eq!(state.problem(), None);
        assert!(state.checked().is_some() && !state.checking());
        assert_eq!(state.downloading(), None);
        assert!(
            changes.load(Ordering::SeqCst) >= 3,
            "checking, percent, done"
        );
        assert_eq!(trial.content(), says(RUNNING), "not before the exit");
        assert_eq!(
            fs::read_to_string(trial.folder().join(NEW_FILE)).unwrap(),
            says("1.1.0")
        );
        assert_eq!(downloads(&trial.folder()), 0);

        // Looking again downloads nothing: the file is no longer served.
        locked(&trial.files).remove("/file");
        assert_eq!(trial.after_check(false).ready(), Some("1.1.0"));

        // The exit of a later session installs it.
        let updater = trial.open();
        assert!(updater.install_ready().unwrap());
        assert_eq!(trial.content(), says("1.1.0"));
        assert_eq!(
            fs::metadata(trial.file()).unwrap().permissions().mode() & 0o777,
            0o755
        );
        assert_eq!(
            fs::read_to_string(trial.folder().join(PREVIOUS_FILE)).unwrap(),
            says(RUNNING)
        );
        assert!(!trial.folder().join(NEW_FILE).exists());
        let state = updater.state();
        assert_eq!((state.ready(), state.previous()), (None, Some(RUNNING)));
        assert!(!updater.install_ready().unwrap(), "only once");
        assert_eq!(
            fs::read_dir(trial.file().parent().unwrap())
                .unwrap()
                .count(),
            1,
            "no leftovers beside the AppImage"
        );

        // The new version runs, and the user goes back from it.
        let newer = Updater::open(Config::new(trial.file(), trial.folder(), "1.1.0"));
        assert_eq!(newer.state().previous(), Some(RUNNING));
        newer.swap_back().unwrap();
        assert_eq!(trial.content(), says(RUNNING));
        assert_eq!(
            fs::read_to_string(trial.folder().join(PREVIOUS_FILE)).unwrap(),
            says("1.1.0")
        );
        assert!(!trial.folder().join(LEFT_FILE).exists());
        let record: Record =
            serde_json::from_slice(&fs::read(trial.folder().join(STATE_FILE)).unwrap()).unwrap();
        assert_eq!(record.refused.as_deref(), Some("1.1.0"));
        assert_eq!(record.previous.as_deref(), Some("1.1.0"));

        // It does not come back by itself, only when asked for.
        trial.publish("1.1.0");
        let state = trial.after_check(false);
        assert_eq!((state.ready(), state.problem()), (None, None));
        assert_eq!(trial.after_check(true).ready(), Some("1.1.0"));
        // A release after it is not refused.
        trial.publish("1.2.0");
        assert_eq!(trial.after_check(false).ready(), Some("1.2.0"));

        // Going back twice leads to where it was, and refuses nothing.
        let older = trial.open();
        assert_eq!(older.state().previous(), Some("1.1.0"));
        older.swap_back().unwrap();
        assert_eq!(trial.content(), says("1.1.0"));
        let record: Record =
            serde_json::from_slice(&fs::read(trial.folder().join(STATE_FILE)).unwrap()).unwrap();
        assert_eq!((record.refused, record.ready), (None, None));
        assert_eq!(record.previous.as_deref(), Some(RUNNING));
    }

    #[test]
    fn what_is_old_forged_damaged_or_broken_is_left_alone() {
        let trial = Trial::new();
        let problem = |trial: &Trial| {
            let state = trial.after_check(true);
            assert_eq!(state.ready(), None);
            assert!(!trial.folder().join(NEW_FILE).exists());
            assert_eq!(downloads(&trial.folder()), 0);
            state.problem().map(str::to_owned)
        };

        // Nothing newer: no problem, and the check counts.
        for version in [RUNNING, "0.9.0", "1.1.0-rc.1"] {
            trial.publish(version);
            let state = trial.after_check(true);
            assert_eq!((state.ready(), state.problem()), (None, None), "{version}");
            assert!(state.checked().is_some());
        }

        // Signed by somebody else, or not at all.
        fs::remove_dir_all(trial.folder()).unwrap();
        trial.publish_signed("1.1.0", &says("1.1.0"), &SigningKey::from_bytes(&[9; 32]));
        let said = problem(&trial).unwrap();
        assert!(
            said.starts_with("The latest version could not be looked up"),
            "{said}"
        );
        assert!(
            said.contains("not signed by the Intelicraft release key"),
            "{said}"
        );
        assert_eq!(
            trial.after_check(true).checked(),
            None,
            "a failed check does not count"
        );
        trial.publish("1.1.0");
        locked(&trial.files).remove("/latest.json.sig");
        assert!(problem(&trial).unwrap().contains("could not be looked up"));
        trial.serve("/latest.json.sig", "");
        assert!(problem(&trial).unwrap().contains("is not signed"));

        // Larger than any release description.
        trial.publish("1.1.0");
        trial.serve("/latest.json", vec![b' '; MAX_MANIFEST + 1]);
        assert!(problem(&trial).unwrap().contains("far too large"));

        // A download from somewhere else.
        let asset = json!({"url": "https://example.com/Intelicraft.AppImage", "sha256": "0".repeat(64), "size": 1});
        let manifest =
            json!({"version": "1.1.0", "files": {std::env::consts::ARCH: asset}}).to_string();
        trial.serve("/latest.json.sig", sign(&trial.key, manifest.as_bytes()));
        trial.serve("/latest.json", manifest);
        assert!(
            problem(&trial)
                .unwrap()
                .contains("outside Intelicraft's releases")
        );

        // Another file than the one signed: other bytes, shorter, longer.
        for other in [
            says("1.1.1"),
            "#!/bin/sh\n".to_owned(),
            says("1.1.0") + "# more\n",
        ] {
            trial.publish("1.1.0");
            trial.serve("/file", other);
            let said = problem(&trial).unwrap();
            assert!(
                said.starts_with("Intelicraft 1.1.0 could not be downloaded"),
                "{said}"
            );
        }

        // The right file, but it does not start, or is another version.
        for broken in ["#!/bin/sh\nexit 1\n".to_owned(), says("1.0.5")] {
            trial.publish_signed("1.1.0", &broken, &trial.key);
            let said = problem(&trial).unwrap();
            assert!(said.contains("does not start on this computer"), "{said}");
        }

        // Not built for this architecture.
        let manifest = json!({"version": "1.1.0", "files": {}}).to_string();
        trial.serve("/latest.json.sig", sign(&trial.key, manifest.as_bytes()));
        trial.serve("/latest.json", manifest);
        assert!(
            problem(&trial)
                .unwrap()
                .contains("not built for this computer")
        );

        assert_eq!(trial.content(), says(RUNNING));
    }

    #[test]
    fn a_release_candidate_updates_to_candidates_and_releases() {
        let trial = Trial::new();
        let candidate = || {
            let config = Config::new(trial.file(), trial.folder(), "1.1.0-rc.1")
                .with_manifest_url(trial.url("/latest.json"))
                .with_key(trial.key.verifying_key().to_bytes());
            let updater = Updater::open(config);
            updater.check(false);
            updater.state()
        };
        trial.publish("1.1.0-rc.2");
        assert_eq!(candidate().ready(), Some("1.1.0-rc.2"));
        trial.publish("1.1.0");
        assert_eq!(candidate().ready(), Some("1.1.0"));
    }

    #[test]
    fn automatic_checks_run_once_a_day_and_only_when_wanted() {
        let trial = Trial::new();
        trial.publish("1.1.0");
        let record = |record: Record| {
            fs::create_dir_all(trial.folder()).unwrap();
            fs::write(
                trial.folder().join(STATE_FILE),
                serde_json::to_vec(&record).unwrap(),
            )
            .unwrap();
        };
        let ready_after_due = || {
            let updater = trial.open();
            updater.check_if_due();
            updater.state().ready().map(str::to_owned)
        };

        record(Record {
            automatic: false,
            ..Record::default()
        });
        assert_eq!(ready_after_due(), None, "turned off");
        record(Record {
            checked: Some(now() - CHECK_INTERVAL + 60),
            ..Record::default()
        });
        assert_eq!(ready_after_due(), None, "checked today");
        record(Record {
            checked: Some(now() - CHECK_INTERVAL - 60),
            ..Record::default()
        });
        assert_eq!(ready_after_due().as_deref(), Some("1.1.0"));

        // INTELICRAFT_NO_UPDATES: not even when asked.
        fs::remove_dir_all(trial.folder()).unwrap();
        let disabled = Updater::open(trial.config().without_checks());
        disabled.check_if_due();
        disabled.check(true);
        let state = disabled.state();
        assert!(!state.checks_enabled());
        assert_eq!((state.ready(), state.checked()), (None, None));
    }

    #[test]
    fn the_real_release_key_and_address_are_the_defaults() {
        let config = Config::new("/a", "/b", RUNNING);
        assert_eq!(config.manifest_url, MANIFEST_URL);
        assert_eq!(config.key, *RELEASE_KEY);
        assert_eq!(config.prefixes, [RELEASES]);
        // Another address does not widen where downloads come from...
        let remote = config
            .clone()
            .with_manifest_url("https://example.com/latest.json");
        assert_eq!(remote.prefixes, [RELEASES]);
        // ...unless it is a test server on this machine.
        let local = config.with_manifest_url("http://127.0.0.1:8000/latest.json");
        assert_eq!(local.prefixes, [RELEASES, "http://127.0.0.1:8000/"]);
        assert_eq!(local.key, *RELEASE_KEY);
    }

    #[test]
    fn the_state_file_is_read_with_defaults_and_cleaned_of_what_is_over() {
        let home = tempfile::tempdir().unwrap();
        let (file, folder) = (home.path().join("app"), home.path().join("state"));
        script(&file, &says(RUNNING));
        let open = || Updater::open(Config::new(&file, &folder, RUNNING).without_checks());
        let state = open().state();
        assert!(state.automatic() && state.in_menu());
        assert_eq!(state.version(), RUNNING);
        assert!(
            !folder.exists(),
            "nothing is written before something changes"
        );

        fs::create_dir_all(&folder).unwrap();
        let write = |json: serde_json::Value| {
            fs::write(folder.join(STATE_FILE), json.to_string()).unwrap();
        };
        // Missing keys take their defaults; unknown ones are ignored.
        write(json!({"automatic": false, "later": 1}));
        let state = open().state();
        assert!(!state.automatic() && state.in_menu());
        fs::write(folder.join(STATE_FILE), "not json").unwrap();
        assert!(open().state().automatic());

        // Ready without its file, or not newer than what runs: over.
        write(json!({"ready": "1.1.0", "previous": "0.9.0"}));
        let state = open().state();
        assert_eq!((state.ready(), state.previous()), (None, None));
        // A download of a process that is gone is cleared away; one of a
        // running process (this one) is not.
        let (abandoned, running) = (
            "download.4194999.part".to_owned(),
            format!("download.{}.part", std::process::id()),
        );
        for name in [NEW_FILE, PREVIOUS_FILE, &abandoned, &running] {
            fs::write(folder.join(name), "x").unwrap();
        }
        let state = open().state();
        assert_eq!(
            (state.ready(), state.previous()),
            (Some("1.1.0"), Some("0.9.0"))
        );
        assert!(!folder.join(abandoned).exists() && folder.join(running).exists());
        write(json!({"ready": RUNNING, "previous": RUNNING}));
        let state = open().state();
        assert_eq!((state.ready(), state.previous()), (None, None));
        assert!(!folder.join(NEW_FILE).exists());
    }

    #[test]
    fn installing_and_going_back_swap_the_files() {
        let home = tempfile::tempdir().unwrap();
        let (file, folder) = (
            home.path().join("apps/Intelicraft.AppImage"),
            home.path().join("state"),
        );
        script(&file, &says(RUNNING));
        script(&folder.join(NEW_FILE), &says("1.1.0"));
        // Downloaded files are not executable until tried.
        fs::set_permissions(folder.join(NEW_FILE), fs::Permissions::from_mode(0o644)).unwrap();
        fs::write(
            folder.join(STATE_FILE),
            json!({"ready": "1.1.0", "refused": "1.0.5"}).to_string(),
        )
        .unwrap();
        let read = |name: &str| fs::read_to_string(folder.join(name)).unwrap();
        let record = || -> Record {
            serde_json::from_slice(&fs::read(folder.join(STATE_FILE)).unwrap()).unwrap()
        };

        let updater = Updater::open(Config::new(&file, &folder, RUNNING).without_checks());
        assert!(updater.swap_back().is_err(), "nothing to go back to yet");
        updater.install().unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), says("1.1.0"));
        assert_eq!(
            fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o755
        );
        assert_eq!(read(PREVIOUS_FILE), says(RUNNING));
        assert_eq!(
            record(),
            Record {
                previous: Some(RUNNING.into()),
                ..Record::default()
            }
        );
        assert!(updater.install().is_err(), "nothing is ready any more");

        let newer = Updater::open(Config::new(&file, &folder, "1.1.0").without_checks());
        newer.swap_back().unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), says(RUNNING));
        assert_eq!(read(PREVIOUS_FILE), says("1.1.0"));
        assert_eq!(
            record(),
            Record {
                previous: Some("1.1.0".into()),
                refused: Some("1.1.0".into()),
                ..Record::default()
            }
        );

        // A file that cannot be replaced is reported and nothing is lost.
        let locked_folder = file.parent().unwrap();
        script(&folder.join(NEW_FILE), &says("1.2.0"));
        fs::write(
            folder.join(STATE_FILE),
            json!({"ready": "1.2.0"}).to_string(),
        )
        .unwrap();
        let updater = Updater::open(Config::new(&file, &folder, RUNNING).without_checks());
        fs::set_permissions(locked_folder, fs::Permissions::from_mode(0o555)).unwrap();
        let error = updater.restart_to_update().unwrap_err();
        fs::set_permissions(locked_folder, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(
            format!("{error:#}").contains("cannot replace its file"),
            "{error:#}"
        );
        assert!(
            updater
                .state()
                .problem()
                .unwrap()
                .contains("cannot replace its file")
        );
        assert_eq!(fs::read_to_string(&file).unwrap(), says(RUNNING));
        assert_eq!(updater.state().ready(), Some("1.2.0"));
    }

    #[test]
    fn a_second_running_intelicraft_does_not_install_over_the_first_ones_update() {
        let home = tempfile::tempdir().unwrap();
        let (file, folder) = (
            home.path().join("Intelicraft.AppImage"),
            home.path().join("state"),
        );
        script(&file, &says(RUNNING));
        script(&folder.join(NEW_FILE), &says("1.1.0"));
        fs::write(
            folder.join(STATE_FILE),
            json!({"ready": "1.1.0"}).to_string(),
        )
        .unwrap();
        let open = || Updater::open(Config::new(&file, &folder, RUNNING).without_checks());
        let (first, second) = (open(), open());
        assert!(first.install_ready().unwrap());
        // The second still believes 1.1.0 is ready and 1.0.0 is the file.
        assert_eq!(second.state().ready(), Some("1.1.0"));
        assert!(!second.install_ready().unwrap());
        assert!(second.install().is_err() && second.swap_back().is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), says("1.1.0"));
        assert_eq!(
            fs::read_to_string(folder.join(PREVIOUS_FILE)).unwrap(),
            says(RUNNING),
            "the copy to go back to is still the old version"
        );
    }

    #[test]
    fn restarting_installs_and_starts_the_new_file_with_the_arguments() {
        let home = tempfile::tempdir().unwrap();
        let (file, folder) = (
            home.path().join("Intelicraft.AppImage"),
            home.path().join("state"),
        );
        let started = home.path().join("started");
        script(&file, &says(RUNNING));
        script(
            &folder.join(NEW_FILE),
            &format!(
                "#!/bin/sh\necho \"$APPIMAGELAUNCHER_DISABLE $*\" > '{}'\n",
                started.display()
            ),
        );
        fs::write(
            folder.join(STATE_FILE),
            json!({"ready": "1.1.0"}).to_string(),
        )
        .unwrap();
        let config = Config::new(&file, &folder, RUNNING)
            .without_checks()
            .with_start_args(["/work/project".into()]);
        Updater::open(config).restart_to_update().unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !started.exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(fs::read_to_string(&started).unwrap(), "1 /work/project\n");
    }

    #[test]
    fn the_settings_are_kept_and_the_menu_follows() {
        let home = tempfile::tempdir().unwrap();
        let (file, folder, data) = (
            home.path().join("Intelicraft.AppImage"),
            home.path().join("data/intelicraft/appimage"),
            home.path().join("data"),
        );
        script(&file, &says(RUNNING));
        let open = || {
            Updater::open(
                Config::new(&file, &folder, RUNNING)
                    .without_checks()
                    .with_menu(&data),
            )
        };
        let entry = data.join(crate::DESKTOP_FILE);
        let updater = open();
        assert!(!entry.exists());
        updater.sync_menu();
        assert!(
            fs::read_to_string(&entry)
                .unwrap()
                .contains(file.to_str().unwrap())
        );

        updater.set_in_menu(false);
        updater.set_automatic(false);
        assert!(!entry.exists());
        let state = open().state();
        assert!(!state.in_menu() && !state.automatic());
        open().sync_menu();
        assert!(!entry.exists(), "off survives a restart");
        updater.set_in_menu(true);
        assert!(entry.exists());
    }
}
