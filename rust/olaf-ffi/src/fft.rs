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

//! `olaf_fft.h`: a Hamming-windowed forward FFT of one audio block, in place.

use std::ptr;

use olaf_core::pffft::Pffft;
use olaf_core::window::HAMMING_1024;

use crate::config::{self, OlafConfig};

/// `Olaf_FFT`.
pub struct OlafFft {
    fft: Pffft,
    input: Vec<f32>,
    output: Vec<f32>,
}

/// A windowed FFT for the configured block size (which must be 1024).
#[no_mangle]
pub unsafe extern "C" fn olaf_fft_new(config: *mut OlafConfig) -> *mut OlafFft {
    // SAFETY: the caller passes NULL or a live configuration.
    let c = unsafe { config::get(config) };
    if !config::check(config::fft_error(c)) {
        return ptr::null_mut();
    }
    let Some(fft) = Pffft::new(HAMMING_1024.len()) else {
        crate::set_errno(libc::ENOMEM);
        return ptr::null_mut();
    };
    Box::into_raw(Box::new(OlafFft {
        fft,
        input: vec![0.0; HAMMING_1024.len()],
        output: vec![0.0; HAMMING_1024.len()],
    }))
}

/// Replaces the 1024 samples at `audio_data` with their ordered real FFT.
#[no_mangle]
pub unsafe extern "C" fn olaf_fft_forward(olaf_fft: *mut OlafFft, audio_data: *mut f32) {
    // SAFETY: the caller passes a live FFT and a block of 1024 floats.
    let (f, audio) = unsafe {
        (
            &mut *olaf_fft,
            std::slice::from_raw_parts_mut(audio_data, HAMMING_1024.len()),
        )
    };
    for ((x, s), w) in f.input.iter_mut().zip(audio.iter()).zip(&HAMMING_1024) {
        *x = s * w;
    }
    f.fft.forward(&f.input, &mut f.output);
    audio.copy_from_slice(&f.output);
}

/// Frees an FFT.
#[no_mangle]
pub unsafe extern "C" fn olaf_fft_destroy(olaf_fft: *mut OlafFft) {
    if !olaf_fft.is_null() {
        // SAFETY: olaf_fft came from olaf_fft_new.
        drop(unsafe { Box::from_raw(olaf_fft) });
    }
}
