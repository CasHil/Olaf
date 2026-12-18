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

//! The terminal side of the TUI, as zigzag drives it: raw mode, the
//! alternate screen, key decoding and frame painting.

use std::io::Write;
use std::time::{Duration, Instant};

/// A decoded key press.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    /// Ctrl + a letter (also delivered as that letter, like zigzag).
    Ctrl(char),
    Up,
    Down,
    Left,
    Right,
    Enter,
    Backspace,
    Tab,
    Escape,
    Paste,
    Other,
}

/// Splits terminal input into keys. A lone ESC becomes Escape once no
/// more input follows within 50 ms.
#[derive(Default)]
pub struct Parser {
    pending: Vec<u8>,
    since: Option<Instant>,
    in_paste: bool,
}

const ESCAPE_TIMEOUT: Duration = Duration::from_millis(50);

fn control(c: u8) -> Key {
    match c {
        8 | 127 => Key::Backspace,
        9 => Key::Tab,
        10 | 13 => Key::Enter,
        27 => Key::Escape,
        1..=26 => Key::Ctrl(char::from(b'a' + c - 1)),
        _ => Key::Other,
    }
}

impl Parser {
    pub fn feed(&mut self, data: &[u8], now: Instant) -> Vec<Key> {
        self.pending.extend_from_slice(data);
        let mut keys = Vec::new();
        loop {
            let b = &self.pending;
            if b.is_empty() {
                self.since = None;
                break;
            }
            if self.in_paste {
                match b.windows(6).position(|w| w == b"\x1b[201~") {
                    Some(i) => {
                        self.pending.drain(..i + 6);
                        self.in_paste = false;
                        keys.push(Key::Paste);
                        continue;
                    }
                    None => break,
                }
            }
            let (key, used) = match b[0] {
                0x1b => match decode_escape(b) {
                    Some(r) => r,
                    None => {
                        // Incomplete: wait for more, or time out.
                        let since = *self.since.get_or_insert(now);
                        if now.duration_since(since) < ESCAPE_TIMEOUT {
                            break;
                        }
                        (Key::Escape, 1)
                    }
                },
                c if c < 0x20 || c == 0x7f => (control(c), 1),
                c => {
                    let len = match c {
                        0xc0..=0xdf => 2,
                        0xe0..=0xef => 3,
                        0xf0..=0xf7 => 4,
                        _ => 1,
                    };
                    if b.len() < len {
                        break;
                    }
                    let ch = std::str::from_utf8(&b[..len])
                        .ok()
                        .and_then(|s| s.chars().next());
                    (ch.map_or(Key::Other, Key::Char), len)
                }
            };
            self.pending.drain(..used);
            self.since = None;
            if key == Key::Paste {
                self.in_paste = true;
                continue;
            }
            keys.push(key);
        }
        keys
    }
}

/// An escape sequence at the start of `b`: the key and its length, or
/// `None` when more bytes are needed.
fn decode_escape(b: &[u8]) -> Option<(Key, usize)> {
    match *b.get(1)? {
        b'[' => {
            let end = b[2..].iter().position(|c| (0x40..=0x7e).contains(c))? + 2;
            let key = match (&b[2..end], b[end]) {
                (b"200", b'~') => Key::Paste,
                (_, b'A') => Key::Up,
                (_, b'B') => Key::Down,
                (_, b'C') => Key::Right,
                (_, b'D') => Key::Left,
                _ => Key::Other,
            };
            Some((key, end + 1))
        }
        b'O' => {
            let key = match *b.get(2)? {
                b'A' => Key::Up,
                b'B' => Key::Down,
                b'C' => Key::Right,
                b'D' => Key::Left,
                _ => Key::Other,
            };
            Some((key, 3))
        }
        // Alt + a key: the key itself.
        c if c >= 0x20 && c != 0x7f => {
            let rest = &b[1..];
            let len = match c {
                0xc0..=0xdf => 2,
                0xe0..=0xef => 3,
                0xf0..=0xf7 => 4,
                _ => 1,
            };
            if rest.len() < len {
                return None;
            }
            let ch = std::str::from_utf8(&rest[..len])
                .ok()
                .and_then(|s| s.chars().next());
            Some((ch.map_or(Key::Other, Key::Char), 1 + len))
        }
        c => Some((control(c), 2)),
    }
}

/// The terminal: raw mode on standard input, frames on standard output.
pub struct Terminal {
    original: Option<libc::termios>,
    out: std::io::Stdout,
    renderer: super::frame::Renderer,
    pub size: (u16, u16),
    env: super::probe::Env,
    mode_2027: bool,
}

/// Columns and rows; 80x24 when unknown.
pub fn size() -> (u16, u16) {
    // SAFETY: TIOCGWINSZ fills a winsize.
    let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
    // SAFETY: ws is a valid winsize.
    let ok = unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut ws) } == 0;
    if ok && ws.ws_col > 0 {
        (ws.ws_col, ws.ws_row)
    } else {
        (80, 24)
    }
}

fn raw_mode() -> Option<libc::termios> {
    // SAFETY: tcgetattr fills a termios for a terminal.
    let mut t: libc::termios = unsafe { std::mem::zeroed() };
    // SAFETY: t is a valid termios.
    if unsafe { libc::tcgetattr(libc::STDIN_FILENO, &mut t) } != 0 {
        return None;
    }
    let original = t;
    t.c_iflag &= !(libc::BRKINT | libc::ICRNL | libc::INPCK | libc::ISTRIP | libc::IXON);
    t.c_oflag &= !libc::OPOST;
    t.c_cflag = (t.c_cflag & !libc::CSIZE) | libc::CS8;
    t.c_lflag &= !(libc::ECHO | libc::ICANON | libc::IEXTEN | libc::ISIG);
    t.c_cc[libc::VMIN] = 0;
    t.c_cc[libc::VTIME] = 1;
    // SAFETY: t is the adjusted copy of the current settings.
    unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSAFLUSH, &t) };
    Some(original)
}

impl super::probe::Io for Terminal {
    fn write(&mut self, bytes: &[u8]) {
        Terminal::write(self, bytes);
    }

    fn read(&mut self, timeout_ms: i32) -> Vec<u8> {
        read_stdin(timeout_ms).unwrap_or_default()
    }

    fn is_tty(&self) -> bool {
        // SAFETY: isatty only inspects the descriptor.
        unsafe { libc::isatty(libc::STDIN_FILENO) == 1 }
    }
}

/// Input that arrives on stdin within `timeout_ms`; `None` at its end.
fn read_stdin(timeout_ms: i32) -> Option<Vec<u8>> {
    let mut fds = libc::pollfd {
        fd: libc::STDIN_FILENO,
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: one valid pollfd.
    if unsafe { libc::poll(&mut fds, 1, timeout_ms) } <= 0 || fds.revents & libc::POLLIN == 0 {
        if fds.revents & (libc::POLLHUP | libc::POLLNVAL) != 0 {
            return None;
        }
        return Some(Vec::new());
    }
    let mut buf = [0u8; 1024];
    // SAFETY: buf has room for its length.
    let n = unsafe { libc::read(libc::STDIN_FILENO, buf.as_mut_ptr().cast(), buf.len()) };
    if n <= 0 {
        return None;
    }
    Some(buf[..n.unsigned_abs()].to_vec())
}

impl Terminal {
    /// Takes the terminal: raw mode, the alternate screen, and zigzag's
    /// start-up probes, whose outcome sets how wide characters count.
    pub fn start() -> Terminal {
        let mut t = Terminal {
            original: None,
            out: std::io::stdout(),
            renderer: super::frame::Renderer::default(),
            size: size(),
            env: super::probe::Env::from_process(),
            mode_2027: false,
        };
        let caps = t.setup();
        let unicode = t.env.unicode_override.unwrap_or(caps.unicode);
        super::width::set_unicode_widths(unicode);
        t.write(b"\x1b[2J\x1b[H");
        t
    }

    fn setup(&mut self) -> super::probe::Caps {
        self.original = raw_mode();
        self.write(b"\x1b[?1049h\x1b[?25l\x1b[?2004h");
        let env = self.env.clone();
        let caps = super::probe::detect(self, &env);
        self.mode_2027 = caps.mode_2027;
        caps
    }

    fn write(&mut self, bytes: &[u8]) {
        let _ = self.out.write_all(bytes);
        let _ = self.out.flush();
    }

    pub fn stop(&mut self) {
        if self.mode_2027 {
            self.write(b"\x1b[?2027l");
            self.mode_2027 = false;
        }
        self.write(b"\x1b[?2004l\x1b[?25h\x1b[?1049l\x1b[0m");
        if let Some(t) = &self.original {
            // SAFETY: restores the settings read at start.
            unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSAFLUSH, t) };
        }
    }

    /// Ctrl+Z: give the terminal back, stop, and take it again on resume
    /// (probing again, as zigzag does; the widths stay as they were).
    pub fn suspend(&mut self) {
        self.stop();
        // SAFETY: stops this process until SIGCONT.
        unsafe { libc::raise(libc::SIGTSTP) };
        self.setup();
        self.renderer.invalidate();
    }

    /// Input available within `timeout`.
    pub fn read(&mut self, timeout: Duration) -> Vec<u8> {
        let ms = i32::try_from(timeout.as_millis()).unwrap_or(i32::MAX);
        read_stdin(ms).unwrap_or_else(|| {
            // End of input (not a terminal): keep running, like upstream.
            std::thread::sleep(timeout);
            Vec::new()
        })
    }

    /// Paints `view` (zigzag's diff renderer); a new size repaints all.
    pub fn render(&mut self, view: &str) {
        let now = size();
        if now != self.size {
            self.size = now;
            self.renderer.invalidate();
        }
        let (cols, rows) = self.size;
        if let Some(out) = self.renderer.render(view, cols, rows) {
            self.write(out.as_bytes());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_decode_like_zigzag() {
        let t = Instant::now();
        let mut p = Parser::default();
        assert_eq!(
            p.feed(b"q\x1b[A\x1bOB\r\n\x7f\x08\x03\x13\t\x1b[1;5C\xc3\xa9", t),
            [
                Key::Char('q'),
                Key::Up,
                Key::Down,
                Key::Enter,
                Key::Enter,
                Key::Backspace,
                Key::Backspace,
                Key::Ctrl('c'),
                Key::Ctrl('s'),
                Key::Tab,
                Key::Right,
                Key::Char('é')
            ]
        );
        assert_eq!(p.feed(b"\x1b[200~s q\x1b[20", t), []);
        assert_eq!(
            p.feed(b"1~m\x1bm\x1b\x01", t),
            [Key::Paste, Key::Char('m'), Key::Char('m'), Key::Ctrl('a')]
        );
        assert_eq!(p.feed(b"\x1b", t), []);
        assert_eq!(p.feed(b"", t + Duration::from_millis(10)), []);
        assert_eq!(p.feed(b"", t + Duration::from_millis(60)), [Key::Escape]);
        assert_eq!(p.feed(b"\x1b[", t), []);
        assert_eq!(
            p.feed(b"D\x1bOx\x00\xe2\x86", t),
            [Key::Left, Key::Other, Key::Other]
        );
        assert_eq!(p.feed(b"\x91", t), [Key::Char('↑')]);
    }
}
