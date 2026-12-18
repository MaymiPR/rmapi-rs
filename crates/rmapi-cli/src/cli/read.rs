//! Commands that only read the library.

use anyhow::Result;
use clap::Parser;
use serde::Serialize;

use super::{Shell, not_found};
use rmapi::filetree::{FileTree, NodeId};

#[derive(Parser)]
#[command(name = "ls", about = "list directory", disable_version_flag = true)]
pub struct LsArgs {
    /// compact format
    #[arg(short, long)]
    compact: bool,
    /// long format
    #[arg(short, long)]
    long: bool,
    /// reverse sort
    #[arg(short, long)]
    reverse: bool,
    /// group directories
    #[arg(short = 'd', long = "group-directories")]
    group_directories: bool,
    /// sort by time
    #[arg(short, long)]
    time: bool,
    /// don't hide template files
    #[arg(short, long = "show-templates")]
    show_templates: bool,
    path: Option<String>,
}

#[derive(Parser)]
#[command(name = "stat", about = "fetch entry metadata", disable_version_flag = true)]
pub struct StatArgs {
    path: String,
}

/// An entry in `-json` listings (the Go rmapi's shape).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeJson<'a> {
    id: &'a str,
    name: &'a str,
    #[serde(rename = "type")]
    kind: &'a str,
    version: i64,
    modified_client: &'a str,
    current_page: i64,
    starred: bool,
    parent: &'a str,
    tags: &'a [String],
}

pub fn node_json(t: &FileTree, n: NodeId) -> NodeJson<'_> {
    let d = &t.node(n).doc;
    NodeJson {
        id: &d.id,
        name: &d.name,
        kind: &d.kind,
        version: d.version,
        modified_client: &d.modified_client,
        current_page: d.current_page,
        starred: d.starred,
        parent: &d.parent,
        tags: &d.tags,
    }
}

impl Shell {
    pub(super) fn ls(&mut self, a: LsArgs) -> Result<()> {
        let t = &self.session.files;
        let mut nodes: Vec<NodeId> = match &a.path {
            None => t.children(self.cwd).collect(),
            Some(p) => t.resolve_many(p, self.cwd, true)?,
        };
        if !a.show_templates {
            nodes.retain(|&n| !t.is_template(n));
        }
        sort_nodes(t, &mut nodes, &a);
        if self.json {
            let list: Vec<NodeJson> = nodes.iter().map(|&n| node_json(t, n)).collect();
            println!("{}", serde_json::to_string_pretty(&list)?);
            return Ok(());
        }
        for n in nodes {
            let node = t.node(n);
            let slash = if node.is_folder() { "/" } else { "" };
            if a.long {
                println!("{}  {}{slash}", local_stamp(&node.doc.modified_client), super::shown(node.name()));
            } else if a.compact {
                println!("{}{slash}", super::shown(node.name()));
            } else {
                println!("[{}]\t{}", if node.is_folder() { "d" } else { "f" }, super::shown(node.name()));
            }
        }
        Ok(())
    }

    pub(super) fn stat(&mut self, a: StatArgs) -> Result<()> {
        let t = &self.session.files;
        let n = t.resolve(&a.path, self.cwd).map_err(|_| not_found("file doesn't exist"))?;
        println!("{}", serde_json::to_string_pretty(&t.node(n).doc)?);
        Ok(())
    }
}

fn sort_nodes(t: &FileTree, nodes: &mut [NodeId], a: &LsArgs) {
    nodes.sort_by(|&x, &y| {
        let (nx, ny) = (t.node(x), t.node(y));
        if a.group_directories && nx.is_folder() != ny.is_folder() {
            return ny.is_folder().cmp(&nx.is_folder());
        }
        let ord = if a.time {
            nx.doc.modified_client.cmp(&ny.doc.modified_client)
        } else {
            nx.name().to_lowercase().cmp(&ny.name().to_lowercase())
        };
        if a.reverse { ord.reverse() } else { ord }
    });
}

/// `Jan  2 2006  15:04` in local time, from an RFC 3339 time.
fn local_stamp(rfc3339: &str) -> String {
    let Ok(ts) = rfc3339.parse::<jiff::Timestamp>() else { return format!("{:<18}", "") };
    ts.to_zoned_datetime(jiff::tz::TimeZone::system()).strftime("%b %e %Y  %H:%M").to_string()
}
