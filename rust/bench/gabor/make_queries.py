"""Cut query clips from raw f32 16 kHz files: a plain excerpt, and the same
excerpt played 4% faster (time and pitch scaled, linear interpolation)."""
import struct
import sys

src, out_dir = sys.argv[1], sys.argv[2]
name = src.rsplit("/", 1)[-1][:-4]
data = open(src, "rb").read()
n = len(data) // 4
x = struct.unpack("<%df" % n, data[: n * 4])
start, length = min(160000, n // 3), 15 * 16000
clip = x[start : start + length]
open(f"{out_dir}/{name}.clip.raw", "wb").write(struct.pack("<%df" % len(clip), *clip))
fast = []
pos = 0.0
while pos + 1 < len(clip):
    i = int(pos)
    f = pos - i
    fast.append(clip[i] * (1 - f) + clip[i + 1] * f)
    pos += 1.04
open(f"{out_dir}/{name}.fast.raw", "wb").write(struct.pack("<%df" % len(fast), *fast))
