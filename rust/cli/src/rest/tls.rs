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

//! TLS for `https://` endpoints, as Zig's `std.http.Client` does it: the
//! certificate authorities come from the same system locations as
//! `std.crypto.Certificate.Bundle.rescan` (Zig ignores SSL_CERT_FILE),
//! with expired ones left out and the first of each subject kept. A
//! bundle that can't be read is `CertificateBundleLoadFailure`, and every
//! failed handshake is `TlsInitializationFailed`.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};

/// The client configuration, built once from the system's authorities.
fn config() -> Result<Arc<ClientConfig>, &'static str> {
    static CONFIG: OnceLock<Result<Arc<ClientConfig>, &'static str>> = OnceLock::new();
    CONFIG
        .get_or_init(|| {
            let mut bundle = Bundle::new(now());
            rescan(&mut bundle).map_err(|_| "CertificateBundleLoadFailure")?;
            // ring rather than aws-lc-rs: it builds for every system of the
            // portable olaf.com with cargo-zigbuild. Zig's client has no
            // post-quantum key exchange either.
            #[allow(deprecated)]
            let provider = Arc::new(rustls::crypto::ring::default_provider());
            let config = ClientConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .map_err(|_| "TlsInitializationFailed")?
                .with_root_certificates(bundle.roots)
                .with_no_client_auth();
            Ok(Arc::new(config))
        })
        .clone()
}

/// Loads the authorities (before connecting, as Zig does).
pub fn prepare() -> Result<(), &'static str> {
    config().map(|_| ())
}

/// Runs the TLS handshake with `host` (as written in the URL, IPv6 in
/// brackets) over `stream`.
pub fn connect(
    host: &str,
    stream: TcpStream,
) -> Result<StreamOwned<ClientConnection, TcpStream>, &'static str> {
    let config = config()?;
    let bare = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    let name = ServerName::try_from(bare.to_owned()).map_err(|_| "TlsInitializationFailed")?;
    let conn = ClientConnection::new(config, name).map_err(|_| "TlsInitializationFailed")?;
    let mut tls = StreamOwned::new(conn, stream);
    while tls.conn.is_handshaking() {
        tls.conn
            .complete_io(&mut tls.sock)
            .map_err(|_| "TlsInitializationFailed")?;
    }
    Ok(tls)
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// A bundle could not be read (any reason: Zig's errors all become
/// `CertificateBundleLoadFailure`).
#[derive(Debug, PartialEq, Eq)]
pub struct LoadError;

impl From<std::io::Error> for LoadError {
    fn from(_: std::io::Error) -> Self {
        LoadError
    }
}

/// `std.crypto.Certificate.Bundle`: the authorities by subject.
pub struct Bundle {
    now: i64,
    subjects: Vec<Vec<u8>>,
    roots: RootCertStore,
}

impl Bundle {
    pub fn new(now: i64) -> Self {
        Bundle {
            now,
            subjects: Vec::new(),
            roots: RootCertStore::empty(),
        }
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.roots.len()
    }

    /// `parseCert`: a certificate that doesn't parse fails the bundle;
    /// one that has expired, repeats a subject or that rustls can't use
    /// as an authority is left out.
    pub fn add_der(&mut self, der: &[u8]) -> Result<(), LoadError> {
        let (subject, not_after) = subject_and_expiry(der).ok_or(LoadError)?;
        if self.now > not_after || self.subjects.iter().any(|s| s == subject) {
            return Ok(());
        }
        if self.roots.add(CertificateDer::from(der.to_vec())).is_ok() {
            self.subjects.push(subject.to_vec());
        }
        Ok(())
    }

    #[cfg_attr(any(target_os = "macos", windows), allow(dead_code))]
    /// `addCertsFromFile`: every PEM certificate in `text`.
    pub fn add_pem(&mut self, text: &[u8]) -> Result<(), LoadError> {
        const BEGIN: &[u8] = b"-----BEGIN CERTIFICATE-----";
        const END: &[u8] = b"-----END CERTIFICATE-----";
        let mut at = 0;
        while let Some(b) = find(text, at, BEGIN) {
            let start = b + BEGIN.len();
            let end = find(text, start, END).ok_or(LoadError)?;
            at = end + END.len();
            let der = base64_decode(&text[start..end]).ok_or(LoadError)?;
            self.add_der(&der)?;
        }
        Ok(())
    }

    #[cfg_attr(any(target_os = "macos", windows), allow(dead_code))]
    fn add_file(&mut self, path: &std::path::Path) -> Result<(), LoadError> {
        let mut text = Vec::new();
        std::fs::File::open(path)?.read_to_end(&mut text)?;
        self.add_pem(&text)
    }

    #[cfg_attr(any(target_os = "macos", windows), allow(dead_code))]
    fn add_dir(&mut self, path: &str) -> Result<(), LoadError> {
        for entry in std::fs::read_dir(path)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_file() || kind.is_symlink() {
                self.add_file(&entry.path())?;
            }
        }
        Ok(())
    }
}

#[cfg_attr(any(target_os = "macos", windows), allow(dead_code))]
fn find(text: &[u8], from: usize, what: &[u8]) -> Option<usize> {
    text.get(from..)?
        .windows(what.len())
        .position(|w| w == what)
        .map(|i| i + from)
}

#[cfg_attr(any(target_os = "macos", windows), allow(dead_code))]
/// Standard base64 with padding, ignoring spaces, tabs and line breaks
/// (`std.base64.standard.decoderWithIgnore(" \t\r\n")`).
pub fn base64_decode(text: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let mut acc = 0u32;
    let mut bits = 0;
    let mut count = 0usize;
    let mut pad = 0usize;
    for &c in text {
        let v = match c {
            b' ' | b'\t' | b'\r' | b'\n' => continue,
            b'=' => {
                pad += 1;
                count += 1;
                continue;
            }
            _ if pad > 0 => return None,
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        count += 1;
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    // Whole quads, at most two pad characters, and no stray set bits.
    if !count.is_multiple_of(4) || pad > 2 || acc != 0 {
        return None;
    }
    Some(out)
}

/// One DER element at `at`: (tag, contents start, end).
fn element(der: &[u8], at: usize) -> Option<(u8, usize, usize)> {
    let tag = *der.get(at)?;
    let first = *der.get(at + 1)?;
    let (len, start) = if first < 0x80 {
        (usize::from(first), at + 2)
    } else {
        let n = usize::from(first & 0x7f);
        if n == 0 || n > 4 {
            return None;
        }
        let mut len = 0usize;
        for i in 0..n {
            len = (len << 8) | usize::from(*der.get(at + 2 + i)?);
        }
        (len, at + 2 + n)
    };
    let end = start.checked_add(len)?;
    (end <= der.len()).then_some((tag, start, end))
}

/// The subject (its DER contents) and the notAfter time of a
/// certificate, in seconds since 1970.
pub fn subject_and_expiry(der: &[u8]) -> Option<(&[u8], i64)> {
    let (0x30, cert, _) = element(der, 0)? else {
        return None;
    };
    let (0x30, tbs, _) = element(der, cert)? else {
        return None;
    };
    let mut at = tbs;
    let (tag, _, end) = element(der, at)?;
    if tag == 0xa0 {
        at = end; // version
    }
    for _ in 0..2 {
        at = element(der, at)?.2; // serial number, signature algorithm
    }
    let (_, _, issuer_end) = element(der, at)?;
    let (0x30, validity, _) = element(der, issuer_end)? else {
        return None;
    };
    let validity_end = element(der, issuer_end)?.2;
    let (_, _, before_end) = element(der, validity)?;
    let (tag, start, end) = element(der, before_end)?;
    let not_after = time(tag, &der[start..end])?;
    let (0x30, s_start, s_end) = element(der, validity_end)? else {
        return None;
    };
    Some((&der[s_start..s_end], not_after))
}

/// A UTCTime (0x17) or GeneralizedTime (0x18), "Z" form.
fn time(tag: u8, text: &[u8]) -> Option<i64> {
    let digits = |s: &[u8]| -> Option<i64> {
        s.iter().try_fold(0i64, |n, &c| {
            c.is_ascii_digit().then(|| n * 10 + i64::from(c - b'0'))
        })
    };
    let (year, rest) = match tag {
        0x17 if text.len() == 13 => {
            let y = digits(&text[..2])?;
            (if y >= 50 { 1900 + y } else { 2000 + y }, &text[2..])
        }
        0x18 if text.len() == 15 => (digits(&text[..4])?, &text[4..]),
        _ => return None,
    };
    if rest[10] != b'Z' {
        return None;
    }
    let month = digits(&rest[0..2])?;
    let day = digits(&rest[2..4])?;
    let hour = digits(&rest[4..6])?;
    let minute = digits(&rest[6..8])?;
    let second = digits(&rest[8..10])?;
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return None;
    }
    // Days from civil (Howard Hinnant's algorithm).
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + hour * 3600 + minute * 60 + second)
}

/// `Bundle.rescan` for this system.
fn rescan(bundle: &mut Bundle) -> Result<(), LoadError> {
    #[cfg(target_os = "linux")]
    return rescan_linux(bundle);
    #[cfg(any(target_os = "freebsd", target_os = "openbsd"))]
    return bundle.add_file("/etc/ssl/cert.pem".as_ref());
    #[cfg(target_os = "netbsd")]
    return bundle.add_file("/etc/openssl/certs/ca-certificates.crt".as_ref());
    #[cfg(target_os = "dragonfly")]
    return bundle.add_file("/usr/local/etc/ssl/cert.pem".as_ref());
    #[cfg(target_os = "illumos")]
    return bundle.add_file("/etc/ssl/cacert.pem".as_ref());
    #[cfg(target_os = "haiku")]
    return bundle.add_file("/boot/system/data/ssl/CARootCertificates.pem".as_ref());
    #[cfg(target_os = "macos")]
    return rescan_mac(bundle);
    #[cfg(windows)]
    return rescan_windows(bundle);
    #[allow(unreachable_code)]
    {
        let _ = bundle;
        Ok(())
    }
}

#[cfg(target_os = "linux")]
fn rescan_linux(bundle: &mut Bundle) -> Result<(), LoadError> {
    // Stop at the first file found; otherwise read every directory.
    const FILES: [&str; 6] = [
        "/etc/ssl/certs/ca-certificates.crt",
        "/etc/pki/tls/certs/ca-bundle.crt",
        "/etc/ssl/ca-bundle.pem",
        "/etc/pki/tls/cacert.pem",
        "/etc/pki/ca-trust/extracted/pem/tls-ca-bundle.pem",
        "/etc/ssl/cert.pem",
    ];
    const DIRS: [&str; 3] = [
        "/etc/ssl/certs",
        "/etc/pki/tls/certs",
        "/system/etc/security/cacerts",
    ];
    for path in FILES {
        match std::fs::File::open(path) {
            Ok(_) => return bundle.add_file(path.as_ref()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err(LoadError),
        }
    }
    for path in DIRS {
        match std::fs::metadata(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            _ => bundle.add_dir(path)?,
        }
    }
    Ok(())
}

/// `rescanMac`: the X.509 records of the two system keychains.
#[cfg(target_os = "macos")]
fn rescan_mac(bundle: &mut Bundle) -> Result<(), LoadError> {
    for path in [
        "/System/Library/Keychains/SystemRootCertificates.keychain",
        "/Library/Keychains/System.keychain",
    ] {
        let data = std::fs::read(path)?;
        scan_keychain(bundle, &data)?;
    }
    Ok(())
}

/// The certificates of an Apple keychain file (the `kych` database).
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub fn scan_keychain(bundle: &mut Bundle, data: &[u8]) -> Result<(), LoadError> {
    const X509_CERTIFICATE: u32 = 0x8000_1000;
    let u32_at = |at: usize| -> Result<u32, LoadError> {
        let b = data
            .get(at..at.checked_add(4).ok_or(LoadError)?)
            .ok_or(LoadError)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    };
    let offset = |base: usize, add: u32| -> Result<usize, LoadError> {
        base.checked_add(add as usize).ok_or(LoadError)
    };
    if data.get(..4) != Some(b"kych") {
        return Err(LoadError);
    }
    let schema = u32_at(12)? as usize;
    let tables = u32_at(schema + 4)?;
    for t in 0..tables as usize {
        let table = offset(schema, u32_at(schema + 8 + 4 * t)?)?;
        if u32_at(table + 4)? != X509_CERTIFICATE {
            continue;
        }
        let records = u32_at(table + 8)?;
        for r in 0..records as usize {
            let record = u32_at(table + 28 + 4 * r)?;
            if record == 0 || !record.is_multiple_of(4) {
                continue;
            }
            let at = offset(table, record)?;
            let size = u32_at(at + 16)? as usize;
            if size == 0 {
                continue;
            }
            let der = data.get(at + 60..at + 60 + size).ok_or(LoadError)?;
            bundle.add_der(der)?;
        }
    }
    Ok(())
}

/// `rescanWindows`: the system ROOT store.
#[cfg(windows)]
fn rescan_windows(bundle: &mut Bundle) -> Result<(), LoadError> {
    use std::ffi::c_void;
    #[repr(C)]
    struct CertContext {
        encoding: u32,
        encoded: *const u8,
        encoded_len: u32,
        info: *mut c_void,
        store: *mut c_void,
    }
    #[link(name = "crypt32")]
    extern "system" {
        fn CertOpenSystemStoreW(prov: usize, name: *const u16) -> *mut c_void;
        fn CertEnumCertificatesInStore(
            store: *mut c_void,
            prev: *const CertContext,
        ) -> *const CertContext;
        fn CertCloseStore(store: *mut c_void, flags: u32) -> i32;
    }
    let root: [u16; 5] = [
        u16::from(b'R'),
        u16::from(b'O'),
        u16::from(b'O'),
        u16::from(b'T'),
        0,
    ];
    // SAFETY: a NUL-terminated store name; the store is closed below.
    let store = unsafe { CertOpenSystemStoreW(0, root.as_ptr()) };
    if store.is_null() {
        return Err(LoadError);
    }
    let mut result = Ok(());
    let mut ctx: *const CertContext = std::ptr::null();
    loop {
        // SAFETY: `ctx` is null or the previous context of this store.
        ctx = unsafe { CertEnumCertificatesInStore(store, ctx) };
        if ctx.is_null() {
            break;
        }
        // SAFETY: the store owns the context and its encoded bytes until
        // the next call.
        let der =
            unsafe { std::slice::from_raw_parts((*ctx).encoded, (*ctx).encoded_len as usize) };
        result = bundle.add_der(der);
        if result.is_err() {
            break;
        }
    }
    // SAFETY: the store is open; a context still held is freed with it.
    unsafe { CertCloseStore(store, 0) };
    result
}

/// Sends `out` over a TLS stream and reads the reply to the end.
pub fn exchange(
    tls: &mut StreamOwned<ClientConnection, TcpStream>,
    out: &[u8],
) -> (std::io::Result<()>, std::io::Result<usize>, Vec<u8>) {
    let wrote = tls.write_all(out).and_then(|()| tls.flush());
    let mut data = Vec::new();
    let read = tls.read_to_end(&mut data);
    (wrote, read, data)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CA: &[u8] = include_bytes!("testdata/ca.pem");
    const SERVER: &[u8] = include_bytes!("testdata/server.pem");

    fn der(pem: &[u8]) -> Vec<u8> {
        let text = std::str::from_utf8(pem).unwrap();
        let body: String = text.lines().filter(|l| !l.starts_with("-----")).collect();
        base64_decode(body.as_bytes()).unwrap()
    }

    #[test]
    fn base64_is_strict_but_skips_spaces() {
        assert_eq!(base64_decode(b"aGk=").unwrap(), b"hi");
        assert_eq!(base64_decode(b"aG\r\n k\t=").unwrap(), b"hi");
        assert_eq!(base64_decode(b"aGVsbG8h").unwrap(), b"hello!");
        assert_eq!(base64_decode(b"YQ==").unwrap(), b"a");
        assert_eq!(base64_decode(b"+/+/").unwrap(), [0xfb, 0xff, 0xbf]);
        assert_eq!(base64_decode(b"").unwrap(), b"");
        assert!(base64_decode(b"aGk").is_none());
        assert!(base64_decode(b"aGl=").is_none());
        assert!(base64_decode(b"a===").is_none());
        assert!(base64_decode(b"aG=k").is_none());
        assert!(base64_decode(b"aG!=").is_none());
    }

    #[test]
    fn times_are_seconds_since_1970() {
        assert_eq!(time(0x17, b"700101000000Z"), Some(0));
        assert_eq!(time(0x17, b"491231235959Z"), Some(2_524_607_999));
        assert_eq!(time(0x18, b"20000301000000Z"), Some(951_868_800));
        assert_eq!(time(0x18, b"21261124183129Z"), Some(4_951_218_689));
        assert_eq!(time(0x17, b"700101000000+"), None);
        assert_eq!(time(0x17, b"701301000000Z"), None);
        assert_eq!(time(0x17, b"700100000000Z"), None);
        assert_eq!(time(0x17, b"700101240000Z"), None);
        assert_eq!(time(0x17, b"700101006000Z"), None);
        assert_eq!(time(0x17, b"700101000060Z"), None);
        assert_eq!(time(0x18, b"700101000000Z"), None);
        assert_eq!(time(0x05, b"700101000000Z"), None);
        assert_eq!(time(0x17, b"7a0101000000Z"), None);
    }

    #[test]
    fn certificates_give_their_subject_and_expiry() {
        let ca = der(CA);
        let (subject, not_after) = subject_and_expiry(&ca).unwrap();
        assert!(subject.windows(12).any(|w| w == b"olaf test CA"));
        assert!(not_after > 4_900_000_000);
        let server = der(SERVER);
        let (subject, _) = subject_and_expiry(&server).unwrap();
        assert!(subject.windows(16).any(|w| w == b"olaf test server"));
        assert!(subject_and_expiry(&ca[..ca.len() - 1]).is_none());
        assert!(subject_and_expiry(b"\x31\x00").is_none());
        assert!(subject_and_expiry(b"").is_none());
        assert_eq!(element(b"\x04\x81\x01x", 0), Some((4, 3, 4)));
        assert_eq!(element(b"\x04\x80", 0), None);
        assert_eq!(element(b"\x04\x85\x01\x01\x01\x01\x01", 0), None);
        assert_eq!(element(b"\x04\x02x", 0), None);
    }

    #[test]
    fn bundles_keep_live_unique_authorities() {
        let mut both = CA.to_vec();
        both.extend_from_slice(b"junk between\n");
        both.extend_from_slice(CA);
        both.extend_from_slice(SERVER);
        let mut b = Bundle::new(now());
        b.add_pem(&both).unwrap();
        assert_eq!(b.len(), 2);
        let mut late = Bundle::new(i64::MAX);
        late.add_pem(CA).unwrap();
        assert_eq!(late.len(), 0);
        let mut b = Bundle::new(0);
        assert_eq!(
            b.add_pem(b"-----BEGIN CERTIFICATE-----\naGk=\n"),
            Err(LoadError)
        );
        assert_eq!(
            b.add_pem(b"-----BEGIN CERTIFICATE-----\n!!\n-----END CERTIFICATE-----"),
            Err(LoadError)
        );
        assert_eq!(
            b.add_pem(b"-----BEGIN CERTIFICATE-----\naGk=\n-----END CERTIFICATE-----"),
            Err(LoadError)
        );
        b.add_pem(b"no certificates here").unwrap();
        assert_eq!(b.len(), 0);
    }

    #[test]
    fn bundles_read_files_and_folders() {
        let dir = std::env::temp_dir().join(format!("olaf-tls-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("a.pem"), CA).unwrap();
        std::fs::write(dir.join("b.pem"), SERVER).unwrap();
        let mut b = Bundle::new(now());
        b.add_dir(dir.to_str().unwrap()).unwrap();
        assert_eq!(b.len(), 2);
        std::fs::write(dir.join("c.pem"), b"-----BEGIN CERTIFICATE-----").unwrap();
        assert_eq!(b.add_dir(dir.to_str().unwrap()), Err(LoadError));
        assert_eq!(
            b.add_dir(dir.join("none").to_str().unwrap()),
            Err(LoadError)
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn keychain(certs: &[&[u8]], table_id: u32) -> Vec<u8> {
        let mut k = b"kych".to_vec();
        let be = |v: u32| v.to_be_bytes();
        k.extend(be(0x10000));
        k.extend(be(20));
        k.extend(be(20)); // schema offset
        k.extend(be(0));
        // schema: size, one table at offset 12
        k.extend(be(0));
        k.extend(be(1));
        k.extend(be(12));
        // table header, then one record offset per certificate (plus an
        // absent and a misaligned one)
        let table = k.len();
        k.extend(be(0));
        k.extend(be(table_id));
        k.extend(be(certs.len() as u32 + 2));
        for _ in 0..4 {
            k.extend(be(0));
        }
        let offsets_at = k.len();
        k.extend(vec![0; 4 * (certs.len() + 2)]);
        k[offsets_at + 4..offsets_at + 8].copy_from_slice(&be(2));
        for (i, c) in certs.iter().enumerate() {
            while !k.len().is_multiple_of(4) {
                k.push(0);
            }
            let at = (k.len() - table) as u32;
            k[offsets_at + 8 + 4 * i..offsets_at + 12 + 4 * i].copy_from_slice(&be(at));
            let mut header = [0u8; 60];
            header[16..20].copy_from_slice(&be(c.len() as u32));
            k.extend(header);
            k.extend_from_slice(c);
        }
        k
    }

    #[test]
    fn keychains_hold_der_certificates() {
        let ca = der(CA);
        let server = der(SERVER);
        let mut b = Bundle::new(now());
        scan_keychain(&mut b, &keychain(&[&ca, &server, b""], 0x8000_1000)).unwrap();
        assert_eq!(b.len(), 2);
        let mut b = Bundle::new(now());
        scan_keychain(&mut b, &keychain(&[&ca], 0x8000_0000)).unwrap();
        assert_eq!(b.len(), 0);
        let mut k = keychain(&[&ca], 0x8000_1000);
        k.truncate(k.len() - 1);
        assert_eq!(scan_keychain(&mut b, &k), Err(LoadError));
        assert_eq!(scan_keychain(&mut b, b"kyc"), Err(LoadError));
        assert_eq!(
            scan_keychain(&mut b, b"nope and more bytes"),
            Err(LoadError)
        );
    }

    #[test]
    fn the_system_bundle_loads() {
        prepare().unwrap();
        assert_eq!(
            connect(
                "bad host name!",
                TcpStream::connect(
                    std::net::TcpListener::bind("127.0.0.1:0")
                        .unwrap()
                        .local_addr()
                        .unwrap()
                )
                .unwrap()
            )
            .err(),
            Some("TlsInitializationFailed")
        );
    }
}
