// olaf-rs: a Rust port of Olaf, Overly Lightweight Acoustic Fingerprinting
// Olaf: Copyright (C) 2019-2025  Joren Six
// Rust port: Copyright (C) 2026  the olaf-rs contributors
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU Affero General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU Affero General Public License for more details.
//
// You should have received a copy of the GNU Affero General Public License
// along with this program.  If not, see <https://www.gnu.org/licenses/>.

//! zigzag's frame renderer (`terminal/frame.zig`, diff mode): a frame
//! rewrites only the rows that changed since the last one, unless the
//! screen cannot be trusted (first frame, resize, suspend) or a row does
//! not map onto one terminal row or leaves a style open; then every row
//! is rewritten.

use super::width::width;
use std::fmt::Write as _;

#[derive(Default)]
pub struct Renderer {
    previous: Option<String>,
    last_line_count: usize,
    dirty_flag: bool,
    started: bool,
}

impl Renderer {
    /// Repaint everything next time, even an unchanged view.
    pub fn invalidate(&mut self) {
        self.dirty_flag = true;
    }

    fn dirty(&self) -> bool {
        self.dirty_flag || !self.started
    }

    /// The bytes that bring the screen from the last frame to `view` on a
    /// `cols` x `rows` terminal; `None` when nothing changed.
    pub fn render(&mut self, view: &str, cols: u16, rows: u16) -> Option<String> {
        if !self.dirty() && self.previous.as_deref() == Some(view) {
            return None;
        }
        let (addressable, styles_closed) = scan(view, cols, rows);
        let use_diff = !self.dirty()
            && self.previous.as_ref().is_some_and(|p| !p.is_empty())
            && addressable
            && styles_closed;
        let mut out = String::from("\x1b[?2026h");
        let count = if use_diff {
            self.write_diff(&mut out, view, cols, rows)
        } else {
            self.write_full(&mut out, view, cols, rows)
        };
        out.push_str("\x1b[?2026l");
        self.last_line_count = count;
        self.previous = Some(view.to_owned());
        self.started = true;
        self.dirty_flag = !addressable || !styles_closed;
        Some(out)
    }

    fn write_full(&self, out: &mut String, view: &str, cols: u16, rows: u16) -> usize {
        let max_row = addressable_rows(rows);
        let mut count = 0;
        for line in view.split('\n') {
            if count < max_row {
                let _ = write!(out, "\x1b[{};1H{line}", count + 1);
                if !fills_row(line, cols) {
                    out.push_str("\x1b[K");
                }
            }
            count += 1;
        }
        for row in count..self.last_line_count.min(max_row) {
            let _ = write!(out, "\x1b[{};1H\x1b[2K", row + 1);
        }
        count
    }

    fn write_diff(&self, out: &mut String, view: &str, cols: u16, rows: u16) -> usize {
        let previous = self.previous.as_deref().unwrap_or_default();
        let mut old = previous.split('\n');
        let mut count = 0;
        let mut last = "";
        for line in view.split('\n') {
            let row = count;
            count += 1;
            last = line;
            if old.next() == Some(line) {
                continue;
            }
            let _ = write!(out, "\x1b[{};1H{line}", row + 1);
            if !fills_row(line, cols) {
                out.push_str("\x1b[K");
            }
        }
        let mut row = count;
        while row < self.last_line_count && row < addressable_rows(rows) {
            let _ = write!(out, "\x1b[{};1H\x1b[2K", row + 1);
            row += 1;
        }
        if row == count {
            let col = width(last).min(usize::from(cols));
            let _ = write!(out, "\x1b[{};{}H", count.saturating_sub(1) + 1, col + 1);
        }
        count
    }
}

fn addressable_rows(rows: u16) -> usize {
    if rows > 0 {
        usize::from(rows)
    } else {
        usize::from(u16::MAX)
    }
}

/// Whether `line` ends exactly at the right edge (then `ESC[K` would wipe
/// the wrapped cursor's row).
fn fills_row(line: &str, cols: u16) -> bool {
    if cols == 0 {
        return false;
    }
    let w = width(line);
    w > 0 && w.is_multiple_of(usize::from(cols))
}

/// Whether every line fits on its row, and whether every line closes the
/// styles it opens.
fn scan(view: &str, cols: u16, rows: u16) -> (bool, bool) {
    let mut addressable = cols > 0 && rows > 0;
    let mut closed = true;
    for (i, line) in view.split('\n').enumerate() {
        if addressable && (i + 1 > usize::from(rows) || width(line) > usize::from(cols)) {
            addressable = false;
        }
        if closed && leaves_style_open(line.as_bytes()) {
            closed = false;
        }
        if !addressable && !closed {
            break;
        }
    }
    (addressable, closed)
}

const FG: u16 = 1;
const BG: u16 = 1 << 1;
const UNDERLINE_COLOR: u16 = 1 << 2;
const BOLD_DIM: u16 = 1 << 3;
const ITALIC: u16 = 1 << 4;
const UNDERLINE: u16 = 1 << 5;
const BLINK: u16 = 1 << 6;
const REVERSE: u16 = 1 << 7;
const HIDDEN: u16 = 1 << 8;
const STRIKE: u16 = 1 << 9;
const OTHER: u16 = 1 << 10;

/// Whether `line` ends with an SGR attribute or a hyperlink in effect.
fn leaves_style_open(line: &[u8]) -> bool {
    let mut active = 0;
    let mut link_open = false;
    let mut i = 0;
    while i < line.len() {
        if line[i] != 0x1b || i + 1 >= line.len() {
            i += 1;
            continue;
        }
        match line[i + 1] {
            b'[' => {
                let start = i + 2;
                let mut end = start;
                while end < line.len() && (0x20..=0x3f).contains(&line[end]) {
                    end += 1;
                }
                if end >= line.len() {
                    break;
                }
                if line[end] == b'm' {
                    active = apply_sgr(&line[start..end], active);
                }
                i = end + 1;
            }
            b']' => {
                let start = i + 2;
                let mut end = start;
                while end < line.len() && line[end] != 0x07 && line[end] != 0x1b {
                    end += 1;
                }
                let payload = &line[start..end];
                if payload.starts_with(b"8;") {
                    let uri_start = payload[2..]
                        .iter()
                        .position(|&c| c == b';')
                        .map_or(payload.len().saturating_sub(1), |p| p + 2)
                        + 1;
                    link_open = uri_start < payload.len();
                }
                i = if end >= line.len() {
                    line.len()
                } else if line[end] == 0x07 {
                    end + 1
                } else {
                    end + 2
                };
            }
            _ => i += 2,
        }
    }
    active != 0 || link_open
}

/// Folds one `CSI ... m` into the attribute set.
fn apply_sgr(params: &[u8], current: u16) -> u16 {
    if params.is_empty() {
        return 0;
    }
    let mut state = current;
    let mut it = params.split(|&c| c == b';');
    while let Some(param) = it.next() {
        let colon = param.iter().position(|&c| c == b':');
        let head = colon.map_or(param, |c| &param[..c]);
        let Some(code) = std::str::from_utf8(head)
            .ok()
            .and_then(|s| s.parse::<u16>().ok())
        else {
            state |= OTHER;
            continue;
        };
        match code {
            0 => state = 0,
            1 | 2 => state |= BOLD_DIM,
            3 => state |= ITALIC,
            4 | 21 => state |= UNDERLINE,
            5 | 6 => state |= BLINK,
            7 => state |= REVERSE,
            8 => state |= HIDDEN,
            9 => state |= STRIKE,
            22 => state &= !BOLD_DIM,
            23 => state &= !ITALIC,
            24 => state &= !UNDERLINE,
            25 => state &= !BLINK,
            27 => state &= !REVERSE,
            28 => state &= !HIDDEN,
            29 => state &= !STRIKE,
            30..=37 | 90..=97 => state |= FG,
            39 => state &= !FG,
            40..=47 | 100..=107 => state |= BG,
            49 => state &= !BG,
            59 => state &= !UNDERLINE_COLOR,
            38 | 48 | 58 => {
                state |= match code {
                    38 => FG,
                    48 => BG,
                    _ => UNDERLINE_COLOR,
                };
                if colon.is_some() {
                    continue;
                }
                let Some(kind) = it.next() else {
                    break;
                };
                let args = match kind {
                    b"2" => 3,
                    b"5" => 1,
                    _ => 0,
                };
                for _ in 0..args {
                    if it.next().is_none() {
                        break;
                    }
                }
            }
            _ => state |= OTHER,
        }
    }
    state
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn styles_left_open_like_zigzag() {
        for closed in [
            "",
            "just text",
            "\x1b[31mred\x1b[0m",
            "\x1b[1;4;31mfancy\x1b[m tail",
            "\x1b[38;2;255;0;0mred\x1b[0m",
            "\x1b[1mbold\x1b[22m",
            "\x1b[31mred\x1b[39m",
            "\x1b[41mbg\x1b[49m",
            "\x1b[2Ktext",
            "\x1b[10;5Htext",
            "\x1b]8;;https://example.com\x07link\x1b]8;;\x07",
        ] {
            assert!(!leaves_style_open(closed.as_bytes()), "{closed:?}");
        }
        for open in [
            "\x1b[31mred",
            "\x1b[41mbackground",
            "\x1b[1mbold\x1b[0m\x1b[4munderline",
            "\x1b[38;2;255;0;0mred",
            "\x1b[48;5;0mblack background",
            "\x1b[38:2::255:0:0mcolon form",
            "\x1b[1;31mboth\x1b[22m",
            "\x1b]8;;https://example.com\x07link text",
            "\x1b[3m\x1b[5m\x1b[7m\x1b[8m\x1b[9m\x1b[21m\x1b[58;5;1m\x1b[99m",
            "\x1b[;1m",
        ] {
            assert!(leaves_style_open(open.as_bytes()), "{open:?}");
        }
        assert!(!leaves_style_open(
            b"\x1b[3;5;7;8;9;4m\x1b[23;25;27;28;29;24m\x1b[58;2;1;2;3m\x1b[59m\x1b[48:5:1m\x1b[49m\x1b[100m\x1b[49m\x1b[97m\x1b[39m\x1b[38;9m\x1b[39m\x1b[38"
        ));
    }

    #[test]
    fn frames_rewrite_changed_rows_only() {
        let mut r = Renderer::default();
        assert_eq!(
            r.render("ab\ncd", 4, 3).unwrap(),
            "\x1b[?2026h\x1b[1;1Hab\x1b[K\x1b[2;1Hcd\x1b[K\x1b[?2026l"
        );
        assert_eq!(r.render("ab\ncd", 4, 3), None);
        assert_eq!(
            r.render("ab\nxyzw", 4, 3).unwrap(),
            "\x1b[?2026h\x1b[2;1Hxyzw\x1b[2;5H\x1b[?2026l"
        );
        assert_eq!(
            r.render("ab", 4, 3).unwrap(),
            "\x1b[?2026h\x1b[2;1H\x1b[2K\x1b[?2026l"
        );
        r.invalidate();
        assert_eq!(
            r.render("ab", 4, 3).unwrap(),
            "\x1b[?2026h\x1b[1;1Hab\x1b[K\x1b[?2026l"
        );
        // Too wide: full repaints until it fits again.
        assert_eq!(
            r.render("abcdef\n1\n2\n3", 4, 3).unwrap(),
            "\x1b[?2026h\x1b[1;1Habcdef\x1b[K\x1b[2;1H1\x1b[K\x1b[3;1H2\x1b[K\x1b[?2026l"
        );
        assert_eq!(
            r.render("abcdef\n1\n2\n3", 4, 3).unwrap(),
            "\x1b[?2026h\x1b[1;1Habcdef\x1b[K\x1b[2;1H1\x1b[K\x1b[3;1H2\x1b[K\x1b[?2026l"
        );
        assert_eq!(
            r.render("\x1b[1mx", 4, 0).unwrap(),
            "\x1b[?2026h\x1b[1;1H\x1b[1mx\x1b[K\x1b[2;1H\x1b[2K\x1b[3;1H\x1b[2K\x1b[4;1H\x1b[2K\x1b[?2026l"
        );
        assert!(r.render("\x1b[1mx", 0, 0).is_some());
    }
}
