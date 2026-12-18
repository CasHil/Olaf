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

//! Builds the audio subset of FFmpeg n9.1 that upstream Olaf vendors as a git
//! submodule (`targets/cli/vendored/ffmpeg`), with the same source lists
//! (`sources.zig`), configuration headers (`profile/`) and flags as its Zig
//! recipe (`build.zig` there), plus upstream's decoder glue
//! (`targets/cli/audio/decoder.c`). FFmpeg is third-party LGPL code, linked
//! statically like LMDB; see `targets/cli/vendored/ffmpeg/README.md`.
use std::path::{Path, PathBuf};

const FLAGS: &[&str] = &[
    "-std=c17",
    "-DHAVE_AV_CONFIG_H",
    "-D_ISOC11_SOURCE",
    "-w",
    "-O3",
    "-fPIC",
    "-DPIC",
    "-D_GNU_SOURCE",
    "-D_FILE_OFFSET_BITS=64",
    "-fno-math-errno",
    "-fno-signed-zeros",
    "-Wno-deprecated-declarations",
];

const PROFILE_FILES: &[&str] = &[
    "config_components.h",
    "libavutil/avconfig.h",
    "libavutil/ffversion.h",
    "libavcodec/bsf_list.c",
    "libavcodec/codec_list.c",
    "libavcodec/parser_list.c",
    "libavformat/demuxer_list.c",
    "libavformat/muxer_list.c",
    "libavformat/protocol_list.c",
];

/// The file names in `pub const <name> = [_][]const u8{ ... };`.
fn source_list(text: &str, name: &str) -> Vec<String> {
    let start = text
        .find(&format!("pub const {name} = "))
        .unwrap_or_else(|| panic!("sources.zig has no {name}"));
    let rest = &text[start..];
    let body = &rest[rest.find('{').expect("list") + 1..rest.find("};").expect("end")];
    body.split('"')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect()
}

/// The C compiler for FFmpeg and the decoder glue: Zig's clang, as in
/// upstream's build, when the build doesn't name one itself.
///
/// FFmpeg's speed depends on the compiler: built by gcc, the Ogg Vorbis
/// decoder takes about a fifth longer than upstream's Zig build. So a native
/// build on a Unix host uses `zig cc` (`OLAF_ZIG`, for example
/// `python3 -m ziglang`, or `zig` on the PATH) for the baseline CPU, like
/// upstream's releases; then clang; then the default compiler, with a
/// warning. `CC` (as cargo-zigbuild sets it) always wins.
fn ffmpeg_compiler(out_dir: &Path) -> Option<PathBuf> {
    println!("cargo:rerun-if-env-changed=OLAF_ZIG");
    let target = std::env::var("TARGET").expect("target");
    let host = std::env::var("HOST").expect("host");
    let named = [
        "CC",
        &format!("CC_{target}"),
        &format!("CC_{}", target.replace('-', "_")),
        "TARGET_CC",
    ]
    .iter()
    .any(|v| std::env::var_os(v).is_some());
    if named || target != host || !cfg!(unix) {
        return None;
    }
    let works = |cmd: &str, arg: &str| {
        std::process::Command::new("sh")
            .args(["-c", &format!("{cmd} {arg} >/dev/null 2>&1")])
            .status()
            .is_ok_and(|s| s.success())
    };
    let zig = std::env::var("OLAF_ZIG").unwrap_or_else(|_| "zig".into());
    let (cmd, args) = if works(&zig, "version") {
        (zig, "cc -mcpu=baseline")
    } else if works("clang", "--version") {
        println!("cargo:warning=no zig found (set OLAF_ZIG): building FFmpeg with clang, not upstream's Zig clang");
        ("clang".into(), "")
    } else {
        println!("cargo:warning=no zig or clang found: FFmpeg built with the default C compiler decodes more slowly than upstream");
        return None;
    };
    let wrapper = out_dir.join("ffmpeg-cc");
    // cc-rs passes clang an LLVM `--target=` triple, which zig cc doesn't
    // parse; the build is native anyway.
    let script = format!(
        "#!/bin/sh\nfor a; do shift; case $a in --target=*) ;; *) set -- \"$@\" \"$a\" ;; esac; done\nexec {cmd} {args} \"$@\"\n"
    );
    std::fs::write(&wrapper, script).expect("compiler wrapper");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    }
    Some(wrapper)
}

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let base = root.join("targets/cli/vendored/ffmpeg");
    let upstream = base.join("upstream");
    println!(
        "cargo:rerun-if-changed={}",
        base.join("sources.zig").display()
    );
    println!("cargo:rerun-if-changed={}", base.join("profile").display());
    println!(
        "cargo:rerun-if-changed={}",
        root.join("targets/cli/audio").display()
    );
    assert!(
        upstream.join("libavcodec").is_dir(),
        "FFmpeg is missing: run `git submodule update --init --depth 1` in the repository root"
    );

    let os = std::env::var("CARGO_CFG_TARGET_OS").expect("target os");
    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").expect("target arch");
    let neon = arch == "aarch64" && os == "macos";
    let windows = os == "windows";
    let darwin = os == "macos";
    let underscore = if darwin { "_" } else { "" };

    // The Zig recipe's generated headers, in one include directory.
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("out dir")).join("ffmpeg-profile");
    let prefix = format!(
        "#define OLAF_WINDOWS {}\n#define OLAF_DARWIN {}\n#define OLAF_NEON {}\n#define OS_NAME {}\n#define EXTERN_PREFIX \"{underscore}\"\n#define EXTERN_ASM {underscore}\n",
        u8::from(windows),
        u8::from(darwin),
        u8::from(neon),
        // Zig's tag names for the OS.
        if darwin { "macos" } else { os.as_str() },
    );
    std::fs::create_dir_all(out.join("libavutil")).expect("profile dir");
    std::fs::create_dir_all(out.join("libavcodec")).expect("profile dir");
    std::fs::create_dir_all(out.join("libavformat")).expect("profile dir");
    let config = std::fs::read_to_string(base.join("profile/config.h")).expect("config.h");
    std::fs::write(out.join("config.h"), format!("{prefix}{config}")).expect("config.h");
    for name in PROFILE_FILES {
        std::fs::copy(base.join("profile").join(name), out.join(name)).expect("profile file");
    }

    let compiler = ffmpeg_compiler(out.parent().expect("out dir"));
    let new_build = || {
        let mut build = cc::Build::new();
        if let Some(c) = &compiler {
            build.compiler(c);
        }
        build
    };

    // Linked before the FFmpeg libraries it calls.
    new_build()
        .file(root.join("targets/cli/audio/decoder.c"))
        .include(&out)
        .include(&upstream)
        .warnings(false)
        .opt_level(3)
        .compile("olafaudio");
    let sources = std::fs::read_to_string(base.join("sources.zig")).expect("sources.zig");
    for lib in ["avformat", "avcodec", "swresample", "avutil"] {
        let mut files = source_list(&sources, lib);
        if neon {
            files.extend(source_list(&sources, &format!("{lib}_arm")));
        }
        let mut build = new_build();
        build
            .include(&out)
            .include(upstream.join("compat/stdbit"))
            .include(&upstream)
            .warnings(false)
            .opt_level(3)
            .pic(true);
        for flag in FLAGS {
            build.flag_if_supported(flag);
        }
        for file in &files {
            build.file(upstream.join(file));
        }
        build.compile(lib);
    }
    if !windows {
        println!("cargo:rustc-link-lib=m");
        println!("cargo:rustc-link-lib=pthread");
    }
}
