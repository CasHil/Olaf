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

//! `olaf`: the desktop command line (`olaf_cli.zig`).

mod audio;
mod commands;
mod config;
mod error;
mod has;
mod help;
mod json;
mod log;
mod output;
mod print;
mod rest;
mod session;
mod sha256;
mod threading;
mod ui;
mod util;
mod zfmt;
mod zmath;

use commands::{Args, Command, Flag, COMMANDS};
use error::{Error, Result};
use output::Format;

/// Text to standard output, after anything the core printed.
fn say(text: &str) {
    output::emit_stdout(text.as_bytes());
}

fn command_entry(w: &mut String, cmd: &Command, width: usize) {
    w.push('\n');
    help::write_command(w, cmd.name, cmd.description, cmd.help, cmd.options, width);
}

fn print_command_list() {
    let width = help::terminal_width();
    let mut w = String::from("The following commands are valid:\n");
    for cmd in &COMMANDS {
        command_entry(&mut w, cmd, width);
        for sub in cmd.subcommands {
            command_entry(&mut w, sub, width);
        }
    }
    say(&w);
}

/// `olaf <name> <usage>`; a group lists its subcommands below.
fn print_usage(cmd: &Command) {
    let width = help::terminal_width();
    let mut w = String::new();
    help::write_usage(&mut w, cmd.name, cmd.help, 0, width);
    for sub in cmd.subcommands {
        w.push_str("  ");
        help::write_usage(&mut w, sub.name, sub.help, 2, width);
    }
    say(&w);
}

fn print_help(launcher: Option<&str>) {
    let exe = match launcher {
        Some(l) => Some(l.to_owned()),
        None => std::env::current_exe()
            .ok()
            .map(|p| p.to_string_lossy().into_owned()),
    };
    match exe.as_deref().and_then(util::modification_date) {
        Some((y, m, d)) => say(&format!(
            "Olaf {y}.{m:02}.{d:02} - Overly Lightweight Audio Fingerprinting\n"
        )),
        None => say("Olaf - Overly Lightweight Audio Fingerprinting\n"),
    }
    print_command_list();
}

/// An environment variable as Zig's `getAlloc` sees it: present, possibly empty.
fn env(name: &str) -> Option<String> {
    std::env::var_os(name).map(|v| v.to_string_lossy().into_owned())
}

fn main() {
    audio::init();
    let code = match run() {
        Ok(()) => 0,
        Err(Error::Usage) => 2,
        Err(
            Error::ProcessingFailed
            | Error::InvalidConfigValue
            | Error::NoHomeDirectory
            | Error::DatabaseNotWritable
            | Error::ListenFailed,
        ) => 1,
        Err(e) => {
            olaf::out::flush();
            output::emit_stderr(format!("error: {}\n", e.name()).as_bytes());
            1
        }
    };
    olaf::out::flush();
    std::process::exit(code);
}

fn run() -> Result<()> {
    let home = env("HOME").or_else(|| env("USERPROFILE"));
    let home = home.as_deref();
    if let Some(tmp) = ["TMPDIR", "TEMP", "TMP"]
        .iter()
        .filter_map(|n| env(n))
        .find(|v| !v.is_empty())
    {
        threading::set_temp_root(&tmp);
    }
    let launcher = env("OLAF_APE_PATH");
    let config = config::wrapper_config(home, launcher.as_deref())?;
    let argv: Vec<String> = std::env::args_os()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();

    std::fs::create_dir_all(config::expand_path(home, &config.db_folder)?)?;
    std::fs::create_dir_all(config::expand_path(home, &config.cache_folder)?)?;

    if argv.len() < 2 {
        // The interactive browser comes with the REST and UI work.
        print_help(launcher.as_deref());
        return Ok(());
    }
    let name = argv[1].as_str();
    if matches!(name, "help" | "--help" | "-h") {
        print_help(launcher.as_deref());
        return Ok(());
    }
    let Some(top) = COMMANDS.iter().find(|c| c.name == name) else {
        say(&format!("No such command: '{name}'\n"));
        print_help(launcher.as_deref());
        return Err(Error::Usage);
    };
    let mut cmd = top;
    let mut rest = &argv[2..];
    if !top.subcommands.is_empty() {
        let found = rest.first().and_then(|first| {
            top.subcommands
                .iter()
                .find(|s| &s.name[top.name.len() + 1..] == first.as_str())
        });
        let Some(sub) = found else {
            if let Some(first) = rest.first() {
                say(&format!(
                    "Unknown 'olaf {}' subcommand '{first}'.\n",
                    top.name
                ));
            }
            print_usage(top);
            return Err(Error::Usage);
        };
        cmd = sub;
        rest = &rest[1..];
    }
    if commands::is_stats(cmd) && rest.len() == 1 && matches!(rest[0].as_str(), "--help" | "-h") {
        let mut w = String::new();
        command_entry(&mut w, cmd, help::terminal_width());
        say(&w);
        return Ok(());
    }
    let mut args = parse_args(home, &config, cmd, rest)?;
    if cmd.needs_audio_files && args.audio_files.is_empty() {
        say("This command needs audio files, none are found.\n");
        print_usage(cmd);
        return Err(Error::Usage);
    }
    (cmd.execute)(&mut args)
}

/// Zig's `std.fmt.parseInt` in base 10: an optional sign, digits with
/// single underscores between them.
fn parse_int<T: TryFrom<u128>>(text: &str) -> Option<T> {
    let (negative, digits) = match text.as_bytes().first() {
        Some(b'+') => (false, &text[1..]),
        Some(b'-') => (true, &text[1..]),
        _ => (false, text),
    };
    if digits.is_empty() || digits.starts_with('_') || digits.ends_with('_') {
        return None;
    }
    let mut value: u128 = 0;
    for ch in digits.bytes() {
        match ch {
            b'_' => {}
            b'0'..=b'9' => value = value.checked_mul(10)?.checked_add(u128::from(ch - b'0'))?,
            _ => return None,
        }
    }
    if negative && value != 0 {
        return None;
    }
    T::try_from(value).ok()
}

/// Rejects an option the command does not accept.
fn allow(cmd: &Command, flag: Flag, arg: &str) -> Result<()> {
    if cmd.flags.contains(&flag) {
        return Ok(());
    }
    say(&format!(
        "'{arg}' is not an option of 'olaf {}'.\n",
        cmd.name
    ));
    print_usage(cmd);
    Err(Error::Usage)
}

fn usage(message: &str) -> Error {
    say(message);
    Error::Usage
}

/// The arguments after the command name: options into `Args`, everything
/// else resolved to audio files (or `--with-ids` file/identifier pairs).
fn parse_args<'a>(
    home: Option<&'a str>,
    config: &'a config::Config,
    cmd: &Command,
    list: &[String],
) -> Result<Args<'a>> {
    let mut args = Args::new(config, home);
    let allowed = &config.allowed_audio_file_extensions;
    let (mut pipe, mut raw_pipe) = (false, false);
    let mut i = 0;
    while i < list.len() {
        let arg = list[i].as_str();
        let next = list.get(i + 1).map(String::as_str);
        match arg {
            "--stdin-format" => {
                i += 1;
                if next != Some("f32le") {
                    return Err(usage("Expected --stdin-format f32le\n"));
                }
                raw_pipe = true;
            }
            "-" => {
                let needs_id = cmd.name == "store" || cmd.name == "cache";
                if pipe
                    || !args.audio_files.is_empty()
                    || (!needs_id && cmd.name != "query" && cmd.name != "print")
                {
                    return Err(usage(
                        "stdin must be the only input to query, print, store or cache\n",
                    ));
                }
                let id_missing = next.is_none_or(|n| n.is_empty() || n.starts_with('-'));
                if (needs_id && !args.use_audio_ids) || (args.use_audio_ids && id_missing) {
                    return Err(usage("Use --with-ids - <identifier> for stdin\n"));
                }
                pipe = true;
                if args.use_audio_ids {
                    i += 1;
                }
                let id = if args.use_audio_ids {
                    list[i].as_str()
                } else {
                    "stdin"
                };
                util::append_audio_file(&mut args.audio_files, "-", Some(id));
            }
            "--threads" => {
                allow(cmd, Flag::Threads, arg)?;
                let Some(value) = next else {
                    return Err(usage("Expected a numeric argument for '--threads': 'olaf cache files --threads 8'\n"));
                };
                args.threads = parse_int(value).unwrap_or(0);
                if args.threads == 0 {
                    return Err(usage(&format!(
                        "'--threads' expects a positive integer, got '{value}'\n"
                    )));
                }
                i += 1;
            }
            "--no-identity-match" => {
                allow(cmd, Flag::NoIdentityMatch, arg)?;
                args.allow_identity_match = false;
            }
            "--with-ids" | "--with_ids" => {
                allow(cmd, Flag::WithIds, arg)?;
                args.use_audio_ids = true;
            }
            "--fragmented" => {
                allow(cmd, Flag::Fragmented, arg)?;
                args.fragmented = true;
            }
            "--skip-store" | "--skip_store" => {
                allow(cmd, Flag::SkipStore, arg)?;
                args.skip_store = true;
            }
            "--format" => {
                allow(cmd, Flag::Format, arg)?;
                let Some(value) = next else {
                    return Err(usage("Expected an argument for '--format': 'olaf query --format json file.mp3'\n"));
                };
                args.format = Some(match value {
                    "text" | "human" => Format::Human,
                    "csv" => Format::Csv,
                    "json" => Format::Json,
                    _ => return Err(usage(&format!("Unknown --format value '{value}', expected 'csv', 'json', 'human' or 'text'.\n"))),
                });
                i += 1;
            }
            "--listen" => {
                allow(cmd, Flag::Listen, arg)?;
                let value = next.unwrap_or("");
                if rest::parse_listen(value).is_none() {
                    return Err(usage(&format!("'--listen' expects host:port or a port (e.g. 0.0.0.0:8920 or 8920), got '{value}'\n")));
                }
                args.listen = Some(value.to_owned());
                i += 1;
            }
            "-n" => {
                allow(cmd, Flag::Instances, arg)?;
                let value = next.unwrap_or("");
                args.instances = parse_int(value).unwrap_or(0);
                if args.instances == 0 {
                    return Err(usage(&format!(
                        "'-n' expects the number of instances (at least 1), got '{value}'\n"
                    )));
                }
                i += 1;
            }
            "--threshold" => {
                allow(cmd, Flag::Threshold, arg)?;
                let value = next.unwrap_or("");
                let threshold: u32 = parse_int(value).unwrap_or(0);
                if threshold == 0 {
                    return Err(usage(&format!(
                        "'--threshold' expects a positive match count, got '{value}'\n"
                    )));
                }
                args.threshold = Some(threshold);
                i += 1;
            }
            "--files" => {
                allow(cmd, Flag::Files, arg)?;
                args.files = true;
            }
            "--db" => {
                allow(cmd, Flag::Db, arg)?;
                args.db = true;
            }
            "--limit" => {
                allow(cmd, Flag::Limit, arg)?;
                i += 1;
                let limit: u64 = parse_int(next.unwrap_or("")).unwrap_or(0);
                if limit == 0 {
                    return Err(usage("'--limit' expects a positive recording count.\n"));
                }
                args.limit = Some(limit);
                args.files = true;
            }
            "--verbose" => {
                allow(cmd, Flag::Verbose, arg)?;
                args.verbose = true;
            }
            "-f" | "--force" => {
                allow(cmd, Flag::Force, arg)?;
                args.force = true;
            }
            _ if cmd.accepts_endpoint
                && (arg.starts_with("http://") || arg.starts_with("https://")) =>
            {
                if let Some(first) = &args.endpoint {
                    return Err(usage(&format!(
                        "'olaf {}' talks to one endpoint; got '{first}' and '{arg}'.\nTo combine several databases, point it to an olaf rest serve-lb.\n",
                        cmd.name
                    )));
                }
                args.endpoint = Some(arg.to_owned());
            }
            _ => {
                if arg.len() > 1 && arg.starts_with('-') {
                    say(&format!(
                        "Unknown option '{arg}' for 'olaf {}'.\n",
                        cmd.name
                    ));
                    print_usage(cmd);
                    return Err(Error::Usage);
                }
                if !cmd.needs_audio_files {
                    return Err(usage(&format!(
                        "'olaf {}' takes no audio files (got '{arg}').\n",
                        cmd.name
                    )));
                }
                if pipe {
                    return Err(Error::Usage);
                }
                if args.use_audio_ids {
                    let Some(id) = next.filter(|n| !(n.len() > 1 && n.starts_with('-'))) else {
                        return Err(usage(&format!("--with-ids expects pairs: audio_file audio_identifier ('{arg}' has no identifier)\n")));
                    };
                    util::audio_file_with_id(home, arg, id, &mut args.audio_files, allowed)?;
                    i += 1;
                } else {
                    util::audio_file_list(home, arg, &mut args.audio_files, allowed)?;
                }
            }
        }
        i += 1;
    }
    if raw_pipe && !pipe {
        return Err(Error::Usage);
    }
    if pipe {
        args.audio_files[0].raw_pipe = raw_pipe;
    }
    Ok(args)
}

#[cfg(test)]
mod tests {
    use super::parse_int;

    #[test]
    fn zig_parse_int() {
        assert_eq!(parse_int::<u32>("8"), Some(8));
        assert_eq!(parse_int::<u32>("+8"), Some(8));
        assert_eq!(parse_int::<u32>("1_000"), Some(1000));
        assert_eq!(parse_int::<u32>("-0"), Some(0));
        assert_eq!(parse_int::<u32>("-1"), None);
        assert_eq!(parse_int::<u32>("_1"), None);
        assert_eq!(parse_int::<u32>("1_"), None);
        assert_eq!(parse_int::<u32>(""), None);
        assert_eq!(parse_int::<u16>("65536"), None);
        assert_eq!(parse_int::<u32>("0x10"), None);
    }
}
