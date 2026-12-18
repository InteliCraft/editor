//! The external tools Intelicraft drives, and where to find them.
//!
//! | Item | What it is |
//! | --- | --- |
//! | [`TOOLS`], [`Tool`] | The pinned tools: debug adapters (sha256-checked archives) and npm packages (a committed lockfile). `cargo xtask setup-tools` installs the same table. |
//! | [`ToolDirs`] | Where tools are looked up: `.cache/tools/<name>/current` in development builds, then `<data dir>/intelicraft/tools/<name>/<version>`, then `PATH`. |
//! | [`install`] | Downloads, verifies and unpacks a tool (or runs `npm ci` for an npm tool). Blocking. |
//! | [`js`] | JavaScript runtimes (Node.js, Deno, Bun), project kinds, and the TypeScript server choice. |
//! | `debug` (feature `dap`) | The Node.js/Deno (js-debug) and Bun debug adapter descriptors and launch arguments. |

#[cfg(feature = "dap")]
pub mod debug;
mod install;
pub mod js;
mod pinned;
mod resolve;

pub use install::{
    DownloadProxy, curl_proxy_args, host_platform, install, set_download_proxy, sha256_of,
};
pub use pinned::{Archive, Download, Source, TOOLS, Tool, tool};
pub use resolve::{Resolved, ToolDirs, find_on_path};
