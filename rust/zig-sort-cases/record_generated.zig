// Records how Zig 0.17.1's std.sort.pdqContext (Zig's libc qsort) orders
// generated inputs: one line per case, `pattern n seed fnv`, where fnv is
// FNV-1a over the original positions (u32, little endian) in sorted order.
// rust/olaf/src/zig_sort.rs generates the same inputs and checks the hashes.
//
//   zig run rust/zig-sort-cases/record_generated.zig > rust/zig-sort-cases/generated.txt
const std = @import("std");

const Ctx = struct {
    keys: []i64,
    idx: []u32,
    pub fn lessThan(c: @This(), a: usize, b: usize) bool {
        return c.keys[a] < c.keys[b];
    }
    pub fn swap(c: @This(), a: usize, b: usize) void {
        std.mem.swap(i64, &c.keys[a], &c.keys[b]);
        std.mem.swap(u32, &c.idx[a], &c.idx[b]);
    }
};

fn next(x: *u64) u64 {
    x.* ^= x.* << 13;
    x.* ^= x.* >> 7;
    x.* ^= x.* << 17;
    return x.*;
}

/// Key i of pattern p (keep in step with keys() in zig_sort.rs).
fn key(p: u32, i: u64, n: u64, x: *u64) i64 {
    const r = next(x);
    const v: u64 = switch (p) {
        0 => r % 4,
        1 => r % (4 * n + 1),
        2 => i,
        3 => n - i,
        4 => (n - i) / 3,
        5 => i % 8,
        6 => @min(i, n - i),
        7 => if (r % 16 == 0) r % (n + 1) else i,
        8 => 7,
        9 => if (i % 2 == 0) i else n + i,
        10 => if (i % 7 == 3) n - i + 1 else n - i,
        11 => r % 2,
        12 => if (r % 3 == 0) 0 else i,
        13 => (n - i) / 2,
        14 => if (i % 5 == 0) n else n - i,
        else => unreachable,
    };
    return @intCast(v);
}

pub fn main(init: std.process.Init) !void {
    const gpa = init.gpa;
    var outbuf: [1 << 16]u8 = undefined;
    var w = std.Io.File.stdout().writer(init.io, &outbuf);
    const sizes = [_]u64{ 100, 127, 128, 200, 256, 500, 1000, 3000 };
    var n: u64 = 0;
    var extra: usize = 0;
    while (true) {
        for (0..15) |pi| {
            const p: u32 = @intCast(pi);
            for (1..5) |seed| {
                var x: u64 = 0x9E3779B97F4A7C15 ^ (seed * 1000003 + n * 31 + p);
                const keys = try gpa.alloc(i64, n);
                defer gpa.free(keys);
                const idx = try gpa.alloc(u32, n);
                defer gpa.free(idx);
                for (0..n) |i| {
                    keys[i] = key(p, i, n, &x);
                    idx[i] = @intCast(i);
                }
                std.sort.pdqContext(0, n, Ctx{ .keys = keys, .idx = idx });
                var h: u32 = 0x811c9dc5;
                for (idx) |v| {
                    for (std.mem.toBytes(v)) |b| h = (h ^ b) *% 0x01000193;
                }
                try w.interface.print("{d} {d} {d} {x}\n", .{ p, n, seed, h });
            }
        }
        if (n < 70) {
            n += 1;
        } else if (extra < sizes.len) {
            n = sizes[extra];
            extra += 1;
        } else break;
    }
    try w.interface.flush();
}
