"""Write edge-case raw audio (f32 LE, 16 kHz mono) to the folder in argv[1]."""
import math
import pathlib
import random
import struct
import sys

out = pathlib.Path(sys.argv[1])
out.mkdir(parents=True, exist_ok=True)
rng = random.Random(1234)
N = 16000 * 8
music = sorted(pathlib.Path(sys.argv[2]).glob("*.raw"))[0] if len(sys.argv) > 2 else None


def write(name, samples):
    (out / f"{name}.raw").write_bytes(struct.pack(f"<{len(samples)}f", *samples))


def tones(n, scale=0.3):
    return [scale * (math.sin(i * 0.05) + 0.5 * math.sin(i * 0.31 + 1) + 0.2 * rng.uniform(-1, 1)) for i in range(n)]


base = tones(N)
write("silence", [0.0] * N)
write("negative-zero", [-0.0] * N)
write("noise", [rng.uniform(-1, 1) for _ in range(N)])
write("tones", base)
write("huge", [s * 1e18 for s in base])
write("overflow", [s * 3e19 for s in base])  # power overflows to +inf
write("tiny", [s * 1e-30 for s in base])
write("denormal", [s * 1e-40 for s in base])
write("clipped", [max(-1.0, min(1.0, s * 50)) for s in base])
for name, bad in (("nan", math.nan), ("inf", math.inf), ("neg-inf", -math.inf)):
    s = list(base)
    for i in range(1000, N, 7919):
        s[i] = bad
    write(name, s)
    s = list(base)
    s[N // 2] = bad
    write(f"single-{name}", s)
for n in (1, 127, 128, 1023, 1024, 1025, 5000, 16000 + 77):
    write(f"short-{n}", base[:n])
if music:
    data = music.read_bytes()
    (out / "music-odd-length.raw").write_bytes(data[: (len(data) // 4 - 37) * 4])
