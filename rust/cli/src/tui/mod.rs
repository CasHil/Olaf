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

//! The terminal UI (`olaf` without arguments; upstream's tui/olaf_tui.zig):
//! a file browser on the left, the database and results on the right.
//! s stores, m queries, f runs a fragmented query on the selected file.

mod frame;
mod picker;
mod probe;
mod sys;
mod term;
mod width;

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::audio::Stream;
use crate::config::Config;
use crate::output::Match;
use crate::session;
use crate::util::basename;
use crate::zfmt::{fixed, fixed32};
use picker::FilePicker;
use term::{Key, Terminal};

const MAX_LOG_LINES: usize = 200;
const STATUS: &str =
    "\n s store  m match (query)  f fragmented  ↑↓/jk move  enter open  h hidden  ~ home  q quit";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Store,
    Query,
    FragmentedQuery,
}

/// What the worker thread shares with the screen.
struct Shared<'a> {
    config: &'a Config,
    log: Mutex<Vec<String>>,
    done: AtomicBool,
}

impl Shared<'_> {
    fn log(&self, line: String) {
        let mut lines = self.log.lock().unwrap_or_else(PoisonError::into_inner);
        if lines.len() >= MAX_LOG_LINES {
            lines.remove(0);
        }
        lines.push(line);
    }

    fn run(&self, op: Op, path: &str) {
        match op {
            Op::Store => self.store(path),
            Op::Query => self.query(path),
            Op::FragmentedQuery => self.fragmented(path),
        }
    }

    fn store(&self, picked: &str) {
        let cfg = self.config;
        // The identifier the CLI gives this file, and its skip_duplicates.
        let path = match crate::util::canonical_path(picked) {
            Ok(p) => p,
            Err(e) => return self.log(format!("  store failed: {}", e.name())),
        };
        if cfg.skip_duplicates && matches!(session::stored_flags(cfg, &[&path]), Ok(f) if f[0]) {
            return self.log("  already indexed (olaf store -f re-stores it)".into());
        }
        let mut stream = match Stream::file(&path, cfg.target_sample_rate) {
            Ok(s) => s,
            Err(e) => return self.log(format!("  transcode failed: {}", e.name())),
        };
        let (id, stats) = match session::store(&mut stream, &path, cfg) {
            Ok(r) => r,
            Err(e) => return self.log(format!("  store failed: {}", e.name())),
        };
        let rt = if stats.cpu_seconds > 0.0 {
            stats.audio_seconds / stats.cpu_seconds
        } else {
            0.0
        };
        self.log(format!("  Stored {}", basename(&path)));
        self.log(format!(
            "  {}s audio in {}s = {}x realtime",
            fixed(stats.audio_seconds, 1),
            fixed(stats.cpu_seconds, 2),
            fixed(rt, 0)
        ));
        self.log(format!("  {} fingerprints  id={id}", stats.fingerprints));
    }

    fn query(&self, path: &str) {
        let cfg = self.config;
        let mut stream = match Stream::file(path, cfg.target_sample_rate) {
            Ok(s) => s,
            Err(e) => return self.log(format!("  transcode failed: {}", e.name())),
        };
        match session::query_collect(&mut stream, path, cfg, 0) {
            Err(e) => self.log(format!("  query failed: {}", e.name())),
            Ok((matches, _)) if matches.is_empty() => self.log("  no matches".into()),
            Ok((matches, _)) => self.log_best_match(&matches, None),
        }
    }

    fn fragmented(&self, path: &str) {
        let cfg = self.config;
        let Ok(mut stream) = Stream::file(path, cfg.target_sample_rate) else {
            return self.log("  decoding failed".into());
        };
        loop {
            let start = match stream.next(cfg) {
                Ok(Some(s)) => s,
                Ok(None) => return,
                Err(_) => return self.log("  decoding failed".into()),
            };
            let (matches, stats) = match session::query_collect(&mut stream, path, cfg, 0) {
                Ok(r) => r,
                Err(e) => {
                    return self.log(format!(
                        "  fragment at {}s: query failed: {}",
                        fixed32(start, 0),
                        e.name()
                    ));
                }
            };
            let window = (start, start + stats.audio_seconds as f32);
            if matches.is_empty() {
                self.log(format!(
                    "  frag {}-{}s: no match",
                    fixed32(window.0, 0),
                    fixed32(window.1, 0)
                ));
            } else {
                self.log_best_match(&matches, Some(window));
            }
        }
    }

    /// The highest-scoring match with its metadata, prefixed with the
    /// fragment window when there is one.
    fn log_best_match(&self, matches: &[Match], frag: Option<(f32, f32)>) {
        let mut best = &matches[0];
        let mut distinct = HashSet::new();
        for m in matches {
            distinct.insert(m.match_identifier);
            if m.match_count > best.match_count {
                best = m;
            }
        }
        let others = distinct.len().saturating_sub(1);
        let prefix = frag.map_or(String::new(), |(a, b)| {
            format!("frag {}-{}s: ", fixed32(a, 0), fixed32(b, 0))
        });
        let span = format!(
            "  Query {}-{}s -> ref {}-{}s",
            fixed32(best.query_start, 1),
            fixed32(best.query_stop, 1),
            fixed32(best.reference_start, 1),
            fixed32(best.reference_stop, 1)
        );
        match session::lookup_meta(self.config, best.match_identifier)
            .ok()
            .flatten()
        {
            Some(md) => {
                let path = String::from_utf8_lossy(&md.path).into_owned();
                self.log(format!(
                    "  {prefix}Match: {}  (id {})",
                    basename(&path),
                    best.match_identifier
                ));
                self.log(format!(
                    "  Ref length: {}s   score: {} fp",
                    fixed32(md.duration, 1),
                    best.match_count
                ));
                self.log(span);
                self.block_bar(best.reference_start, best.reference_stop, md.duration);
            }
            None => {
                self.log(format!(
                    "  {prefix}Match id={}  score {} fp",
                    best.match_identifier, best.match_count
                ));
                self.log(span);
            }
        }
        if others > 0 {
            self.log(format!("  (+{others} other matches)"));
        }
    }

    /// A 28-cell bar marking [lo, hi] within [0, total], with its axis.
    fn block_bar(&self, lo: f32, hi: f32, total: f32) {
        const WIDTH: usize = 28;
        if total <= 0.0 {
            return;
        }
        let lo_cell = ((lo / total).clamp(0.0, 1.0) * WIDTH as f32) as usize;
        let mut hi_cell = ((hi / total).clamp(0.0, 1.0) * WIDTH as f32) as usize;
        if hi_cell <= lo_cell {
            hi_cell = lo_cell + 1;
        }
        hi_cell = hi_cell.min(WIDTH);
        let bar: String = (0..WIDTH)
            .map(|i| {
                if i >= lo_cell && i < hi_cell {
                    '#'
                } else {
                    '.'
                }
            })
            .collect();
        self.log(format!("  [{bar}]"));
        self.log(format!("  0s -> {}s", fixed32(total, 0)));
    }
}

struct Model<'a> {
    shared: &'a Shared<'a>,
    picker: FilePicker,
    stats: Option<olaf::db::Stats>,
    running: bool,
    spinner: usize,
    /// When the next spinner tick is due while an operation runs.
    tick_at: Option<Instant>,
}

enum Action {
    None,
    Quit,
    Begin(Op),
}

impl Model<'_> {
    fn key(&mut self, key: &Key) -> Action {
        let c = match key {
            Key::Char(c) | Key::Ctrl(c) => Some(*c),
            _ => None,
        };
        match (key, c) {
            (_, Some('q' | 'Q')) | (Key::Escape, _) => Action::Quit,
            (_, Some('m' | 'M')) => Action::Begin(Op::Query),
            (_, Some('s' | 'S')) => Action::Begin(Op::Store),
            (_, Some('f' | 'F')) => Action::Begin(Op::FragmentedQuery),
            (_, Some('j')) | (Key::Down, _) => {
                self.picker.cursor_down();
                Action::None
            }
            (_, Some('k')) | (Key::Up, _) => {
                self.picker.cursor_up();
                Action::None
            }
            (_, Some('h')) => {
                self.picker.toggle_hidden();
                Action::None
            }
            (_, Some('~')) => {
                self.picker.navigate_home();
                Action::None
            }
            (Key::Enter, _) => {
                self.picker.select_current();
                Action::None
            }
            (Key::Backspace, _) => {
                self.picker.back();
                Action::None
            }
            _ => Action::None,
        }
    }

    fn refresh_stats(&mut self) {
        self.stats = session::stats(self.shared.config).ok();
    }

    fn view(&mut self, cols: u16, rows: u16) -> String {
        let body_h = if rows > 3 { usize::from(rows) - 2 } else { 3 };
        self.picker.height = u16::try_from(body_h).unwrap_or(u16::MAX);
        let left = self.picker.view();
        let left_w = width::max_codepoints(&left);
        let right_w = if usize::from(cols) > left_w + 2 {
            usize::from(cols) - left_w - 2
        } else {
            20
        };
        let right = self.render_right(body_h, right_w);
        let columns = join_horizontal(&[&left, "  ", &right]);
        join_vertical(&[&columns, STATUS])
    }

    fn render_right(&self, body_h: usize, right_w: usize) -> String {
        let mut w = String::from("Database\n--------\n");
        match &self.stats {
            Some(s) => {
                let fps = if s.total_duration > 0.0 {
                    s.total_fingerprints as f64 / f64::from(s.total_duration)
                } else {
                    0.0
                };
                w.push_str(&format!("Songs:        {}\n", s.song_count));
                w.push_str(&format!(
                    "Duration:     {}s\n",
                    fixed32(s.total_duration, 1)
                ));
                w.push_str(&format!("Fingerprints: {}\n", s.total_fingerprints));
                w.push_str(&format!("Avg fp/s:     {}\n", fixed(fps, 1)));
            }
            None => w.push_str("(no statistics)\n\n\n\n"),
        }
        w.push('\n');
        let mut rows = 7;
        if self.running {
            const FRAMES: [&str; 4] = ["|", "/", "-", "\\"];
            w.push_str(&format!("{} working...\n\n", FRAMES[self.spinner % 4]));
            rows += 2;
        }
        w.push_str("Results\n-------\n");
        rows += 2;
        let log_rows = body_h.saturating_sub(rows);
        let lines = self
            .shared
            .log
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let shown = &lines[lines.len().saturating_sub(log_rows)..];
        for line in shown {
            w.push_str(width::truncate_codepoints(line, right_w));
            w.push('\n');
        }
        rows += shown.len();
        while rows < body_h {
            w.push('\n');
            rows += 1;
        }
        w
    }
}

/// Blocks side by side, top-aligned, each padded to its widest line
/// (zigzag's `join.horizontal`).
fn join_horizontal(parts: &[&str]) -> String {
    let lines: Vec<Vec<&str>> = parts.iter().map(|p| p.split('\n').collect()).collect();
    let widths: Vec<usize> = parts.iter().map(|p| width::width(p)).collect();
    let height = lines.iter().map(Vec::len).max().unwrap_or(1).max(1);
    let mut out = String::new();
    for row in 0..height {
        if row > 0 {
            out.push('\n');
        }
        for (part, &w) in lines.iter().zip(&widths) {
            let line = part.get(row).copied().unwrap_or("");
            out.push_str(line);
            out.extend(std::iter::repeat_n(
                ' ',
                w.saturating_sub(width::width(line)),
            ));
        }
    }
    out
}

/// Blocks stacked, every line padded to the widest (`join.vertical`, left).
fn join_vertical(parts: &[&str]) -> String {
    let max = parts.iter().map(|p| width::width(p)).max().unwrap_or(0);
    let lines: Vec<String> = parts
        .iter()
        .flat_map(|p| p.split('\n'))
        .map(|l| format!("{l}{}", " ".repeat(max.saturating_sub(width::width(l)))))
        .collect();
    lines.join("\n")
}

/// While the TUI owns the terminal, standard error (the core's warnings,
/// FFmpeg) goes to ~/.olaf/olaf_tui.log.
#[cfg(unix)]
fn redirect_stderr(config: &Config) -> Option<(i32, String)> {
    use std::os::fd::AsRawFd;
    let home = config.home.as_deref()?;
    let path = format!("{}/.olaf/olaf_tui.log", home.trim_end_matches('/'));
    let file = std::fs::File::create(&path).ok()?;
    // SAFETY: duplicates standard error so it can be restored.
    let saved = unsafe { libc::dup(libc::STDERR_FILENO) };
    if saved < 0 {
        return None;
    }
    // SAFETY: points standard error at the open log file.
    unsafe { libc::dup2(file.as_raw_fd(), libc::STDERR_FILENO) };
    Some((saved, path))
}

/// Upstream keeps standard error on Windows.
#[cfg(windows)]
fn redirect_stderr(_config: &Config) -> Option<(i32, String)> {
    None
}

#[cfg(unix)]
fn restore_stderr(saved: i32) {
    // SAFETY: restores standard error from the saved descriptor.
    unsafe {
        libc::dup2(saved, libc::STDERR_FILENO);
        libc::close(saved);
    }
}

#[cfg(windows)]
fn restore_stderr(_saved: i32) {}

/// Runs the TUI until q, Escape or Ctrl+C.
pub fn run(config: &Config) -> crate::error::Result<()> {
    let shared = Shared {
        config,
        log: Mutex::new(Vec::new()),
        done: AtomicBool::new(true),
    };
    // The browser compares extensions as written: offer each allowed one
    // in lower and upper case.
    let extensions = config
        .allowed_audio_file_extensions
        .iter()
        .flat_map(|e| [e.to_ascii_lowercase(), e.to_ascii_uppercase()])
        .collect();
    let mut picker = FilePicker::new(extensions);
    if let Some(h) = &config.home {
        picker.set_home_path(h);
    }
    let cwd = std::env::current_dir()?;
    picker.navigate(&cwd.to_string_lossy());
    let mut model = Model {
        shared: &shared,
        picker,
        stats: session::stats(config).ok(),
        running: false,
        spinner: 0,
        tick_at: None,
    };
    let mut term = Terminal::start();
    let redirect = redirect_stderr(config);
    if let Some((_, path)) = &redirect {
        shared.log(format!("messages go to {path}"));
    }
    std::thread::scope(|scope| {
        let mut worker: Option<std::thread::ScopedJoinHandle<'_, ()>> = None;
        let mut parser = term::Parser::default();
        let frame = Duration::from_micros(16_667);
        'frames: loop {
            let (cols, rows) = term.size;
            let view = model.view(cols, rows);
            term.render(&view);
            let input = term.read(frame);
            for key in parser.feed(&input, Instant::now()) {
                match key {
                    Key::Ctrl('c') => break 'frames,
                    Key::Ctrl('z') => {
                        term.suspend();
                        continue;
                    }
                    _ => {}
                }
                match model.key(&key) {
                    Action::Quit => break 'frames,
                    Action::None => {}
                    Action::Begin(op) => {
                        if model.running || !model.picker.select_current() {
                            continue;
                        }
                        let Some(path) = model.picker.selected().map(str::to_owned) else {
                            continue;
                        };
                        let label = match op {
                            Op::Store => "Storing",
                            Op::Query => "Querying",
                            Op::FragmentedQuery => "Fragmented query",
                        };
                        shared.log(format!("{label}: {}", basename(&path)));
                        model.running = true;
                        model.spinner = 0;
                        shared.done.store(false, Ordering::Release);
                        let s = &shared;
                        worker = Some(scope.spawn(move || {
                            s.run(op, &path);
                            s.done.store(true, Ordering::Release);
                        }));
                        model.tick_at = Some(Instant::now() + Duration::from_millis(100));
                    }
                }
            }
            if model.tick_at.is_some_and(|t| Instant::now() >= t) {
                model.tick_at = None;
                if model.running {
                    model.spinner += 1;
                    if shared.done.load(Ordering::Acquire) {
                        if let Some(w) = worker.take() {
                            let _ = w.join();
                        }
                        model.running = false;
                        model.refresh_stats();
                    } else {
                        model.tick_at = Some(Instant::now() + Duration::from_millis(100));
                    }
                }
            }
        }
        // Quitting while an operation runs waits for it.
        if let Some(w) = worker.take() {
            let _ = w.join();
        }
    });
    term.stop();
    if let Some((saved, _)) = redirect {
        restore_stderr(saved);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_pad_by_display_width() {
        assert_eq!(
            join_horizontal(&["a\n📁", "|", "x\ny\nz"]),
            "a |x\n📁 y\n   z"
        );
        assert_eq!(
            join_vertical(&["ab\n\x1b[1mc\x1b[0m", "\nd"]),
            "ab\n\x1b[1mc\x1b[0m \n  \nd "
        );
    }
}
