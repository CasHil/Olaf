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

//! `olaf print`: JSON Lines diagnostics for one input. The diagnostics
//! module of the core is ported separately; until it lands this command
//! reports that it is unavailable.

use crate::config::Config;
use crate::error::{Error, Result};
use crate::util::AudioFile;

pub fn run(config: &Config, _file: &AudioFile, _verbose: bool) -> Result<()> {
    crate::log::err(format_args!(
        "Failed to extract diagnostics for preset '{}': not part of this build yet",
        config.preset
    ));
    Err(Error::ProcessingFailed)
}
