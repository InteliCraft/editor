//! File and folder icons of the Project view, from the New UI icon set
//! (`platform/icons/src/expui/fileTypes`, `expui/nodes`).

use ij_assets::{IconKey, icons};

use crate::rules::FolderRole;

/// The icon of a file called `name`, by its exact name, then its extension,
/// as `FileTypeManager` resolves file types. Unknown types use the plain
/// text icon, as IntelliJ shows auto-detected text files.
pub fn file_icon(name: &str) -> IconKey {
    let lower = name.to_ascii_lowercase();
    match lower.as_str() {
        // The ignore file type (`IgnoreFileType`, `expui/fileTypes/ignored.svg`).
        ".gitignore" | ".ignore" | ".dockerignore" => return icons::file_types::IGNORED,
        // The TOML plugin maps Cargo's lock file to TOML by name.
        "cargo.lock" => return icons::file_types::TOML,
        ".editorconfig" => return icons::file_types::EDITOR_CONFIG,
        "dockerfile" | "containerfile" => return icons::file_types::DOCKER,
        "jenkinsfile" => return icons::file_types::JENKINS,
        "manifest.mf" => return icons::file_types::MANIFEST,
        _ => {}
    }
    let extension = lower.rsplit_once('.').map(|(_, ext)| ext).unwrap_or("");
    match extension {
        "toml" => icons::file_types::TOML,
        "md" | "markdown" => icons::file_types::MARKDOWN,
        "json" | "jsonc" | "json5" => icons::file_types::JSON,
        "yaml" | "yml" => icons::file_types::YAML,
        "xml" | "xsl" | "plist" => icons::file_types::XML,
        "xsd" => icons::file_types::XSD,
        "html" | "htm" => icons::file_types::HTML,
        "xhtml" => icons::file_types::XHTML,
        "css" | "scss" | "sass" | "less" => icons::file_types::CSS,
        "js" | "mjs" | "cjs" | "jsx" => icons::file_types::JAVA_SCRIPT,
        "ts" | "mts" | "cts" | "tsx" => icons::file_types::TYPE_SCRIPT,
        "vue" => icons::file_types::VUE,
        "java" => icons::file_types::JAVA,
        "class" => icons::file_types::JAVA_CLASS,
        "groovy" => icons::file_types::GROOVY,
        "gradle" | "kts" => icons::file_types::GRADLE,
        "c" => icons::file_types::C,
        "h" => icons::file_types::H,
        "cc" | "cpp" | "cxx" | "hpp" | "hh" | "hxx" => icons::file_types::CPP,
        "cs" => icons::file_types::CSHARP,
        "swift" => icons::file_types::SWIFT_LANG,
        "pl" | "pm" => icons::file_types::PERL,
        "sh" | "bash" | "zsh" | "fish" => icons::file_types::SHELL,
        "bat" | "cmd" | "ps1" => icons::file_types::MICROSOFT_WINDOWS,
        "sql" => icons::file_types::SQL,
        "graphql" | "gql" => icons::file_types::GRAPHQL,
        "tf" | "tfvars" => icons::file_types::TERRAFORM,
        "properties" | "env" => icons::file_types::PROPERTIES,
        "csv" | "tsv" => icons::file_types::CSV,
        "rst" => icons::file_types::RST,
        "patch" | "diff" => icons::file_types::PATCH,
        "http" | "rest" => icons::file_types::HTTP,
        "ini" | "cfg" | "conf" => icons::file_types::CONFIG,
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "ico" | "webp" | "svg" | "tiff" => {
            icons::file_types::IMAGE
        }
        "ttf" | "otf" | "woff" | "woff2" => icons::file_types::FONT,
        "zip" | "jar" | "war" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "7z" | "rar" | "crate" => {
            icons::file_types::ARCHIVE
        }
        "exe" | "dll" | "so" | "dylib" | "a" | "o" | "rlib" | "wasm" | "bin" => {
            icons::file_types::BINARY_DATA
        }
        _ => icons::file_types::TEXT,
    }
}

/// The icon of a folder with `role` (`PsiDirectoryNode.setupIcon`: module,
/// source, test, and excluded roots each have their own folder).
pub fn folder_icon(role: FolderRole) -> IconKey {
    match role {
        FolderRole::Module => icons::nodes::MODULE,
        FolderRole::Sources => icons::nodes::SOURCE_ROOT,
        FolderRole::Tests => icons::nodes::TEST_ROOT,
        FolderRole::Excluded => icons::nodes::EXCLUDE_ROOT,
        FolderRole::Plain => icons::nodes::FOLDER,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_by_name_then_extension() {
        assert_eq!(file_icon("Cargo.toml"), icons::file_types::TOML);
        assert_eq!(file_icon("README.MD"), icons::file_types::MARKDOWN);
        assert_eq!(file_icon(".gitignore"), icons::file_types::IGNORED);
        assert_eq!(file_icon("Cargo.lock"), icons::file_types::TOML);
        assert_eq!(file_icon("Dockerfile"), icons::file_types::DOCKER);
        assert_eq!(file_icon("main.rs"), icons::file_types::TEXT);
        assert_eq!(file_icon("logo.svg"), icons::file_types::IMAGE);
        assert_eq!(
            folder_icon(FolderRole::Excluded),
            icons::nodes::EXCLUDE_ROOT
        );
    }
}
