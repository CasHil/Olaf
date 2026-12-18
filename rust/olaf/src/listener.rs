//! Live matching on a microcontroller: the audio loop of upstream's ESP32
//! sketch (`targets/ESP32/esp32_inmp441_olaf/esp32_inmp441_olaf.ino`).
//!
//! Samples arrive in small pieces. They fill a 1024-sample block; every full
//! block is windowed, transformed and handed to the feature extractor and the
//! matcher, then shifted by one hop. As in the sketch, the first block starts
//! with `block - hop` zeros. Matches go to the callback, every
//! `print_result_every` seconds with the embedded settings.
//!
//! This module has no platform code: the firmware reads the microphone and
//! reacts to matches; [`Listener`] does the rest. It works without `std`.

use alloc::{vec, vec::Vec};

use crate::config::Config;
use crate::ep_extractor::BINS;
use crate::features::{Features, Status, Totals};
use crate::index::Index;
use crate::matcher::{Match, Matcher};
use crate::pffft::Pffft;
use crate::window::HAMMING_1024;

const BLOCK: usize = 1024;

/// Converts one microphone sample as the sketch does: amplify with integer
/// wrap-around to 16 bits, then scale to `[-1, 1)`.
pub fn i16_sample(sample: i16, gain: u16) -> f32 {
    let amplified = (gain as i32 * sample as i32) as i16;
    amplified as f32 / 32768.0
}

/// Matches a live stream against an index (the sketch's `process_audio_block`
/// and `loop`).
pub struct Listener<'a, I: Index, F: FnMut(&Match<'_>)> {
    config: &'a Config,
    block: Vec<f32>,
    index: usize,
    fft: Pffft,
    fft_in: Vec<f32>,
    fft_out: Vec<f32>,
    power: [f32; BINS],
    features: Features,
    matcher: Matcher<'a, F>,
    db: I,
    failed: bool,
}

impl<'a, I: Index, F: FnMut(&Match<'_>)> Listener<'a, I, F> {
    /// A listener with these settings (normally [`Config::esp_32`]) on `db`.
    /// Returns `None` for invalid settings or a block size other than 1024.
    pub fn new(config: &'a Config, db: I, on_result: F) -> Option<Self> {
        if config.error().is_some() || config.audio_block_size as usize != BLOCK {
            return None;
        }
        let hop = config.audio_step_size as usize;
        if hop == 0 || hop > BLOCK {
            return None;
        }
        Some(Listener {
            config,
            block: vec![0.0; BLOCK],
            index: BLOCK - hop,
            fft: Pffft::new(BLOCK)?,
            fft_in: vec![0.0; BLOCK],
            fft_out: vec![0.0; BLOCK],
            power: [0.0; BINS],
            features: Features::new(config, true),
            matcher: Matcher::new(config, on_result),
            db,
            failed: false,
        })
    }

    /// Whether extraction failed; the sketch then stops processing audio.
    pub fn failed(&self) -> bool {
        self.failed
    }

    /// Frame, peak and fingerprint counts so far.
    pub fn totals(&self) -> &Totals {
        self.features.totals()
    }

    /// The index matched against.
    pub fn index(&mut self) -> &mut I {
        &mut self.db
    }

    /// Adds samples (mono, at the configured rate, in `[-1, 1)`).
    pub fn push(&mut self, samples: &[f32]) {
        let hop = self.config.audio_step_size as usize;
        for &s in samples {
            if self.failed {
                return;
            }
            self.block[self.index] = s;
            self.index += 1;
            if self.index == BLOCK {
                self.process_block();
                self.block.copy_within(hop.., 0);
                self.index = BLOCK - hop;
            }
        }
    }

    fn process_block(&mut self) {
        for ((x, &s), &w) in self.fft_in.iter_mut().zip(&self.block).zip(HAMMING_1024.iter()) {
            *x = s * w;
        }
        self.fft.forward(&self.fft_in, &mut self.fft_out);
        for (p, c) in self.power.iter_mut().zip(self.fft_out.chunks_exact(2)) {
            let power = c[0] * c[0] + c[1] * c[1];
            *p = if self.config.sqrt_magnitude {
                crate::math::sqrt(power as f64) as f32
            } else {
                power
            };
        }
        self.features.push(&self.power);
        loop {
            match self.features.next() {
                Status::Ready => {
                    let fingerprints = self.features.fingerprints();
                    if !fingerprints.is_empty() {
                        self.matcher.match_fingerprints(&mut self.db, fingerprints);
                    }
                }
                Status::Error => {
                    self.failed = true;
                    return;
                }
                _ => return,
            }
        }
    }
}
