//! `rmapi`: the command line.
//!
//! `rmapi [-ni] [-json] <command> [args]` runs one command; `rmapi version` and `rmapi reset` work offline.

mod cli;

use std::process::ExitCode;

use rmapi::{Session, SessionOptions, config};

const USAGE: &str = "\
Usage: rmapi [-ni] [-json] [command [arguments]]

Without a command, rmapi starts an interactive shell.

  -ni       not interactive: never ask for a one-time code
  -json     print listings as JSON

Offline commands:
  version   prints the version
  reset     removes the config file (and with it the tokens)

Run `rmapi help` for the commands that use the cloud.";

fn main() -> ExitCode {
    init_log();
    let mut args = std::env::args().skip(1).peekable();
    let mut non_interactive = false;
    let mut json = false;
    while let Some(a) = args.peek() {
        match a.as_str() {
            "-ni" | "--ni" => non_interactive = true,
            "-json" | "--json" => json = true,
            "-h" | "-help" | "--help" => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            "--" => {
                args.next();
                break;
            }
            s if s.starts_with('-') && s.len() > 1 => {
                eprintln!("Error: unknown option {s}\n\n{USAGE}");
                return ExitCode::from(2);
            }
            _ => break,
        }
        args.next();
    }
    let rest: Vec<String> = args.collect();

    match rest.first().map(String::as_str) {
        Some("version") => {
            println!("{}", rmapi::VERSION);
            return ExitCode::SUCCESS;
        }
        Some("reset") => return reset(),
        Some("help") => {
            return match cli::help(rest.get(1).map(String::as_str)) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("Error: {e}");
                    ExitCode::FAILURE
                }
            };
        }
        _ => {}
    }

    let options = SessionOptions { non_interactive, ..Default::default() };
    let session = match Session::open(options) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Error: {e}");
            return ExitCode::FAILURE;
        }
    };
    let mut shell = cli::Shell::new(session, json);
    let result = if rest.is_empty() { shell.repl() } else { shell.run(&rest) };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) if e.is::<cli::Stop>() => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Error: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn reset() -> ExitCode {
    let path = match config::config_path() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("Error: {e}");
            return ExitCode::FAILURE;
        }
    };
    match std::fs::remove_file(&path) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Error: cannot remove {}: {e}", path.display());
            ExitCode::FAILURE
        }
    }
}

/// `RMAPI_TRACE=1` logs every request, `RMAPI_TRACE=2` the steps; otherwise only warnings.
fn init_log() {
    let level = match std::env::var("RMAPI_TRACE").as_deref() {
        Ok("1") => log::LevelFilter::Debug,
        Ok("2") => log::LevelFilter::Info,
        _ => log::LevelFilter::Warn,
    };
    log::set_max_level(level);
    let _ = log::set_logger(&StderrLog);
}

struct StderrLog;

impl log::Log for StderrLog {
    fn enabled(&self, m: &log::Metadata) -> bool {
        m.level() <= log::max_level()
    }
    fn log(&self, r: &log::Record) {
        if self.enabled(r.metadata()) && r.target().starts_with("rmapi") {
            eprintln!("{}: {}", r.level(), r.args());
        }
    }
    fn flush(&self) {}
}
