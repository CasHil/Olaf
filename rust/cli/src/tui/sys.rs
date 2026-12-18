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

//! What the terminal UI needs from the operating system, as zigzag's
//! platform layers provide it (`terminal/platform/posix.zig` and
//! `windows.zig`): raw mode, the window size, reading input with a
//! timeout, and suspending.

#[cfg(unix)]
pub use unix::*;
#[cfg(windows)]
pub use win::*;

#[cfg(unix)]
mod unix {
    /// The terminal settings to restore.
    pub type Saved = libc::termios;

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

    pub fn enable_raw() -> Option<Saved> {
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

    pub fn disable_raw(saved: &Saved) {
        // SAFETY: restores the settings read by enable_raw.
        unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSAFLUSH, saved) };
    }

    pub fn stdin_is_tty() -> bool {
        // SAFETY: isatty only inspects the descriptor.
        unsafe { libc::isatty(libc::STDIN_FILENO) == 1 }
    }

    /// Input that arrives on stdin within `timeout_ms`; `None` at its end.
    pub fn read_stdin(timeout_ms: i32) -> Option<Vec<u8>> {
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

    /// Ctrl+Z: stop until the shell continues the process.
    pub fn suspend_process() -> bool {
        // SAFETY: stops this process until SIGCONT.
        unsafe { libc::raise(libc::SIGTSTP) };
        true
    }
}

#[cfg(windows)]
#[allow(non_snake_case, clippy::upper_case_acronyms)]
mod win {
    use core::ffi::c_void;

    type HANDLE = *mut c_void;
    type BOOL = i32;
    type DWORD = u32;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct COORD {
        X: i16,
        Y: i16,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct SMALL_RECT {
        Left: i16,
        Top: i16,
        Right: i16,
        Bottom: i16,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CONSOLE_SCREEN_BUFFER_INFO {
        dwSize: COORD,
        dwCursorPosition: COORD,
        wAttributes: u16,
        srWindow: SMALL_RECT,
        dwMaximumWindowSize: COORD,
    }

    /// An INPUT_RECORD: the event type and the largest event (20 bytes).
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct INPUT_RECORD {
        EventType: u16,
        _pad: u16,
        /// For a KEY_EVENT the first field is bKeyDown.
        Event: [u32; 4],
    }

    const STD_INPUT_HANDLE: DWORD = -10i32 as DWORD;
    const STD_OUTPUT_HANDLE: DWORD = -11i32 as DWORD;
    const INVALID_HANDLE_VALUE: HANDLE = -1isize as HANDLE;
    const ENABLE_VIRTUAL_TERMINAL_PROCESSING: DWORD = 0x0004;
    const ENABLE_VIRTUAL_TERMINAL_INPUT: DWORD = 0x0200;
    const CP_UTF8: u32 = 65001;
    const WAIT_OBJECT_0: DWORD = 0;
    const FILE_TYPE_CHAR: DWORD = 2;
    const FILE_TYPE_PIPE: DWORD = 3;
    const KEY_EVENT: u16 = 1;
    const MOUSE_EVENT: u16 = 2;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetStdHandle(n: DWORD) -> HANDLE;
        fn GetConsoleMode(h: HANDLE, mode: *mut DWORD) -> BOOL;
        fn SetConsoleMode(h: HANDLE, mode: DWORD) -> BOOL;
        fn GetConsoleScreenBufferInfo(h: HANDLE, info: *mut CONSOLE_SCREEN_BUFFER_INFO) -> BOOL;
        fn GetConsoleOutputCP() -> u32;
        fn GetConsoleCP() -> u32;
        fn SetConsoleOutputCP(cp: u32) -> BOOL;
        fn SetConsoleCP(cp: u32) -> BOOL;
        fn WaitForSingleObject(h: HANDLE, ms: DWORD) -> DWORD;
        fn GetFileType(h: HANDLE) -> DWORD;
        fn PeekNamedPipe(
            h: HANDLE,
            buf: *mut c_void,
            size: DWORD,
            read: *mut DWORD,
            avail: *mut DWORD,
            left: *mut DWORD,
        ) -> BOOL;
        fn GetNumberOfConsoleInputEvents(h: HANDLE, n: *mut DWORD) -> BOOL;
        fn PeekConsoleInputW(h: HANDLE, rec: *mut INPUT_RECORD, len: DWORD, n: *mut DWORD) -> BOOL;
        fn ReadConsoleInputW(h: HANDLE, rec: *mut INPUT_RECORD, len: DWORD, n: *mut DWORD) -> BOOL;
        fn ReadFile(
            h: HANDLE,
            buf: *mut c_void,
            len: DWORD,
            read: *mut DWORD,
            overlapped: *mut c_void,
        ) -> BOOL;
    }

    fn handle(n: DWORD) -> HANDLE {
        // SAFETY: GetStdHandle only looks the handle up.
        unsafe { GetStdHandle(n) }
    }

    /// The console modes and code pages to restore.
    pub struct Saved {
        input_mode: DWORD,
        output_mode: DWORD,
        output_cp: u32,
        input_cp: u32,
    }

    /// Columns and rows of the visible window; 80x24 when unknown.
    pub fn size() -> (u16, u16) {
        // SAFETY: info is a valid out pointer.
        let mut info: CONSOLE_SCREEN_BUFFER_INFO = unsafe { std::mem::zeroed() };
        // SAFETY: as above.
        if unsafe { GetConsoleScreenBufferInfo(handle(STD_OUTPUT_HANDLE), &mut info) } == 0 {
            return (80, 24);
        }
        let w = info.srWindow;
        (
            u16::try_from(w.Right - w.Left + 1).unwrap_or(80),
            u16::try_from(w.Bottom - w.Top + 1).unwrap_or(24),
        )
    }

    pub fn enable_raw() -> Option<Saved> {
        let (input, output) = (handle(STD_INPUT_HANDLE), handle(STD_OUTPUT_HANDLE));
        if input == INVALID_HANDLE_VALUE || output == INVALID_HANDLE_VALUE {
            return None;
        }
        let (mut input_mode, mut output_mode) = (0, 0);
        // SAFETY: valid handles and out pointers.
        unsafe {
            if GetConsoleMode(input, &mut input_mode) == 0
                || GetConsoleMode(output, &mut output_mode) == 0
                || SetConsoleMode(input, ENABLE_VIRTUAL_TERMINAL_INPUT) == 0
            {
                return None;
            }
            if SetConsoleMode(output, output_mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING) == 0 {
                SetConsoleMode(input, input_mode);
                return None;
            }
            let saved = Saved {
                input_mode,
                output_mode,
                output_cp: GetConsoleOutputCP(),
                input_cp: GetConsoleCP(),
            };
            SetConsoleOutputCP(CP_UTF8);
            SetConsoleCP(CP_UTF8);
            Some(saved)
        }
    }

    pub fn disable_raw(saved: &Saved) {
        // SAFETY: restores what enable_raw read.
        unsafe {
            SetConsoleMode(handle(STD_INPUT_HANDLE), saved.input_mode);
            SetConsoleMode(handle(STD_OUTPUT_HANDLE), saved.output_mode);
            if saved.output_cp != 0 {
                SetConsoleOutputCP(saved.output_cp);
            }
            if saved.input_cp != 0 {
                SetConsoleCP(saved.input_cp);
            }
        }
    }

    pub fn stdin_is_tty() -> bool {
        let h = handle(STD_INPUT_HANDLE);
        let mut mode = 0;
        // SAFETY: mode is a valid out pointer.
        h != INVALID_HANDLE_VALUE && unsafe { GetConsoleMode(h, &mut mode) } != 0
    }

    /// Skips focus, menu and size events so a wake-up means bytes to read.
    fn has_readable_console_input(h: HANDLE) -> bool {
        // SAFETY: rec is a valid out record; all calls get valid pointers.
        let mut rec: INPUT_RECORD = unsafe { std::mem::zeroed() };
        loop {
            let (mut count, mut n) = (0, 0);
            // SAFETY: as above.
            unsafe {
                if GetNumberOfConsoleInputEvents(h, &mut count) == 0 || count == 0 {
                    return false;
                }
                if PeekConsoleInputW(h, &mut rec, 1, &mut n) == 0 || n == 0 {
                    return false;
                }
            }
            match rec.EventType {
                KEY_EVENT if rec.Event[0] != 0 => return true,
                MOUSE_EVENT => return true,
                _ => {}
            }
            // SAFETY: as above.
            if unsafe { ReadConsoleInputW(h, &mut rec, 1, &mut n) } == 0 || n == 0 {
                return false;
            }
        }
    }

    /// Input that arrives on stdin within `timeout_ms` (an empty result
    /// when none does, like zigzag; Windows never reports the end).
    pub fn read_stdin(timeout_ms: i32) -> Option<Vec<u8>> {
        let h = handle(STD_INPUT_HANDLE);
        if h == INVALID_HANDLE_VALUE {
            return Some(Vec::new());
        }
        let wait = DWORD::try_from(timeout_ms).unwrap_or(DWORD::MAX);
        // SAFETY: h is a valid handle; out pointers are valid.
        unsafe {
            if WaitForSingleObject(h, wait) != WAIT_OBJECT_0 {
                return Some(Vec::new());
            }
            let kind = GetFileType(h);
            if kind == FILE_TYPE_PIPE {
                let mut avail = 0;
                if PeekNamedPipe(
                    h,
                    std::ptr::null_mut(),
                    0,
                    std::ptr::null_mut(),
                    &mut avail,
                    std::ptr::null_mut(),
                ) == 0
                    || avail == 0
                {
                    return Some(Vec::new());
                }
            }
            if kind == FILE_TYPE_CHAR && !has_readable_console_input(h) {
                return Some(Vec::new());
            }
            let mut buf = [0u8; 1024];
            let mut n = 0;
            if ReadFile(
                h,
                buf.as_mut_ptr().cast(),
                1024,
                &mut n,
                std::ptr::null_mut(),
            ) == 0
            {
                return Some(Vec::new());
            }
            Some(buf[..n as usize].to_vec())
        }
    }

    /// Windows has no Ctrl+Z suspend: zigzag ignores it there.
    pub fn suspend_process() -> bool {
        false
    }
}
