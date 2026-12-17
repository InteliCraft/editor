# Debugger and external tools

Intelicraft debugs through the Debug Adapter Protocol (DAP). It does not
ship the adapters: `cargo xtask setup-tools` installs pinned,
sha256-checked releases into `.cache/tools/<name>/<version>` (with a
`current` link), and release builds install the same versions into the
user's data directory on request.

| Tool | Version | Licence | Debugs |
|---|---|---|---|
| CodeLLDB (`codelldb`) | 1.12.3 | MIT (bundles LLVM lldb, Apache-2.0 WITH LLVM-exception) | Rust (and C/C++) |
| vscode-js-debug (`js-debug`) | 1.151.0 | MIT | Node.js, Deno |
| Bun for VS Code (`bun-vscode`) | 0.0.32 | MIT | Bun |

```sh
cargo xtask setup-tools            # all of them
cargo xtask setup-tools codelldb   # one
```

## Notes

- CodeLLDB runs as `extension/adapter/codelldb` over stdio and loads
  rustc's LLDB formatters from the active toolchain's sysroot by itself,
  so `Vec`, `String` and `HashMap` show their contents.
- js-debug runs as `node js-debug/src/dapDebugServer.js <port>`: a TCP
  DAP server that starts child sessions with the `startDebugging` reverse
  request. Deno is debugged through it with `runtimeExecutable: "deno"`
  and `--inspect-wait`.
- Bun speaks the WebKit inspector protocol, which js-debug cannot drive.
  Its adapter is bundled inside the extension's `dist/extension.js`, so
  Intelicraft runs it through a small host script under `bun`.
