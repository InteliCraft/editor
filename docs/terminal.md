# Terminal

Intelicraft's terminal emulator is Ghostty's **libghostty-vt** (MIT), used
through the `ghostty-vt` crate (Apache-2.0). It parses the VT stream, keeps
the screen, scrollback and modes, encodes keys and mouse input, and reports
effects (title, bell, clipboard, replies to the pty) as events.

## Building

Linux and macOS have no prebuilt libghostty-vt, so `ghostty-vt-sys` builds
it from the sha256-pinned source release with **Zig 0.17.x**. Install the
pinned Zig once per checkout:

```sh
cargo xtask setup-zig
```

It downloads Zig 0.17.1 from ziglang.org into `.cache/zig/`, checks it
against the sha256 in `xtask/src/setup_zig.rs`, and `.cargo/config.toml`
points `ZIG` at it. Without it, building any crate that depends on
`terminal` (including the app) fails with "ghostty-vt-sys needs Zig
0.17.x". The first build of libghostty-vt takes a few minutes; Cargo caches
it afterwards. Zig is only a build tool: nothing of it ships.

Windows links the prebuilt library from the release and needs no Zig.

## Threading

libghostty-vt is not thread-safe and its handles are `!Send`. Every
terminal lives on its own engine thread, which owns the pty reader and the
`Terminal`; the UI talks to it through channels and receives render
snapshots.
