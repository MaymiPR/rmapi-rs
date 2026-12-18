//! The interactive shell: `rmapi` without a command. Lines are split like a POSIX shell (quotes for names with
//! spaces), Tab completes commands and library paths, and `exit` or Ctrl-D leaves.

use anyhow::Result;
use rustyline::completion::{Completer, Pair};
use rustyline::error::ReadlineError;
use rustyline::highlight::Highlighter;
use rustyline::hint::Hinter;
use rustyline::validate::Validator;
use rustyline::{Context, Editor, Helper};

use super::{COMMANDS, Shell, Stop};
use rmapi::filetree::{FileTree, NodeId};

/// Completion over a snapshot of the library and the current folder.
pub struct PathHelper {
    pub files: FileTree,
    pub cwd: NodeId,
}

impl Completer for PathHelper {
    type Candidate = Pair;

    fn complete(&self, line: &str, pos: usize, _: &Context<'_>) -> rustyline::Result<(usize, Vec<Pair>)> {
        let before = &line[..pos];
        let start = word_start(before);
        let word = &before[start..];
        if before[..start].trim().is_empty() {
            let c = COMMANDS
                .iter()
                .filter(|(n, _)| n.starts_with(word))
                .map(|(n, _)| Pair { display: n.to_string(), replacement: format!("{n} ") })
                .collect();
            return Ok((start, c));
        }
        let raw = word.trim_start_matches(['"', '\'']);
        let (dir_part, prefix) = match raw.rfind('/') {
            Some(i) => (&raw[..=i], &raw[i + 1..]),
            None => ("", raw),
        };
        let dir = if dir_part.is_empty() { Some(self.cwd) } else { self.files.resolve(dir_part, self.cwd).ok() };
        let Some(dir) = dir else { return Ok((start, Vec::new())) };
        let lower = prefix.to_lowercase();
        let mut out = Vec::new();
        for c in self.files.sorted_children(dir) {
            let node = self.files.node(c);
            let name = node.name().replace('/', "\\/");
            if !name.to_lowercase().starts_with(&lower) {
                continue;
            }
            let full = format!("{dir_part}{name}{}", if node.is_folder() { "/" } else { "" });
            let replacement = if full.contains(' ') || word.starts_with('"') { format!("\"{full}") } else { full };
            out.push(Pair { display: format!("{name}{}", if node.is_folder() { "/" } else { "" }), replacement });
        }
        Ok((start, out))
    }
}

/// Where the word under the cursor starts, treating a quoted part as one word.
fn word_start(s: &str) -> usize {
    let mut start = 0;
    let mut quote = None;
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (None, '"' | '\'') => {
                quote = Some(c);
                if i == 0 || s[..i].ends_with(' ') {
                    start = i;
                }
            }
            (Some(q), c) if c == q => quote = None,
            (None, ' ') => start = i + 1,
            _ => {}
        }
    }
    start
}

impl Hinter for PathHelper {
    type Hint = String;
}
impl Highlighter for PathHelper {}
impl Validator for PathHelper {}
impl Helper for PathHelper {}

impl Shell {
    fn prompt(&self) -> String {
        format!("[{}]>", super::shown(&self.session.files.path(self.cwd)))
    }

    /// Runs the interactive shell until `exit` or end of input.
    pub fn repl(&mut self) -> Result<()> {
        let mut rl: Editor<PathHelper, rustyline::history::DefaultHistory> = Editor::new()?;
        let user = if self.session.user.is_empty() { "unknown" } else { &self.session.user };
        println!("ReMarkable Cloud API Shell, User: {user}, SyncVersion: 1.5");
        loop {
            rl.set_helper(Some(PathHelper { files: self.session.files.clone(), cwd: self.cwd }));
            let line = match rl.readline(&self.prompt()) {
                Ok(l) => l,
                Err(ReadlineError::Interrupted) => continue,
                Err(ReadlineError::Eof) => return Ok(()),
                Err(e) => return Err(e.into()),
            };
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let _ = rl.add_history_entry(trimmed);
            let Some(words) = shlex::split(trimmed) else {
                eprintln!("Error: unbalanced quotes");
                continue;
            };
            if matches!(words[0].as_str(), "exit" | "quit") {
                return Ok(());
            }
            if let Err(e) = self.run(&words)
                && !e.is::<Stop>()
            {
                eprintln!("Error: {e:#}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_with_quotes() {
        assert_eq!(word_start("ls /Bo"), 3);
        assert_eq!(word_start("ls \"/My Bo"), 3);
        assert_eq!(word_start("get \"a b\" /x"), 10);
        assert_eq!(word_start("ls"), 0);
    }
}
