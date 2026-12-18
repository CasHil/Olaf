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

//! A Wi-Fi microphone on an ESP32 with an INMP441 I2S microphone: the Rust
//! port of `targets/ESP32/esp32_inmp441_wifi_mic/esp32_inmp441_wifi_mic.ino`.
//!
//! Samples from the microphone are amplified, converted to 32-bit
//! little-endian floats and sent in UDP packets to a receiver. On the
//! receiver, to listen:
//!
//! ```text
//! nc -l -u 3000 | ffplay -f f32le -ar 16000 -ac 1 -
//! ```
//!
//! or to record:
//!
//! ```text
//! nc -l -u 3000 | ffmpeg -f f32le -ar 16000 -ac 1 -i pipe: microphone.wav
//! ```
//!
//! The network is set at build time, where the sketch has it in the source:
//! `OLAF_WIFI_SSID`, `OLAF_WIFI_PASSWORD` (WPA2) and `OLAF_UDP_TARGET`
//! (default `192.168.88.253:3000`, as in the sketch). The sketch uses a
//! fixed address from DHCP the same way: this port asks DHCP for one.
//!
//! Wiring as for the matcher: INMP441 WS to GPIO25, SD to GPIO33, SCK to
//! GPIO32 (ESP32-C3: WS GPIO4, SD GPIO5, SCK GPIO6).

#![no_std]
#![no_main]

extern crate alloc;

use core::net::{Ipv4Addr, SocketAddrV4};

use embassy_executor::Spawner;
use embassy_net::udp::{PacketMetadata, UdpSocket};
use embassy_net::{Runner, StackResources};
use embassy_time::Timer;
use esp_backtrace as _;
use esp_hal::dma_rx_stream_buffer;
use esp_hal::i2s::master::{Channels, DataFormat, I2s, TdmConfig};
use esp_hal::rng::Rng;
use esp_hal::time::Rate;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;
use esp_radio::wifi::{sta::StationConfig, AuthenticationMethodConfig, Config, Interface, WifiController};
use static_cell::StaticCell;

use olaf::listener::i16_sample;

esp_bootloader_esp_idf::esp_app_desc!();

/// Amplifies the quiet microphone signal, as the sketch's `gain_factor`.
const GAIN: u16 = 40;

/// Bytes per microphone read (the sketch's `bufferLen`).
const READ_BYTES: usize = 64;

const SSID: &str = match option_env!("OLAF_WIFI_SSID") {
    Some(s) => s,
    None => "****",
};
const PASSWORD: &str = match option_env!("OLAF_WIFI_PASSWORD") {
    Some(s) => s,
    None => "*****",
};
const TARGET: &str = match option_env!("OLAF_UDP_TARGET") {
    Some(s) => s,
    None => "192.168.88.253:3000",
};

#[embassy_executor::task]
async fn net_task(mut runner: Runner<'static, Interface>) -> ! {
    runner.run().await
}

fn halt(message: &str) -> ! {
    println!("{message}");
    loop {
        core::hint::spin_loop();
    }
}

#[esp_rtos::main]
async fn main(spawner: Spawner) -> ! {
    let peripherals = esp_hal::init(esp_hal::Config::default().with_cpu_clock(esp_hal::clock::CpuClock::max()));
    esp_alloc::heap_allocator!(#[esp_hal::ram(reclaimed)] size: 64 * 1024);
    esp_alloc::heap_allocator!(size: 32 * 1024);

    esp_rtos::start(TimerGroup::new(peripherals.TIMG0).timer0);

    println!(" ");
    println!("Starting WiFi microphone");

    let target: SocketAddrV4 = match TARGET.parse() {
        Ok(t) => t,
        Err(_) => halt("OLAF_UDP_TARGET is not an IPv4 address and port"),
    };

    let mut controller = match WifiController::new(peripherals.WIFI, Default::default()) {
        Ok(c) => c,
        Err(_) => halt("WiFi Failed"),
    };
    let station = Interface::station();
    let (Ok(ssid), Ok(password)) = (SSID.try_into(), PASSWORD.try_into()) else {
        halt("WiFi Failed");
    };
    let config = Config::Station(
        StationConfig::default()
            .with_ssid(ssid)
            .with_authentication(AuthenticationMethodConfig::Wpa2Personal(password)),
    );
    if controller.set_config(&config).is_err() || controller.connect_async().await.is_err() {
        halt("WiFi Failed");
    }

    let rng = Rng::new();
    let seed = (rng.random() as u64) << 32 | rng.random() as u64;
    static RESOURCES: StaticCell<StackResources<3>> = StaticCell::new();
    let (stack, runner) = embassy_net::new(
        station,
        embassy_net::Config::dhcpv4(Default::default()),
        RESOURCES.init(StackResources::new()),
        seed,
    );
    spawner.spawn(net_task(runner).unwrap());
    stack.wait_config_up().await;
    println!("You are connected to the network {SSID}");

    let mut rx_meta = [PacketMetadata::EMPTY; 1];
    let mut rx_buffer = [0u8; 64];
    let mut tx_meta = [PacketMetadata::EMPTY; 16];
    let mut tx_buffer = [0u8; 16 * READ_BYTES * 2];
    let mut socket = UdpSocket::new(stack, &mut rx_meta, &mut rx_buffer, &mut tx_meta, &mut tx_buffer);
    if socket.bind(0).is_err() {
        halt("UDP bind failed");
    }
    let remote = (Ipv4Addr::from(*target.ip()), target.port());

    #[cfg(feature = "esp32")]
    let (dma, sck, ws, sd) = (peripherals.DMA_I2S0, peripherals.GPIO32, peripherals.GPIO25, peripherals.GPIO33);
    #[cfg(feature = "esp32c3")]
    let (dma, sck, ws, sd) = (peripherals.DMA_CH0, peripherals.GPIO6, peripherals.GPIO4, peripherals.GPIO5);

    // 16-bit samples, left channel only, 16 kHz, Philips standard.
    let i2s = match I2s::new(
        peripherals.I2S0,
        dma,
        TdmConfig::new_tdm_philips()
            .with_sample_rate(Rate::from_hz(16_000))
            .with_data_format(DataFormat::Data16Channel16)
            .with_channels(Channels::LEFT),
    ) {
        Ok(i2s) => i2s,
        Err(_) => halt("I2S configuration failed"),
    };
    let rx = i2s.i2s_rx.with_bclk(sck).with_ws(ws).with_din(sd).build();
    let Ok(mut transfer) = rx.read(dma_rx_stream_buffer!(8 * READ_BYTES * 8, 512)) else {
        halt("I2S read failed");
    };

    let mut bytes = [0u8; READ_BYTES];
    let mut packet = [0u8; READ_BYTES * 2];
    loop {
        let available = transfer.available_bytes().min(READ_BYTES) & !1;
        if available == 0 {
            // 64 bytes of 16 kHz 16-bit audio take 2 ms to arrive.
            Timer::after_micros(500).await;
            continue;
        }
        transfer.pop(&mut bytes[..available]);
        let n = available / 2;
        for (out, b) in packet.chunks_exact_mut(4).zip(bytes[..available].chunks_exact(2)) {
            let sample = i16_sample(i16::from_le_bytes([b[0], b[1]]), GAIN);
            out.copy_from_slice(&sample.to_le_bytes());
        }
        // Like the sketch, a packet that cannot be sent is dropped.
        let _ = socket.send_to(&packet[..n * 4], remote).await;
    }
}
