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

//! What zigzag asks the terminal at start-up: how it measures wide
//! characters (DEC mode 2027, Kitty text sizing, known terminals) and which
//! image protocols it speaks. The UI draws no images, but the queries and
//! their waits are part of what the terminal sees. Replies are parsed like
//! zigzag does, so a query ends as soon as its answer arrives.

use std::time::{Duration, Instant};

/// Terminal identity from the environment (zigzag's `Environment`).
#[derive(Clone, Debug, Default)]
pub struct Env {
    pub term: String,
    pub term_program: String,
    pub lc_terminal: String,
    pub term_features: String,
    pub tmux: bool,
    pub zellij: bool,
    pub kitty_window: bool,
    /// `ZZ_UNICODE_WIDTH`: Some(true) unicode, Some(false) legacy.
    pub unicode_override: Option<bool>,
}

impl Env {
    pub fn from_process() -> Env {
        let get = |name: &str| {
            std::env::var_os(name)
                .map(|v| v.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        let present = |name: &str| !get(name).is_empty();
        let over = get("ZZ_UNICODE_WIDTH");
        Env {
            term: get("TERM"),
            term_program: get("TERM_PROGRAM"),
            lc_terminal: get("LC_TERMINAL"),
            term_features: get("TERM_FEATURES"),
            tmux: present("TMUX"),
            zellij: present("ZELLIJ"),
            kitty_window: present("KITTY_WINDOW_ID"),
            unicode_override: if over.eq_ignore_ascii_case("unicode") {
                Some(true)
            } else if over.eq_ignore_ascii_case("legacy") {
                Some(false)
            } else {
                None
            },
        }
    }

    fn term_contains(&self, needle: &str) -> bool {
        self.term.contains(needle)
    }

    fn program_is(&self, name: &str) -> bool {
        self.term_program.eq_ignore_ascii_case(name)
    }

    pub fn in_multiplexer(&self) -> bool {
        self.tmux || self.zellij || self.term_contains("screen")
    }

    pub fn known_unicode_width(&self) -> bool {
        self.program_is("WezTerm")
            || self.program_is("iTerm.app")
            || self.term_contains("wezterm")
            || self.term_contains("ghostty")
    }

    pub fn kitty(&self) -> bool {
        self.kitty_window || self.term_contains("kitty")
    }

    fn kitty_graphics(&self) -> bool {
        self.kitty()
            || self.term_contains("ghostty")
            || self.program_is("ghostty")
            || self.term_contains("wezterm")
            || self.program_is("WezTerm")
    }

    fn iterm2(&self) -> bool {
        self.program_is("iTerm.app") || self.lc_terminal.eq_ignore_ascii_case("iTerm2")
    }

    fn sixel(&self) -> bool {
        ["sixel", "mlterm", "yaft", "contour"]
            .iter()
            .any(|t| self.term_contains(t))
    }
}

/// The terminal side the probes talk to.
pub trait Io {
    fn write(&mut self, bytes: &[u8]);
    /// Input that arrives within `timeout_ms` (0: only what is waiting).
    fn read(&mut self, timeout_ms: i32) -> Vec<u8>;
    fn is_tty(&self) -> bool;
}

/// Outcome of the start-up probes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Caps {
    pub mode_2027: bool,
    /// Unicode (true) or legacy wcwidth (false) character widths.
    pub unicode: bool,
}

fn drain(io: &mut dyn Io) {
    while !io.read(0).is_empty() {}
}

/// Writes `query` and reads replies for up to `deadline_ms` (in reads of
/// `step_ms`) until `parse` recognizes one.
fn ask<T>(
    io: &mut dyn Io,
    query: &[u8],
    deadline_ms: u64,
    step_ms: i32,
    parse: impl Fn(&[u8]) -> Option<T>,
    cap: usize,
) -> Option<T> {
    io.write(query);
    let start = Instant::now();
    let mut got = Vec::new();
    while start.elapsed() < Duration::from_millis(deadline_ms) {
        let chunk = io.read(step_ms);
        if chunk.is_empty() {
            continue;
        }
        let room = cap - got.len();
        got.extend_from_slice(&chunk[..chunk.len().min(room)]);
        if let Some(v) = parse(&got) {
            return Some(v);
        }
    }
    None
}

fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    hay.get(from..)?
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|p| p + from)
}

fn digits(b: &[u8], mut i: usize) -> usize {
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    i
}

/// `ESC[?2027;<n>$y`: supported when n is not 0.
pub fn parse_2027(b: &[u8]) -> Option<bool> {
    let prefix = b"\x1b[?2027;";
    let mut from = 0;
    while let Some(start) = find(b, prefix, from) {
        let i = start + prefix.len();
        let end = digits(b, i);
        if end > i && end + 1 < b.len() && b[end] == b'$' && b[end + 1] == b'y' {
            return Some(b[i..end].iter().any(|&d| d != b'0'));
        }
        from = start + 1;
    }
    None
}

/// The columns of the first two cursor position reports.
pub fn parse_two_cpr(b: &[u8]) -> Option<(usize, usize)> {
    let mut found = Vec::new();
    let mut idx = 0;
    while found.len() < 2 {
        let Some(esc) = find(b, b"\x1b[", idx) else {
            break;
        };
        let mut i = digits(b, esc + 2);
        if i >= b.len() || b[i] != b';' {
            idx = esc + 1;
            continue;
        }
        i += 1;
        let col_start = i;
        i = digits(b, i);
        if i >= b.len() || b[i] != b'R' || col_start == i {
            idx = esc + 1;
            continue;
        }
        match std::str::from_utf8(&b[col_start..i])
            .ok()
            .and_then(|s| s.parse().ok())
        {
            Some(col) => found.push(col),
            None => {
                idx = esc + 1;
                continue;
            }
        }
        idx = i + 1;
    }
    (found.len() == 2).then(|| (found[0], found[1]))
}

/// The reply to the Kitty graphics probe with id 9931: OK or not.
pub fn parse_kitty_graphics(b: &[u8]) -> Option<bool> {
    let mut from = 0;
    loop {
        let start = find(b, b"\x1b_G", from)?;
        let content = start + 3;
        let semi = content + b.get(content..)?.iter().position(|&c| c == b';')?;
        let st = find(b, b"\x1b\\", semi + 1)?;
        if b[content..semi]
            .split(|&c| c == b',')
            .any(|p| p == b"i=9931")
        {
            return Some(b[semi + 1..st].starts_with(b"OK"));
        }
        from = st + 2;
    }
}

/// Whether a feature list such as "T3LrMSc7UUw9Sx" has `code`.
pub fn features_contain(features: &[u8], code: &[u8]) -> bool {
    let mut i = 0;
    while i < features.len() {
        if !features[i].is_ascii_uppercase() {
            i += 1;
            continue;
        }
        let mut j = i + 1;
        while j < features.len() && features[j].is_ascii_lowercase() {
            j += 1;
        }
        if &features[i..j] == code {
            return true;
        }
        i = digits(features, j);
    }
    false
}

/// iTerm2's capability reply: whether it lists sixel.
pub fn parse_iterm2_sixel(b: &[u8]) -> Option<bool> {
    let prefix = b"\x1b]1337;Capabilities=";
    let start = find(b, prefix, 0)? + prefix.len();
    let end = (start..b.len())
        .find(|&i| b[i] == 0x07 || (b[i] == 0x1b && b.get(i + 1) == Some(&b'\\')))?;
    Some(features_contain(&b[start..end], b"Sx"))
}

/// Primary device attributes (`ESC[?62;4c`): the parameter text.
pub fn parse_da1(b: &[u8]) -> Option<Vec<u8>> {
    let mut from = 0;
    while let Some(start) = find(b, b"\x1b[", from) {
        let mut i = start + 2;
        if i < b.len() && b[i] == b'?' {
            i += 1;
        }
        let params = i;
        while i < b.len() && (b[i].is_ascii_digit() || b[i] == b';') {
            i += 1;
        }
        if i >= b.len() {
            return None;
        }
        if b[i] == b'c' && i > params {
            return Some(b[params..i].to_vec());
        }
        from = start + 1;
    }
    None
}

/// zigzag's `detectUnicodeWidthCapabilities` and `detectImageCapabilities`,
/// run after the screen modes are set.
pub fn detect(io: &mut dyn Io, env: &Env) -> Caps {
    let mut caps = Caps::default();
    let mut text_sizing = false;
    if env.kitty() {
        let probe = b"\r\x1b[6n\x1b]66;w=2; \x07\x1b[6n";
        text_sizing = ask(io, probe, 250, 40, parse_two_cpr, 512)
            .is_some_and(|(first, second)| second == first + 2);
    }
    if !io.is_tty() {
        return caps;
    }
    // zigzag does not ask Windows consoles about mode 2027.
    caps.mode_2027 =
        !cfg!(windows) && ask(io, b"\x1b[?2027$p", 250, 40, parse_2027, 512).unwrap_or(false);
    if caps.mode_2027 {
        io.write(b"\x1b[?2027h");
    }
    caps.unicode =
        !env.in_multiplexer() && (caps.mode_2027 || text_sizing || env.known_unicode_width());

    let features = env.term_features.as_bytes();
    let iterm = env.iterm2() || env.program_is("WezTerm");
    let mut sixel = env.sixel() || features_contain(features, b"Sx");
    if env.kitty_graphics() {
        drain(io);
        ask(
            io,
            b"\x1b_Ga=q,i=9931,s=1,v=1,t=d,f=24;AAAA\x1b\\",
            500,
            30,
            parse_kitty_graphics,
            1024,
        );
    }
    if iterm || !features.is_empty() {
        drain(io);
        if let Some(sx) = ask(
            io,
            b"\x1b]1337;Capabilities\x07",
            180,
            30,
            parse_iterm2_sixel,
            2048,
        ) {
            sixel = sixel || sx;
        }
    }
    if !sixel {
        drain(io);
        ask(io, b"\x1b[c", 120, 25, parse_da1, 1024);
    }
    caps
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replies_parse_like_zigzag() {
        assert_eq!(parse_2027(b"\x1b[?2027;2$y"), Some(true));
        assert_eq!(parse_2027(b"junk\x1b[?2027;00$y"), Some(false));
        assert_eq!(parse_2027(b"\x1b[?2027;$y\x1b[?2027;1$"), None);
        assert_eq!(parse_2027(b"\x1b[?2027;1x\x1b[?2027;3$y"), Some(true));
        assert_eq!(parse_two_cpr(b"\x1b[5;1R\x1b[5;3R"), Some((1, 3)));
        assert_eq!(
            parse_two_cpr(b"\x1b[?1;2c\x1b[5R\x1b[;7R\x1b[5;1R"),
            Some((7, 1))
        );
        assert_eq!(
            parse_two_cpr(b"\x1b[5;R\x1b[5;9Rx\x1b[5;10R"),
            Some((9, 10))
        );
        assert_eq!(
            parse_kitty_graphics(b"\x1b_Gi=99312;OK\x1b\\\x1b_Gi=9931;ENOENT\x1b\\"),
            Some(false)
        );
        assert_eq!(
            parse_kitty_graphics(b"\x1b_Ga=q,i=9931;OK\x1b\\"),
            Some(true)
        );
        assert_eq!(parse_kitty_graphics(b"\x1b_Gi=9931;OK"), None);
        assert_eq!(parse_kitty_graphics(b"\x1b_Gi=9931"), None);
        assert!(features_contain(b"T3LrMSc7UUw9Sx", b"Sx"));
        assert!(features_contain(b"xT3Sx2", b"Sx"));
        assert!(!features_contain(b"T3LrMSc7", b"Sx"));
        assert!(!features_contain(b"Sxa", b"Sx"));
        assert_eq!(
            parse_iterm2_sixel(b"\x1b]1337;Capabilities=FSx\x07"),
            Some(true)
        );
        assert_eq!(
            parse_iterm2_sixel(b"\x1b]1337;Capabilities=F\x1b\\"),
            Some(false)
        );
        assert_eq!(parse_iterm2_sixel(b"\x1b]1337;Capabilities=F"), None);
        assert_eq!(parse_da1(b"\x1b[?62;4;22c"), Some(b"62;4;22".to_vec()));
        assert_eq!(parse_da1(b"\x1b[?c\x1b[1;2R\x1b[6c"), Some(b"6".to_vec()));
        assert_eq!(parse_da1(b"\x1b[?62;4"), None);
    }

    /// A terminal that answers some queries.
    struct Fake {
        tty: bool,
        written: Vec<u8>,
        replies: Vec<(&'static [u8], &'static [u8])>,
        pending: Vec<u8>,
    }

    impl Io for Fake {
        fn write(&mut self, bytes: &[u8]) {
            self.written.extend_from_slice(bytes);
            for (query, reply) in &self.replies {
                if bytes.starts_with(query) {
                    self.pending.extend_from_slice(reply);
                }
            }
        }
        fn read(&mut self, timeout_ms: i32) -> Vec<u8> {
            if self.pending.is_empty() && timeout_ms > 0 {
                std::thread::sleep(Duration::from_millis(5));
            }
            std::mem::take(&mut self.pending)
        }
        fn is_tty(&self) -> bool {
            self.tty
        }
    }

    fn run(env: &Env, tty: bool, replies: Vec<(&'static [u8], &'static [u8])>) -> (Caps, Vec<u8>) {
        let mut io = Fake {
            tty,
            written: Vec::new(),
            replies,
            pending: Vec::new(),
        };
        let caps = detect(&mut io, env);
        (caps, io.written)
    }

    #[test]
    fn start_up_probes_follow_the_terminal() {
        let plain = Env::default();
        assert_eq!(run(&plain, false, vec![]), (Caps::default(), Vec::new()));
        let (caps, out) = run(&plain, true, vec![(b"\x1b[?2027$p", b"\x1b[?2027;1$y")]);
        assert_eq!(
            caps,
            Caps {
                mode_2027: true,
                unicode: true
            }
        );
        assert_eq!(out, b"\x1b[?2027$p\x1b[?2027h\x1b[c");

        let tmux = Env {
            tmux: true,
            ..Env::default()
        };
        let (caps, _) = run(&tmux, true, vec![(b"\x1b[?2027$p", b"\x1b[?2027;1$y")]);
        assert_eq!(
            caps,
            Caps {
                mode_2027: true,
                unicode: false
            }
        );

        let kitty = Env {
            term: "xterm-kitty".into(),
            ..Env::default()
        };
        let (caps, out) = run(
            &kitty,
            true,
            vec![
                (b"\r\x1b[6n", b"\x1b[3;1R\x1b[3;3R"),
                (b"\x1b_G", b"\x1b_Gi=9931;OK\x1b\\"),
                (b"\x1b[c", b"\x1b[?62;4c"),
            ],
        );
        assert_eq!(
            caps,
            Caps {
                mode_2027: false,
                unicode: true
            }
        );
        assert_eq!(
                out,
                b"\r\x1b[6n\x1b]66;w=2; \x07\x1b[6n\x1b[?2027$p\x1b_Ga=q,i=9931,s=1,v=1,t=d,f=24;AAAA\x1b\\\x1b[c"
            );
        // Kitty's probe runs even without a terminal on stdin.
        let (caps, out) = run(&kitty, false, vec![]);
        assert_eq!(caps, Caps::default());
        assert_eq!(out, b"\r\x1b[6n\x1b]66;w=2; \x07\x1b[6n");

        let iterm = Env {
            term_program: "iterm.APP".into(),
            term: "xterm-256color".into(),
            ..Env::default()
        };
        let (caps, out) = run(
            &iterm,
            true,
            vec![(b"\x1b]1337", b"\x1b]1337;Capabilities=FSx\x07")],
        );
        assert_eq!(
            caps,
            Caps {
                mode_2027: false,
                unicode: true
            }
        );
        assert_eq!(out, b"\x1b[?2027$p\x1b]1337;Capabilities\x07");

        for (env, unicode) in [
            (
                Env {
                    term: "foo-ghostty".into(),
                    ..Env::default()
                },
                true,
            ),
            (
                Env {
                    term: "wezterm".into(),
                    ..Env::default()
                },
                true,
            ),
            (
                Env {
                    term_program: "WezTerm".into(),
                    ..Env::default()
                },
                true,
            ),
            (
                Env {
                    term: "screen-ghostty".into(),
                    ..Env::default()
                },
                false,
            ),
            (
                Env {
                    zellij: true,
                    term: "xterm-ghostty".into(),
                    ..Env::default()
                },
                false,
            ),
        ] {
            assert_eq!(run(&env, true, vec![]).0.unicode, unicode, "{env:?}");
        }
        let sixel = Env {
            term: "mlterm".into(),
            term_features: "T3".into(),
            lc_terminal: "iterm2".into(),
            ..Env::default()
        };
        assert_eq!(
            run(&sixel, true, vec![]).1,
            b"\x1b[?2027$p\x1b]1337;Capabilities\x07"
        );
    }
}
