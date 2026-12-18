//! [`SettingsPage`]: the pages of the Settings tree, in IntelliJ's order.

use std::collections::HashSet;
use std::sync::{LazyLock, Mutex};

/// A page of the Settings tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SettingsPage {
    /// The "Appearance & Behavior" group.
    AppearanceBehavior,
    /// Appearance & Behavior > Appearance: theme, font size, compact mode.
    Appearance,
    /// Appearance & Behavior > Accessibility.
    Accessibility,
    /// Appearance & Behavior > Menus and Toolbars.
    MenusToolbars,
    /// Appearance & Behavior > System Settings.
    SystemSettings,
    /// System Settings > Updates.
    Updates,
    /// System Settings > Passwords.
    Passwords,
    /// System Settings > HTTP Proxy.
    HttpProxy,
    /// Appearance & Behavior > File Colors.
    FileColors,
    /// Appearance & Behavior > Scopes.
    Scopes,
    /// Appearance & Behavior > Notifications.
    Notifications,
    /// Appearance & Behavior > Data Editor and Viewer.
    DataEditor,
    /// Appearance & Behavior > Quick Lists.
    QuickLists,
    /// Appearance & Behavior > Required Plugins.
    RequiredPlugins,
    /// Appearance & Behavior > Trusted Locations.
    TrustedLocations,
    /// Appearance & Behavior > Path Variables.
    PathVariables,
    /// Appearance & Behavior > Presentation Assistant.
    PresentationAssistant,
    /// Keymap: every action and its shortcuts.
    Keymap,
    /// The "Editor" group.
    Editor,
    /// Editor > General.
    EditorGeneral,
    /// Editor > Font.
    EditorFont,
    /// Editor > Color Scheme.
    ColorScheme,
    /// Plugins: the installed plugins.
    Plugins,
    /// The "Version Control" group.
    VersionControl,
    /// Version Control > Commit.
    Commit,
    /// The "Build, Execution, Deployment" group.
    BuildExecutionDeployment,
    /// Build, Execution, Deployment > Build Tools.
    BuildTools,
    /// Build, Execution, Deployment > Debugger.
    Debugger,
    /// Languages & Frameworks.
    LanguagesFrameworks,
    /// Languages & Frameworks > Language Servers.
    LanguageServers,
    /// Languages & Frameworks > Node.js: interpreters and the TypeScript
    /// server.
    NodeJs,
    /// The "MCP Server" group.
    McpServer,
    /// MCP Server > Clients.
    McpClients,
    /// Tools.
    Tools,
    /// Tools > Actions on Save: reformat and optimize imports on save.
    ActionsOnSave,
    /// Tools > External Tools.
    ExternalTools,
    /// Tools > <plugin name>: the settings a plugin declares in the
    /// `[settings]` table of its manifest.
    PluginSettings(PluginPage),
    /// Backup and Sync.
    BackupSync,
    /// Advanced Settings.
    AdvancedSettings,
}

/// The top-level pages, in tree order.
pub(crate) const ROOTS: &[SettingsPage] = &[
    SettingsPage::AppearanceBehavior,
    SettingsPage::Keymap,
    SettingsPage::Editor,
    SettingsPage::Plugins,
    SettingsPage::VersionControl,
    SettingsPage::BuildExecutionDeployment,
    SettingsPage::LanguagesFrameworks,
    SettingsPage::McpServer,
    SettingsPage::Tools,
    SettingsPage::BackupSync,
    SettingsPage::AdvancedSettings,
];

/// A plugin's page under Tools. Its texts are interned, so the page stays
/// `Copy` like the built-in ones; a plugin interns them once.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PluginPage {
    plugin_id: &'static str,
    name: &'static str,
    element_id: &'static str,
}

/// Every text a [`PluginPage`] was made with, each kept once.
static INTERNED: LazyLock<Mutex<HashSet<&'static str>>> = LazyLock::new(Default::default);

fn intern(text: &str) -> &'static str {
    let mut interned = INTERNED.lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(found) = interned.get(text) {
        return found;
    }
    let leaked: &'static str = Box::leak(text.to_owned().into_boxed_str());
    interned.insert(leaked);
    leaked
}

impl PluginPage {
    /// The page of the plugin `plugin_id`, titled with its `name`.
    pub fn new(plugin_id: &str, name: &str) -> Self {
        Self {
            plugin_id: intern(plugin_id),
            name: intern(name),
            element_id: intern(&format!("plugin-settings-{plugin_id}")),
        }
    }

    /// The plugin.
    pub fn plugin_id(&self) -> &'static str {
        self.plugin_id
    }

    /// The plugin's name: the tree text.
    pub fn name(&self) -> &'static str {
        self.name
    }
}

impl SettingsPage {
    /// The page of a plugin's settings.
    pub fn plugin(plugin_id: &str, name: &str) -> Self {
        Self::PluginSettings(PluginPage::new(plugin_id, name))
    }

    /// The tree text.
    pub const fn title(self) -> &'static str {
        match self {
            Self::AppearanceBehavior => "Appearance & Behavior",
            Self::Appearance => "Appearance",
            Self::Accessibility => "Accessibility",
            Self::MenusToolbars => "Menus and Toolbars",
            Self::SystemSettings => "System Settings",
            Self::Updates => "Updates",
            Self::Passwords => "Passwords",
            Self::HttpProxy => "HTTP Proxy",
            Self::FileColors => "File Colors",
            Self::Scopes => "Scopes",
            Self::Notifications => "Notifications",
            Self::DataEditor => "Data Editor and Viewer",
            Self::QuickLists => "Quick Lists",
            Self::RequiredPlugins => "Required Plugins",
            Self::TrustedLocations => "Trusted Locations",
            Self::PathVariables => "Path Variables",
            Self::PresentationAssistant => "Presentation Assistant",
            Self::Keymap => "Keymap",
            Self::Editor => "Editor",
            Self::EditorGeneral => "General",
            Self::EditorFont => "Font",
            Self::ColorScheme => "Color Scheme",
            Self::Plugins => "Plugins",
            Self::VersionControl => "Version Control",
            Self::Commit => "Commit",
            Self::BuildExecutionDeployment => "Build, Execution, Deployment",
            Self::BuildTools => "Build Tools",
            Self::Debugger => "Debugger",
            Self::LanguagesFrameworks => "Languages & Frameworks",
            Self::LanguageServers => "Language Servers",
            Self::NodeJs => "Node.js",
            Self::McpServer => "MCP Server",
            Self::McpClients => "Clients",
            Self::Tools => "Tools",
            Self::ActionsOnSave => "Actions on Save",
            Self::ExternalTools => "External Tools",
            Self::PluginSettings(page) => page.name,
            Self::BackupSync => "Backup and Sync",
            Self::AdvancedSettings => "Advanced Settings",
        }
    }

    /// A stable id for element ids.
    pub const fn id(self) -> &'static str {
        match self {
            Self::AppearanceBehavior => "appearance-behavior",
            Self::Appearance => "appearance",
            Self::Accessibility => "accessibility",
            Self::MenusToolbars => "menus-toolbars",
            Self::SystemSettings => "system-settings",
            Self::Updates => "updates",
            Self::Passwords => "passwords",
            Self::HttpProxy => "http-proxy",
            Self::FileColors => "file-colors",
            Self::Scopes => "scopes",
            Self::Notifications => "notifications",
            Self::DataEditor => "data-editor",
            Self::QuickLists => "quick-lists",
            Self::RequiredPlugins => "required-plugins",
            Self::TrustedLocations => "trusted-locations",
            Self::PathVariables => "path-variables",
            Self::PresentationAssistant => "presentation-assistant",
            Self::Keymap => "keymap",
            Self::Editor => "editor",
            Self::EditorGeneral => "editor-general",
            Self::EditorFont => "editor-font",
            Self::ColorScheme => "color-scheme",
            Self::Plugins => "plugins",
            Self::VersionControl => "version-control",
            Self::Commit => "commit",
            Self::BuildExecutionDeployment => "build-execution-deployment",
            Self::BuildTools => "build-tools",
            Self::Debugger => "debugger",
            Self::LanguagesFrameworks => "languages-frameworks",
            Self::LanguageServers => "language-servers",
            Self::NodeJs => "nodejs",
            Self::McpServer => "mcp-server",
            Self::McpClients => "mcp-clients",
            Self::Tools => "tools",
            Self::ActionsOnSave => "actions-on-save",
            Self::ExternalTools => "external-tools",
            Self::PluginSettings(page) => page.element_id,
            Self::BackupSync => "backup-sync",
            Self::AdvancedSettings => "advanced-settings",
        }
    }

    /// The built-in pages under this one. Tools also holds a page per
    /// plugin with settings, which the dialog adds.
    pub const fn children(self) -> &'static [Self] {
        match self {
            Self::AppearanceBehavior => &[
                Self::Appearance,
                Self::Accessibility,
                Self::MenusToolbars,
                Self::SystemSettings,
                Self::FileColors,
                Self::Scopes,
                Self::Notifications,
                Self::DataEditor,
                Self::QuickLists,
                Self::RequiredPlugins,
                Self::TrustedLocations,
                Self::PathVariables,
                Self::PresentationAssistant,
            ],
            Self::SystemSettings => &[Self::Updates, Self::Passwords, Self::HttpProxy],
            Self::Editor => &[Self::EditorGeneral, Self::EditorFont, Self::ColorScheme],
            Self::VersionControl => &[Self::Commit],
            Self::BuildExecutionDeployment => &[Self::BuildTools, Self::Debugger],
            Self::LanguagesFrameworks => &[Self::LanguageServers, Self::NodeJs],
            Self::McpServer => &[Self::McpClients],
            Self::Tools => &[Self::ActionsOnSave, Self::ExternalTools],
            _ => &[],
        }
    }

    /// Whether the page holds project-level settings, which the tree marks
    /// with an icon (`SettingsTreeView.setProjectIcon`).
    pub const fn is_project_level(self) -> bool {
        matches!(
            self,
            Self::SystemSettings
                | Self::FileColors
                | Self::Scopes
                | Self::RequiredPlugins
                | Self::PathVariables
                | Self::VersionControl
        )
    }

    /// The group the page is in.
    pub fn parent(self) -> Option<Self> {
        if let Self::PluginSettings(_) = self {
            return Some(Self::Tools);
        }
        fn find(pages: &[SettingsPage], page: SettingsPage) -> Option<SettingsPage> {
            pages.iter().find_map(|candidate| {
                if candidate.children().contains(&page) {
                    Some(*candidate)
                } else {
                    find(candidate.children(), page)
                }
            })
        }
        find(ROOTS, self)
    }

    /// The page's groups, outermost first, then the page.
    pub fn path(self) -> Vec<Self> {
        let mut path = vec![self];
        let mut page = self;
        while let Some(parent) = page.parent() {
            path.insert(0, parent);
            page = parent;
        }
        path
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parents_and_paths_follow_the_tree() {
        assert_eq!(
            SettingsPage::Appearance.parent(),
            Some(SettingsPage::AppearanceBehavior)
        );
        assert_eq!(
            SettingsPage::HttpProxy.path(),
            [
                SettingsPage::AppearanceBehavior,
                SettingsPage::SystemSettings,
                SettingsPage::HttpProxy
            ]
        );
        assert_eq!(SettingsPage::Keymap.parent(), None);
        let page = SettingsPage::plugin("hello", "Hello");
        assert_eq!(page, SettingsPage::plugin("hello", "Hello"));
        assert_eq!(page.title(), "Hello");
        assert_eq!(page.id(), "plugin-settings-hello");
        assert_eq!(page.path(), [SettingsPage::Tools, page]);
    }
}
