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

//! Decoding through the vendored FFmpeg (`targets/cli/audio.zig` over
//! upstream's `decoder.c`): every input becomes mono f32 at the target rate,
//! read in fragments for fragmented queries.

use std::ffi::{c_char, c_int, c_void, CStr, CString};

use crate::config::Config;
use crate::error::{Error, Result};
use crate::util::AudioFile;

#[repr(C)]
struct Decoder {
    _p: [u8; 0],
}

extern "C" {
    fn audio_init();
    fn audio_open(
        path: *const c_char,
        data: *const u8,
        size: usize,
        rate: c_int,
        raw: c_int,
    ) -> *mut Decoder;
    fn audio_read(decoder: *mut c_void, out: *mut f32, count: c_int) -> c_int;
    fn audio_next(decoder: *mut Decoder, duration: i64, overlap: c_int) -> c_int;
    fn audio_destroy(decoder: *mut Decoder);
    fn audio_tag(
        decoder: *mut Decoder,
        previous: *const c_void,
        key: *mut *const c_char,
        value: *mut *const c_char,
    ) -> *const c_void;
    fn audio_export(decoder: *mut Decoder, path: *const c_char, wav: c_int) -> c_int;
    fn audio_preview(
        decoder: *mut Decoder,
        start: f64,
        seconds: f64,
        wav: c_int,
        bytes: *mut *mut u8,
    ) -> c_int;
    fn audio_free(bytes: *mut c_void);
}

/// Limits FFmpeg's logging to errors, before any worker starts.
pub fn init() {
    // SAFETY: sets a process-wide log level; no other effect.
    unsafe { audio_init() };
}

fn c_path(path: &str) -> Result<CString> {
    CString::new(path).map_err(|_| Error::AudioOpenFailed)
}

/// One open input.
pub struct Stream {
    decoder: *mut Decoder,
    offset: u64,
}

// SAFETY: a decoder is used by one thread at a time; it owns its buffers.
unsafe impl Send for Stream {}

impl Stream {
    /// Opens a command-line input: a file, standard input (`-`), or raw f32
    /// samples on standard input (`--stdin-format f32le`).
    pub fn open(item: &AudioFile, cfg: &Config) -> Result<Stream> {
        if item.raw_pipe {
            // SAFETY: a NULL path reads standard input.
            let d = unsafe {
                audio_open(
                    std::ptr::null(),
                    std::ptr::null(),
                    0,
                    cfg.target_sample_rate as c_int,
                    1,
                )
            };
            return Stream::wrap(d);
        }
        Stream::file(&item.path, cfg.target_sample_rate)
    }

    /// Opens a file (`-` for standard input); `.raw` files are f32 samples.
    pub fn file(path: &str, rate: u32) -> Result<Stream> {
        let pipe = path == "-";
        let raw = path.len() >= 4 && path[path.len() - 4..].eq_ignore_ascii_case(".raw");
        let name = c_path(path)?;
        // SAFETY: name outlives the call; a NULL path reads standard input.
        let d = unsafe {
            audio_open(
                if pipe {
                    std::ptr::null()
                } else {
                    name.as_ptr()
                },
                std::ptr::null(),
                0,
                rate as c_int,
                c_int::from(raw),
            )
        };
        Stream::wrap(d)
    }

    /// Decodes an in-memory file (an upload). `data` must outlive the stream.
    pub fn memory(data: &[u8], rate: u32) -> Result<Stream> {
        if data.is_empty() {
            return Err(Error::AudioOpenFailed);
        }
        // SAFETY: the decoder borrows data until it is destroyed; callers
        // keep the bytes alive for the stream's lifetime.
        let d = unsafe {
            audio_open(
                std::ptr::null(),
                data.as_ptr(),
                data.len(),
                rate as c_int,
                0,
            )
        };
        Stream::wrap(d)
    }

    fn wrap(d: *mut Decoder) -> Result<Stream> {
        if d.is_null() {
            return Err(Error::AudioOpenFailed);
        }
        Ok(Stream {
            decoder: d,
            offset: 0,
        })
    }

    /// Starts the next fragment of `fragment_duration_in_seconds` with
    /// `fragment_overlap_in_seconds` replayed; returns its start in seconds,
    /// or `None` at the end.
    pub fn next(&mut self, cfg: &Config) -> Result<Option<f32>> {
        let rate = i64::from(cfg.target_sample_rate);
        let overlap = c_int::try_from(rate * i64::from(cfg.fragment_overlap_in_seconds))
            .map_err(|_| Error::InvalidConfigValue)?;
        // SAFETY: the decoder is open.
        let rc = unsafe {
            audio_next(
                self.decoder,
                rate * i64::from(cfg.fragment_duration_in_seconds),
                overlap,
            )
        };
        if rc < 0 {
            return Err(Error::AudioOpenFailed);
        }
        if rc == 0 {
            return Ok(None);
        }
        let start = self.offset;
        self.offset +=
            u64::from(cfg.fragment_duration_in_seconds - cfg.fragment_overlap_in_seconds);
        Ok(Some(start as f32))
    }

    /// Fills `out` with samples: the count, 0 at the end, negative on error.
    #[expect(
        dead_code,
        reason = "used by the REST server and browser UI (PARITY.md phase 7)"
    )]
    pub fn read(&mut self, out: &mut [f32]) -> i32 {
        let count = c_int::try_from(out.len()).unwrap_or(c_int::MAX);
        // SAFETY: out has room for count samples.
        unsafe { audio_read(self.decoder.cast(), out.as_mut_ptr(), count) }
    }

    /// A sample source for the core's reader that reads from this stream.
    /// The stream must outlive the reader.
    pub fn pcm(&mut self) -> olaf::reader::PcmRead {
        let decoder = SendPtr(self.decoder);
        Box::new(move |out: &mut [f32]| {
            let d = &decoder;
            let count = c_int::try_from(out.len()).unwrap_or(c_int::MAX);
            // SAFETY: the stream outlives the reader (see above).
            unsafe { audio_read(d.0.cast(), out.as_mut_ptr(), count) }
        })
    }

    /// Container tags, in container order.
    pub fn tags(&self) -> Vec<(Vec<u8>, Vec<u8>)> {
        let mut out = Vec::new();
        let mut prev: *const c_void = std::ptr::null();
        loop {
            let (mut key, mut value): (*const c_char, *const c_char) =
                (std::ptr::null(), std::ptr::null());
            // SAFETY: the decoder is open; key and value are valid out pointers.
            let item = unsafe { audio_tag(self.decoder, prev, &mut key, &mut value) };
            if item.is_null() {
                return out;
            }
            prev = item;
            // SAFETY: FFmpeg's dictionary strings are NUL-terminated and live
            // until the decoder is destroyed.
            let (k, v) = unsafe {
                (
                    CStr::from_ptr(key).to_bytes().to_vec(),
                    CStr::from_ptr(value).to_bytes().to_vec(),
                )
            };
            out.push((k, v));
        }
    }

    /// Writes the rest of the stream as mono f32 or a 16-bit WAV.
    pub fn export(&mut self, path: &str, wav: bool) -> Result<()> {
        let dest = c_path(path)?;
        // SAFETY: the decoder is open and dest outlives the call.
        if unsafe { audio_export(self.decoder, dest.as_ptr(), c_int::from(wav)) } < 0 {
            return Err(Error::AudioExportFailed);
        }
        Ok(())
    }
}

/// An excerpt of a file (or of `data` when `path` is `None`) as stereo
/// 44.1 kHz WAV or AAC bytes, for the web page (`preview.zig`).
pub fn preview(
    path: Option<&str>,
    data: &[u8],
    start: f64,
    seconds: f64,
    wav: bool,
) -> Option<Vec<u8>> {
    let name = match path {
        Some(p) => Some(CString::new(p).ok()?),
        None if data.is_empty() => return None,
        None => None,
    };
    // SAFETY: name and data outlive the decoder, destroyed below.
    let d = unsafe {
        audio_open(
            name.as_ref().map_or(std::ptr::null(), |n| n.as_ptr()),
            if name.is_none() {
                data.as_ptr()
            } else {
                std::ptr::null()
            },
            data.len(),
            44100,
            0,
        )
    };
    let stream = Stream::wrap(d).ok()?;
    let mut bytes: *mut u8 = std::ptr::null_mut();
    // SAFETY: the decoder is open; bytes receives an av_malloc'd buffer.
    let n = unsafe { audio_preview(stream.decoder, start, seconds, c_int::from(wav), &mut bytes) };
    let out = (n > 0 && !bytes.is_null())
        // SAFETY: FFmpeg returned n bytes at bytes, freed below.
        .then(|| unsafe { std::slice::from_raw_parts(bytes, n as usize) }.to_vec());
    // SAFETY: allocated by FFmpeg for this call (or null).
    unsafe { audio_free(bytes.cast()) };
    out
}

struct SendPtr(*mut Decoder);

impl Drop for Stream {
    fn drop(&mut self) {
        // SAFETY: the decoder was opened by this stream and is released once.
        unsafe { audio_destroy(self.decoder) };
    }
}

/// `to_raw` / `to_wav`: converts `path` at `rate` into `output`.
pub fn convert(path: &str, output: &str, rate: u32, wav: bool) -> Result<()> {
    let mut stream = Stream::file(path, rate)?;
    stream.export(output, wav)
}
