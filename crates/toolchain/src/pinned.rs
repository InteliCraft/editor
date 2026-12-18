//! The pinned tool table, shared by the application and
//! `cargo xtask setup-tools` so versions, URLs and checksums cannot drift.

/// How a downloaded archive is packed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Archive {
    /// A zip (a VS Code `.vsix`).
    Zip,
    TarGz,
}

/// One pinned download.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Download {
    /// The VS Code platform name (`linux-x64`), or `"any"`.
    pub platform: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
}

/// Where a tool comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// A sha256-checked archive per platform.
    Archive {
        format: Archive,
        downloads: &'static [Download],
    },
    /// An npm package set, installed with `npm ci` from a committed
    /// `package.json` and `package-lock.json` (whose integrity hashes npm
    /// checks).
    Npm {
        package_json: &'static str,
        package_lock: &'static str,
    },
}

/// A pinned external tool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tool {
    /// The directory name under the tools root (`js-debug`).
    pub name: &'static str,
    /// The name people know it by ("TypeScript").
    pub display_name: &'static str,
    pub version: &'static str,
    pub source: Source,
    /// The executable to look for on `PATH` when the tool is not
    /// installed, if a `PATH` copy is usable.
    pub path_executable: Option<&'static str>,
    /// Files made executable after unpacking (zips drop the bits);
    /// relative to the install directory. A trailing `/` means every file
    /// of that directory.
    pub executables: &'static [&'static str],
}

impl Tool {
    /// The download for `platform`, if one is pinned.
    pub fn download_for(&self, platform: &str) -> Option<&'static Download> {
        match self.source {
            Source::Archive { downloads, .. } => downloads
                .iter()
                .find(|d| d.platform == platform || d.platform == "any"),
            Source::Npm { .. } => None,
        }
    }
}

/// The tool called `name`.
pub fn tool(name: &str) -> Option<&'static Tool> {
    TOOLS.iter().find(|tool| tool.name == name)
}

/// Every pinned tool.
pub const TOOLS: &[Tool] = &[
    // The Rust debug adapter (MIT; bundles LLVM's lldb).
    Tool {
        name: "codelldb",
        display_name: "CodeLLDB",
        version: "1.12.3",
        source: Source::Archive {
            format: Archive::Zip,
            downloads: &[
                Download {
                    platform: "linux-x64",
                    url: "https://github.com/vadimcn/codelldb/releases/download/v1.12.3/codelldb-linux-x64.vsix",
                    sha256: "1cd7f386598022b51a5b93b9ffa23e812b23f519cfe1833384ec4bef4bfd1be1",
                },
                Download {
                    platform: "linux-arm64",
                    url: "https://github.com/vadimcn/codelldb/releases/download/v1.12.3/codelldb-linux-arm64.vsix",
                    sha256: "0887f67d440554617894266f80706b700907c36b95e6e49d23b95a0e05318101",
                },
                Download {
                    platform: "darwin-arm64",
                    url: "https://github.com/vadimcn/codelldb/releases/download/v1.12.3/codelldb-darwin-arm64.vsix",
                    sha256: "2f114a990e1b368dd1dbd33c80c0e719767af2d228391ec0df0571c957f9ac91",
                },
                Download {
                    platform: "darwin-x64",
                    url: "https://github.com/vadimcn/codelldb/releases/download/v1.12.3/codelldb-darwin-x64.vsix",
                    sha256: "e25cc716b94c62c07fec268ff2785d2b797245b160502baef8b9c970a0c4d8e8",
                },
                Download {
                    platform: "win32-x64",
                    url: "https://github.com/vadimcn/codelldb/releases/download/v1.12.3/codelldb-win32-x64.vsix",
                    sha256: "a916e509308dac817732f63ca604a8b93ed29cd16f38a2fa9f0b64ed58e8f51a",
                },
            ],
        },
        path_executable: None,
        executables: &[
            "extension/adapter/codelldb",
            "extension/bin/codelldb-launch",
            "extension/lldb/bin/",
        ],
    },
    // The Node.js and Deno debug adapter (MIT), a standalone DAP server.
    Tool {
        name: "js-debug",
        display_name: "JavaScript Debugger",
        version: "1.151.0",
        source: Source::Archive {
            format: Archive::TarGz,
            downloads: &[Download {
                platform: "any",
                url: "https://github.com/microsoft/vscode-js-debug/releases/download/v1.151.0/js-debug-dap-v1.151.0.tar.gz",
                sha256: "e106f4b93e28240a6d02587709c9b243b866f0fa4a2db3fc44d6e7f69bef27d4",
            }],
        },
        path_executable: None,
        executables: &[],
    },
    // Bun's debug adapter, from its VS Code extension (MIT).
    Tool {
        name: "bun-vscode",
        display_name: "Bun Debugger",
        version: "0.0.32",
        source: Source::Archive {
            format: Archive::Zip,
            downloads: &[Download {
                platform: "any",
                url: "https://open-vsx.org/api/oven/bun-vscode/0.0.32/file/oven.bun-vscode-0.0.32.vsix",
                sha256: "86eb349bbd821b69acb9f8e117adc659978829eda99ddc08a53dc72d43a14702",
            }],
        },
        path_executable: None,
        executables: &[],
    },
    // The TypeScript/JavaScript language server: TypeScript 7's native
    // `tsc --lsp --stdio` (Apache-2.0). A `PATH` `tsc` is usually an
    // older TypeScript without an LSP mode, so it is not used.
    Tool {
        name: "typescript",
        display_name: "TypeScript",
        version: "7.1.2",
        source: Source::Npm {
            package_json: include_str!("../../../tools/typescript/package.json"),
            package_lock: include_str!("../../../tools/typescript/package-lock.json"),
        },
        path_executable: None,
        executables: &[],
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_download_is_pinned() {
        for tool in TOOLS {
            match tool.source {
                Source::Archive { downloads, .. } => {
                    assert!(!downloads.is_empty(), "{}", tool.name);
                    for download in downloads {
                        assert!(download.url.contains(tool.version), "{}", tool.name);
                        assert_eq!(download.sha256.len(), 64, "{}", tool.name);
                    }
                }
                Source::Npm {
                    package_json,
                    package_lock,
                } => {
                    let package: serde_json::Value = serde_json::from_str(package_json).unwrap();
                    let lock: serde_json::Value = serde_json::from_str(package_lock).unwrap();
                    let packages = lock["packages"].as_object().unwrap();
                    // The lock is for this package.json, pinned exactly.
                    let deps = package["dependencies"].as_object().unwrap();
                    for (name, version) in deps {
                        assert_eq!(version.as_str(), Some(tool.version), "{name}");
                        let locked = &packages[&format!("node_modules/{name}")];
                        assert_eq!(locked["version"].as_str(), Some(tool.version));
                    }
                    for (path, entry) in packages.iter().filter(|(p, _)| !p.is_empty()) {
                        assert!(entry["integrity"].is_string(), "{path} has no integrity");
                    }
                }
            }
        }
        assert!(tool("js-debug").is_some());
        assert!(tool("nope").is_none());
    }
}
