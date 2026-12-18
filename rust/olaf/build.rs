//! Builds the vendored LMDB 1.0.4 that the C version links, so the Rust port
//! reads and writes the same database files. LMDB is the only C left: it is
//! third-party code (src/vendored/lmdb), not part of Olaf itself.
fn main() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../src/vendored/lmdb");
    println!("cargo:rerun-if-changed={}", dir.display());
    cc::Build::new()
        .file(dir.join("mdb.c"))
        .file(dir.join("midl.c"))
        .include(&dir)
        .flag_if_supported("-std=c11")
        .flag_if_supported("-Wno-unused-parameter")
        .flag_if_supported("-Wno-pedantic")
        .opt_level(2)
        .warnings(false)
        .compile("lmdb");
    if std::env::var("CARGO_CFG_TARGET_FAMILY").as_deref() == Ok("unix") {
        println!("cargo:rustc-link-lib=pthread");
    }
}
