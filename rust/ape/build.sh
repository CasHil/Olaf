#!/bin/bash
# Build olaf.com, the portable Rust olaf: upstream's Cosmopolitan launcher
# (targets/ape) carrying a native build of rust/cli for each system and CPU
# upstream ships, in upstream's order.
#
#   rust/ape/build.sh <output folder>
#
# Needs Zig 0.17.1 and cosmocc 4.0.2 on PATH, cargo-zigbuild, and the Rust
# targets below (rustup target add ...; rust-src for the two built with
# -Zbuild-std, which Rust ships without a standard library).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
mkdir -p "$1"
out=$(cd "$1" && pwd)
cli="$root/rust/cli"

# name, Rust target, extra cargo flags
payloads=(
	"linux-x86_64 x86_64-unknown-linux-musl"
	"linux-aarch64 aarch64-unknown-linux-musl"
	"macos-x86_64 x86_64-apple-darwin"
	"macos-aarch64 aarch64-apple-darwin"
	"windows-x86_64 x86_64-pc-windows-gnu"
	"freebsd-x86_64 x86_64-unknown-freebsd"
	"freebsd-aarch64 aarch64-unknown-freebsd build-std"
	"openbsd-x86_64 x86_64-unknown-openbsd build-std"
	"netbsd-x86_64 x86_64-unknown-netbsd"
)
args=()
for entry in "${payloads[@]}"; do
	read -r name target std <<< "$entry"
	flags=()
	if [[ ${std:-} == build-std ]]; then
		flags=(-Zbuild-std=std,panic_abort)
		export RUSTC_BOOTSTRAP=1
	fi
	(cd "$cli" && cargo zigbuild --release --locked --target "$target" "${flags[@]}")
	unset RUSTC_BOOTSTRAP
	exe="$cli/target/$target/release/olaf"
	[[ $target == *windows* ]] && exe+=.exe
	args+=("$name" "$exe")
done

python3 "$root/targets/ape/package.py" "$(command -v zig)" "$root/targets/ape/launcher.c" \
	"$root/targets/ape/digest.zig" "$out/olaf.com" "${args[@]}"
echo "$out/olaf.com"
