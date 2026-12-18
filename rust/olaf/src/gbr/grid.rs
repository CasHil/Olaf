// olaf-rs: a Rust port of Olaf, Overly Lightweight Acoustic Fingerprinting
//
// This file is a translation of cgaborator (gbr) v0.1.1 (`gbr_grid.c`).
// Gaborator: Copyright (C) 1992-2023 Andreas Gustafsson. C port portions
// Copyright (C) 2026 Joren Six. Rust port: Copyright (C) 2026 the olaf-rs
// contributors. Licensed under the GNU Affero General Public License,
// version 3 only. See `src/vendored/gbr/LICENSE` and `NOTICE`.

//! `Gbr_Grid`: streaming constant-Q magnitudes on a uniform hop grid.

use alloc::{vec, vec::Vec};

use super::analyze::Coefs;
use super::{Analyzer, Scale};

#[cfg(test)]
mod cases;

/// `GRID_CORE`: input samples analysed together. The output does not
/// depend on it.
const GRID_CORE: i64 = 1 << 14;

/// `Gbr_Grid_Config`.
#[derive(Clone, Copy, Debug)]
pub struct GridConfig {
    pub sample_rate: f64,
    pub bands_per_octave: f64,
    pub f_min: f64,
    pub f_ref: f64,
    pub hop_samples: i32,
}

/// `Gbr_Grid_Frame`: magnitudes at one grid time, highest band first.
#[derive(Clone, Copy, Debug)]
pub struct GridFrame<'a> {
    pub frame_index: i64,
    pub sample_time: i64,
    pub mags: &'a [f32],
}

/// `Gbr_Grid`.
pub struct Grid {
    analyzer: Analyzer,
    scale: Scale,
    sample_rate: f64,
    hop: i64,
    n_bands: i32,
    margin: i64,
    align: i64,
    buf: Vec<f32>,
    buf_base: i64,
    fed_end: i64,
    flushed: bool,
    failed: bool,
    next_frame: i64,
    coefs: Option<Coefs>,
    blk0: i64,
    blk1: i64,
    mags: Vec<f32>,
}

impl Grid {
    /// `gbr_grid_new`. `None` for invalid settings.
    #[must_use]
    pub fn new(cfg: &GridConfig) -> Option<Grid> {
        if cfg.hop_samples <= 0
            || !cfg.sample_rate.is_finite()
            || cfg.sample_rate <= 0.0
            || !cfg.f_min.is_finite()
            || cfg.f_min <= 0.0
            || cfg.f_min >= 0.5 * cfg.sample_rate
            || !cfg.f_ref.is_finite()
            || cfg.f_ref <= 0.0
        {
            return None;
        }
        let scale = Scale::new(
            cfg.bands_per_octave,
            cfg.f_min / cfg.sample_rate,
            cfg.f_ref / cfg.sample_rate,
        )?;
        let analyzer = Analyzer::new(&scale)?;
        let n_bands = analyzer.n_bandpass_bands_total;
        let margin = (0..analyzer.n_octaves)
            .map(|oct| i64::from(analyzer.fat_size(oct)) << oct)
            .fold(0, i64::max);
        let align = 1i64 << analyzer.max_step_log2;
        Some(Grid {
            analyzer,
            scale,
            sample_rate: cfg.sample_rate,
            hop: i64::from(cfg.hop_samples),
            n_bands,
            margin,
            align,
            buf: Vec::new(),
            buf_base: 0,
            fed_end: 0,
            flushed: false,
            failed: false,
            next_frame: 0,
            coefs: None,
            blk0: 0,
            blk1: 0,
            mags: vec![0.0; n_bands.max(1) as usize],
        })
    }

    /// `gbr_grid_n_bands`.
    #[must_use]
    pub fn n_bands(&self) -> i32 {
        self.n_bands
    }

    /// `gbr_grid_band_frequency`: centre of band `b` in Hz, 0 when out of
    /// range.
    #[must_use]
    pub fn band_frequency(&self, b: i32) -> f64 {
        if b < 0 || b >= self.n_bands {
            return 0.0;
        }
        self.scale.bandpass_band_ff(f64::from(b)) * self.sample_rate
    }

    /// `gbr_grid_latency_samples`: the analysis look-ahead.
    #[must_use]
    pub fn latency_samples(&self) -> i64 {
        self.margin
    }

    /// `gbr_grid_block_samples`.
    #[must_use]
    pub fn block_samples(&self) -> i64 {
        GRID_CORE
    }

    /// The analyzer behind the grid.
    #[must_use]
    pub fn analyzer(&self) -> &Analyzer {
        &self.analyzer
    }

    /// `gbr_grid_failed`.
    #[must_use]
    pub fn failed(&self) -> bool {
        self.failed
    }

    /// `gbr_grid_feed`. `false` after a flush or for input past the
    /// supported length; the grid then stays failed.
    pub fn feed(&mut self, samples: &[f32]) -> bool {
        if self.failed {
            return false;
        }
        if samples.is_empty() {
            return true;
        }
        let n = samples.len() as i64;
        if self.flushed || n > i64::MAX - self.fed_end - GRID_CORE - self.margin - self.hop {
            self.failed = true;
            return false;
        }
        self.buf.extend_from_slice(samples);
        self.fed_end += n;
        true
    }

    /// `gbr_grid_flush`: end of input.
    pub fn flush(&mut self) {
        self.flushed = true;
    }

    fn drop_before(&mut self, keep_from: i64) {
        if keep_from <= self.buf_base {
            return;
        }
        let drop = (keep_from - self.buf_base).min(self.buf.len() as i64);
        if drop <= 0 {
            return;
        }
        self.buf.drain(..drop as usize);
        self.buf_base += drop;
    }

    fn analyze_block_for(&mut self, c: i64) -> bool {
        let blk0 = (c / GRID_CORE) * GRID_CORE;
        let blk1 = blk0 + GRID_CORE;
        let mut w0 = (blk0 - self.margin).max(0);
        w0 -= w0 % self.align;
        let w1 = (blk1 + self.margin).min(self.fed_end);
        if w1 - w0 <= 0 || w0 < self.buf_base || w1 > self.buf_base + self.buf.len() as i64 {
            return false;
        }
        let mut coefs = Coefs::new(&self.analyzer);
        let window = &self.buf[(w0 - self.buf_base) as usize..(w1 - self.buf_base) as usize];
        if !self.analyzer.analyze(window, w0, w1, &mut coefs) {
            return false;
        }
        self.coefs = Some(coefs);
        self.blk0 = blk0;
        self.blk1 = blk1;
        true
    }

    /// `gbr_grid_next`: the next frame whose block is final, if any.
    #[expect(
        clippy::should_implement_trait,
        reason = "lends a buffer the iterator trait can't"
    )]
    pub fn next(&mut self) -> Option<GridFrame<'_>> {
        if self.failed {
            return None;
        }
        let c = self.next_frame * self.hop;
        if c >= self.fed_end {
            return None;
        }
        let blk0 = (c / GRID_CORE) * GRID_CORE;
        let blk1 = blk0 + GRID_CORE;
        if !(self.fed_end >= blk1 + self.margin || self.flushed) {
            return None;
        }
        if self.coefs.is_none() || c < self.blk0 || c >= self.blk1 {
            let mut need_from = (blk0 - self.margin).max(0);
            need_from -= need_from % self.align;
            self.drop_before(need_from);
            if !self.analyze_block_for(c) {
                self.failed = true;
                return None;
            }
        }
        let coefs = self.coefs.as_ref()?;
        for b in 0..self.n_bands {
            let shift = self.analyzer.band_step_log2(b);
            self.mags[b as usize] = coefs.magnitude(b, c >> shift);
        }
        let frame = GridFrame {
            frame_index: self.next_frame,
            sample_time: c,
            mags: &self.mags[..self.n_bands as usize],
        };
        self.next_frame += 1;
        Some(frame)
    }
}
