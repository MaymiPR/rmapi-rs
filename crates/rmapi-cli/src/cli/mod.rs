//! The commands, shared by one-shot use (`rmapi ls /`) and the interactive shell.

mod browse;
mod read;
mod repl;
mod write;

use anyhow::{Result, bail};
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
            "mget" => self.mget(parse(words)?),
            "mkdir" => self.mkdir(parse(words)?),
            "put" => self.put(parse(words)?),
            "mput" => self.mput(parse(words)?),
            "mv" => self.mv(parse(words)?),
            "patch" => self.patch(parse(words)?),
            "rm" => self.rm(parse(words)?),
            "nuke" => self.nuke(parse(words)?),
            other => bail!("unknown command '{other}', run `rmapi help`"),
        }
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
        Err(e) => Err(anyhow::anyhow!("{}", e.render().to_string().trim_end())),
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
            None => bail!("unknown command '{c}'"),
        },
    }
    Ok(())
}
