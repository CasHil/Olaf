# Portable binary (olaf.com)

The Rust `olaf` as upstream ships its Zig CLI in [targets/ape](../../targets/ape):
one `olaf.com` that runs on Linux, macOS, Windows, FreeBSD, OpenBSD and
NetBSD. It is upstream's Cosmopolitan launcher, unchanged
(`targets/ape/launcher.c` and `package.py`), carrying a native build of
[rust/cli](../cli) for each system and CPU upstream carries:

| Payload | Rust target |
| --- | --- |
| linux-x86_64, linux-aarch64 | `*-unknown-linux-musl` (static) |
| macos-x86_64, macos-aarch64 | `*-apple-darwin` |
| windows-x86_64 | `x86_64-pc-windows-gnu` |
| freebsd-x86_64, freebsd-aarch64 | `*-unknown-freebsd` |
| openbsd-x86_64 | `x86_64-unknown-openbsd` |
| netbsd-x86_64 | `x86_64-unknown-netbsd` |

The launcher picks the payload for the running system, checks its SHA-256,
caches it in `~/.olaf-ape/` and runs it with `OLAF_APE_PATH` pointing at
`olaf.com`, exactly as upstream's does. See upstream's README for how the
launcher and the OpenBSD shell bootstrap work.

## Build

Needs Zig 0.17.1 and [cosmocc 4.0.2](https://cosmo.zip/pub/cosmocc/cosmocc-4.0.2.zip)
on PATH, and [cargo-zigbuild](https://github.com/rust-cross/cargo-zigbuild),
which compiles and links each target (Rust, FFmpeg, LMDB) with Zig's C
toolchain:

```bash
rustup target add x86_64-unknown-linux-musl aarch64-unknown-linux-musl \
  x86_64-apple-darwin aarch64-apple-darwin x86_64-pc-windows-gnu \
  x86_64-unknown-freebsd x86_64-unknown-netbsd
rustup component add rust-src   # aarch64 FreeBSD and OpenBSD build std from source
cargo install --locked cargo-zigbuild@0.25.0
rust/ape/build.sh out
HOME=/tmp/olaf-home out/olaf.com help
```

## Checks

- `rust/bench/ape_check.sh out/olaf.com [upstream olaf.com]`: the launcher
  checks of upstream's `smoke.sh` (one cached payload after parallel first
  runs, reuse, repair of a damaged cache, a configuration beside `olaf.com`,
  exit status 2 for an unknown command), the cached payload against the
  archive, every recorded CLI case (`rust/cli-cases`) through the launcher,
  and the payload list against upstream's.
- `rust/bench/ape_compare.sh out/olaf.com <upstream olaf.com> rust/fixtures`:
  the same session through both files on the machine at hand. CI runs it on
  Linux x86-64 and ARM64, macOS ARM64 and x86-64 and Windows, and runs
  upstream's OpenBSD 7.8 and 8.0 checks.

Upstream's `ape-core` (the C library and raw-audio CLI built by cosmocc) has
no Rust counterpart: Rust has no Cosmopolitan target. The raw-audio CLI of
this port is `olaf_rs` (rust/olaf).
