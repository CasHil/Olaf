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

//! The file browser of the terminal UI (zigzag's `FilePicker`).

use crate::tui::width::{self, styled};
use crate::zfmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    File,
    Directory,
    Symlink,
    Parent,
}

struct Entry {
    name: String,
    kind: Kind,
    size: u64,
}

pub struct FilePicker {
    current_path: String,
    entries: Vec<Entry>,
    cursor: usize,
    y_offset: usize,
    selected_path: Option<String>,
    pub height: u16,
    show_hidden: bool,
    allowed_extensions: Vec<String>,
    home_path: String,
}

/// `std.fs.path.extension`: from the last dot, unless the name starts
/// with its only dot.
fn extension(name: &str) -> &str {
    match name.rfind('.') {
        Some(0) | None => "",
        Some(i) => &name[i..],
    }
}

/// `std.fs.path.dirname` on POSIX.
pub fn dirname(path: &str) -> Option<&str> {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    let i = trimmed.rfind('/')?;
    let parent = trimmed[..i].trim_end_matches('/');
    Some(if parent.is_empty() { "/" } else { parent })
}

/// `std.fs.path.join` of two parts.
fn join(a: &str, b: &str) -> String {
    if a.is_empty() {
        return b.to_owned();
    }
    if a.ends_with('/') {
        format!("{a}{}", b.trim_start_matches('/'))
    } else if b.starts_with('/') {
        format!("{a}{b}")
    } else {
        format!("{a}/{b}")
    }
}

impl FilePicker {
    /// Files with one of `extensions` (and directories).
    pub fn new(extensions: Vec<String>) -> FilePicker {
        FilePicker {
            current_path: String::new(),
            entries: Vec::new(),
            cursor: 0,
            y_offset: 0,
            selected_path: None,
            height: 15,
            show_hidden: false,
            allowed_extensions: extensions,
            home_path: "/".into(),
        }
    }

    pub fn set_home_path(&mut self, home: &str) {
        self.home_path = if home.is_empty() {
            "/".into()
        } else {
            home.into()
        };
    }

    pub fn navigate(&mut self, path: &str) {
        path.clone_into(&mut self.current_path);
        self.entries.clear();
        if path != "/" {
            self.entries.push(Entry {
                name: "..".into(),
                kind: Kind::Parent,
                size: 0,
            });
        }
        let Ok(dir) = std::fs::read_dir(path) else {
            return;
        };
        for item in dir {
            let Ok(item) = item else { break };
            let name = item.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') && !self.show_hidden {
                continue;
            }
            let Ok(t) = item.file_type() else { continue };
            let kind = if t.is_dir() {
                Kind::Directory
            } else if t.is_symlink() {
                Kind::Symlink
            } else {
                Kind::File
            };
            if kind != Kind::Directory
                && !self
                    .allowed_extensions
                    .iter()
                    .any(|e| e == extension(&name))
            {
                continue;
            }
            let size = if t.is_file() {
                std::fs::metadata(item.path()).map_or(0, |m| m.len())
            } else {
                0
            };
            self.entries.push(Entry { name, kind, size });
        }
        let rank = |k: Kind| match k {
            Kind::Parent => 0,
            Kind::Directory => 1,
            _ => 2,
        };
        self.entries.sort_by(|a, b| {
            rank(a.kind)
                .cmp(&rank(b.kind))
                .then_with(|| a.name.as_bytes().cmp(b.name.as_bytes()))
        });
        self.cursor = 0;
        self.y_offset = 0;
    }

    fn navigate_parent(&mut self) {
        let parent = dirname(&self.current_path).unwrap_or("/").to_owned();
        self.navigate(&parent);
    }

    pub fn navigate_home(&mut self) {
        let home = self.home_path.clone();
        self.navigate(&home);
    }

    pub fn cursor_up(&mut self) {
        if self.cursor > 0 {
            self.cursor -= 1;
            self.ensure_visible();
        }
    }

    pub fn cursor_down(&mut self) {
        if self.cursor < self.entries.len().saturating_sub(1) {
            self.cursor += 1;
            self.ensure_visible();
        }
    }

    fn ensure_visible(&mut self) {
        let height = usize::from(self.height);
        if self.cursor < self.y_offset {
            self.y_offset = self.cursor;
        } else if self.cursor >= self.y_offset + height {
            self.y_offset = self.cursor + 1 - height;
        }
    }

    /// Opens a directory (`false`) or selects a file (`true`).
    pub fn select_current(&mut self) -> bool {
        let Some(entry) = self.entries.get(self.cursor) else {
            return false;
        };
        match entry.kind {
            Kind::Parent => {
                self.navigate_parent();
                false
            }
            Kind::Directory => {
                let path = join(&self.current_path, &entry.name);
                self.navigate(&path);
                false
            }
            Kind::File | Kind::Symlink => {
                self.selected_path = Some(join(&self.current_path, &entry.name));
                true
            }
        }
    }

    pub fn selected(&self) -> Option<&str> {
        self.selected_path.as_deref()
    }

    pub fn back(&mut self) {
        self.navigate_parent();
    }

    pub fn toggle_hidden(&mut self) {
        self.show_hidden = !self.show_hidden;
        let path = self.current_path.clone();
        self.navigate(&path);
    }

    fn format_size(size: u64) -> String {
        let s = size as f64;
        if size < 1024 {
            format!("{size}B")
        } else if size < 1024 * 1024 {
            format!("{}K", zfmt::fixed(s / 1024.0, 1))
        } else if size < 1024 * 1024 * 1024 {
            format!("{}M", zfmt::fixed(s / (1024.0 * 1024.0), 1))
        } else {
            format!("{}G", zfmt::fixed(s / (1024.0 * 1024.0 * 1024.0), 1))
        }
    }

    pub fn view(&self) -> String {
        let mut w = styled(width::BOLD_YELLOW, &self.current_path);
        w.push_str("\n\n");
        for rendered in 0..usize::from(self.height.saturating_sub(2)) {
            if rendered > 0 {
                w.push('\n');
            }
            let idx = self.y_offset + rendered;
            let Some(entry) = self.entries.get(idx) else {
                continue;
            };
            let selected = idx == self.cursor;
            w.push_str(if selected { "> " } else { "  " });
            w.push_str(match entry.kind {
                Kind::Directory => "📁 ",
                Kind::Parent => "📂 ",
                Kind::Symlink => "🔗 ",
                Kind::File => "📄 ",
            });
            let style = if selected {
                width::BOLD_CYAN
            } else {
                match entry.kind {
                    Kind::Directory | Kind::Parent => width::BOLD_BLUE,
                    _ => width::PLAIN,
                }
            };
            w.push_str(&styled(style, &entry.name));
            if entry.kind == Kind::File {
                w.push_str("  ");
                w.push_str(&styled(width::GRAY_12, &Self::format_size(entry.size)));
            }
        }
        w
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_like_zig() {
        assert_eq!(extension("a.b.mp3"), ".mp3");
        assert_eq!(extension(".hidden"), "");
        assert_eq!(extension("noext"), "");
        assert_eq!(extension("a."), ".");
        assert_eq!(dirname("/a/b"), Some("/a"));
        assert_eq!(dirname("/a"), Some("/"));
        assert_eq!(dirname("/"), None);
        assert_eq!(dirname("a"), None);
        assert_eq!(join("/", "x"), "/x");
        assert_eq!(join("/a", "x"), "/a/x");
        assert_eq!(FilePicker::format_size(1023), "1023B");
        assert_eq!(FilePicker::format_size(76186), "74.4K");
        assert_eq!(FilePicker::format_size(5 << 20), "5.0M");
        assert_eq!(FilePicker::format_size(3 << 30), "3.0G");
    }

    #[test]
    fn browses_a_folder() {
        let dir = std::env::temp_dir().join(format!("olaf-picker-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("b.mp3"), [0u8; 10]).unwrap();
        std::fs::write(dir.join("a.MP3"), [0u8; 2000]).unwrap();
        std::fs::write(dir.join("notes.txt"), b"x").unwrap();
        std::fs::write(dir.join(".h.mp3"), b"x").unwrap();
        let root = dir.to_str().unwrap().to_owned();
        let mut p = FilePicker::new(vec![".mp3".into(), ".MP3".into()]);
        p.height = 5;
        p.navigate(&root);
        let names: Vec<&str> = p.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["..", "sub", "a.MP3", "b.mp3"]);
        assert!(p
            .view()
            .contains("a.MP3\x1b[0m  \x1b[38;5;244m\x1b[38;5;244m2.0K\x1b[0m"));
        p.toggle_hidden();
        assert_eq!(p.entries.len(), 5);
        p.cursor_down();
        assert!(!p.select_current());
        assert_eq!(p.current_path, format!("{root}/sub"));
        assert!(!p.select_current());
        assert_eq!(p.current_path, root);
        for _ in 0..10 {
            p.cursor_down();
        }
        assert_eq!((p.cursor, p.y_offset), (4, 0));
        p.height = 2;
        p.cursor_up();
        p.cursor_down();
        assert_eq!(p.y_offset, 3);
        assert!(p.select_current());
        assert_eq!(p.selected(), Some(format!("{root}/b.mp3").as_str()));
        p.back();
        assert_eq!(p.current_path, dir.parent().unwrap().to_str().unwrap());
        p.set_home_path("");
        p.navigate_home();
        assert_eq!(p.current_path, "/");
        assert_eq!(p.entries[0].kind, Kind::Directory);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
