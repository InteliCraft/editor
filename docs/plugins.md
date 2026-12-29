# Plugins in the application

Intelicraft loads plugins at startup. A plugin package is a directory
holding a `plugin.toml` manifest and, for a plugin with code, the
WebAssembly component it names (`component = "plugin.wasm"`). A plugin
without code (API 0.3) only declares languages, themes and color schemes in
its manifest; it loads without Wasmtime.

## Where plugins are loaded from

| Source | Meaning |
| --- | --- |
| `<data dir>/intelicraft/plugins/<id>/` | Installed plugins. On Linux the data directory is `~/.local/share`. Every subdirectory with a `plugin.toml` is a package. |
| `--plugins-dev <DIR>` (repeatable) | One package directory outside the plugins directory, for development. |
| `INTELICRAFT_PLUGINS_DEV` | More development package directories, separated like `PATH`. |

Discovery and activation are scheduled right after startup, so the first
window is built before any plugin loads. Each plugin then compiles and runs
on its own thread. Tool windows, status bar widgets and notifications appear
in every project window. A plugin’s language servers attach to matching
files, including those already open. Disabling or uninstalling the plugin
disconnects those editors and stops its servers across all projects.

Rust syntax highlighting is built in. Enable the Rust plugin (`lang-rust`)
to use rust-analyzer for completions, diagnostics and navigation.

JavaScript, JSX, TypeScript and TSX highlighting is also built in. Both
official plugins can be enabled together. The Deno plugin (`lang-deno`)
uses `deno lsp` when the project root contains `deno.json` or `deno.jsonc`.
The TypeScript plugin (`lang-typescript`) handles other projects with
TypeScript 7 or later. It prefers the project's own compiler and offers
to install the pinned version if needed. Disabling either plugin leaves
its projects without that server.

Python, Go, C and C++ also have built-in highlighting. Their official
language plugins use executables on the editor's PATH.

| Plugin | Executable | Project markers |
| --- | --- | --- |
| Python (`lang-python`) | `basedpyright-langserver` | `pyproject.toml`, `pyrightconfig.json`, `setup.py`, `requirements.txt` |
| Go (`lang-go`) | `gopls` | `go.work`, `go.mod` |
| C and C++ (`lang-cpp`) | `clangd` | `compile_commands.json`, `compile_flags.txt`, `.clangd`, `CMakeLists.txt` |

Open **Settings › Language Servers** to inspect a server's project root,
executable, reported version and log or to restart it. Completion suggestions,
imports and inlay hints depend on the server. TypeScript plugin 0.1.1 enables
auto-import suggestions and requests type and parameter hints.

When you open a supported file, Intelicraft can suggest a matching plugin
once per session. **View Plugin** opens its Marketplace entry for review.
Recommendations require a verified index and an attested stable release.
You can turn them off in **Settings › Required Plugins**. On the same page,
select installed plugins to get a warning if they become unavailable.

## Managing plugins

Settings › Plugins has two tabs:

- **Marketplace** lists the plugins of the registry,
  [`InteliCraft/plugins`](https://github.com/InteliCraft/plugins), from its
  `index.json`. The search field filters by name and description, and takes
  `/tag:<tag>` and `/sortBy:rating|installs|name|updated` (rating by
  default; `stars` and `downloads` still work as other names for the first
  two). Pre-releases show only when the version selector's "Pre-releases" box
  is ticked.
- **Installed** lists what is on this machine, with Update for the plugins
  that have one, and the development packages separately.

Installing, updating, disabling and uninstalling never need a restart: the
running version is stopped, its package replaced or removed, and the new one
loaded. The gear menu has Install Plugin from Disk… (a `<id>-<version>.zip`
or a package directory), Manage Plugin Repositories… (the index URL) and
Update All.

A download is accepted only when its size and SHA-256 match the index, and
only from the index's host, `github.com`, `objects.githubusercontent.com` and
`release-assets.githubusercontent.com` (checked on every redirect). Archives
are unpacked into `<plugins dir>/.staging/` and must not hold absolute paths,
`..` or links; the finished package replaces `<plugins dir>/<id>/` in one
rename. Releases without a GitHub build attestation show "Unverified build";
a release the index has build provenance for shows "Built by `<workflow>` at
`<commit>`", linking the CI run.

**Ratings and installs.** An index of schema 2 (the marketplace server,
[`docs/marketplace-api.md`](marketplace-api.md)) carries each plugin's
rating, the average of the users' 1–5 stars and how many rated, and its
install count. A list row shows the installs and five stars with the number
of ratings; the detail pane adds the average and "Rate on intelicraft.dev",
which opens the plugin's page on the website: ratings are given there, the
editor only shows them. A plugin nobody has rated shows no stars and sorts
after the rated ones. Installs and updates fetch a release through the
index's `download_url` when it has one, so the server counts the install and
redirects to the GitHub asset; the size and SHA-256 are checked all the same.
A schema-1 index has no ratings and counts GitHub downloads instead.

**The signed index.** The marketplace server signs its index: next to
`index.json` it publishes `index.json.sig`, an Ed25519 signature over the
index's exact bytes (`ed25519 <key-id> <base64>`). The editor pins the public
keys it trusts in `crates/plugin-host/src/marketplace/keys.rs` (several, so a
key can be rotated) and, once that list has a key, refuses the default
repository's index when the signature is missing, malformed, by another key
or does not match. The signature is cached beside the index, so a `304 Not
Modified` costs no second request, and the cached pair is checked again each
time it is used. A repository set in Manage Plugin Repositories… need not be
signed; the list then says "Unsigned repository". The key list is empty until
the server is deployed, and until then no index is checked.

The marketplace checks for updates at startup and every 24 hours, and shows
"Plugin updates available" with an Update link; Settings › Plugins and its
Installed tab carry the count. The index is cached with its ETag in
`<cache dir>/intelicraft/marketplace/`. The proxy comes from `HTTPS_PROXY`,
`HTTP_PROXY`, `ALL_PROXY` and `NO_PROXY` until Settings › HTTP Proxy sets it.

### Saved decisions and permissions

`<config dir>/intelicraft/plugin-state.toml` keeps what the user decided:

```toml
[marketplace]
index-url = "https://example.com/index.json"   # only when not the default

[plugins.hello-toolwindow]
enabled = false

[[plugins.lang-rust.process]]
command = "rust-analyzer"
args = ["--version"]
grant = "granted"     # or "denied"; no entry until you answer

[[plugins.lang-rust.download]]
host = "github.com"
path = "/rust-lang/rust-analyzer/releases/**"
grant = "granted"
```

Plugins start enabled unless marked otherwise. What a plugin may run and
what Intelicraft may download for it is decided rule by rule:

- **The prompt.** A plugin whose manifest has process or download rules
  starts without them, and a prompt lists every rule with a check box: the
  command and its argument patterns, or the host and the path pattern.
  Allow grants the ticked rules and denies the others (the plugin restarts
  with them); Deny refuses them all and keeps the plugin running without.
- **Settings › Plugins › <plugin> › Permissions** lists the same rules.
  Tick or clear a box and press Apply: a revoked rule refuses the plugin's
  next spawn or download at once, without a restart; a newly allowed one
  restarts the plugin. A dash marks a rule you have not answered.
- **Updates.** An update that asks for a rule the version it replaces did
  not have prompts again; the answers already given stay, and answers
  about rules the update dropped are forgotten. An update whose request
  grew only in file system roots or editor access prompts too, and Deny
  there disables it.
- **`process = true`** (API 0.1 and 0.2) counts as the single rule "any
  program". A `process = "granted"` line saved by an older Intelicraft is
  read as that rule's answer. Leave to run any program does not carry
  over an update: the next version asks again, since an update is when a
  plugin can name its commands instead. A refusal stands.
- Plain `http` is accepted only for the local machine.

Uninstalling forgets the plugin's entry; its settings and data directory
stay.

## Installing the sample plugins

```sh
rustup target add wasm32-wasip2   # once
cargo xtask install-plugins       # builds and installs hello-toolwindow, lang-rust, lang-xml, theme-dusk and keymap-vscodeish
```

| Sample | Shows |
| --- | --- |
| `hello-toolwindow` | An action in Tools, a notification, a tool window, a status bar widget and a settings page. |
| `lang-rust` | A language server (rust-analyzer), downloaded from its GitHub releases into the plugin's data directory when it is not installed. Process and download rules. |
| `lang-xml` | A plugin without code: the XML language on a tree-sitter grammar declared by repository and commit, with highlight, outline, bracket, fold and indent queries. `install-plugins` builds the grammar (see [Grammars](#grammars)). |
| `theme-dusk` | A plugin without code: one `.theme.json` and one `.icls`. `install-plugins` copies it without building anything. |

`test-probe`, `queries-probe`, `compat-v01` and `compat-v02` are fixtures of the
plugin-host tests.

`lang-rust`, `lang-xml` and `theme-dusk` are released to the marketplace from
[InteliCraft/official-plugins](https://github.com/InteliCraft/official-plugins),
where they have grown since. The copies here stay as they are, because the
tests load them.

`--dest DIR` installs somewhere else; naming packages
(`cargo xtask install-plugins hello-toolwindow`) installs only those.

### By hand

The same, step by step:

```sh
rustup target add wasm32-wasip2
cargo build --release --target wasm32-wasip2 --manifest-path plugins/Cargo.toml

dest=~/.local/share/intelicraft/plugins/hello-toolwindow
mkdir -p "$dest"
cp plugins/hello-toolwindow/plugin.toml "$dest/plugin.toml"
cp plugins/target/wasm32-wasip2/release/hello_toolwindow.wasm "$dest/plugin.wasm"
```

Start `intelicraft <project>`: a "Hello" button appears on the right stripe,
a counter widget in the status bar, "Hello: Greet" at the end of the main
menu's Tools menu, and Settings › Tools › Hello Tool Window.

A package may hold more than these two files: the grammars its manifest
declares (`grammars/<name>.wasm`, which `install-plugins` builds), query
files, themes. `install-plugins` copies the package's directories along.

To run a package without installing it, lay out the same two files in any
directory and pass it with `--plugins-dev`:

```sh
cargo run -p intelicraft -- --plugins-dev /path/to/hello-toolwindow <project>
```

## Writing a plugin

A plugin is a Cargo package with `crate-type = ["cdylib"]`, built for
`wasm32-wasip2` against `crates/plugin-sdk`, and a `plugin.toml`. The
samples in `plugins/` are complete examples.

```rust
use plugin_sdk::{Plugin, PluginContext, actions::Action, menus::Menu, notifications::Notification};

struct Hello;

impl Plugin for Hello {
    fn activate(_context: &PluginContext) -> Result<Self, String> {
        Action::new("hello.greet", "Hello: Greet")
            .menu(Menu::ToolsMenu)
            .register()?;
        Ok(Self)
    }

    fn on_action(&mut self, id: &str) {
        if id == "hello.greet" {
            Notification::info("Hello", "Hello from WebAssembly").show();
        }
    }
}

plugin_sdk::export_plugin!(Hello);
```

### API versions

The WIT package in `/wit`, `intelicraft:plugin`, is the plugin API; its
version is the API version, now **0.3**. A manifest names the version the
plugin was built against (`api = "0.3"`), and the host loads it when the
major version matches and the minor is not newer than its own. New minor
versions only add, and the host keeps running components built against
older ones: it links the frozen 0.1 and 0.2 WIT
(`crates/plugin-host/wit/0.1`, `crates/plugin-host/wit/0.2`) next to 0.3
and picks the bindings by the plugin export a component has.

API 0.2 added the `[settings]` schema, editor events, menu contributions and
`root = "plugin"`. API 0.3 added host downloads, extra tree-sitter queries,
process and download rules, and the declarations of [plugins without
code](#plugins-without-code): grammars, languages, themes, colour schemes,
keymaps and default shortcuts; `component` became optional. Older plugins
keep working unchanged; they just cannot use those. The SDK always builds
for the newest API.

### The manifest

```toml
id = "hello-toolwindow"          # lowercase letters, digits, - _ .
name = "Hello Tool Window"
version = "0.2.0"
description = "Sample plugin."
authors = ["Intelicraft contributors"]
license = "MIT OR Apache-2.0"
component = "plugin.wasm"
api = "0.3"

[capabilities]
editor = "read"                  # "none" (default), "read" or "write"
network = false                  # never granted

[[capabilities.fs]]
root = "project"                 # "project", "data" or "plugin"
access = "read"                  # "read" or "read-write"

[[capabilities.process]]         # API 0.3; the user allows each rule
command = "git"
args = ["status", "**"]

[[capabilities.download]]        # API 0.3; the user allows each rule
host = "github.com"
path = "/owner/repo/releases/**"
```

The directory roots a plugin can ask for:

| `root` | Directory | Guest path |
| --- | --- | --- |
| `project` | The open project. | `/project` |
| `data` | `<data dir>/intelicraft/plugin-data/<id>/`, the plugin's own, for caches and state. | `/data` |
| `plugin` | The plugin's own package directory, read-only. It is always readable, so asking for it changes nothing; `read-write` is refused. | `/plugin` |

Writable files belong under `data`. The `fs` interface and WASI (`std::fs`)
see the same roots; links that leave a root are refused.

### Running programs: `[[capabilities.process]]`

`process::run` and `process::spawn` start a program only when a rule the
user granted matches both the command and the arguments; otherwise they
fail with `capability-denied`, naming the command.

```toml
[[capabilities.process]]
command = "rust-analyzer"        # looked up on PATH
args = ["--version"]

[[capabilities.process]]
command = "$data/bin/*"          # a file in the plugin's data directory
                                 # args omitted: any arguments
```

| `command` | Matches |
| --- | --- |
| a name (`git`) | That name exactly, as the plugin passes it; the program is found on `PATH` when it runs. `/usr/bin/git` does not match `git`. |
| an absolute path (`/usr/bin/env`) | That path. |
| `$data/<glob>` | A file inside the plugin's data directory, links followed. `*` and `?` stay within one path component, `**` crosses them. |
| `*` | Any program. |

`args` holds one glob per argument (`*` is any run of characters, `?` one),
and the count must match, unless the last pattern is `**`, which stands
for any further arguments, none included. Leaving `args` out means
`["**"]`; `args = []` means no arguments at all. The plugin may write a
command in its data directory as `$data/...` instead of the host path.

`process = true`, the only form before API 0.3, is the rule `command =
"*"`.

A language server's command is not a process rule: registering one asks
for nothing. To keep that from running arbitrary files, the command of
`LspServer` must be a program name (found on `PATH`) or a file inside the
plugin's own data directory, as a host path or as `$data/...`; anything
else is refused with `capability-denied`.

### Language server options

An API 0.3 component can add project rules to an `LspServer` it registers.
The table name must match the server id. The table alone never starts a
process. For example, the Deno plugin registers `deno` for `typescript`
and supplies these options in `plugin.toml`.

```toml
[language-servers.deno]
additional-languages = ["javascript", "tsx"]
project-files = ["deno.json", "deno.jsonc"]
root-markers = ["deno.json", "deno.jsonc"]
settings.deno = { enable = true, lint = true }
```

All fields are optional. `additional-languages` lists other editor language
ids for the same server. A nonempty `project-files` list requires at least
one matching file at the project root. Any match in `exclude-project-files`
rules the server out. `root-markers` guides per-file root lookup. These
three lists take plain file names. `settings` answers the server's
`workspace/configuration` requests.

The TypeScript plugin sets `tool = "typescript"` with command `tsc` to
request local or pinned compiler discovery. Only this tool and command
pair is supported. A user-specified executable in Language Servers settings
takes precedence over compiler discovery.

### Downloads: `[[capabilities.download]]`

Plugins have no network access. A plugin asks Intelicraft to fetch a file,
and Intelicraft does so only from URLs a granted rule covers:

```toml
[[capabilities.download]]
host = "github.com"                              # exact, no wildcard
path = "/rust-lang/rust-analyzer/releases/**"    # default "/**"

[[capabilities.download]]                        # where GitHub redirects release assets
host = "release-assets.githubusercontent.com"
path = "/github-production-release-asset/**"
```

```rust
use plugin_sdk::downloads::{ArchiveKind, Download};

let id = Download::new(url, "rust-analyzer/rust-analyzer")   // relative to the data directory
    .sha256(hash)                                            // optional
    .unpack(ArchiveKind::Gzip)
    .title("Downloading rust-analyzer")
    .start()?;

fn on_download_finished(&mut self, id: u64, outcome: Result<&str, &str>) {
    // Ok: the absolute host path of the file or directory. Err: why it failed.
}
```

- **What is allowed.** The URL must be `https` on the standard port and
  match a granted rule: the host exactly, the path by glob (`*` within one
  segment, `**` across them; the query is not looked at). Every redirect
  is checked the same way, so a rule must name each host on the way. No
  host is implied: GitHub release downloads redirect to
  `release-assets.githubusercontent.com` (formerly
  `objects.githubusercontent.com`), which needs its own rule. `start`
  fails with `capability-denied` for a URL no rule covers and with
  `invalid-argument` for a malformed URL, hash or destination.
- **Limits.** A download may be 512 MB and what it unpacks to eight times
  that; a plugin may have four running. With a `sha256`, other bytes fail
  the download.
- **Unpacking.** `None` keeps the file, `Gzip` inflates one file, and
  `TarGzip` and `Zip` unpack into a directory at `dest`. Entries with
  absolute paths or `..`, and links and special files, fail the download.
  Archives keep their executable bits; a single file that starts like a
  program (ELF, Mach-O, `#!`) is made executable.
- **Where it lands.** `dest` is relative to the plugin's data directory,
  `<data dir>/intelicraft/plugin-data/<id>/`. The result is assembled
  elsewhere and moved there in one rename, replacing what was at `dest`;
  a failed or cancelled download leaves nothing. A plugin with a download
  rule has this directory even when it does not ask for the `data` root:
  it then gets host paths (for a language server command or a `$data/`
  process rule) but cannot read the files itself. Ask for
  `root = "data"` to see them under `/data`.
- **Progress and cancelling.** The download runs in the background; the
  status bar's progress slot shows its title and percentage. The plugin
  cancels with `downloads::cancel(id)`; disabling, updating or
  uninstalling the plugin cancels its downloads. A revoked rule stops
  downloads that have not started and redirects not yet followed.
- **Proxy.** Downloads go through Settings › HTTP Proxy, like the
  marketplace.

`plugins/lang-rust` uses all of it: it runs `rust-analyzer --version`,
and when there is none downloads the latest release for the machine
(`uname -sm`) and registers the downloaded file as the language server.
`crates/plugin-host/tests/live_rust_analyzer.rs` runs that against the
real GitHub releases (ignored by default, as it needs the network):

```sh
cargo test -p plugin-host --test live_rust_analyzer -- --ignored
```

### Settings

`[settings]` declares the settings the user edits. Each field is a table
with a `type` (`bool`, `string`, `enum` or `number`), a `label`, an optional
`description` and a `default`:

```toml
[settings.greeting]
type = "string"
label = "Greeting:"
description = "The first words of the Hello: Greet notification."
default = "Greetings"

[settings.punctuation]
type = "enum"
label = "Ending:"
options = [{ value = "!", label = "Exclamation mark" }, "."]
default = "!"

[settings.shout]
type = "bool"
label = "Shout the greeting"

[settings.step]
type = "number"
label = "Increment by:"
min = 1
max = 10
default = 1
```

Settings › Tools › <plugin name> shows a form with a check box, a text
field, a combo box or a number field per field, in manifest order, with the
description as a comment. A number takes whole numbers when its default,
`min` and `max` are TOML integers. Edits apply on Apply or OK: the values
are stored in the plugin's settings (`<data dir>/intelicraft/plugin-settings/<id>.json`)
and the plugin hears of each change in `on_settings_changed`.

In the plugin, `settings::get` returns the stored value or else the declared
default (`get_string`, `get_bool` and `get_number` parse it). Values the
plugin stores under a declared key must fit the declaration. A malformed
`[settings]` table keeps the plugin from loading, with the reason in
Settings › Plugins.

### Editor events

```rust
use plugin_sdk::events::{self, EditorEvent, EditorEventKind};

events::subscribe(&[EditorEventKind::DocumentSaved, EditorEventKind::ActiveEditorChanged])?;

fn on_event(&mut self, event: EditorEvent) {
    if let EditorEvent::DocumentSaved(document) = event {
        // document.document is the file:// URI, document.text the whole text
    }
}
```

| Event | When | Carries |
| --- | --- | --- |
| `DocumentOpened` | A file finished loading in an editor tab. | URI and text |
| `DocumentChanged` | The text changed and then stayed unchanged for 300 ms. Several edits make one event; a save delivers a pending change first. | URI and text |
| `DocumentSaved` | The file was written. | URI and text |
| `ActiveEditorChanged` | Another editor tab became active. | URI, or none |

Only subscribed plugins receive events. The ones that carry text need
`editor = "read"`: without it, `subscribe` fails with `capability-denied`
for them.

### Menus

An action can go in the main menu's Tools menu (`ToolsMenu`), the editor's
context menu (`EditorPopupMenu`) and the Project view's context menu
(`ProjectViewPopupMenu`):

```rust
Action::new("hello.greet", "Hello: Greet")
    .menu(Menu::ToolsMenu)
    .menu_at(Menu::ProjectViewPopupMenu, MenuAnchor::After("CopyPaths".into()))
    .register()?;
```

The anchor is IntelliJ's: `First` and `Last` put the action before or after
the menu's own items, `Before(id)` and `After(id)` next to an item. An
anchor id the menu does not show counts as `Last`; the editor's context
menu has no item ids, so its `Before` and `After` also count as `Last`. A
plugin can add only its own actions, and they leave the menus with it.

### Grammars

A plugin names the tree-sitter grammars it needs by repository and commit;
it does not keep compiled grammars in its repository:

```toml
[grammars.xml]
repository = "https://github.com/tree-sitter-grammars/tree-sitter-xml"
rev = "4b64dd3a03ec002258d6268d712fd93716d6ab57"   # the full commit hash
path = "xml"                                       # optional: the directory holding src/parser.c
```

Packing the plugin builds each one into the package:

| File | Holds |
| --- | --- |
| `grammars/<name>.wasm` | `src/parser.c` and `src/scanner.c` of the commit, compiled as `tree-sitter build --wasm` compiles them. The host loads it from here. |
| `grammars/<name>.toml` | `repository`, `rev`, `path`, `license` (the SPDX expression found) and `toolchain`. The marketplace shows them. |
| `grammars/<name>.LICENSE` | The licence text of the grammar's source. |

- **The name** is the parser's: `[grammars.xml]` needs `tree_sitter_xml`
  in `parser.c`. A C++ scanner cannot be built.
- **The licence** must be MIT, Apache-2.0, BSD-2-Clause, BSD-3-Clause, ISC,
  Zlib or the Unlicense; anything else fails the pack. It is read from
  `tree-sitter.json`, `package.json` or `Cargo.toml` (the grammar's
  directory before the repository root), else recognised from the
  `LICENSE`/`COPYING` files. A licence file recognised as something the
  declaration does not name fails too.
- **The compiler** is the clang of wasi-sdk 35.0, downloaded from its
  GitHub release and checked against a pinned SHA-256
  (`crates/plugin-pack/src/toolchain.rs`). The same commit gives the same
  module everywhere. `INTELICRAFT_WASI_SDK=/path/to/wasi-sdk` uses another
  copy instead.

Locally:

```sh
cargo xtask plugin-pack path/to/plugin            # writes <id>-<version>.zip here
cargo xtask plugin-pack path/to/plugin --out dist --include extra-dir
```

It builds the component when the plugin has one (a `component` in
`plugin.toml` and a `Cargo.toml` beside it), builds the grammars, and packs
the manifest, `README.md`, `icon.svg` and the files the manifest declares;
`--include` adds more files or directories. The zip installs with Settings ›
Plugins › ⚙ › Install Plugin from Disk…. wasi-sdk (about 200 MB) goes to
`.cache/wasi-sdk/` and built grammars to `.cache/grammars/`, so a grammar
is fetched and compiled once. `cargo xtask install-plugins` builds declared
grammars the same way.

In CI, the publish action (`InteliCraft/actions/publish@v1`, from v1.1.0)
does the same with the same compiler and licence rules; see
[Publishing to the marketplace](#publishing-to-the-marketplace).

A language uses a declared grammar through `[[languages]]` (see
[Plugins without code](#plugins-without-code)). A component can register
one itself instead, with the highlight query:

```rust
Grammar::new("xml", "grammars/xml.wasm")
    .highlights("queries/highlights.scm")
    .file_glob("*.xml")
    .register()?;
```

Paths are relative to the package. The module's grammar name is taken to
be the language id, else the file name without `tree-sitter-`.
The language is created for the globs unless the editor knows it; a known
language without a grammar, like XML, takes the plugin's. A plugin cannot
replace a grammar built into the editor. Highlight capture names are the
usual tree-sitter ones (`keyword`, `string`, `tag`, `property`…). Files
already open when the grammar loads are highlighted with it, and go back to
plain text when the plugin is disabled or uninstalled.

API 0.2 plugins that ship a grammar module they built themselves keep
working: `Grammar::new` takes any path inside the package.

When two enabled plugins provide the same language id, the first one keeps
it. The second one's declaration fails it with "the language `xml` is
already provided by the plugin `lang-xml`" in Settings › Plugins; a grammar
its component registers is skipped with a warning in the log. Disabling
the first frees the id.

### Extra tree-sitter queries

A plugin that registers a grammar can add the other queries Intelicraft
reads (API 0.3), for its own language or another one with a grammar:

```rust
Queries::new("xml")
    .outline("queries/outline.scm")
    .brackets("queries/brackets.scm")
    .folds("queries/folds.scm")
    .indents("queries/indents.scm")
    .register()?;
```

It fails with `not-found` when no grammar of the language is registered,
and with `invalid-argument` for a path outside the package or a set with
no file. The captures follow Zed and nvim-treesitter:

| File | Captures | What it does |
| --- | --- | --- |
| `outline.scm` | `@item` on the symbol's node, `@name` on its label, optional `@context` | The Structure tool window when no language server gives symbols, and the breadcrumbs. |
| `brackets.scm` | `@open`, `@close` in one pattern | The pair highlighted at the caret (`MATCHED_BRACE_ATTRIBUTES`). |
| `folds.scm` | `@fold` | The folding regions, instead of every multi-line node. |
| `indents.scm` | `@indent` (or `@indent.begin`), `@end` (or `@outdent`, `@indent.end`, `@indent.branch`) | Enter inside an `@indent` node opened on the line indents one level; Enter right before its `@end` token puts that token on its own line. |
| `injections.scm` | `@injection.content`, `@injection.language` or `#set! injection.language` | Highlights an embedded language when its grammar is present. |

## Plugins without code

From API 0.3, `component` is optional. A manifest without it declares
what it contributes; enabling the plugin applies the declarations at once
(it is Active without a thread), and disabling, updating or uninstalling
it takes them back. A plugin with a component may declare the same
tables: they are applied before its `activate` runs.

The `lang-xml` sample is a whole language without a line of code: a
grammar, the language on it and a directory of queries
(`plugins/lang-xml/`):

```toml
id = "lang-xml"
name = "XML"
version = "0.2.0"
license = "MIT OR Apache-2.0"
api = "0.3"

[grammars.xml]
repository = "https://github.com/tree-sitter-grammars/tree-sitter-xml"
rev = "4b64dd3a03ec002258d6268d712fd93716d6ab57"
path = "xml"

[[languages]]
id = "xml"
name = "XML"
grammar = "xml"
files = ["*.xml", "*.xsd", "*.xsl", "*.xslt", "*.svg", "*.rng"]
first-line = "^<\\?xml\\s"
queries = "languages/xml"            # highlights, outline, brackets, folds, indents .scm
block-comment = ["<!--", "-->"]
brackets = [["(", ")"], ["[", "]"], ["{", "}"]]
indent = "    "
```

Its repository holds `plugin.toml` and `languages/xml/*.scm`; packing adds
`grammars/xml.wasm` ([Grammars](#grammars)). `theme-dusk` is the same for
appearance:

```toml
[[themes]]
path = "themes/dusk.theme.json"

[[color-schemes]]
path = "themes/Dusk.icls"
```

| Table | Contributes |
| --- | --- |
| `[grammars.<name>]` | A tree-sitter grammar by `repository`, `rev` (a full commit hash) and optional `path`. Packing builds it into `grammars/<name>.wasm` in the package ([Grammars](#grammars)); a package without that file fails to load with a message naming it. |
| `[[languages]]` | A language: `id`, `name`, `grammar` (a declared grammar or one the editor bundles, such as `json`), `files` globs, `first-line` (a regular expression for files the globs miss), `queries` (a directory holding any of `highlights.scm`, `brackets.scm`, `indents.scm`, `outline.scm`, `injections.scm`, `folds.scm`), `line-comment`, `block-comment` (Comment with Line/Block Comment), `brackets` (closed automatically, and Enter between them indents) and `indent` (one indent level, such as `"  "` or `"\t"`). |
| `[[themes]]` | An IntelliJ `.theme.json`, read as IntelliJ reads one: `parentTheme` (a bundled theme such as `Islands Dark`), `dark`, named `colors` and `ui` keys. `editorScheme` names a scheme, or a scheme file path inside the package. It appears in Settings › Appearance › Theme and in the Home frame's theme switcher; its name must not be a bundled theme's. When the plugin goes, the default theme takes over. |
| `[[color-schemes]]` | An IntelliJ editor color scheme (`.icls` or scheme `.xml`), with `parent_scheme`. It appears in Settings › Editor › Color Scheme. |
| `[[keymaps]]` | An IntelliJ keymap `.xml` (`<keymap name=... parent=...>`), the format of IntelliJ's bundled keymaps. It appears in Settings › Keymap's keymap list while the plugin is enabled; its `parent` must be a bundled keymap or another loaded keymap. Editing it makes a copy, as IntelliJ does. Sample: `plugins/keymap-vscodeish`. |
| `[[actions]]` | Default shortcuts for actions the plugin's component registers: `id`, `shortcut` in IntelliJ keystroke syntax (`"ctrl alt H"`; two strokes as `"ctrl K, ctrl C"`), and `keymaps`, a table of per-keymap shortcuts (`{ "Default for KDE" = "ctrl alt shift H" }`) that win over `shortcut`. They bind once the action is registered, unless the user changed that action's shortcuts, and go away with the plugin. |

Every path is relative to the package and must stay inside it, links
included. A language on a bundled grammar gets a grammar of its own id, so
its queries apply to its files only. A language id the editor knows
without a grammar (like `xml`) takes the declaration; the editor's entry
comes back when the plugin goes. A declared language cannot replace a
language the editor highlights with a built-in grammar.

## Publishing to the marketplace

The marketplace is the server at
[plugins.intelicraft.dev](https://plugins.intelicraft.dev)
([`InteliCraft/marketplace`](https://github.com/InteliCraft/marketplace)),
which serves the signed index, counts installs and keeps users' star
ratings (given on [intelicraft.dev](https://intelicraft.dev/plugins)). The
registry repository [`InteliCraft/plugins`](https://github.com/InteliCraft/plugins)
says which plugins exist; its README has the details.

1. **Keep the plugin in its own GitHub repository.** Its issues are where
   users report problems.
2. **Release with the publish action.** Add
   `.github/workflows/release.yml`:

   ```yaml
   name: Release
   on:
     release:
       types: [published]
   jobs:
     publish:
       runs-on: ubuntu-latest
       permissions:
         contents: write
         id-token: write
         attestations: write
       steps:
         - uses: actions/checkout@v5
         - uses: InteliCraft/actions/publish@v1
           with:
             package: my-plugin   # the Cargo package; leave out for a plugin without code
             plugin-dir: .        # where plugin.toml, README.md and icon.svg are
   ```

   Publishing a GitHub release tagged with the manifest's version (`v1.0.0`)
   builds the component for `wasm32-wasip2` (when the plugin has one) and
   the grammars the manifest declares, packs `<id>-<version>.zip`,
   attests its provenance, attaches it to the release and lists it in the
   marketplace with the job's OIDC token, within seconds. See
   [`InteliCraft/actions`](https://github.com/InteliCraft/actions) for every
   input. [`InteliCraft/hello-toolwindow`](https://github.com/InteliCraft/hello-toolwindow)
   is a complete example.
3. **List it once.** Open a pull request on the registry that adds
   `plugins/<id>.toml`:

   ```toml
   id = "my-plugin"         # the id in plugin.toml
   repo = "you/my-plugin"   # the repository with the releases
   tags = ["language"]      # optional
   ```

   The registry's check validates the newest release the way Intelicraft
   does. After the merge, re-run the newest release's job to list it; later
   releases list themselves.

The zip holds `plugin.toml` and the component (if the plugin has code) at
its root, optionally `README.md` (the marketplace page) and `icon.svg`,
the files the manifest declares (queries, themes, color schemes, keymaps)
and the built grammars under `grammars/`. Intelicraft unpacks whatever
else it holds as well; files a component reads from its package go in
with the action's `include` input (`--include` locally).
`cargo xtask plugin-pack` writes the same zip.

## Limits

- The plugin host has one project root: the project opened most recently.
- The editor's context menu places plugin actions only first or last.
