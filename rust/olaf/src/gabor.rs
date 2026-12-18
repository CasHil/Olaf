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

//! The Gabor (constant-Q) pipeline of Olaf's `gabor-pair`, `gabor-triplet`
//! and `robust` presets: a [`Frontend`] that turns PCM into log-frequency
//! spectra (`olaf_spectral_frontend.c`, Gabor path), [`crate::log_peaks`],
//! [`crate::geometry`], and with `lmdb` the desktop runner
//! (`olaf_gabor.c`) and the diagnostics printer (`olaf_diagnostics.c`).

mod frontend;
pub use frontend::{Frame, Frontend};

#[cfg(feature = "std")]
pub mod diagnostics;
#[cfg(feature = "lmdb")]
mod runner;
#[cfg(feature = "lmdb")]
pub use runner::{run, Mode, Report, Settings, Stats};

/// Fills a buffer with samples and returns how many it wrote, zero at the
/// end of input or a negative value on error (`pcmRead`).
pub type Source<'a> = dyn FnMut(&mut [f32]) -> i32 + 'a;

use crate::geometry::{INVARIANT, PAIR, TRIPLET};

/// Gabor settings that complement [`crate::config::Config`]
/// (`Olaf_Gabor_Config`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GaborConfig {
    /// Fingerprint layout: [`PAIR`], [`TRIPLET`] or [`INVARIANT`].
    pub strategy: i32,
    /// Frequency bands per octave.
    pub bands: i32,
    /// Lowest band centre in Hz.
    pub low: i32,
    /// Highest band centre in Hz.
    pub high: i32,
    /// Tuning reference in Hz.
    pub reference: i32,
    /// Minimum robust match score.
    pub threshold: f64,
    /// Return candidates before acceptance filtering.
    pub candidates: bool,
    /// Invariant search policy.
    pub lookup: crate::geometry::Lookup,
    /// Invariant combinations per anchor when indexing; zero keeps five.
    pub index_triplets: i32,
    /// Query-only combination limit; zero keeps five.
    pub query_triplets: i32,
}

impl GaborConfig {
    /// The settings of a Gabor preset of the desktop CLI
    /// (`olaf_cli_config.zig`): `gabor-pair`, `gabor-triplet` or `robust`.
    #[must_use]
    pub fn preset(name: &str) -> Option<GaborConfig> {
        let (strategy, bands) = match name {
            "gabor-pair" => (PAIR, 24),
            "gabor-triplet" => (TRIPLET, 24),
            "robust" => (INVARIANT, 36),
            _ => return None,
        };
        let robust = strategy == INVARIANT;
        Some(GaborConfig {
            strategy,
            bands,
            low: 100,
            high: 4000,
            reference: 440,
            // `min_score: f32 = 0.05`, widened to double.
            threshold: f64::from(0.05f32),
            candidates: false,
            lookup: if robust {
                crate::geometry::Lookup::Adaptive
            } else {
                crate::geometry::Lookup::Broad
            },
            index_triplets: if robust { 2 } else { 5 },
            query_triplets: 5,
        })
    }

    /// Applies the preset's changes to the common settings, as the desktop
    /// CLI does when no setting was given explicitly. `None` for a name that
    /// is not a Gabor preset.
    pub fn apply_preset(name: &str, config: &mut crate::config::Config) -> Option<GaborConfig> {
        let g = GaborConfig::preset(name)?;
        let robust = g.strategy == INVARIANT;
        config.search_range = 5;
        if robust {
            config.filter_size_time = 32;
            config.half_filter_size_time = 16;
        } else {
            config.min_match_count = 32;
        }
        config.min_event_point_magnitude = if robust { 0.000_01 } else { 0.0001 };
        config.filter_size_frequency = if robust { 13 } else { 9 };
        config.half_filter_size_frequency = config.filter_size_frequency / 2;
        Some(g)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::geometry::Lookup;

    #[test]
    fn presets_follow_the_desktop_cli() {
        crate::test_util::time_limited(|| {
            assert!(GaborConfig::preset("olaf").is_none());
            let mut c = Config::default_desktop();
            assert!(GaborConfig::apply_preset("olaf-lite", &mut c).is_none());
            for (name, strategy, bands, fsf, fst, min_match, magnitude, lookup, index) in [
                (
                    "gabor-pair",
                    PAIR,
                    24,
                    9,
                    c.filter_size_time,
                    32,
                    0.0001,
                    Lookup::Broad,
                    5,
                ),
                (
                    "gabor-triplet",
                    TRIPLET,
                    24,
                    9,
                    c.filter_size_time,
                    32,
                    0.0001,
                    Lookup::Broad,
                    5,
                ),
                (
                    "robust",
                    INVARIANT,
                    36,
                    13,
                    32,
                    c.min_match_count,
                    0.000_01,
                    Lookup::Adaptive,
                    2,
                ),
            ] {
                let mut c = Config::default_desktop();
                let g = GaborConfig::apply_preset(name, &mut c).unwrap();
                assert_eq!(
                    (g.strategy, g.bands, g.low, g.high, g.reference),
                    (strategy, bands, 100, 4000, 440)
                );
                assert_eq!(
                    (g.lookup, g.index_triplets, g.query_triplets, g.candidates),
                    (lookup, index, 5, false)
                );
                assert_eq!(g.threshold.to_bits(), f64::from(0.05f32).to_bits());
                assert_eq!(c.search_range, 5);
                assert_eq!(
                    (c.filter_size_frequency, c.half_filter_size_frequency),
                    (fsf, fsf / 2),
                    "{name}"
                );
                assert_eq!(
                    (c.filter_size_time, c.half_filter_size_time),
                    (fst, fst / 2),
                    "{name}"
                );
                assert_eq!(c.min_match_count, min_match, "{name}");
                assert_eq!(
                    c.min_event_point_magnitude.to_bits(),
                    f32::to_bits(magnitude),
                    "{name}"
                );
            }
        });
    }
}
