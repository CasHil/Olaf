#!/usr/bin/env python3
"""Reuse cargo-mutants results between CI runs.

A mutant that the tests caught (or that did not build) stays caught as long
as neither the file it mutates nor the tests change. This script keeps such
outcomes in a small database (one line per mutant: the hash of the test
suite, the hash of the mutated file, the mutant's name) that CI carries from
run to run in the Actions cache.

    python3 rust/ci/mutants_cache.py restore DB
        Writes the still-valid entries of DB to rust/olaf/mutants.out/
        previously_caught.txt, which `cargo mutants --iterate` skips.
    python3 rust/ci/mutants_cache.py save DB MUTANTS_OUT...
        Adds the caught and unviable mutants of finished runs (their
        mutants.out folders) to DB, and drops entries that are no longer
        valid.

Missed mutants and timeouts are never stored: they run again every time.
"Tests" means every file that decides whether a test catches a mutant
outside the mutated file itself: rust/olaf/tests, the recorded cases and
fixtures, the build script and the manifests. Changing any of them, or the
toolchain, invalidates every stored result.
"""
import hashlib
import sys
from pathlib import Path

RUST = Path(__file__).resolve().parent.parent
CRATE = RUST / "olaf"


def digest(paths) -> str:
    h = hashlib.sha256()
    for p in sorted(paths):
        h.update(str(p.relative_to(RUST)).encode() + b"\0")
        h.update(p.read_bytes() + b"\0")
    return h.hexdigest()[:16]


def suite_hash() -> str:
    files = [p for p in (CRATE / "tests").rglob("*") if p.is_file()]
    for d in RUST.glob("*-cases"):
        files += [p for p in d.rglob("*") if p.is_file()]
    files += [p for p in (RUST / "fixtures").rglob("*") if p.is_file()]
    files += [p for p in (CRATE / n for n in ("build.rs", "Cargo.toml", "Cargo.lock",
                                               "rust-toolchain.toml", ".cargo/mutants.toml"))
              if p.is_file()]
    return digest(files)


def file_hash(name: str, cache: dict) -> str | None:
    path = name.split(":", 1)[0]
    if path not in cache:
        p = CRATE / path
        cache[path] = digest([p]) if p.is_file() else None
    return cache[path]


def valid_entries(db: Path, suite: str, files: dict) -> dict[str, str]:
    """name -> file hash, for the entries of `db` that still hold."""
    entries = {}
    if db.is_file():
        for line in db.read_text().splitlines():
            parts = line.split("\t")
            if len(parts) == 3 and parts[0] == suite and file_hash(parts[2], files) == parts[1]:
                entries[parts[2]] = parts[1]
    return entries


def main(argv: list[str]) -> int:
    if len(argv) < 2 or argv[0] not in ("restore", "save"):
        print(__doc__)
        return 2
    db = Path(argv[1])
    suite, files = suite_hash(), {}
    entries = valid_entries(db, suite, files)
    if argv[0] == "restore":
        out = CRATE / "mutants.out"
        out.mkdir(exist_ok=True)
        (out / "previously_caught.txt").write_text("".join(n + "\n" for n in sorted(entries)))
        print(f"{len(entries)} caught or unviable mutants reused from earlier runs")
        return 0
    added = 0
    for folder in map(Path, argv[2:]):
        for name in ("caught.txt", "unviable.txt"):
            p = folder / name
            if not p.is_file():
                continue
            for mutant in p.read_text().splitlines():
                h = file_hash(mutant, files)
                if mutant and h and mutant not in entries:
                    entries[mutant] = h
                    added += 1
    db.parent.mkdir(parents=True, exist_ok=True)
    db.write_text("".join(f"{suite}\t{h}\t{n}\n" for n, h in sorted(entries.items())))
    print(f"{len(entries)} results stored ({added} new)")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
