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

//! `olaf print` (`olaf_cli_cmd_print.zig`): JSON Lines diagnostics for one
//! input with the configured preset, written by the core's
//! `olaf::gabor::diagnostics::print_index`.

use std::io::Write as _;

use crate::audio::Stream;
use crate::config::Config;
use crate::error::{Error, Result};
use crate::session;
use crate::util::AudioFile;

pub fn run(config: &Config, file: &AudioFile, verbose: bool) -> Result<()> {
    let core = session::core_config(config)?;
    let mut stream = Stream::open(file, config)?;
    let mut read = stream.pcm();
    let profile = session::extraction_profile(config);
    let int = |v: u32| i32::try_from(v).unwrap_or(i32::MAX);
    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::with_capacity(1 << 16, stdout.lock());
    let ok = olaf::gabor::diagnostics::print_index(
        &core,
        &mut *read,
        &config.preset,
        &profile,
        int(config.bands_per_octave),
        int(config.minimum_frequency),
        int(config.maximum_frequency),
        int(config.reference_frequency),
        int(config.robust_index_triplets),
        verbose,
        &mut out,
    );
    let flushed = out.flush().is_ok();
    drop(out);
    if !(ok && flushed) {
        crate::log::err(format_args!(
            "Failed to extract diagnostics for preset '{}'",
            config.preset
        ));
        return Err(Error::ProcessingFailed);
    }
    Ok(())
}
