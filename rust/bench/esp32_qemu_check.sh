#!/bin/bash
# Run the ESP32-C3 firmware in Espressif's QEMU and compare it with the host.
#
#   rust/bench/esp32_qemu_check.sh [track] [start_s] [duration_s]
#
# Builds the `selftest` firmware (the matcher's audio path, fed from audio
# compiled into the image instead of the microphone) for the ESP32-C3 with a
# reference made by olaf_mem from one corpus track, runs it in
# qemu-system-riscv32 and compares what it prints on the serial port with
# rust/nostd-check `listen` on the host for the same 16-bit input.
#
# Defaults: track drese-midi, excerpt from 4 s, 12 s long.
#
# Needs: bin/olaf_mem (make mem), the corpus (rust/bench/fetch_corpus.sh),
# the esp Rust toolchain (espup, used as `cargo +esp`), espflash, and
# Espressif's QEMU build (https://github.com/espressif/qemu/releases) on PATH
# or in $QEMU. The run takes a few minutes: QEMU emulates the CPU slowly.
#
# The classic ESP32 (Xtensa) image builds the same way, but Espressif's
# Xtensa QEMU faults in the floating-point code early on, so that chip is
# checked on a real board (see rust/esp32/README.md).
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
track=${1:-drese-midi}
start=${2:-4}
duration=${3:-12}
qemu=${QEMU:-qemu-system-riscv32}
fw="$root/rust/esp32/firmware"
work=$(mktemp -d)
trap 'rm -rf "$work"; [ -n "${pid:-}" ] && kill "$pid" 2> /dev/null' EXIT

raw="$here/corpus/raw/$track.raw"
[ -f "$raw" ] || { echo "missing $raw: run rust/bench/fetch_corpus.sh"; exit 2; }
(cd "$work" && HOME="$work" "$root/bin/olaf_mem" store "$raw" "$track" > "$work/ref.h" 2> /dev/null) ||
	{ echo "olaf_mem store failed: run make mem"; exit 2; }

# The same microphone-like level as esp32_check.sh: 1/40 of full scale.
python3 - "$raw" "$work/audio.s16" "$start" "$duration" <<'EOF'
import array, sys
a = array.array('f')
with open(sys.argv[1], 'rb') as f:
    a.frombytes(f.read())
start, length = int(sys.argv[3]) * 16000, int(sys.argv[4]) * 16000
s = array.array('h', (max(-32768, min(32767, round(x * 32768 / 40))) for x in a[start:start + length]))
with open(sys.argv[2], 'wb') as f:
    s.tofile(f)
EOF

OLAF_FP_REF_MEM="$work/ref.h" CARGO_TARGET_DIR="$work/host" \
	cargo build -q --release --manifest-path "$root/rust/nostd-check/Cargo.toml" || { echo "host build failed"; exit 2; }
"$work/host/release/olaf-nostd-check" listen < "$work/audio.s16" > "$work/host.out"

(cd "$fw" && OLAF_FP_REF_MEM="$work/ref.h" OLAF_SELFTEST_AUDIO="$work/audio.s16" CARGO_TARGET_DIR="$work/fw" \
	cargo +esp build -q --release --target riscv32imc-unknown-none-elf --no-default-features \
	--features esp32c3,selftest --bin selftest) || { echo "firmware build failed"; exit 2; }
espflash save-image --chip esp32c3 --merge --flash-size 4mb \
	"$work/fw/riscv32imc-unknown-none-elf/release/selftest" "$work/c3.bin" > /dev/null 2>&1 ||
	{ echo "espflash save-image failed"; exit 2; }

"$qemu" -nographic -machine esp32c3 -drive file="$work/c3.bin",if=mtd,format=raw \
	-serial file:"$work/serial.out" -monitor none > "$work/qemu.log" 2>&1 &
pid=$!
for _ in $(seq 1 360); do
	sleep 5
	grep -q "selftest done\|panicked\|PANIC" "$work/serial.out" 2> /dev/null && break
done
kill "$pid" 2> /dev/null
pid=

tr -d '\r' < "$work/serial.out" | sed -n '/\[OLAF\] selftest start/,/\[OLAF\] selftest done/p' |
	sed '1d;$d' > "$work/device.out"
grep -q "selftest done" "$work/serial.out" || { echo "QEMU run did not finish"; tail -20 "$work/serial.out"; exit 1; }
if cmp -s "$work/host.out" "$work/device.out"; then
	echo "esp32c3 in QEMU: identical to the host ($(grep -c '^[1-9]' "$work/host.out") match lines, $(wc -l < "$work/host.out") lines)"
else
	echo "esp32c3 in QEMU: DIFFERENT from the host"
	diff "$work/host.out" "$work/device.out" | head -20
	exit 1
fi
