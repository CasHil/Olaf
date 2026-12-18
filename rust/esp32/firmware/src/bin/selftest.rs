//! Runs the matcher firmware's audio path on recorded audio compiled into
//! the image (`OLAF_SELFTEST_AUDIO`, signed 16-bit little-endian, 16 kHz,
//! mono, before the gain), then prints `[OLAF] selftest done`.
//!
//! `rust/bench/esp32_qemu_check.sh` runs it in Espressif's QEMU and compares
//! the serial output with the host build, to check that the device computes
//! the same floats.

#![no_std]
#![no_main]

extern crate alloc;

use esp_backtrace as _;
use esp_hal::main;
use esp_println::{print, println};

use olaf::config::Config;
use olaf::listener::{i16_sample, Listener};
use olaf::matcher::Match;
use olaf::mem::{reference, MemDb};

esp_bootloader_esp_idf::esp_app_desc!();

static AUDIO: &[u8] = include_bytes!(env!("OLAF_SELFTEST_AUDIO"));

fn on_result(m: &Match<'_>) {
    print!("{}, {:.2}, {:.2}, ", m.match_count, m.query_start, m.query_stop);
    for chunk in m.path.utf8_chunks() {
        print!("{}", chunk.valid());
    }
    println!(", {}, {:.2}, {:.2}", m.match_identifier, m.reference_start, m.reference_stop);
}

fn diag(args: core::fmt::Arguments<'_>) {
    print!("{args}");
}

#[main]
fn main() -> ! {
    let _peripherals = esp_hal::init(esp_hal::Config::default());
    esp_alloc::heap_allocator!(size: 128 * 1024);
    println!("[OLAF] selftest start");
    olaf::diag::set_sink(diag);
    let config: &'static Config = alloc::boxed::Box::leak(alloc::boxed::Box::new(Config::esp_32()));
    let mut listener = Listener::new(config, MemDb::new(reference()), on_result).expect("settings");
    let mut samples = [0f32; 32];
    for chunk in AUDIO.chunks(64) {
        let n = chunk.len() / 2;
        for (s, b) in samples[..n].iter_mut().zip(chunk.chunks_exact(2)) {
            *s = i16_sample(i16::from_le_bytes([b[0], b[1]]), 40);
        }
        listener.push(&samples[..n]);
        if listener.failed() {
            break;
        }
    }
    println!("[OLAF] selftest done");
    loop {}
}
