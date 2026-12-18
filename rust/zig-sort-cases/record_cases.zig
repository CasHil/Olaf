const std = @import("std");

const Ctx = struct {
    keys: []i32,
    idx: []u32,
    pub fn lessThan(c: @This(), a: usize, b: usize) bool {
        return c.keys[a] < c.keys[b];
    }
    pub fn swap(c: @This(), a: usize, b: usize) void {
        std.mem.swap(i32, &c.keys[a], &c.keys[b]);
        std.mem.swap(u32, &c.idx[a], &c.idx[b]);
    }
};

pub fn main(init: std.process.Init) !void {
    const gpa = init.gpa;
    const io = init.io;
    var inbuf: [1 << 16]u8 = undefined;
    var r = std.Io.File.stdin().reader(io, &inbuf);
    var outbuf: [1 << 16]u8 = undefined;
    var w = std.Io.File.stdout().writer(io, &outbuf);
    while (try r.interface.takeDelimiter('\n')) |line| {
        var it = std.mem.tokenizeScalar(u8, line, ' ');
        const kind = it.next().?;
        var keys: std.ArrayList(i32) = .empty;
        defer keys.deinit(gpa);
        var idx: std.ArrayList(u32) = .empty;
        defer idx.deinit(gpa);
        while (it.next()) |t| {
            try keys.append(gpa, try std.fmt.parseInt(i32, t, 10));
            try idx.append(gpa, @intCast(idx.items.len));
        }
        const c = Ctx{ .keys = keys.items, .idx = idx.items };
        if (std.mem.eql(u8, kind, "heap")) {
            std.sort.heapContext(0, keys.items.len, c);
        } else if (std.mem.eql(u8, kind, "heap3")) {
            // a heap sort of all but the first three items
            std.sort.heapContext(3, keys.items.len, c);
        } else std.sort.pdqContext(0, keys.items.len, c);
        try w.interface.print("{s}", .{kind});
        for (idx.items) |i| try w.interface.print(" {d}", .{i});
        try w.interface.print("\n", .{});
    }
    try w.interface.flush();
}
