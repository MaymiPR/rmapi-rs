//! The commands, shared by one-shot use (`rmapi ls /`) and the interactive shell.

mod browse;
mod read;
mod repl;
mod write;

use anyhow::Result;
use clap::Parser;

use rmapi::Session;
use rmapi::filetree::{NodeId, ROOT};

/// The state commands run in: the library, the current folder and the output format.
pub struct Shell {
    pub session: Session,
    pub cwd: NodeId,
    pub json: bool,
}

/// Name and one-line help of every command, in the order `help` lists them.
pub const COMMANDS: &[(&str, &str)] = &[
    ("help", "list the commands, or `help <command>` for one"),
    ("account", "account info"),
    ("version", "prints the version"),
    ("refresh", "refreshes the tree with remote changes"),
    ("pwd", "print current directory"),
    ("cd", "change directory"),
    ("ls", "list directory"),
    ("stat", "fetch entry metadata"),
    ("find", "find files recursively"),
    ("get", "copy remote file to local"),
    ("geta", "copy remote file to local and generate a PDF with its annotations"),
    ("text", "print the typed text of a document as Markdown"),
    ("mget", "recursively copy remote directory to local"),
    ("mkdir", "create a directory"),
    ("put", "copy a local document to cloud"),
    ("mput", "recursively copy local files to remote directory"),
    ("mv", "mv file or directory"),
    ("patch", "replace, add or remove files inside a document, keeping its id"),
    ("rm", "move entries to the trash (--purge deletes for good)"),
    ("nuke", "deletes everything"),
    ("exit", "leave the shell"),
];

impl Shell {
    /// Prints progress text. `-json` leaves it out, so that stdout holds only the command's JSON result.
    fn say(&self, text: impl std::fmt::Display) {
        if !self.json {
            use std::io::Write;
            print!("{text}");
            let _ = std::io::stdout().flush();
        }
    }

    /// Prints a command's JSON result when `-json` is on.
    fn result(&self, value: serde_json::Value) -> Result<()> {
        if self.json {
            println!("{}", serde_json::to_string_pretty(&value)?);
        }
        Ok(())
    }

    /// The `-json` form of the entry with document id `id`: the listing's fields and its `path`.
    fn entry_json(&self, id: &str) -> Result<serde_json::Value> {
        let t = &self.session.files;
        let n = t.by_doc_id(id).ok_or_else(|| not_found(format!("entry {id} is not in the library")))?;
        let mut v = serde_json::to_value(read::node_json(t, n))?;
        v["path"] = t.path(n).into();
        Ok(v)
    }

    pub fn new(session: Session, json: bool) -> Shell {
        Shell { session, cwd: ROOT, json }
    }

    /// Runs one command line, already split into words.
    pub fn run(&mut self, words: &[String]) -> Result<()> {
        let Some(name) = words.first() else { return Ok(()) };
        match name.as_str() {
            "help" => help(words.get(1).map(String::as_str)),
            "account" => {
                let user = if self.session.user.is_empty() { "unknown" } else { &self.session.user };
                println!("User: {user}, SyncVersion: 1.5");
                Ok(())
            }
            "version" => {
                println!("{}", rmapi::VERSION);
                Ok(())
            }
            "refresh" => {
                self.session.refresh()?;
                println!("root hash: {}\ngeneration: {}", self.session.tree.hash, self.session.tree.generation);
                Ok(())
            }
            "ls" => self.ls(parse(words)?),
            "stat" => self.stat(parse(words)?),
            "pwd" => self.pwd(),
            "cd" => self.cd(parse(words)?),
            "find" => self.find(parse(words)?),
            "get" => self.get(parse(words)?),
            "geta" => self.geta(parse(words)?),
            "text" => self.text(parse(words)?),
            "mget" => self.mget(parse(words)?),
            "mkdir" => self.mkdir(parse(words)?),
            "put" => self.put(parse(words)?),
            "mput" => self.mput(parse(words)?),
            "mv" => self.mv(parse(words)?),
            "patch" => self.patch(parse(words)?),
            "rm" => self.rm(parse(words)?),
            "nuke" => self.nuke(parse(words)?),
            other => Err(usage(format!("unknown command '{other}', run `rmapi help`"))),
        }
    }
}

/// Checks a command line's arguments without the cloud: `--help` prints the command's usage and returns [`Stop`],
/// a wrong argument is a usage error, and `Ok` means the line still needs the cloud.
pub fn check_offline(words: &[String]) -> Result<()> {
    use browse::{CdArgs, FindArgs, GetArgs, GetaArgs, MgetArgs, TextArgs};
    use read::{LsArgs, StatArgs};
    use write::{MkdirArgs, MputArgs, MvArgs, NukeArgs, PatchArgs, PutArgs, RmArgs};
    let Some(name) = words.first() else { return Ok(()) };
    match name.as_str() {
        "ls" => parse::<LsArgs>(words).map(drop),
        "stat" => parse::<StatArgs>(words).map(drop),
        "cd" => parse::<CdArgs>(words).map(drop),
        "find" => parse::<FindArgs>(words).map(drop),
        "get" => parse::<GetArgs>(words).map(drop),
        "geta" => parse::<GetaArgs>(words).map(drop),
        "text" => parse::<TextArgs>(words).map(drop),
        "mget" => parse::<MgetArgs>(words).map(drop),
        "mkdir" => parse::<MkdirArgs>(words).map(drop),
        "put" => parse::<PutArgs>(words).map(drop),
        "mput" => parse::<MputArgs>(words).map(drop),
        "mv" => parse::<MvArgs>(words).map(drop),
        "patch" => parse::<PatchArgs>(words).map(drop),
        "rm" => parse::<RmArgs>(words).map(drop),
        "nuke" => parse::<NukeArgs>(words).map(drop),
        "reset" => {
            println!("reset: removes the config file (and with it the tokens)");
            Err(Stop.into())
        }
        // commands without options: their line of help
        n if COMMANDS.iter().any(|(c, _)| *c == n) => help(Some(n)).and(Err(Stop.into())),
        other => Err(usage(format!("unknown command '{other}', run `rmapi help`"))),
    }
}

/// Parses a command's arguments; `-h`/`--help` prints its usage and stops the command without an error.
fn parse<T: Parser>(words: &[String]) -> Result<T> {
    match T::try_parse_from(words) {
        Ok(v) => Ok(v),
        Err(e) if matches!(e.kind(), clap::error::ErrorKind::DisplayHelp | clap::error::ErrorKind::DisplayVersion) => {
            print!("{e}");
            Err(Stop.into())
        }
        Err(e) => Err(usage(e.render().to_string().trim_end())),
    }
}

/// Ends a command early without an error (after printing its help).
#[derive(Debug)]
pub struct Stop;

impl std::fmt::Display for Stop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("stopped")
    }
}

impl std::error::Error for Stop {}

/// What a failed command returns to the shell that ran it.
pub mod exit {
    /// Any other failure.
    pub const FAILURE: u8 = 1;
    /// A wrong command, option or argument.
    pub const USAGE: u8 = 2;
    /// The path, id or file does not exist.
    pub const NOT_FOUND: u8 = 3;
    /// Not paired, or the cloud refused the tokens: run `rmapi` interactively to pair again.
    pub const AUTH: u8 = 4;
    /// Other clients kept changing the library; nothing was written. Run the command again.
    pub const CONFLICT: u8 = 5;
    /// The cloud could not be reached or answered with an error.
    pub const REMOTE: u8 = 6;
}

/// An error with the exit code it ends `rmapi` with.
#[derive(Debug)]
pub struct Coded(pub u8, pub String);

impl std::fmt::Display for Coded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.1)
    }
}

impl std::error::Error for Coded {}

/// A "does not exist" error, exit code [`exit::NOT_FOUND`].
/// A library name or path as it is printed on the terminal: control characters (escape sequences, line breaks)
/// show as `?`, so a name cannot move the cursor, change colours or fake another line.
pub fn shown(s: &str) -> String {
    s.chars().map(|c| if c.is_control() { '?' } else { c }).collect()
}

/// `s` with its control characters other than line breaks and tabs shown as `?`: cloud text printed as text.
pub fn shown_text(s: &str) -> String {
    s.chars().map(|c| if c.is_control() && c != '\n' && c != '\t' { '?' } else { c }).collect()
}

pub fn not_found(text: impl Into<String>) -> anyhow::Error {
    Coded(exit::NOT_FOUND, text.into()).into()
}

/// A usage error, exit code [`exit::USAGE`].
pub fn usage(text: impl Into<String>) -> anyhow::Error {
    Coded(exit::USAGE, text.into()).into()
}

/// The exit code for an error: the first cause that names one.
pub fn exit_code(e: &anyhow::Error) -> u8 {
    for cause in e.chain() {
        if let Some(Coded(code, _)) = cause.downcast_ref::<Coded>() {
            return *code;
        }
        if let Some(e) = cause.downcast_ref::<rmapi::Error>() {
            use rmapi::Error as E;
            return match e {
                E::NotFound(_) => exit::NOT_FOUND,
                E::NotPaired | E::Unauthorized | E::UserTokenRefused { .. } => exit::AUTH,
                E::SyncConflict { .. } | E::WrongGeneration => exit::CONFLICT,
                E::Status { .. } | E::Http { .. } => exit::REMOTE,
                _ => exit::FAILURE,
            };
        }
    }
    exit::FAILURE
}

pub fn help(command: Option<&str>) -> Result<()> {
    match command {
        None => {
            println!("Commands:");
            for (name, text) in COMMANDS {
                println!("  {name:<10}{text}");
            }
        }
        Some(c) => match COMMANDS.iter().find(|(n, _)| *n == c) {
            Some((n, t)) => println!("{n}: {t}\nRun `{n} --help` for its options."),
            None => return Err(usage(format!("unknown command '{c}'"))),
        },
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Context;

    #[test]
    fn library_errors_map_to_exit_codes() {
        let code = |e: rmapi::Error| exit_code(&anyhow::Error::from(e).context("while doing something"));
        assert_eq!(code(rmapi::Error::NotFound("x".into())), exit::NOT_FOUND);
        assert_eq!(code(rmapi::Error::NotPaired), exit::AUTH);
        assert_eq!(code(rmapi::Error::Unauthorized), exit::AUTH);
        assert_eq!(code(rmapi::Error::SyncConflict { attempts: 10 }), exit::CONFLICT);
        let status = rmapi::Error::Status { method: "GET".into(), url: "u".into(), status: 500, detail: String::new() };
        assert_eq!(code(status), exit::REMOTE);
        assert_eq!(code(rmapi::Error::Invalid("x".into())), exit::FAILURE);
        let wrapped: Result<()> = Err(not_found("gone")).context("outer");
        assert_eq!(exit_code(&wrapped.unwrap_err()), exit::NOT_FOUND);
    }
}
