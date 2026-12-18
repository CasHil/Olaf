# olaf-rs changelog

Releases of the Rust port. Tags are `olaf-rs-v<version>`; upstream Olaf's
own `v*` tags and CHANGELOG.md are left alone.

## 0.1.0

First release. A Rust port of all of upstream Olaf as of commit `a2238e7`
(4.1.2), checked byte for byte against the original builds
(see [PARITY.md](https://github.com/CasHil/olaf-rs/blob/master/rust/PARITY.md)):

- `olaf`, the desktop CLI: every command (store, query, print, has, delete,
  dedup, stats, cache, store_cached, clear, config, to_raw, to_wav), all five
  presets including the Gabor ones, the REST server and load balancer with
  http and https, the web pages and the terminal browser. Audio is decoded by
  the same vendored FFmpeg.
- `olaf_rs` and `olaf_mem`, drop-ins for `olaf_c` and `make mem`.
- `olaf.wasm` and the offline inspector module, with the same exports.
- ESP32 and ESP32-C3 firmware (matcher and Wi-Fi microphone). The classic
  ESP32 and Wi-Fi builds are not yet tested on a real board.
- `libolaf.so` for the Python wrapper.
- The Docker image layout and the portable `olaf.com`.

Assets: `olaf_cli-cosmopolitan.tar.gz` (`olaf.com`, for Linux, macOS,
Windows and the BSDs, with the licences), `olaf_cli-openbsd-x86_64.tar.gz`,
`olaf.wasm` and `olaf_inspector.wasm`.
