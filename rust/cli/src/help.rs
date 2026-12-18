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

//! Command help (`olaf_cli_help.zig`): descriptions, usage lines and option
//! tables, word-wrapped to the terminal with hanging indents.

/// One documented option.
#[derive(Clone, Copy)]
pub struct Opt {
    pub name: &'static str,
    pub text: &'static str,
}

pub const DEFAULT_WIDTH: usize = 80;
#[cfg_attr(not(unix), allow(dead_code))]
const MAX_WIDTH: usize = 100;
#[cfg_attr(not(unix), allow(dead_code))]
const MIN_WIDTH: usize = 40;
const DESCRIPTION_INDENT: usize = 2;
const OPTION_INDENT: usize = 4;
const MAX_OPTION_COLUMN: usize = 28;

/// The column count of the terminal on standard output, clamped; 80 when
/// standard output is not a terminal.
pub fn terminal_width() -> usize {
    #[cfg(unix)]
    {
        // SAFETY: winsize is a plain C struct that ioctl fills.
        let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
        // SAFETY: TIOCGWINSZ writes a winsize to the pointer.
        let rc = unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut ws) };
        if rc != 0 || ws.ws_col == 0 {
            return DEFAULT_WIDTH;
        }
        (ws.ws_col as usize).clamp(MIN_WIDTH, MAX_WIDTH)
    }
    #[cfg(not(unix))]
    {
        DEFAULT_WIDTH
    }
}

/// A command entry of `olaf help`.
pub fn write_command(
    w: &mut String,
    name: &str,
    description: &str,
    usage: &str,
    options: &[Opt],
    width: usize,
) {
    w.push_str(name);
    w.push('\n');
    for line in description.split('\n') {
        w.push_str(&" ".repeat(DESCRIPTION_INDENT));
        write_wrapped(
            w,
            line,
            DESCRIPTION_INDENT,
            DESCRIPTION_INDENT,
            width,
            false,
        );
        w.push('\n');
    }
    w.push_str(&" ".repeat(DESCRIPTION_INDENT));
    write_usage(w, name, usage, DESCRIPTION_INDENT, width);
    write_options(w, options, width);
}

/// `olaf <name> <usage>`, continuation lines aligned after the name.
pub fn write_usage(w: &mut String, name: &str, usage: &str, col: usize, width: usize) {
    w.push_str("olaf ");
    w.push_str(name);
    let prefix = col + "olaf ".len() + name.len();
    if !usage.is_empty() {
        w.push(' ');
        let indent = if prefix < width / 2 {
            prefix + 1
        } else {
            col + 4
        };
        write_wrapped(w, usage, prefix + 1, indent, width, true);
    }
    w.push('\n');
}

fn write_options(w: &mut String, options: &[Opt], width: usize) {
    let longest = options
        .iter()
        .map(|o| o.name.len())
        .filter(|&n| n <= MAX_OPTION_COLUMN)
        .max()
        .unwrap_or(0);
    let text_col = OPTION_INDENT + longest + 2;
    for o in options {
        w.push_str(&" ".repeat(OPTION_INDENT));
        w.push_str(o.name);
        if o.name.len() > longest {
            w.push('\n');
            w.push_str(&" ".repeat(text_col));
        } else {
            w.push_str(&" ".repeat(text_col - OPTION_INDENT - o.name.len()));
        }
        write_wrapped(w, o.text, text_col, text_col, width, false);
        w.push('\n');
    }
}

fn write_wrapped(
    w: &mut String,
    text: &str,
    col_start: usize,
    indent: usize,
    width: usize,
    groups: bool,
) {
    let mut col = col_start;
    let mut first = true;
    let mut rest = text.trim_matches(' ');
    while !rest.is_empty() {
        let end = word_end(rest, groups);
        let word = &rest[..end];
        rest = rest[end..].trim_start_matches(' ');
        if !first && col + 1 + word.len() > width {
            w.push('\n');
            w.push_str(&" ".repeat(indent));
            col = indent;
        } else if !first {
            w.push(' ');
            col += 1;
        }
        w.push_str(word);
        col += word.len();
        first = false;
    }
}

fn word_end(s: &str, groups: bool) -> usize {
    let mut depth: usize = 0;
    for (i, ch) in s.bytes().enumerate() {
        match ch {
            b'[' | b'<' if groups => depth += 1,
            b']' | b'>' if groups => depth = depth.saturating_sub(1),
            b' ' if depth == 0 => return i,
            _ => {}
        }
    }
    s.len()
}
