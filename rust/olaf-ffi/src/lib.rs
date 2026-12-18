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

//! `libolaf.so` in Rust.
//!
//! Upstream's `make lib` builds the C core as a shared library, and the
//! Python wrapper (`targets/python-wrapper`) compiles a CFFI extension against
//! the C headers and links it. This crate exports the same functions with the
//! same structures, so the extension loads this library instead and works
//! unchanged. The work is done by the `olaf` crate (the Rust port of the
//! core); this crate adds the C structures and the C ownership rules around
//! it. The LMDB index (`olaf_db.c`) is ported here in full, including the
//! parts the `olaf_c` port never needed: the process-wide environment
//! registry, extraction profiles, range scans, metadata visits and imports.
//!
//! Text the C library prints goes through C's own `stdout` and `stderr`
//! (see [`cio`]), so it is buffered and ordered exactly as `printf` output.

#![allow(
    clippy::missing_safety_doc,
    reason = "the C headers document the contracts; every export takes C pointers"
)]

pub mod cio;
pub mod config;
pub mod db;
pub mod extractors;
pub mod features;
pub mod fft;
pub mod matcher;
pub mod writer;

/// Sets C's `errno`, as the C constructors do before returning NULL.
pub(crate) fn set_errno(value: libc::c_int) {
    // SAFETY: __errno_location returns this thread's errno slot.
    unsafe { *libc::__errno_location() = value };
}

/// The C layouts, as gcc reports them for x86_64 and aarch64 Linux
/// (`sizeof` and `offsetof` on the headers in `src/`).
#[cfg(all(test, target_os = "linux", target_pointer_width = "64"))]
mod layout {
    use std::mem::{offset_of, size_of};

    use crate::config::OlafConfig;
    use crate::db::{OlafDbStats, OlafDbStorage, OlafResourceMetadata};
    use crate::extractors::{OlafEventPoint, OlafEventPoints, OlafFingerprint, OlafFingerprints};
    use crate::features::{OlafFeatureBatch, OlafFeatureReader, OlafFeatureTotals};

    #[test]
    fn structs_match_c() {
        assert_eq!(size_of::<OlafConfig>(), 160);
        assert_eq!(offset_of!(OlafConfig, sqrt_magnitude), 72);
        assert_eq!(offset_of!(OlafConfig, min_match_time_diff), 120);
        assert_eq!(offset_of!(OlafConfig, max_db_collisions), 136);
        assert_eq!(offset_of!(OlafConfig, pcm_read), 144);
        assert_eq!(size_of::<OlafFeatureReader>(), 24);
        assert_eq!(size_of::<OlafFeatureBatch>(), 48);
        assert_eq!(size_of::<OlafFeatureTotals>(), 40);
        assert_eq!(size_of::<OlafResourceMetadata>(), 528);
        assert_eq!(size_of::<OlafDbStats>(), 16);
        assert_eq!(size_of::<OlafDbStorage>(), 24);
        assert_eq!(size_of::<OlafEventPoint>(), 16);
        assert_eq!(size_of::<OlafFingerprint>(), 36);
        assert_eq!(size_of::<OlafFingerprints>(), 16);
        assert_eq!(size_of::<OlafEventPoints>(), 16);
    }

    #[test]
    fn feature_workspace_size_matches_c() {
        // sizeof(Olaf_Features) is 2232; the rest is the default settings'
        // filter history, event points and fingerprints.
        let c = crate::config::olaf_config_default();
        // SAFETY: c is a fresh configuration, destroyed once.
        unsafe {
            assert_eq!(crate::features::olaf_features_bytes(c), 65_736);
            crate::config::olaf_config_destroy(c);
        }
    }
}
