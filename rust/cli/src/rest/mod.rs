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

//! The REST commands (`olaf rest ...`). Listen addresses are parsed here;
//! the servers and clients follow in their own change.

pub mod api;
pub mod client;
pub mod envelope;
pub mod fetch;
pub mod http;
pub mod lb;
pub mod local;
pub mod params;
pub mod server;
pub mod tls;

use crate::commands::Args;
use crate::error::{Error, Result};
use crate::output::Format;

/// A `--listen` / `rest_listen` address.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListenAddress {
    pub host: String,
    pub port: u16,
}

fn parse_port(text: &str) -> Option<u16> {
    if !text.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    text.parse::<u16>().ok().filter(|&p| p != 0)
}

/// `host:port`, `[v6]:port` or a port alone (on 127.0.0.1).
pub fn parse_listen(text: &str) -> Option<ListenAddress> {
    let Some(colon) = text.rfind(':') else {
        return Some(ListenAddress {
            host: "127.0.0.1".into(),
            port: parse_port(text)?,
        });
    };
    let mut host = &text[..colon];
    if host.len() >= 2 && host.starts_with('[') && host.ends_with(']') {
        host = &host[1..host.len() - 1];
    }
    let port = parse_port(&text[colon + 1..])?;
    host.parse::<std::net::IpAddr>().ok()?;
    Some(ListenAddress {
        host: host.to_owned(),
        port,
    })
}

/// `olaf rest serve [--listen host:port|port] [-n count]`.
pub fn serve(args: &mut Args<'_>) -> Result<()> {
    let rest = server::Scope::Rest;
    let config = args.config;
    let listen = args.listen.as_deref().unwrap_or(&config.rest_listen);
    let Some(first) = parse_listen(listen) else {
        rest.err(format_args!("config: 'rest_listen' must be host:port or a port (e.g. 127.0.0.1:8920 or 8920), got \"{listen}\""));
        return Err(Error::InvalidConfigValue);
    };
    let n = usize::from(args.instances);
    if usize::from(first.port) + n - 1 > usize::from(u16::MAX) {
        rest.err(format_args!(
            "-n {n} from port {} goes past port 65535",
            first.port
        ));
        return Err(Error::InvalidConfigValue);
    }
    if n > 1 && !config.rest_append_db_path_with_addr {
        rest.err(format_args!(
            "-n {n} needs rest_append_db_path_with_addr: the instances would share one database"
        ));
        return Err(Error::InvalidConfigValue);
    }
    let mut configs = Vec::with_capacity(n);
    let mut addresses = Vec::with_capacity(n);
    for i in 0..n {
        let address = ListenAddress {
            host: first.host.clone(),
            port: first.port + u16::try_from(i).unwrap_or(u16::MAX),
        };
        let mut cfg = config.clone();
        if config.rest_append_db_path_with_addr {
            cfg.db_folder = local::addr_db_folder(&config.db_folder, &address);
            if let Err(e) = std::fs::create_dir_all(&cfg.db_folder) {
                let e = Error::from(&e);
                rest.err(format_args!(
                    "cannot create database folder '{}' ({e})",
                    cfg.db_folder
                ));
                return Err(e);
            }
        }
        // Create the database up front: requests never meet a missing one.
        crate::session::prepare_db(&cfg, true)?;
        configs.push(cfg);
        addresses.push(address);
    }
    let locals: Vec<local::LocalBackend<'_>> =
        configs.iter().map(local::LocalBackend::new).collect();
    let mut opts = Vec::with_capacity(n);
    let mut urls = Vec::with_capacity(n);
    for ((cfg, address), local) in configs.iter().zip(&addresses).zip(&locals) {
        urls.push(server::client_url(address));
        let label = if n > 1 {
            format!("[{}:{}] ", address.host, address.port)
        } else {
            String::new()
        };
        if config.rest_append_db_path_with_addr {
            rest.info(format_args!(
                "{label}database: {} (db_folder {} + {}, rest_append_db_path_with_addr)",
                cfg.db_folder,
                config.db_folder,
                &cfg.db_folder[config.db_folder.len()..]
            ));
        } else {
            rest.info(format_args!(
                "{label}database: {} (db_folder)",
                cfg.db_folder
            ));
        }
        let mut o = server::Options {
            host: address.host.clone(),
            port: address.port,
            max_body_bytes: config.rest_max_body_mb as usize * 1024 * 1024,
            name: "olaf rest serve",
            max_matches: Some(config.max_results as usize),
            log_label: label,
            scope: rest,
            extension: None,
        };
        if config.rest_ui {
            o.extension = Some(crate::ui::extension(local, &o, config.rest_workers));
        }
        opts.push(o);
    }
    if n > 1 {
        let mut line = b"[".to_vec();
        for (i, url) in urls.iter().enumerate() {
            if i > 0 {
                line.push(b',');
            }
            crate::output::json_string(&mut line, url.as_bytes());
        }
        line.push(b']');
        rest.info(format_args!(
            "rest_lb_backends for these instances: {}",
            String::from_utf8_lossy(&line)
        ));
    }
    let backends: Vec<&dyn api::Backend> = locals.iter().map(|b| b as &dyn api::Backend).collect();
    server::serve_all(&backends, &opts)
}

/// `olaf rest serve-lb [--listen host:port|port]`.
pub fn serve_lb(args: &mut Args<'_>) -> Result<()> {
    let scope = server::Scope::RestLb;
    let config = args.config;
    let listen = args.listen.as_deref().unwrap_or(&config.rest_lb_listen);
    let Some(address) = parse_listen(listen) else {
        scope.err(format_args!("config: 'rest_lb_listen' must be host:port or a port (e.g. 127.0.0.1:9920 or 9920), got \"{listen}\""));
        return Err(Error::InvalidConfigValue);
    };
    let Some(strategy) = lb::StoreStrategy::parse(&config.rest_lb_store_strategy) else {
        scope.err(format_args!(
            "config: 'rest_lb_store_strategy' must be \"random\" or \"hash\", got \"{}\"",
            config.rest_lb_store_strategy
        ));
        return Err(Error::InvalidConfigValue);
    };
    if config.rest_lb_backends.is_empty() {
        scope.err(format_args!("config: 'rest_lb_backends' lists no backends"));
        return Err(Error::InvalidConfigValue);
    }
    let mut backends = Vec::with_capacity(config.rest_lb_backends.len());
    for url in &config.rest_lb_backends {
        let Some(b) = lb::normalize_url(url) else {
            scope.err(format_args!(
                "config: 'rest_lb_backends' entry \"{url}\" is not an http:// or https:// URL"
            ));
            return Err(Error::InvalidConfigValue);
        };
        backends.push(b.to_owned());
    }
    // Informational: an unreachable backend is still used once it is up.
    let problems = lb::probe(&backends);
    scope.info(format_args!(
        "{} backend{}, store strategy {}",
        backends.len(),
        if backends.len() == 1 { "" } else { "s" },
        strategy.name()
    ));
    for (b, problem) in backends.iter().zip(&problems) {
        match problem {
            Some(p) => scope.warn(format_args!("backend {b}: {p}")),
            None => scope.info(format_args!("backend {b}: ok")),
        }
    }
    let backend = lb::LbBackend::new(backends, strategy);
    let opts = server::Options {
        host: address.host,
        port: address.port,
        max_body_bytes: config.rest_max_body_mb as usize * 1024 * 1024,
        name: "olaf rest serve-lb",
        max_matches: Some(config.max_results as usize),
        log_label: String::new(),
        scope,
        extension: None,
    };
    server::serve_all(&[&backend], &[opts])
}

fn client_job<'a>(args: &Args<'a>, action: client::Action) -> Result<client::Job<'a>> {
    Ok(client::Job {
        config: args.config,
        url: client::endpoint_url(args)?,
        action,
        store_format: args.store_format(),
        query_format: args.query_format(),
        force: false,
        allow_identity_match: true,
        fragmented: false,
        threshold: 0,
        has_format: Format::Json,
    })
}

/// `olaf rest store [url] ...`.
pub fn store(args: &mut Args<'_>) -> Result<()> {
    let mut job = client_job(args, client::Action::Store)?;
    job.force = args.force;
    // One CSV header before any record, as `olaf store` prints it.
    if args.store_format() == Format::Csv {
        crate::output::emit_stderr(crate::output::STORE_CSV_HEADER.as_bytes());
    }
    client::run(&args.audio_files, args.threads, &job)
}

/// `olaf rest query [url] ...`.
pub fn query(args: &mut Args<'_>) -> Result<()> {
    if args.format == Some(Format::Human) {
        crate::zprint!("query output has no human format; use --format csv or json.\n");
        return Err(Error::Usage);
    }
    let mut job = client_job(args, client::Action::Query)?;
    job.allow_identity_match = args.allow_identity_match;
    job.fragmented = args.fragmented;
    client::run(&args.audio_files, args.threads, &job)
}

/// `olaf rest has [url] ...`.
pub fn has(args: &mut Args<'_>) -> Result<()> {
    let mut job = client_job(args, client::Action::Has)?;
    job.store_format = Format::Human;
    job.query_format = crate::output::QueryFormat::Json;
    job.fragmented = true;
    job.threshold = args.threshold.unwrap_or(args.config.has_min_match_count);
    job.has_format = crate::commands::files::has_format(args)?;
    client::run(&args.audio_files, args.threads, &job)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listen_addresses() {
        assert_eq!(
            parse_listen("8920"),
            Some(ListenAddress {
                host: "127.0.0.1".into(),
                port: 8920
            })
        );
        assert_eq!(
            parse_listen("0.0.0.0:80"),
            Some(ListenAddress {
                host: "0.0.0.0".into(),
                port: 80
            })
        );
        assert_eq!(
            parse_listen("[::1]:80"),
            Some(ListenAddress {
                host: "::1".into(),
                port: 80
            })
        );
        assert_eq!(parse_listen("0"), None);
        assert_eq!(parse_listen("+80"), None);
        assert_eq!(parse_listen("localhost:80"), None);
        assert_eq!(parse_listen(""), None);
    }
}
