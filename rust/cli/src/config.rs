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

//! The JSON configuration (`targets/cli/olaf_cli_config.zig`): defaults,
//! loading from `~/.olaf/olaf_config.json` or next to the executable,
//! presets, bounds and the cross-setting checks.

use crate::error::{Error, Result};
use crate::json::Value;
use crate::log;
use crate::zfmt;

/// A setting's value, for the generic loading and printing code.
pub enum Val<'a> {
    Str(&'a str),
    List(&'a [String]),
    Bool(bool),
    U32(u32),
    F32(f32),
}

macro_rules! settings {
    ($($name:ident: $ty:ty = $default:expr,)*) => {
        /// Every setting, in the order upstream declares, loads and prints them.
        #[derive(Clone, Debug)]
        pub struct Config {
            /// Absolute path of the config file loaded, or `None` for defaults.
            pub config_path: Option<String>,
            /// `$HOME` (or `%USERPROFILE%`), for `~/` in paths.
            pub home: Option<String>,
            $(pub $name: $ty,)*
        }

        impl Default for Config {
            fn default() -> Config {
                Config { config_path: None, home: None, $($name: $default,)* }
            }
        }

        /// The names of all settings.
        pub const NAMES: &[&str] = &[$(stringify!($name),)*];

        impl Config {
            fn value(&self, name: &str) -> Option<Val<'_>> {
                match name {
                    $(stringify!($name) => Some(Setting::val(&self.$name)),)*
                    _ => None,
                }
            }

            fn load_all(&mut self, obj: Option<&[(String, Value)]>) -> Result<()> {
                $(
                    self.$name = Setting::load(obj, stringify!($name), std::mem::take(&mut self.$name))?;
                )*
                Ok(())
            }
        }
    };
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

settings! {
    db_folder: String = "~/.olaf/db/".into(),
    cache_folder: String = "~/.olaf/cache".into(),
    check_incoming_audio: bool = true,
    skip_duplicates: bool = true,
    fragment_duration_in_seconds: u32 = 30,
    fragment_overlap_in_seconds: u32 = 5,
    target_sample_rate: u32 = 16000,
    allowed_audio_file_extensions: Vec<String> = strings(&[
        ".3g2", ".3gp", ".aac", ".ac3", ".aif", ".aifc", ".aiff", ".amr",
        ".ape", ".asf", ".au", ".avi", ".awb", ".caf", ".dff", ".dfpwm",
        ".dsf", ".dts", ".dtshd", ".eac3", ".ec3", ".flac", ".flv", ".loas",
        ".m2a", ".m2ts", ".m4a", ".m4b", ".m4v", ".mka", ".mkv", ".mlp",
        ".mov", ".mp1", ".mp2", ".mp3", ".mp4", ".mpa", ".mpc", ".mpeg",
        ".mpg", ".mts", ".oga", ".ogg", ".ogv", ".opus", ".qoa", ".ra",
        ".raw", ".rm", ".rmvb", ".shn", ".snd", ".spx", ".tak", ".thd",
        ".truehd", ".ts", ".tta", ".vob", ".voc", ".w64", ".wav", ".wave",
        ".weba", ".webm", ".wma", ".wmv", ".wv", ".xwma",
    ]),
    rest_listen: String = "127.0.0.1:8920".into(),
    rest_append_db_path_with_addr: bool = true,
    rest_max_body_mb: u32 = 512,
    rest_workers: u32 = 4,
    rest_ui: bool = false,
    rest_lb_listen: String = "127.0.0.1:9920".into(),
    rest_lb_backends: Vec<String> = strings(&["http://127.0.0.1:8921", "http://127.0.0.1:8920"]),
    rest_lb_store_strategy: String = "random".into(),
    has_min_match_count: u32 = 20,
    preset: String = "olaf".into(),
    spectral_backend: String = "fft".into(),
    fingerprint_strategy: String = "triplet".into(),
    matching_strategy: String = "offset".into(),
    robust_lookup: String = "broad".into(),
    robust_index_triplets: u32 = 5,
    robust_query_triplets: u32 = 5,
    bands_per_octave: u32 = 24,
    minimum_frequency: u32 = 100,
    maximum_frequency: u32 = 4000,
    reference_frequency: u32 = 440,
    diagnostic_candidates: bool = false,
    min_score: f32 = 0.05,
    audio_block_size: u32 = 1024,
    audio_step_size: u32 = 128,
    bytes_per_audio_sample: u32 = 4,
    max_event_points: u32 = 60,
    event_point_threshold: u32 = 30,
    sqrt_magnitude: bool = false,
    filter_size_frequency: u32 = 103,
    filter_size_time: u32 = 24,
    min_event_point_magnitude: f32 = 0.001,
    max_event_point_usages: u32 = 10,
    min_frequency_bin: u32 = 9,
    max_frequency_bin: u32 = 470,
    verbose: bool = false,
    number_of_eps_per_fp: u32 = 3,
    use_magnitude_info: bool = false,
    min_time_distance: u32 = 2,
    max_time_distance: u32 = 33,
    min_freq_distance: u32 = 1,
    max_freq_distance: u32 = 128,
    max_fingerprints: u32 = 300,
    max_results: u32 = 50,
    search_range: u32 = 4,
    min_match_count: u32 = 6,
    min_pair_frame_runs: u32 = 1,
    min_match_time_diff: f32 = 0.0,
    keep_matches_for: f32 = 0.0,
    print_result_every: f32 = 0.0,
    max_db_collisions: u32 = 2500,
}

/// Loading and printing per setting type (`loadField`).
trait Setting: Sized {
    const EXPECTED: &'static str;
    fn val(&self) -> Val<'_>;
    fn has_type(v: &Value) -> bool;
    fn from_json(name: &str, v: &Value) -> Result<Self>;

    fn load(obj: Option<&[(String, Value)]>, name: &str, current: Self) -> Result<Self> {
        let Some(v) = obj.and_then(|o| o.iter().find(|(k, _)| k == name).map(|(_, v)| v)) else {
            return Ok(current);
        };
        if !Self::has_type(v) {
            log::err(format_args!(
                "config: '{name}' must be a {}",
                Self::EXPECTED
            ));
            return Err(Error::InvalidConfigValue);
        }
        Self::from_json(name, v)
    }
}

impl Setting for String {
    const EXPECTED: &'static str = "string";
    fn val(&self) -> Val<'_> {
        Val::Str(self)
    }
    fn has_type(v: &Value) -> bool {
        matches!(v, Value::String(_))
    }
    fn from_json(_: &str, v: &Value) -> Result<Self> {
        Ok(v.as_str().unwrap_or_default().to_owned())
    }
}

impl Setting for Vec<String> {
    const EXPECTED: &'static str = "list of strings";
    fn val(&self) -> Val<'_> {
        Val::List(self)
    }
    fn has_type(v: &Value) -> bool {
        matches!(v, Value::Array(items) if items.iter().all(|i| matches!(i, Value::String(_))))
    }
    fn from_json(_: &str, v: &Value) -> Result<Self> {
        let Value::Array(items) = v else {
            return Ok(Vec::new());
        };
        Ok(items
            .iter()
            .filter_map(|i| i.as_str().map(str::to_owned))
            .collect())
    }
}

impl Setting for bool {
    const EXPECTED: &'static str = "boolean";
    fn val(&self) -> Val<'_> {
        Val::Bool(*self)
    }
    fn has_type(v: &Value) -> bool {
        matches!(v, Value::Bool(_))
    }
    fn from_json(_: &str, v: &Value) -> Result<Self> {
        Ok(matches!(v, Value::Bool(true)))
    }
}

impl Setting for f32 {
    const EXPECTED: &'static str = "number";
    fn val(&self) -> Val<'_> {
        Val::F32(*self)
    }
    fn has_type(v: &Value) -> bool {
        matches!(v, Value::Float(_) | Value::Integer(_))
    }
    fn from_json(name: &str, v: &Value) -> Result<Self> {
        let value = match v {
            Value::Float(f) => *f,
            Value::Integer(i) => *i as f64,
            _ => 0.0,
        };
        if !value.is_finite() || value < 0.0 || value > f64::from(f32::MAX) {
            log::err(format_args!(
                "config: '{name}' = {} must be finite, nonnegative and fit f32",
                zfmt::shortest(value)
            ));
            return Err(Error::InvalidConfigValue);
        }
        Ok(value as f32)
    }
}

impl Setting for u32 {
    const EXPECTED: &'static str = "integer";
    fn val(&self) -> Val<'_> {
        Val::U32(*self)
    }
    fn has_type(v: &Value) -> bool {
        matches!(v, Value::Integer(_))
    }
    fn from_json(name: &str, v: &Value) -> Result<Self> {
        let Value::Integer(i) = *v else { return Ok(0) };
        let Ok(value) = u32::try_from(i) else {
            log::err(format_args!(
                "config: '{name}' = {i} is out of range (0..4294967295)"
            ));
            return Err(Error::InvalidConfigValue);
        };
        if !in_bounds(name, i64::from(value)) {
            let (min, max) = bounds(name);
            log::err(format_args!(
                "config: '{name}' = {value} is out of range ({}..{})",
                min.unwrap_or(0),
                max.unwrap_or(i64::from(i32::MAX))
            ));
            return Err(Error::InvalidConfigValue);
        }
        Ok(value)
    }
}

/// Numeric bounds, as in `olaf_config.schema.json`. Every integer setting
/// must in addition fit the C `int` it is copied into.
const BOUNDS: &[(&str, i64, Option<i64>)] = &[
    ("robust_index_triplets", 1, Some(10)),
    ("robust_query_triplets", 1, Some(10)),
    ("bands_per_octave", 1, Some(96)),
    ("minimum_frequency", 1, Some(23999)),
    ("maximum_frequency", 2, Some(23999)),
    ("reference_frequency", 1, Some(23999)),
    ("fragment_duration_in_seconds", 1, None),
    ("fragment_overlap_in_seconds", 0, None),
    ("target_sample_rate", 4000, Some(48000)),
    ("audio_block_size", 1024, Some(1024)),
    ("audio_step_size", 1, Some(1024)),
    ("bytes_per_audio_sample", 4, Some(4)),
    ("max_event_points", 1, None),
    ("event_point_threshold", 0, None),
    ("filter_size_frequency", 1, None),
    ("filter_size_time", 2, None),
    ("max_event_point_usages", 1, None),
    ("min_frequency_bin", 0, Some(511)),
    ("max_frequency_bin", 9, Some(511)),
    ("number_of_eps_per_fp", 2, Some(3)),
    ("min_time_distance", 1, None),
    ("max_time_distance", 1, None),
    ("min_freq_distance", 0, None),
    ("max_freq_distance", 0, None),
    ("max_fingerprints", 1, None),
    ("max_results", 1, None),
    ("search_range", 0, None),
    ("min_match_count", 1, None),
    ("min_pair_frame_runs", 1, Some(5)),
    ("max_db_collisions", 1, None),
    ("has_min_match_count", 1, None),
    ("rest_max_body_mb", 1, Some(4096)),
    ("rest_workers", 1, None),
];

fn bounds(name: &str) -> (Option<i64>, Option<i64>) {
    BOUNDS
        .iter()
        .find(|b| b.0 == name)
        .map_or((None, None), |b| (Some(b.1), b.2))
}

fn in_bounds(name: &str, v: i64) -> bool {
    let (min, max) = bounds(name);
    v <= i64::from(i32::MAX) && min.is_none_or(|m| v >= m) && max.is_none_or(|m| v <= m)
}

struct Preset {
    name: &'static str,
    backend: &'static str,
    fingerprint: &'static str,
    matcher: &'static str,
}

const PRESETS: &[Preset] = &[
    Preset {
        name: "olaf",
        backend: "fft",
        fingerprint: "triplet",
        matcher: "offset",
    },
    Preset {
        name: "olaf-lite",
        backend: "fft",
        fingerprint: "pair",
        matcher: "offset",
    },
    Preset {
        name: "gabor-pair",
        backend: "gabor",
        fingerprint: "pair",
        matcher: "offset",
    },
    Preset {
        name: "gabor-triplet",
        backend: "gabor",
        fingerprint: "triplet",
        matcher: "offset",
    },
    Preset {
        name: "robust",
        backend: "gabor",
        fingerprint: "invariant_triplet",
        matcher: "affine",
    },
];

fn invalid_selection(message: &str) -> Error {
    log::err(format_args!("config: {message}"));
    Error::InvalidConfigValue
}

/// Applies the preset and the settings derived from it (`resolvePreset`).
/// `explicit` holds the keys present in the file.
fn resolve_preset(c: &mut Config, explicit: &[(String, Value)]) -> Result<()> {
    let has = |key: &str| explicit.iter().any(|(k, _)| k == key);
    if !has("fragment_overlap_in_seconds") && c.fragment_duration_in_seconds <= 5 {
        c.fragment_overlap_in_seconds = 0;
    }
    let Some(base) = PRESETS.iter().find(|p| p.name == c.preset) else {
        return Err(invalid_selection(
            "unknown preset, expected olaf, olaf-lite, gabor-pair, gabor-triplet or robust",
        ));
    };
    if !has("spectral_backend") {
        c.spectral_backend = base.backend.into();
    }
    if !has("matching_strategy") {
        c.matching_strategy = base.matcher.into();
    }
    if !has("fingerprint_strategy") {
        c.fingerprint_strategy = base.fingerprint.into();
        if has("number_of_eps_per_fp") && !has("preset") {
            c.fingerprint_strategy = if c.number_of_eps_per_fp == 2 {
                "pair"
            } else {
                "triplet"
            }
            .into();
        }
    }
    let count = if c.fingerprint_strategy == "pair" {
        2
    } else {
        3
    };
    if has("number_of_eps_per_fp") && c.number_of_eps_per_fp != count {
        return Err(invalid_selection(
            "number_of_eps_per_fp conflicts with the selected fingerprint strategy",
        ));
    }
    c.number_of_eps_per_fp = count;
    for candidate in PRESETS {
        if c.spectral_backend == candidate.backend
            && c.fingerprint_strategy == candidate.fingerprint
            && c.matching_strategy == candidate.matcher
        {
            c.preset = candidate.name.into();
            if !has("search_range") && candidate.name != "olaf" {
                c.search_range = 5;
            }
            if c.spectral_backend == "gabor" {
                let robust = candidate.name == "robust";
                if robust {
                    if !has("robust_lookup") {
                        c.robust_lookup = "adaptive".into();
                    }
                    if !has("bands_per_octave") {
                        c.bands_per_octave = 36;
                    }
                    if !has("filter_size_time") {
                        c.filter_size_time = 32;
                    }
                    if !has("robust_index_triplets") {
                        c.robust_index_triplets = 2;
                    }
                } else if !has("min_match_count") {
                    c.min_match_count = 32;
                }
                if !has("min_event_point_magnitude") {
                    c.min_event_point_magnitude = if robust { 0.00001 } else { 0.0001 };
                }
                if !has("filter_size_frequency") {
                    c.filter_size_frequency = if robust { 13 } else { 9 };
                }
                if !has("min_frequency_bin") {
                    c.min_frequency_bin = 0;
                }
            }
            return Ok(());
        }
    }
    Err(invalid_selection("unsupported spectral_backend, fingerprint_strategy or matching_strategy combination. Affine matching requires Gabor invariant triplets"))
}

/// The first setting that breaks a rule, with the rule (`validationIssue`).
pub fn validation_issue(c: &Config) -> Option<(&'static str, &'static str)> {
    for &name in NAMES {
        match c.value(name) {
            Some(Val::U32(v)) if !in_bounds(name, i64::from(v)) => {
                return Some((name, "must satisfy its documented bounds and fit C int"));
            }
            Some(Val::F32(v)) if !v.is_finite() || v < 0.0 => {
                return Some((name, "must be finite and nonnegative"))
            }
            _ => {}
        }
    }
    if c.fragment_overlap_in_seconds >= c.fragment_duration_in_seconds {
        return Some((
            "fragment_overlap_in_seconds",
            "must be smaller than fragment_duration_in_seconds",
        ));
    }
    if c.max_frequency_bin < c.min_frequency_bin {
        return Some(("max_frequency_bin", "must be at least min_frequency_bin"));
    }
    if c.robust_lookup != "broad" {
        if ![
            "anchor_window",
            "exact_geometry",
            "ratio_window",
            "adaptive",
            "bounded",
        ]
        .contains(&c.robust_lookup.as_str())
        {
            return Some((
                "robust_lookup",
                "must be broad, anchor_window, exact_geometry, ratio_window, adaptive or bounded",
            ));
        }
        if c.preset != "robust" {
            return Some((
                "robust_lookup",
                "only broad is supported outside the robust preset",
            ));
        }
    }
    if c.min_score > 1.0 {
        return Some(("min_score", "must be at most one"));
    }
    if c.spectral_backend == "gabor" {
        if c.minimum_frequency >= c.maximum_frequency {
            return Some(("minimum_frequency", "must be below maximum_frequency"));
        }
        if c.maximum_frequency.wrapping_mul(2) >= c.target_sample_rate {
            return Some(("maximum_frequency", "must be below Nyquist"));
        }
        if c.filter_size_frequency.is_multiple_of(2) {
            return Some((
                "filter_size_frequency",
                "must be odd for a logarithmic spectrum",
            ));
        }
        let width = f64::from(c.bands_per_octave)
            * (f64::from(c.maximum_frequency) / f64::from(c.minimum_frequency)).log2();
        if width >= 512.0 {
            return Some((
                "bands_per_octave",
                "selected band range must fit the nine-bit frequency field",
            ));
        }
        if width + 1.0 < f64::from(c.filter_size_frequency) {
            return Some((
                "filter_size_frequency",
                "must fit the Gabor frequency range",
            ));
        }
    }
    if c.event_point_threshold >= c.max_event_points {
        return Some(("event_point_threshold", "must be below max_event_points"));
    }
    if c.min_time_distance > c.max_time_distance {
        return Some(("min_time_distance", "must not exceed max_time_distance"));
    }
    if c.min_freq_distance > c.max_freq_distance {
        return Some(("min_freq_distance", "must not exceed max_freq_distance"));
    }
    if u64::from(c.max_event_point_usages) + u64::from(c.max_fingerprints) > i32::MAX as u64 {
        return Some((
            "max_event_point_usages",
            "plus max_fingerprints must fit C int",
        ));
    }
    for (name, value) in [
        ("keep_matches_for", c.keep_matches_for),
        ("print_result_every", c.print_result_every),
    ] {
        let blocks =
            f64::from(value) * f64::from(c.target_sample_rate) / f64::from(c.audio_step_size);
        if blocks > f64::from(i32::MAX) {
            return Some((name, "duration in audio blocks must fit C int"));
        }
    }
    None
}

/// Fails with `InvalidConfigValue` when a rule is broken, logging the value
/// for numeric settings (`validate`).
pub fn validate(c: &Config) -> Result<()> {
    let Some((field, requirement)) = validation_issue(c) else {
        return Ok(());
    };
    match c.value(field) {
        Some(Val::U32(v)) => log::err(format_args!("config: '{field}' = {v}: {requirement}")),
        Some(Val::F32(v)) => log::err(format_args!(
            "config: '{field}' = {}: {requirement}",
            zfmt::shortest32(v)
        )),
        _ => {}
    }
    Err(Error::InvalidConfigValue)
}

/// Replaces a leading `~` with `home` (`expandPath`).
pub fn expand_path(home: Option<&str>, path: &str) -> Result<String> {
    let tilde = path == "~" || path.starts_with("~/") || path.starts_with("~\\");
    if !tilde {
        return Ok(path.to_owned());
    }
    let Some(h) = home else {
        log::err_scoped(format_args!(
            "cannot expand '{path}': neither HOME nor USERPROFILE is set"
        ));
        return Err(Error::NoHomeDirectory);
    };
    Ok(format!("{h}{}", &path[1..]))
}

fn ensure_trailing_slash(path: String) -> String {
    if path.is_empty() || path.ends_with('/') || path.ends_with('\\') {
        path
    } else {
        format!("{path}/")
    }
}

/// Reads the config file at `path`; a missing file means all defaults
/// (`readJsonConfigOrDefault`).
pub fn read_or_default(home: Option<&str>, path: &str) -> Result<Config> {
    let mut config = Config {
        home: home.map(str::to_owned),
        ..Config::default()
    };
    let parsed = match std::fs::File::open(path) {
        Ok(file) => {
            config.config_path = Some(
                std::fs::canonicalize(path)
                    .map_or_else(|_| path.to_owned(), |p| p.to_string_lossy().into_owned()),
            );
            let mut contents = Vec::new();
            use std::io::Read as _;
            file.take(1024 * 1024 + 1).read_to_end(&mut contents)?;
            if contents.len() > 1024 * 1024 {
                return Err(Error::StreamTooLong);
            }
            let v = crate::json::parse(&contents)?;
            if !matches!(v, Value::Object(_)) {
                return Err(Error::InvalidJson);
            }
            Some(v)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.into()),
    };
    let obj = match &parsed {
        Some(Value::Object(entries)) => Some(entries.as_slice()),
        _ => None,
    };
    config.load_all(obj)?;
    if let Some(entries) = obj {
        for (key, _) in entries {
            if !key.starts_with('$') && !NAMES.contains(&key.as_str()) {
                log::warn(format_args!(
                    "config: unknown setting '{key}' in {path} is ignored"
                ));
            }
        }
        resolve_preset(&mut config, entries)?;
    }
    validate(&config)?;
    config.db_folder = ensure_trailing_slash(expand_path(home, &config.db_folder)?);
    config.cache_folder = expand_path(home, &config.cache_folder)?;
    Ok(config)
}

/// Loads `~/.olaf/olaf_config.json`, else `olaf_config.json` next to the
/// executable (or `launcher`), else the defaults (`olafWrapperConfig`).
pub fn wrapper_config(home: Option<&str>, launcher: Option<&str>) -> Result<Config> {
    if let Some(h) = home {
        let in_home = format!("{h}/.olaf/olaf_config.json");
        match std::fs::File::open(&in_home) {
            Ok(_) => return read_or_default(home, &in_home),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    let exe = match launcher {
        Some(l) => l.to_owned(),
        None => std::env::current_exe()?.to_string_lossy().into_owned(),
    };
    let dir = std::path::Path::new(&exe)
        .parent()
        .map_or_else(|| ".".to_owned(), |d| d.to_string_lossy().into_owned());
    let dir = if dir.is_empty() { ".".to_owned() } else { dir };
    read_or_default(home, &format!("{dir}/olaf_config.json"))
}

impl Config {
    /// Every setting as `  name: value` (`writeSettings`).
    pub fn settings_text(&self) -> String {
        use std::fmt::Write as _;
        let mut w = String::new();
        match &self.config_path {
            Some(p) => {
                let _ = writeln!(w, "Config file: {p}");
            }
            None => w.push_str("Config file: <defaults \u{2014} no config file found>\n"),
        }
        w.push_str("Current Config:\n");
        for &name in NAMES {
            match self.value(name) {
                Some(Val::Str(s)) => {
                    let _ = writeln!(w, "  {name}: {s}");
                }
                Some(Val::List(items)) => {
                    let _ = writeln!(w, "  {name}:");
                    for item in items {
                        let _ = writeln!(w, "    {item}");
                    }
                }
                Some(Val::Bool(b)) => {
                    let _ = writeln!(w, "  {name}: {b}");
                }
                Some(Val::U32(v)) => {
                    let _ = writeln!(w, "  {name}: {v}");
                }
                Some(Val::F32(v)) => {
                    let _ = writeln!(w, "  {name}: {}", zfmt::shortest32(v));
                }
                None => {}
            }
        }
        w
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_valid_and_match_the_core() {
        let c = Config::default();
        assert!(validation_issue(&c).is_none());
        let core = olaf::config::Config::default_desktop();
        assert_eq!(c.max_event_points as usize, core.max_event_points as usize);
        assert_eq!(c.max_db_collisions as usize, core.max_db_collisions);
    }

    #[test]
    fn presets_resolve() {
        let obj = vec![("preset".to_owned(), Value::String("robust".into()))];
        let mut c = Config {
            preset: "robust".into(),
            ..Config::default()
        };
        resolve_preset(&mut c, &obj).unwrap();
        assert_eq!(c.bands_per_octave, 36);
        assert_eq!(c.robust_lookup, "adaptive");
        assert_eq!(c.search_range, 5);
        assert_eq!(c.filter_size_frequency, 13);
    }
}
