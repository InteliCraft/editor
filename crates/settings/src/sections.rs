//! The persisted settings of the pages backed by features: Editor ›
//! General and Color Scheme, Version Control › Commit, the Debugger, the
//! Notifications, File Colors, Language Servers, HTTP Proxy and Advanced
//! Settings. Each is a `settings.toml` table; the application reads them
//! from the [`crate::SettingsStore`] and hands them to the features.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// "Remove trailing spaces on:" of Editor › General › On Save.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StripTrailingSpaces {
    /// The check box is off.
    None,
    /// "Modified lines".
    #[default]
    Modified,
    /// "All lines".
    All,
}

/// Editor › General (`EditorOptionsPanel`, with the caret blinking of
/// Editor › General › Appearance and the smart Home of Smart Keys).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct EditorGeneralSettings {
    /// "Caret blinking (ms):" on or off.
    pub caret_blinking: bool,
    /// The blink period.
    pub caret_blink_period_ms: u32,
    /// "Soft-wrap these files:".
    pub soft_wraps: bool,
    /// The file patterns, `;`-separated.
    pub soft_wrap_files: String,
    /// "Home moves caret to first non-whitespace character".
    pub smart_home: bool,
    /// Keep a private local copy of previous saved versions.
    pub local_history: bool,
    /// "Remove trailing spaces on:".
    pub strip_trailing_spaces: StripTrailingSpaces,
    /// "Keep trailing spaces on caret line".
    pub keep_trailing_spaces_on_caret_line: bool,
    /// "Remove trailing blank lines at the end of saved files".
    pub remove_trailing_blank_lines: bool,
    /// "Ensure every saved file ends with a line break".
    pub ensure_line_feed: bool,
}

impl Default for EditorGeneralSettings {
    fn default() -> Self {
        Self {
            caret_blinking: true,
            caret_blink_period_ms: 500,
            soft_wraps: true,
            soft_wrap_files: "*.md; *.txt; *.rst; *.adoc".to_owned(),
            smart_home: true,
            local_history: true,
            strip_trailing_spaces: StripTrailingSpaces::Modified,
            keep_trailing_spaces_on_caret_line: true,
            remove_trailing_blank_lines: false,
            ensure_line_feed: false,
        }
    }
}

/// Editor › Color Scheme: the scheme, empty for the theme's own.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct ColorSchemeSettings {
    /// A built-in scheme name (`Darcula`, `Default`, …); empty follows the
    /// theme.
    pub scheme: String,
}

/// Version Control › Commit: the commit message inspections
/// (`SubjectBodySeparationInspection`, `SubjectLimitInspection`,
/// `BodyLimitInspection`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct CommitSettings {
    /// "Blank line between subject and body".
    pub blank_line_between_subject_and_body: bool,
    /// "Limit subject line".
    pub limit_subject_line: bool,
    /// Its right margin.
    pub subject_line_length: u32,
    /// "Limit body line".
    pub limit_body_line: bool,
    /// Its right margin.
    pub body_line_length: u32,
    /// "Wrap when typing reaches right margin".
    pub wrap_body: bool,
}

impl Default for CommitSettings {
    fn default() -> Self {
        Self {
            blank_line_between_subject_and_body: true,
            limit_subject_line: true,
            subject_line_length: 72,
            limit_body_line: true,
            body_line_length: 72,
            wrap_body: false,
        }
    }
}

/// Build, Execution, Deployment › Debugger: where the debug adapters are
/// installed. Empty paths look in the tool directories.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct DebuggerSettings {
    /// The CodeLLDB installation (the directory with `extension/`).
    pub codelldb_path: String,
    /// The vscode-js-debug installation (the directory with `js-debug/`).
    pub js_debug_path: String,
    /// The bun-vscode extension (the directory with `extension/`).
    pub bun_debug_path: String,
}

/// How a notification group shows its notifications
/// (`NotificationDisplayType`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationDisplay {
    /// "Balloon": hides by itself.
    #[default]
    Balloon,
    /// "Sticky balloon": stays until closed.
    StickyBalloon,
    /// "Tool window only": no balloon, an unread entry in Notifications.
    ToolWindow,
    /// "No popup": no balloon, a read entry in Notifications.
    None,
}

impl NotificationDisplay {
    /// Every type, in the order the page offers them.
    pub const ALL: [Self; 4] = [
        Self::Balloon,
        Self::StickyBalloon,
        Self::ToolWindow,
        Self::None,
    ];

    /// The text the page shows.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Balloon => "Balloon",
            Self::StickyBalloon => "Sticky balloon",
            Self::ToolWindow => "Tool window only",
            Self::None => "No popup",
        }
    }
}

/// Appearance & Behavior › Notifications.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct NotificationSettings {
    /// The display type of each group whose type was changed, by group id.
    pub groups: BTreeMap<String, NotificationDisplay>,
}

/// The colors of Appearance & Behavior › File Colors (`FileColor.*`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub enum FileColor {
    #[default]
    Yellow,
    Green,
    Orange,
    Rose,
    Violet,
    Blue,
    Gray,
}

impl FileColor {
    /// Every color, in IntelliJ's order.
    pub const ALL: [Self; 7] = [
        Self::Blue,
        Self::Green,
        Self::Orange,
        Self::Rose,
        Self::Violet,
        Self::Yellow,
        Self::Gray,
    ];

    /// The color's name.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Yellow => "Yellow",
            Self::Green => "Green",
            Self::Orange => "Orange",
            Self::Rose => "Rose",
            Self::Violet => "Violet",
            Self::Blue => "Blue",
            Self::Gray => "Gray",
        }
    }
}

/// The built-in scope of test sources.
pub const TESTS_SCOPE: &str = "Tests";
/// The built-in scope of files outside the project.
pub const NON_PROJECT_SCOPE: &str = "Non-Project Files";

/// One row of the File Colors table: a scope and its color.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct FileColorRule {
    /// [`TESTS_SCOPE`], [`NON_PROJECT_SCOPE`], or a pattern over the
    /// project-relative path (`*`, `**`, `?`).
    pub scope: String,
    pub color: FileColor,
}

impl FileColorRule {
    pub fn new(scope: impl Into<String>, color: FileColor) -> Self {
        Self {
            scope: scope.into(),
            color,
        }
    }
}

/// Appearance & Behavior › File Colors (`FileColorsConfigurable`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct FileColorSettings {
    /// "Enable file colors".
    pub enabled: bool,
    /// "Use in editor tabs".
    pub use_in_editor_tabs: bool,
    /// "Use in project view".
    pub use_in_project_view: bool,
    /// The scopes and their colors, first match wins.
    pub rules: Vec<FileColorRule>,
}

impl Default for FileColorSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            use_in_editor_tabs: true,
            use_in_project_view: true,
            // `FileColorsModel`'s predefined colors.
            rules: vec![
                FileColorRule::new(NON_PROJECT_SCOPE, FileColor::Yellow),
                FileColorRule::new(TESTS_SCOPE, FileColor::Green),
            ],
        }
    }
}

/// One language server's settings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct LanguageServerSetting {
    /// Whether the server is started for its languages.
    pub enabled: bool,
    /// The executable to run instead of the configured one; empty keeps it.
    pub path: String,
}

impl Default for LanguageServerSetting {
    fn default() -> Self {
        Self {
            enabled: true,
            path: String::new(),
        }
    }
}

/// Languages & Frameworks › Language Servers.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct LanguageServerSettings {
    /// The servers whose settings differ from the defaults, by server id.
    pub servers: BTreeMap<String, LanguageServerSetting>,
}

impl LanguageServerSettings {
    /// The settings of `server_id`.
    pub fn server(&self, server_id: &str) -> LanguageServerSetting {
        self.servers.get(server_id).cloned().unwrap_or_default()
    }
}

/// HTTP Proxy's choice (`ProxySettingsUi`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProxyMode {
    /// "No proxy".
    None,
    /// "Auto-detect proxy settings": the environment's `HTTPS_PROXY`,
    /// `HTTP_PROXY`, `ALL_PROXY` and `NO_PROXY`.
    #[default]
    AutoDetect,
    /// "Manual proxy configuration".
    Manual,
}

/// Appearance & Behavior › System Settings › HTTP Proxy.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct ProxySettings {
    pub mode: ProxyMode,
    /// "Host name:".
    pub host: String,
    /// "Port number:".
    pub port: u16,
    /// "No proxy for:", comma-separated hosts (`*.domain.com, 192.168.*`).
    pub no_proxy: String,
    /// "Proxy authentication".
    pub authentication: bool,
    /// "Login:".
    pub login: String,
    /// "Password:". Kept in `settings.toml` only with "Remember".
    pub password: String,
    /// "Remember": save the password.
    pub remember_password: bool,
}

impl Default for ProxySettings {
    fn default() -> Self {
        Self {
            mode: ProxyMode::AutoDetect,
            host: String::new(),
            port: 80,
            no_proxy: String::new(),
            authentication: false,
            login: String::new(),
            password: String::new(),
            remember_password: false,
        }
    }
}

impl ProxySettings {
    /// The manual proxy as a URL (`http://login:password@host:port`), if
    /// one is configured.
    pub fn manual_url(&self) -> Option<String> {
        let host = self.host.trim();
        if self.mode != ProxyMode::Manual || host.is_empty() {
            return None;
        }
        let auth = if self.authentication && !self.login.is_empty() {
            let login = percent_encode(&self.login);
            if self.password.is_empty() {
                format!("{login}@")
            } else {
                format!("{login}:{}@", percent_encode(&self.password))
            }
        } else {
            String::new()
        };
        Some(format!("http://{auth}{host}:{}", self.port))
    }

    /// The "No proxy for:" hosts.
    pub fn no_proxy_hosts(&self) -> Vec<String> {
        self.no_proxy
            .split([',', ';'])
            .map(str::trim)
            .filter(|host| !host.is_empty())
            .map(str::to_owned)
            .collect()
    }
}

fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Advanced Settings: the toggles that had no page.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct AdvancedSettings {
    /// Check the plugin repository for updates at startup and every 24
    /// hours.
    pub plugin_update_checks: bool,
    /// Print each keystroke and the action it ran to stderr (also on with
    /// `INTELICRAFT_TRACE_KEYS`).
    pub trace_keystrokes: bool,
}

impl Default for AdvancedSettings {
    fn default() -> Self {
        Self {
            plugin_update_checks: true,
            trace_keystrokes: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_manual_proxy_url_carries_the_login() {
        let mut proxy = ProxySettings {
            mode: ProxyMode::Manual,
            host: "proxy.local".into(),
            port: 3128,
            no_proxy: "localhost, *.corp".into(),
            ..ProxySettings::default()
        };
        assert_eq!(
            proxy.manual_url().as_deref(),
            Some("http://proxy.local:3128")
        );
        assert_eq!(proxy.no_proxy_hosts(), ["localhost", "*.corp"]);
        proxy.authentication = true;
        proxy.login = "me".into();
        proxy.password = "p@ss".into();
        assert_eq!(
            proxy.manual_url().as_deref(),
            Some("http://me:p%40ss@proxy.local:3128")
        );
        proxy.mode = ProxyMode::AutoDetect;
        assert_eq!(proxy.manual_url(), None);
    }
}
