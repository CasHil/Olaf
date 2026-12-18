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

//! The browser module `olaf.wasm` (upstream's `src/olaf_wasm.c`), on the
//! `no_std` core: live matching against the reference compiled into the
//! module, with the in-memory index and the embedded settings.
//!
//! Built for `wasm32-unknown-unknown`, it has the exports and imports of
//! the C module, so `targets/wasm/js/olaf_wasm.js`, the demos and
//! `targets/wasm/olaf_wasm_test.mjs` load it unchanged:
//!
//! * exports `memory`, `_initialize`, `malloc`, `free`,
//!   `olaf_wasm_set_visualize`, `olaf_wasm_describe` and
//!   `olaf_fingerprint_match`;
//! * imports `env.olaf_fp_matcher_callback`, `env.olaf_spectrum_callback`
//!   and `env.olaf_event_point_callback`. It needs none of the WASI calls
//!   the C library makes; the loader still offers them.
//!
//! [`Module`] is the platform-free part, tested on the host; the exported
//! functions at the bottom only move pointers.

use olaf::config::Config;
use olaf::ep_extractor::BINS;
use olaf::listener::{Block, Listener};
use olaf::matcher::Match;
use olaf::mem::{reference, MemDb};

/// Where the module's callbacks go: the JavaScript imports in the browser,
/// a recorder in the tests.
pub trait Env {
    /// `olaf_fp_matcher_callback`.
    fn on_match(m: &Match<'_>);
    /// `olaf_spectrum_callback`: one block's magnitudes.
    fn on_spectrum(block_index: i32, magnitudes: &[f32; BINS]);
    /// `olaf_event_point_callback`.
    fn on_event_point(time_index: i32, frequency_bin: i32, magnitude: f32);
}

/// The state of `olaf_wasm.c` (`struct Olaf_Wasm_State`).
pub struct Module {
    config: &'static Config,
    listener: Listener<'static, MemDb<'static>, fn(&Match<'_>)>,
}

/// `int` as C converts a `size_t` to it.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    reason = "C's implicit size_t to int conversion"
)]
fn c_int(n: usize) -> i32 {
    n as i32
}

impl Module {
    /// `olaf_wasm_init`: the embedded settings and the compiled-in reference.
    ///
    /// # Panics
    /// Never: the embedded settings are valid.
    #[must_use]
    pub fn new<E: Env>() -> Module {
        let config: &'static Config = Box::leak(Box::new(Config::esp_32()));
        let on_match: fn(&Match<'_>) = E::on_match;
        let mut listener = Listener::new(config, MemDb::new(reference()), on_match)
            .expect("the embedded settings are valid"); // INFALLIBLE: fixed settings
        listener.keep_peaks();
        Module { config, listener }
    }

    /// `olaf_wasm_describe`: sample rate, block size, step size and the
    /// event point latency in blocks.
    #[must_use]
    pub fn describe(&self) -> [i32; 4] {
        let c = self.config;
        [
            c.audio_sample_rate,
            c.audio_block_size,
            c.audio_step_size,
            c.filter_size_time - 1 - c.half_filter_size_time,
        ]
    }

    /// `olaf_fingerprint_match`: adds mono samples at 16 kHz and returns the
    /// index of the current audio block, or -1 once extraction failed.
    /// With `visualize`, every block's spectrum and new event points go to
    /// `E` before the block is matched.
    pub fn fingerprint_match<E: Env>(&mut self, samples: &[f32], visualize: bool) -> i32 {
        // Display the physical center. Hashes retain the legacy time label.
        let correction = 2 * self.config.half_filter_size_time + 1 - self.config.filter_size_time;
        self.listener.push_observed(samples, |block: &Block<'_>| {
            if visualize {
                E::on_spectrum(c_int(block.index), block.magnitudes);
                for ep in block.peaks {
                    E::on_event_point(ep.time_index + correction, ep.frequency_bin, ep.magnitude);
                }
            }
        });
        if self.listener.failed() {
            -1
        } else {
            c_int(self.listener.blocks())
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod exports;

#[cfg(test)]
#[allow(clippy::cast_precision_loss, reason = "small test data")]
mod tests {
    use super::*;
    use std::cell::RefCell;

    thread_local! {
        static CALLS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }

    struct Recorder;

    impl Env for Recorder {
        fn on_match(m: &Match<'_>) {
            CALLS.with_borrow_mut(|c| c.push(format!("match {}", m.match_count)));
        }
        fn on_spectrum(block_index: i32, magnitudes: &[f32; BINS]) {
            let loud = magnitudes.iter().filter(|&&m| m > 0.0).count();
            CALLS.with_borrow_mut(|c| c.push(format!("spectrum {block_index} {loud}")));
        }
        fn on_event_point(time_index: i32, frequency_bin: i32, _: f32) {
            CALLS.with_borrow_mut(|c| c.push(format!("ep {time_index} {frequency_bin}")));
        }
    }

    fn calls() -> Vec<String> {
        CALLS.with_borrow_mut(core::mem::take)
    }

    #[test]
    fn describes_the_embedded_grid() {
        assert_eq!(Module::new::<Recorder>().describe(), [16000, 1024, 256, 5]);
    }

    #[test]
    fn returns_the_block_index_and_reports_blocks_when_asked() {
        let mut m = Module::new::<Recorder>();
        let samples: Vec<f32> = (0..16000)
            .map(|i| ((i * 7919 % 2003) as f32 / 1001.0 - 1.0) * 0.5)
            .collect();
        assert_eq!(m.fingerprint_match::<Recorder>(&samples[..255], false), 0);
        assert_eq!(
            m.fingerprint_match::<Recorder>(&samples[255..256 * 3], false),
            3
        );
        assert!(calls().is_empty());
        assert_eq!(
            m.fingerprint_match::<Recorder>(&samples[256 * 3..256 * 4], true),
            4
        );
        assert_eq!(calls(), ["spectrum 3 512"]);
        let blocks = m.fingerprint_match::<Recorder>(&samples[256 * 4..], true);
        assert_eq!(blocks, 62);
        let calls = calls();
        let spectra: Vec<_> = calls.iter().filter(|c| c.starts_with("spectrum")).collect();
        assert_eq!(spectra.len(), 58);
        assert_eq!(spectra.last().map(|s| s.as_str()), Some("spectrum 61 512"));
        // Event points carry the block of the filter's centre: one block
        // later than the legacy time index the fingerprints use.
        let first_ep = calls
            .iter()
            .find(|c| c.starts_with("ep"))
            .expect("event points");
        let time: i32 = first_ep.split(' ').nth(1).unwrap().parse().unwrap();
        assert!(time >= 1, "{first_ep}");
        assert!(calls
            .iter()
            .all(|c| !c.starts_with("match") || c == "match 0"));
    }
}
