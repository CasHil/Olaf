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

//! Errors by their Zig names: the upstream CLI prints `error: <Name>` when
//! one ends the program and `error.<Name>` in per-file failure lines.

macro_rules! errors {
    ($($name:ident),* $(,)?) => {
        // Every name in upstream's error set; the REST server, the terminal
        // browser and the Gabor backend (later phases) raise some of them.
        #[allow(dead_code, clippy::enum_variant_names)]
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Error {
            $($name,)*
        }

        impl Error {
            pub fn name(self) -> &'static str {
                match self {
                    $(Error::$name => stringify!($name),)*
                }
            }
        }
    };
}

errors!(
    AccessDenied,
    AudioExportFailed,
    AudioOpenFailed,
    CacheDigestMismatch,
    CacheFileOpenFailed,
    CacheReadFailed,
    CacheWriteFailed,
    ConfigNotLoaded,
    CoreInitializationFailed,
    DatabaseNotWritable,
    DatabaseOpenFailed,
    DatabaseScanFailed,
    DatabaseStatsFailed,
    DirectoryNotSupported,
    DuplicateField,
    EndpointUnreachable,
    ExceededMaxDepth,
    ExtractionProfileMismatch,
    FFmpegFailed,
    FftProcessingFailed,
    FileBusy,
    FileTooBig,
    FileNotFound,
    GaborDisabled,
    GaborProcessingFailed,
    InputOutput,
    InvalidAlignment,
    InvalidConfigValue,
    InvalidJson,
    InvalidMetadata,
    InvalidResponse,
    IsDir,
    ListenFailed,
    MalformedCacheFile,
    NameTooLong,
    NoDevice,
    NoHomeDirectory,
    NoSpaceLeft,
    NotAudioFile,
    NotDir,
    OutOfMemory,
    Overflow,
    PathAlreadyExists,
    PermissionDenied,
    ProcessingFailed,
    ReadOnlyFileSystem,
    RemoteRequestFailed,
    RenameAcrossMountPoints,
    StreamTooLong,
    SymLinkLoop,
    SyntaxError,
    UnexpectedEndOfInput,
    Unexpected,
    UnsupportedFileType,
    Usage,
);

impl std::fmt::Display for Error {
    /// `{}` of a Zig error: `error.Name`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "error.{}", self.name())
    }
}

impl From<&std::io::Error> for Error {
    /// The Zig error a file system call reports for this OS error.
    fn from(e: &std::io::Error) -> Error {
        match e.raw_os_error() {
            Some(libc::ENOENT) => Error::FileNotFound,
            Some(libc::EACCES | libc::EPERM) => Error::AccessDenied,
            Some(libc::EISDIR) => Error::IsDir,
            Some(libc::ENOTDIR) => Error::NotDir,
            Some(libc::EEXIST) => Error::PathAlreadyExists,
            Some(libc::ENAMETOOLONG) => Error::NameTooLong,
            Some(libc::ELOOP) => Error::SymLinkLoop,
            Some(libc::ENOSPC) => Error::NoSpaceLeft,
            Some(libc::EROFS) => Error::ReadOnlyFileSystem,
            Some(libc::EXDEV) => Error::RenameAcrossMountPoints,
            Some(libc::ETXTBSY | libc::EBUSY) => Error::FileBusy,
            Some(libc::EIO) => Error::InputOutput,
            Some(libc::ENOMEM) => Error::OutOfMemory,
            _ => Error::Unexpected,
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Error {
        Error::from(&e)
    }
}
