"""Turn hyperfine JSON from bench.sh into results/summary.md."""
import json
import pathlib
import sys

res = pathlib.Path(sys.argv[1])
env = dict(l.split("=", 1) for l in (res / "env.txt").read_text().splitlines() if "=" in l)

WORKLOADS = [
    ("print", "Extract fingerprints of every track, no index (`print`, 1 process; Rust with `--threads 1`)"),
    ("print-parallel", "Same, with Rust on all cores (its default); C has no parallel mode"),
    ("store", "Build a fresh index of every track (`store`, 1 process; Rust with `--threads 1`)"),
    ("store-parallel", "Same, with Rust fingerprinting files on all cores (its default); C has no parallel mode"),
    ("query-batch", "Query 16 excerpts of 20 s against the index (`query`, 1 process; Rust with `--threads 1`)"),
    ("query-batch-parallel", "Same, with Rust on all cores (its default)"),
    ("query-single", "Query one 20 s excerpt (`query`, startup + LMDB open dominate)"),
    ("stats", "Index statistics (`stats`, startup + LMDB scan)"),
]


def stat(r, key):
    return r["summary"][key]


rows = []
for name, what in WORKLOADS:
    f = res / f"{name}.json"
    if not f.exists():
        continue
    by = {r["name"]: r for r in json.loads(f.read_text())["results"]}
    c, rs = by["C"], by["Rust"]
    cw, rw = stat(c, "time_wall_clock"), stat(rs, "time_wall_clock")
    cm, rm = stat(c, "memory_peak_resident"), stat(rs, "memory_peak_resident")
    ratio = rw["mean"] / cw["mean"]
    rows.append(
        f"| {name} | {cw['mean']*1e3:.1f} ± {cw['stddev']*1e3:.1f} | "
        f"{rw['mean']*1e3:.1f} ± {rw['stddev']*1e3:.1f} | {ratio:.3f}x | "
        f"{cm['max']/2**20:.1f} | {rm['max']/2**20:.1f} | {cw['count']} |"
    )

secs = int(env["corpus_seconds"])
out = [
    "# Olaf: C (olaf_c) vs Rust (olaf_rs)",
    "",
    f"Corpus: {env['corpus_tracks']} tracks, {secs // 60} min {secs % 60} s of audio "
    "(librosa/data examples, 16 kHz mono f32).",
    f"Rust binary: {env.get('rust_build', 'default release build')}.",
    f"Machine: {env['cpu']}, {env.get('cores', '?')} cores. {env['cc']}. {env['rustc']}.",
    "",
    "Wall time in ms, mean ± standard deviation. Ratio is Rust / C: below 1 means Rust is faster.",
    "",
    "| workload | C ms | Rust ms | ratio | C peak RSS MiB | Rust peak RSS MiB | runs |",
    "|---|---:|---:|---:|---:|---:|---:|",
    *rows,
    "",
    "| binary | C | Rust |",
    "|---|---:|---:|",
    f"| size as built | {int(env['c_binary_bytes'])//1024} KiB | {int(env['rust_binary_bytes'])//1024} KiB |",
    f"| size stripped | {int(env['c_stripped_bytes'])//1024} KiB | {int(env['rust_stripped_bytes'])//1024} KiB |",
    "",
    "Workloads:",
    "",
    *[f"- **{n}**: {w}" for n, w in WORKLOADS],
    "",
]
(res / "summary.md").write_text("\n".join(out))
print("\n".join(out))
