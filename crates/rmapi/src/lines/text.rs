//! The typed text of a v6 page changed to match Markdown, the way the tablet changes it.
//!
//! Only the page's text block changes, and with it the page's list of authors and its count of characters and
//! lines. Ink, layers, templates and every other block are written back byte for byte as read. The text is a CRDT
//! sequence of items, each a run of characters with consecutive ids; deleted characters stay as tombstones (an empty
//! item with a deleted length). Paragraph styles are keyed by the id of the newline that starts the paragraph (the
//! first paragraph uses 0:0). Text changes the way the tablet makes them: unchanged characters keep their ids,
//! removed ones become tombstones (items split exactly where the tablet's own files split them), and new characters
//! come from an author of their own, so their ids never clash with the tablet's.
//!
//! The Markdown is the one [`super::markdown`] reads, the way rMObsidian writes page notes. The block format follows
//! rmscene (github.com/ricklupton/rmscene); the extra values that software 3.29 stores with list and heading styles
//! were measured on a Paper Pro Move (rMObsidian).

mod diff;
mod md;

use super::blocks::{ANCHOR_LIMIT, Block, File, W};
use super::v6::{self, END, Id, Reader, TAG_BYTE4};
use crate::error::{Error, Result};
use diff::Tag;
use md::{char_code, code_char};
use std::collections::{BTreeSet, HashMap, HashSet};
use uuid::Uuid;

/// What an item of typed text holds.
#[derive(Clone, Debug, PartialEq)]
pub enum TextValue {
    /// A run of characters; the item's id is the first one's, the others follow it.
    Text(String),
    /// A formatting code: 1 bold on, 2 bold off, 3 italic on, 4 italic off.
    Code(u32),
    /// Nothing: deleted characters (a tombstone), or an empty item.
    Empty,
}

/// An item of a page's typed text as the page stores it: a run of characters with consecutive ids, a formatting
/// code, or deleted characters. Items are in file order; [`super::sequence`] puts their characters in reading order.
#[derive(Clone, Debug, PartialEq)]
pub struct TextItem {
    /// The id of its first character: the author number and a counter.
    pub id: Id,
    /// The character it follows, `(0, 0)` for the start of the text.
    pub left: Id,
    /// The character it comes before, `(0, 0)` for the end of the text.
    pub right: Id,
    /// How many characters were deleted here; 0 for an item that is still shown.
    pub deleted: u32,
    /// What it holds.
    pub value: TextValue,
    /// the flag stored with the string, kept as read
    ascii: u8,
}

impl TextItem {
    fn len(&self) -> u64 {
        match &self.value {
            _ if self.deleted > 0 => self.deleted as u64,
            TextValue::Text(s) => s.chars().count().max(1) as u64,
            _ => 1,
        }
    }
    /// The id of the item's last character.
    fn last_id(&self) -> Id {
        (self.id.0, self.id.1.saturating_add(self.len() - 1))
    }
}

#[derive(Clone, Debug, PartialEq)]
struct StyleEntry {
    char_id: Id,
    stamp: Id,
    /// the style sub-block: 0x11, the style code, then the extra values of software 3.29
    raw: Vec<u8>,
}

/// The text block of a page, every value kept so that it is written back byte for byte.
#[derive(Clone, Debug)]
struct TextBlock {
    block_id: Id,
    items: Vec<TextItem>,
    styles: Vec<StyleEntry>,
    /// whether the block holds a list of styles (an empty list is still written)
    has_styles: bool,
    x: f64,
    y: f64,
    width: f32,
    tail: Vec<u8>,
}

/// One character in reading order: `c` for a letter, `code` for a formatting code, neither for a deleted one.
#[derive(Clone, Copy, Debug)]
struct Ch {
    id: Id,
    c: Option<char>,
    code: Option<u32>,
}

/// A paragraph: the id that starts it (END or its newline) and its runs of (text, bold, italic).
struct Para {
    start: Id,
    spans: Vec<(String, bool, bool)>,
}

impl Para {
    fn plain(&self) -> String {
        self.spans.iter().map(|s| s.0.as_str()).collect()
    }
}

/// The extra values stored with a style (tag byte: field << 4 | type; type 1 one byte, type 4 four).
fn parse_fields(raw: &[u8]) -> HashMap<u8, u32> {
    let mut out = HashMap::new();
    let mut i = 0;
    while i < raw.len() {
        let (field, kind) = (raw[i] >> 4, raw[i] & 0x0F);
        let n = match kind {
            1 => 1,
            4 => 4,
            _ => break,
        };
        let Some(b) = raw.get(i + 1..i + 1 + n) else { break };
        let v = if n == 1 { b[0] as u32 } else { u32::from_le_bytes([b[0], b[1], b[2], b[3]]) };
        out.insert(field, v);
        i += 1 + n;
    }
    out
}

fn extra_bytes(fields: &[(u8, u32)]) -> Vec<u8> {
    let mut out = Vec::new();
    for &(field, value) in fields {
        if value > 255 || field == 3 {
            out.push(field << 4 | 4);
            out.extend(value.to_le_bytes());
        } else {
            out.push(field << 4 | 1);
            out.push(value as u8);
        }
    }
    out
}

impl TextBlock {
    fn empty(x: f64, y: f64, width: f32) -> TextBlock {
        TextBlock {
            block_id: END,
            items: Vec::new(),
            styles: Vec::new(),
            has_styles: true,
            x,
            y,
            width,
            tail: Vec::new(),
        }
    }

    /// Reads a text block. A block with a value this writer would not write back as it is, is an error: the page is
    /// then left alone rather than changed in part.
    fn parse(body: &[u8]) -> Result<TextBlock> {
        let t = Self::read(body)?;
        if t.bytes() != body {
            return Err(Error::Format("the typed text of the page holds values this writer does not know".into()));
        }
        Ok(t)
    }

    fn read(body: &[u8]) -> Result<TextBlock> {
        let mut r = Reader { d: body, p: 0 };
        let block_id = r.id(1)?;
        let mut outer = r.subblock(2)?;
        let mut t = TextBlock::empty(0.0, 0.0, 0.0);
        t.block_id = block_id;
        let mut a = outer.subblock(1)?;
        let mut items = a.subblock(1)?;
        let n = items.varuint()?;
        for _ in 0..n {
            let mut it = items.subblock(0)?;
            let (id, left, right) = (it.id(2)?, it.id(3)?, it.id(4)?);
            let deleted = it.int(5)?;
            let (mut value, mut ascii) = (TextValue::Empty, 1);
            if let Some(mut v) = it.has_subblock(6)? {
                let len = v.varuint()? as usize;
                ascii = v.u8()?;
                let s = String::from_utf8(v.take(len)?.to_vec())
                    .map_err(|_| Error::Format("typed text that is not UTF-8".into()))?;
                if v.has_tag(2, TAG_BYTE4) {
                    value = TextValue::Code(v.u32()?);
                } else if !s.is_empty() {
                    value = TextValue::Text(s);
                }
            }
            t.items.push(TextItem { id, left, right, deleted, value, ascii });
        }
        t.has_styles = false;
        if let Some(mut fm) = outer.has_subblock(2)? {
            t.has_styles = true;
            let mut f = fm.subblock(1)?;
            let n = f.varuint()?;
            for _ in 0..n {
                let char_id = f.raw_id()?;
                let stamp = f.id(1)?;
                let s = f.subblock(2)?;
                t.styles.push(StyleEntry { char_id, stamp, raw: s.d.to_vec() });
            }
        }
        let mut pos = r.subblock(3)?;
        t.x = pos.f64()?;
        t.y = pos.f64()?;
        t.width = r.float(4)?;
        t.tail = r.d[r.p..].to_vec();
        Ok(t)
    }

    fn bytes(&self) -> Vec<u8> {
        let mut w = W::default();
        w.id(1, self.block_id);
        w.sub(2, |w| {
            w.sub(1, |w| {
                w.sub(1, |w| {
                    w.varuint(self.items.len() as u64);
                    for it in &self.items {
                        w.sub(0, |w| {
                            w.id(2, it.id);
                            w.id(3, it.left);
                            w.id(4, it.right);
                            w.int(5, it.deleted);
                            let (s, code) = match &it.value {
                                TextValue::Text(s) if !s.is_empty() => (s.as_str(), None),
                                TextValue::Code(c) => ("", Some(*c)),
                                _ => return,
                            };
                            w.sub(6, |w| {
                                w.varuint(s.len() as u64);
                                w.d.push(it.ascii);
                                w.d.extend(s.as_bytes());
                                if let Some(c) = code {
                                    w.int(2, c);
                                }
                            });
                        });
                    }
                });
            });
            if self.has_styles || !self.styles.is_empty() {
                w.sub(2, |w| {
                    w.sub(1, |w| {
                        w.varuint(self.styles.len() as u64);
                        for s in &self.styles {
                            w.raw_id(s.char_id);
                            w.id(1, s.stamp);
                            w.sub(2, |w| w.d.extend(&s.raw));
                        }
                    });
                });
            }
        });
        w.sub(3, |w| {
            w.d.extend(self.x.to_le_bytes());
            w.d.extend(self.y.to_le_bytes());
        });
        w.float(4, self.width);
        w.d.extend(&self.tail);
        w.d
    }

    fn max_clock(&self) -> u64 {
        let mut best = self.block_id.1;
        let ids = self.items.iter().flat_map(|it| [it.last_id(), it.left, it.right]);
        for id in ids.chain(self.styles.iter().flat_map(|s| [s.char_id, s.stamp])) {
            if id.1 < ANCHOR_LIMIT {
                best = best.max(id.1);
            }
        }
        best
    }

    /// Every character in reading order, deleted ones included.
    fn chars(&self) -> Vec<Ch> {
        let mut flat: Vec<(Id, Id, Id, Ch)> = Vec::new();
        let anchors: BTreeSet<Id> = self.items.iter().flat_map(|it| [it.left, it.right]).collect();
        for it in &self.items {
            let glyphs: Vec<(Option<char>, Option<u32>)> = match &it.value {
                _ if it.deleted > 0 => Vec::new(),
                TextValue::Text(s) => s.chars().map(|c| (Some(c), None)).collect(),
                TextValue::Code(c) => vec![(None, Some(*c))],
                TextValue::Empty => vec![(None, None)],
            };
            let shown = !glyphs.is_empty();
            let len = if shown { glyphs.len() as u64 } else { it.deleted as u64 };
            // ids that pass the end of the counter only come from a damaged file: such an item is left out
            for (k, id, left, right) in v6::run_ids(it.id, it.left, it.right, len, shown, &anchors).unwrap_or_default()
            {
                let (c, code) = glyphs.get(k as usize).copied().unwrap_or((None, None));
                flat.push((id, left, right, Ch { id, c, code }));
            }
        }
        let order = v6::sequence(&flat.iter().map(|f| (f.0, f.1, f.2)).collect::<Vec<_>>());
        order.into_iter().map(|i| flat[i].3).collect()
    }

    /// The text in order, formatting codes as private-use characters, deleted characters left out.
    fn visible(&self) -> Vec<(char, Id)> {
        self.chars()
            .into_iter()
            .filter_map(|ch| match (ch.c, ch.code) {
                (Some(c), _) => Some((c, ch.id)),
                (None, Some(code)) => Some((code_char(code), ch.id)),
                _ => None,
            })
            .collect()
    }

    /// Paragraphs as rmscene reads them: a newline at the start of what is left begins the next paragraph; bold and
    /// italic carry on from one paragraph to the next.
    fn paragraphs(&self) -> Vec<Para> {
        let chars = self.chars();
        let (mut bold, mut italic) = (false, false);
        let mut out = Vec::new();
        let mut k = 0;
        while k < chars.len() {
            let start = if chars[k].c == Some('\n') {
                k += 1;
                chars[k - 1].id
            } else {
                END
            };
            let mut spans: Vec<(String, bool, bool)> = Vec::new();
            while k < chars.len() {
                let ch = chars[k];
                match (ch.c, ch.code) {
                    (_, Some(code)) => match code {
                        md::BOLD_ON => bold = true,
                        md::BOLD_OFF => bold = false,
                        md::ITALIC_ON => italic = true,
                        md::ITALIC_OFF => italic = false,
                        _ => {}
                    },
                    (Some('\n'), _) => break,
                    (Some(c), _) => match spans.last_mut() {
                        Some(last) if last.1 == bold && last.2 == italic => last.0.push(c),
                        _ => spans.push((c.to_string(), bold, italic)),
                    },
                    _ => {}
                }
                k += 1;
            }
            out.push(Para { start, spans });
        }
        out
    }

    /// The style of the paragraph that starts at `start`: (code, extra values, extra values as stored).
    fn style(&self, start: Id) -> Option<(u8, HashMap<u8, u32>, Vec<u8>)> {
        let s = self.styles.iter().filter(|s| s.char_id == start).max_by_key(|s| s.stamp)?;
        let code = *s.raw.get(1)?;
        let extra = s.raw.get(2..).unwrap_or(&[]).to_vec();
        Some((code, parse_fields(&extra), extra))
    }

    /// The page's check boxes now: (text, level) -> (ticked on its own, shown ticked).
    fn checklist(&self) -> HashMap<(String, usize), (bool, bool)> {
        let mut out = HashMap::new();
        for para in self.paragraphs() {
            let Some((code, extra, _)) = self.style(para.start) else { continue };
            if !(6..=9).contains(&code) {
                continue;
            }
            let field3 = if extra.get(&2) == Some(&3) { extra.get(&3).copied().unwrap_or(0) } else { 0 };
            let (level, state) = ((field3 & 0x0F) as usize, (field3 >> 8) & 0xFF);
            let own = matches!(code, 7 | 9);
            out.insert((md::strip_inline(&para.plain()), level), (own, own || state & 1 == 1));
        }
        out
    }
}

// ------------------------------------------------------------------ Markdown to paragraphs

const LIST_BULLET: u32 = 0;
const LIST_CHECK: u32 = 1;
const LIST_NUMBER: u32 = 2;

fn list_extra(kind: u32, indent: usize) -> Vec<u8> {
    if indent == 0 { Vec::new() } else { extra_bytes(&[(2, 3), (3, kind * 16 + indent as u32)]) }
}

/// Check box details (software 3.29, measured): field 3 = state * 256 + 16 + indent, where state 0 is unticked, 1
/// ticked, 2 "partly done" (some items below are ticked), 3 shown ticked through a box above or below it. A top
/// level box only carries details when it is not plainly ticked or unticked.
fn check_extra(level: usize, state: u32) -> Vec<u8> {
    if level == 0 && state <= 1 {
        Vec::new()
    } else {
        extra_bytes(&[(2, 3), (3, state * 256 + LIST_CHECK * 16 + level as u32)])
    }
}

struct MdLine {
    level: usize,
    text: String,
    raw: String,
    indent: String,
    heading: Option<usize>,
    bullet: bool,
    number: bool,
    check: Option<bool>,
    explicit: bool,
    touched: bool,
    inherited: bool,
    all_below: bool,
    state: u32,
}

/// The tablet's check list rules applied to the ticks set in the Markdown (measured on software 3.29): ticking a box
/// ticks everything below it (through it), unticking it unticks everything below. `base` is the page's check list
/// now, so boxes that were not touched keep exactly how the tablet stored them.
fn checklist_states(lines: &mut [MdLine], base: &HashMap<(String, usize), (bool, bool)>) {
    let checks: Vec<usize> = (0..lines.len()).filter(|i| lines[*i].check.is_some()).collect();
    let below = |lines: &[MdLine], n: usize| -> Vec<usize> {
        let mut out = Vec::new();
        for &o in &checks[n + 1..] {
            if lines[o].level <= lines[checks[n]].level {
                break;
            }
            out.push(o);
        }
        out
    };
    let above = |lines: &[MdLine], n: usize| -> Vec<usize> {
        let mut out = Vec::new();
        let mut level = lines[checks[n]].level;
        for &o in checks[..n].iter().rev() {
            if lines[o].level < level {
                out.push(o);
                level = lines[o].level;
            }
        }
        out
    };
    for &i in &checks {
        let ticked = lines[i].check.unwrap_or(false);
        let (own, shown) = base.get(&(lines[i].text.clone(), lines[i].level)).copied().unwrap_or((false, false));
        if ticked == shown {
            lines[i].explicit = own;
            lines[i].touched = false;
        } else {
            lines[i].explicit = ticked;
            lines[i].touched = true;
        }
    }
    for n in 0..checks.len() {
        if lines[checks[n]].touched {
            for o in below(lines, n) {
                lines[o].explicit = false;
            }
        }
    }
    for n in 0..checks.len() {
        let inherited = above(lines, n).iter().any(|a| lines[*a].explicit);
        lines[checks[n]].inherited = inherited;
    }
    for n in (0..checks.len()).rev() {
        let kids = below(lines, n);
        let shown_kids: Vec<bool> =
            kids.iter().map(|k| lines[*k].explicit || lines[*k].inherited || lines[*k].all_below).collect();
        let i = checks[n];
        lines[i].all_below = lines[i].level == 0 && !kids.is_empty() && shown_kids.iter().all(|x| *x);
        lines[i].state = if lines[i].explicit || lines[i].inherited || lines[i].all_below {
            if lines[i].explicit { 1 } else { 3 }
        } else if lines[i].level == 0 && shown_kids.iter().any(|x| *x) {
            2
        } else {
            0
        };
    }
}

/// Page-note text as one (text, style code, extra values) per paragraph.
fn markdown_to_paragraphs(md: &str, base: &HashMap<(String, usize), (bool, bool)>) -> Vec<(String, u8, Vec<u8>)> {
    let mut lines: Vec<MdLine> = md
        .split('\n')
        .map(|l| {
            let m = md::parse_line(l);
            MdLine {
                level: md::indent_level(m.indent),
                text: md::strip_inline(m.text),
                raw: m.text.to_string(),
                indent: m.indent.to_string(),
                heading: m.heading,
                bullet: m.bullet,
                number: m.number,
                check: m.check,
                explicit: false,
                touched: false,
                inherited: false,
                all_below: false,
                state: 0,
            }
        })
        .collect();
    checklist_states(&mut lines, base);
    lines
        .into_iter()
        .map(|l| {
            let level = l.level;
            if let Some(n) = l.heading {
                let extra = if n == 2 { extra_bytes(&[(2, 2), (3, 3)]) } else { Vec::new() };
                (l.raw, if n == 1 { 2 } else { 3 }, extra)
            } else if l.check.is_some() {
                let code = match (l.explicit, level > 0) {
                    (true, true) => 9,
                    (true, false) => 7,
                    (false, true) => 8,
                    (false, false) => 6,
                };
                (l.raw, code, check_extra(level, l.state))
            } else if l.bullet {
                (l.raw, if level > 0 { 5 } else { 4 }, list_extra(LIST_BULLET, level))
            } else if l.number {
                (l.raw, if level > 0 { 11 } else { 10 }, list_extra(LIST_NUMBER, level))
            } else if level == 0 {
                (format!("{}{}", l.indent, l.raw), 1, Vec::new())
            } else {
                (l.raw, 1, Vec::new())
            }
        })
        .collect()
}

/// The page's new text with formatting codes. A line whose Markdown matches one of the tablet's paragraphs keeps
/// that paragraph's codes exactly as stored; other lines get codes from their Markdown.
fn new_text(old: &str, paras: &[(String, u8, Vec<u8>)]) -> String {
    let mut keep: HashMap<String, String> = HashMap::new();
    let mut state = (false, false);
    for para in old.split('\n') {
        let (chars, end) = md::tokens_state(para, state.0, state.1);
        if state == (false, false) && end == (false, false) {
            keep.entry(md::chars_to_md(&chars)).or_insert_with(|| para.to_string());
        }
        state = end;
    }
    paras
        .iter()
        .map(|(md, _, _)| keep.get(md).cloned().unwrap_or_else(|| md::md_to_tokens(md)))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Lines and the newlines between them as separate tokens, so a line keeps matching when one is added after it.
fn tokens(text: &[char]) -> Vec<Vec<char>> {
    let mut out = vec![Vec::new()];
    for &c in text {
        if c == '\n' {
            out.push(vec!['\n']);
            out.push(Vec::new());
        } else {
            out.last_mut().expect("there is always a token").push(c);
        }
    }
    out
}

/// Character edits from `old` to `new`, worked out line by line: unchanged lines are kept, an edited line keeps the
/// characters that stayed, and added or removed lines are whole insertions or deletions.
fn flat_opcodes(old: &[char], new: &[char]) -> Vec<diff::Opcode> {
    let (a, b) = (tokens(old), tokens(new));
    let pos = |t: &[Vec<char>]| {
        let mut p = vec![0];
        for x in t {
            p.push(p[p.len() - 1] + x.len());
        }
        p
    };
    let (pa, pb) = (pos(&a), pos(&b));
    let mut ops = Vec::new();
    let edit = |ops: &mut Vec<diff::Opcode>, i: usize, j: usize| {
        for (t, x1, x2, y1, y2) in diff::opcodes(&a[i], &b[j]) {
            ops.push((t, pa[i] + x1, pa[i] + x2, pb[j] + y1, pb[j] + y2));
        }
    };
    for (tag, i1, i2, j1, j2) in diff::opcodes(&a, &b) {
        if tag != Tag::Replace {
            ops.push((tag, pa[i1], pa[i2], pb[j1], pb[j2]));
            continue;
        }
        // pair the changed lines in order: a line is an edit of another when at least half of it is the same
        let (n, m) = (i2 - i1, j2 - j1);
        // past a million pairs the changed lines are replaced as a block, so the pairing stays small
        if n.saturating_mul(m) > 1 << 20 {
            ops.push((tag, pa[i1], pa[i2], pb[j1], pb[j2]));
            continue;
        }
        let sim: Vec<Vec<bool>> =
            (0..n).map(|x| (0..m).map(|y| diff::ratio(&a[i1 + x], &b[j1 + y]) >= 0.5).collect()).collect();
        let mut best = vec![vec![0usize; m + 1]; n + 1];
        for x in (0..n).rev() {
            for y in (0..m).rev() {
                best[x][y] = best[x + 1][y].max(best[x][y + 1]).max(if sim[x][y] { best[x + 1][y + 1] + 1 } else { 0 });
            }
        }
        let (mut x, mut y) = (0, 0);
        while x < n || y < m {
            if x < n && y < m && sim[x][y] && best[x][y] == best[x + 1][y + 1] + 1 {
                edit(&mut ops, i1 + x, j1 + y);
                x += 1;
                y += 1;
            } else if x < n && (y == m || best[x][y] == best[x + 1][y]) {
                ops.push((Tag::Delete, pa[i1 + x], pa[i1 + x + 1], pb[j1 + y], pb[j1 + y]));
                x += 1;
            } else {
                ops.push((Tag::Insert, pa[i1 + x], pa[i1 + x], pb[j1 + y], pb[j1 + y + 1]));
                y += 1;
            }
        }
    }
    ops
}

// ------------------------------------------------------------------ the page

/// The page area typed text starts in on a Paper Pro Move (x, y, width).
const TEXT_AREA: (f64, f64, f32) = (-370.0, 234.0, 740.0);

/// The page's text block, if it has one.
fn text_block(f: &File) -> Result<Option<TextBlock>> {
    match f.blocks.iter().find(|b| b.kind() == v6::BLOCK_ROOT_TEXT) {
        Some(b) => Ok(Some(TextBlock::parse(&b.body)?)),
        None => Ok(None),
    }
}

fn set_text(f: &mut File, t: &TextBlock) {
    let body = t.bytes();
    if let Some(b) = f.blocks.iter_mut().find(|b| b.kind() == v6::BLOCK_ROOT_TEXT) {
        b.body = body;
        return;
    }
    // a page with only ink (or nothing) has no text area yet: added where the tablet puts it, after the scene's own
    // blocks
    let scene = [v6::BLOCK_SCENE_TREE, v6::BLOCK_SCENE_INFO, v6::BLOCK_PAGE_INFO, v6::BLOCK_MIGRATION];
    let at = f.blocks.iter().rposition(|b| scene.contains(&b.kind())).map(|i| i + 1).unwrap_or(0);
    f.blocks.insert(at, Block { head: [0, 1, 1, v6::BLOCK_ROOT_TEXT], body });
}

/// The tablet keeps a count of the page's characters and lines: kept right after an edit.
fn set_counts(f: &mut File, chars: u32, lines: u32) {
    let Some(b) = f.blocks.iter_mut().find(|b| b.kind() == v6::BLOCK_PAGE_INFO) else { return };
    let mut patches = Vec::new();
    let mut r = Reader { d: &b.body, p: 0 };
    while r.remaining() > 0 {
        let Ok(tag) = r.varuint() else { break };
        if (tag & 0xF) as u8 != TAG_BYTE4 {
            break;
        }
        match tag >> 4 {
            3 => patches.push((r.p, chars)),
            4 => patches.push((r.p, lines)),
            _ => {}
        }
        if r.take(4).is_err() {
            break;
        }
    }
    for (at, v) in patches {
        b.body[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }
}

/// The page's highest id counter: every character of its typed text, every neighbour and style stamp included.
fn file_clock(f: &File) -> Result<u64> {
    let text = text_block(f)?.map(|t| t.max_clock()).unwrap_or(0);
    Ok(f.clock().max(text))
}

/// Changes the page's typed text to match `md`. Returns whether anything changed.
fn apply(file: &mut File, md: &str, author: Uuid) -> Result<bool> {
    let mut text = match text_block(file)? {
        Some(t) => t,
        None if md.trim().is_empty() => return Ok(false),
        None => TextBlock::empty(TEXT_AREA.0, TEXT_AREA.1, TEXT_AREA.2),
    };
    let old = text.visible();
    let old_str: String = old.iter().map(|c| c.0).collect();
    let paras = markdown_to_paragraphs(md, &text.checklist());
    let new_str = new_text(&old_str, &paras);
    let me = file.author_number(author)?;
    // ids of a run are its first id plus the position in the run, so the highest id in use is its last character
    let mut clock = file.clock().max(text.max_clock()) + 1;
    let mut tick = |n: u64| {
        let start = clock;
        clock += n;
        start
    };

    let old_chars: Vec<char> = old_str.chars().collect();
    let new_chars: Vec<char> = new_str.chars().collect();
    let ops = flat_opcodes(&old_chars, &new_chars);
    let mut deleted: HashSet<Id> = HashSet::new();
    for &(tag, i1, i2, _, _) in &ops {
        if matches!(tag, Tag::Delete | Tag::Replace) {
            deleted.extend(old[i1..i2].iter().map(|c| c.1));
        }
    }
    let kept_before = |mut i: usize| {
        while i > 0 {
            i -= 1;
            if !deleted.contains(&old[i].1) {
                return old[i].1;
            }
        }
        END
    };
    let kept_from = |mut i: usize| {
        while i < old.len() {
            if !deleted.contains(&old[i].1) {
                return old[i].1;
            }
            i += 1;
        }
        END
    };

    // new text attaches to the nearest characters that stay; pieces of new text in the same gap are one run
    struct Piece {
        left: Id,
        right: Id,
        chunk: Vec<char>,
        first: usize,
        count: usize,
    }
    enum NewId {
        Old(Id),
        New(usize),
    }
    let mut pieces: Vec<Piece> = Vec::new();
    let mut new_ids: Vec<NewId> = Vec::new();
    for &(tag, i1, i2, j1, j2) in &ops {
        if tag == Tag::Equal {
            new_ids.extend(old[i1..i2].iter().map(|c| NewId::Old(c.1)));
            continue;
        }
        if matches!(tag, Tag::Insert | Tag::Replace) {
            let (left, right) = (kept_before(i1), kept_from(i2));
            match pieces.last_mut() {
                Some(p) if p.left == left && p.right == right && p.first == new_ids.len() - p.count => {
                    p.chunk.extend(&new_chars[j1..j2]);
                }
                _ => pieces.push(Piece {
                    left,
                    right,
                    chunk: new_chars[j1..j2].to_vec(),
                    first: new_ids.len(),
                    count: 0,
                }),
            }
            let n = pieces.len() - 1;
            let p = &mut pieces[n];
            p.count = new_ids.len() + (j2 - j1) - p.first;
            new_ids.extend((0..j2 - j1).map(|_| NewId::New(n)));
        }
    }
    let mut inserts: Vec<TextItem> = Vec::new();
    let mut run_start = Vec::new();
    let mut groups: Vec<Vec<TextItem>> = Vec::new();
    for p in &pieces {
        let start = tick(p.chunk.len() as u64);
        run_start.push(start);
        // letters in a row are one item; each formatting code is an item of its own
        let mut group = Vec::new();
        let mut k = 0u64;
        let mut prev = p.left;
        let mut i = 0;
        while i < p.chunk.len() {
            let (value, n) = match char_code(p.chunk[i]) {
                Some(code) => (TextValue::Code(code), 1),
                None => {
                    let mut j = i;
                    while j < p.chunk.len() && char_code(p.chunk[j]).is_none() {
                        j += 1;
                    }
                    (TextValue::Text(p.chunk[i..j].iter().collect()), j - i)
                }
            };
            group.push(TextItem { id: (me, start + k), left: prev, right: p.right, deleted: 0, value, ascii: 1 });
            k += n as u64;
            prev = (me, start + k - 1);
            i += n;
        }
        inserts.extend(group.iter().cloned());
        if !group.is_empty() {
            groups.push(group);
        }
    }
    let mut offsets: HashMap<usize, u64> = HashMap::new();
    let resolved: Vec<Id> = new_ids
        .iter()
        .map(|n| match n {
            NewId::Old(id) => *id,
            NewId::New(p) => {
                let k = offsets.entry(*p).or_insert(0);
                *k += 1;
                (me, run_start[*p] + *k - 1)
            }
        })
        .collect();

    let changed_text = !deleted.is_empty() || !inserts.is_empty();
    // the tablet links text only to the edges of items: every left id the last character of an item, every right id
    // the first. Items are split wherever new text attaches.
    let mut must_start: HashSet<Id> = HashSet::new();
    for g in &groups {
        let first = &g[0];
        if first.left != END {
            must_start.insert((first.left.0, first.left.1 + 1));
        }
        if first.right != END {
            must_start.insert(first.right);
        }
    }
    if changed_text {
        let mut items: Vec<TextItem> = Vec::new();
        for item in &text.items {
            if let TextValue::Code(_) = item.value
                && item.deleted == 0
                && deleted.contains(&item.id)
            {
                items.push(TextItem { deleted: 1, value: TextValue::Empty, ..item.clone() });
                continue;
            }
            let TextValue::Text(s) = &item.value else {
                items.push(item.clone());
                continue;
            };
            if item.deleted > 0 {
                items.push(item.clone());
                continue;
            }
            let mut parts: Vec<(bool, Id, String)> = Vec::new();
            for (k, c) in s.chars().enumerate() {
                let cid = (item.id.0, item.id.1 + k as u64);
                let gone = deleted.contains(&cid);
                match parts.last_mut() {
                    Some(last) if last.0 == gone && !must_start.contains(&cid) => last.2.push(c),
                    _ => parts.push((gone, cid, c.to_string())),
                }
            }
            if parts.len() == 1 && !parts[0].0 {
                items.push(item.clone());
                continue;
            }
            let mut left = item.left;
            for (gone, cid, chars) in parts {
                let n = chars.chars().count() as u64;
                let (deleted, value) = if gone { (n as u32, TextValue::Empty) } else { (0, TextValue::Text(chars)) };
                items.push(TextItem { id: cid, left, right: item.right, deleted, value, ascii: item.ascii });
                left = (cid.0, cid.1 + n - 1);
            }
        }
        // runs are stored in reading order: each new run goes right after the run ending with the character it follows
        let mut ordered = items;
        let inserted: HashSet<Id> = inserts.iter().map(|i| i.id).collect();
        for group in groups {
            let first = &group[0];
            let mut at = if first.left == END {
                0
            } else {
                ordered
                    .iter()
                    .position(|it| it.last_id() == first.left)
                    .map(|k| k + 1)
                    .ok_or_else(|| Error::Format("the typed text to attach new text to is missing".into()))?
            };
            while at < ordered.len() && inserted.contains(&ordered[at].id) {
                at += 1;
            }
            for (k, it) in group.into_iter().enumerate() {
                ordered.insert(at + k, it);
            }
        }
        text.items = ordered;
    }

    // paragraph styles: the first paragraph is keyed by 0:0, the others by the newline before them
    let mut keys = vec![END];
    keys.extend(new_chars.iter().zip(&resolved).filter(|(c, _)| **c == '\n').map(|(_, id)| *id));
    let mut restyled = 0;
    for (key, (_, code, extra)) in keys.iter().zip(&paras) {
        let same = text.style(*key).is_some_and(|(c, _, raw)| c == *code && &raw == extra);
        if same {
            continue;
        }
        let mut raw = vec![0x11, *code];
        raw.extend(extra);
        let stamp = (me, tick(1));
        // a style already there is changed where it stands (the order of the file stays)
        match text.styles.iter().position(|s| s.char_id == *key) {
            Some(k) => {
                text.styles[k] = StyleEntry { char_id: *key, stamp, raw };
                let mut seen = false;
                text.styles.retain(|s| s.char_id != *key || !std::mem::replace(&mut seen, true));
            }
            None => text.styles.push(StyleEntry { char_id: *key, stamp, raw }),
        }
        restyled += 1;
    }
    if !changed_text && restyled == 0 {
        return Ok(false);
    }
    set_text(file, &text);
    let plain: String = new_chars.iter().filter(|c| char_code(**c).is_none()).collect();
    set_counts(file, plain.chars().count() as u32 + 1, plain.matches('\n').count() as u32 + 1);
    Ok(true)
}

/// Returns the v6 page `page` with its typed text changed to match `md`, written as `author`.
///
/// `md` is Markdown as [`super::markdown`] reads it, the way rMObsidian writes page notes: `#`, `##` and `###`
/// headings, `-` bullets, `- [ ]` and `- [x]` check boxes, numbered items, a tab (or two or four spaces) per list
/// level, `**bold**` and `*italic*`. The text changes the way the tablet changes it:
/// - Characters that stay keep their ids; removed ones stay as deleted items (tombstones), and new ones get ids of
///   `author`, above every id on the page. A line is diffed against the line it is an edit of, so an edited line
///   keeps the characters that stayed.
/// - A line whose Markdown matches a paragraph of the page keeps that paragraph's formatting codes as stored.
/// - Check boxes follow the tablet's rules: ticking a box ticks the boxes below it, a box with some ticked boxes
///   below it is partly done, and boxes that were not touched keep their state as stored.
/// - A page without typed text gets a text area where a Paper Pro Move puts it.
///
/// Every other block of the page stays byte for byte, apart from the list of authors, which gains `author`, and the
/// page's count of characters and lines. When the text already matches, the page comes back unchanged. Fails on a
/// page that is not a v6 page, and on typed text with values this writer does not know (the page is not changed in
/// part).
pub fn set_markdown(page: &[u8], md: &str, author: Uuid) -> Result<Vec<u8>> {
    let mut f = File::parse(page)?;
    if apply(&mut f, md, author)? { Ok(f.bytes()) } else { Ok(page.to_vec()) }
}

/// A new page of a Paper Pro Move ([`crate::ink::blank_page`], 820 x 1458) by `author`, holding `md` as its typed
/// text (see [`set_markdown`]).
pub fn page_with_markdown(md: &str, author: Uuid) -> Result<Vec<u8>> {
    let page = crate::ink::blank_page(820, 1458, author);
    if md.trim().is_empty() { Ok(page) } else { set_markdown(&page, md, author) }
}

/// The items of the typed text of the v6 page `page`, in file order; none when the page has no typed text. With
/// the authors of [`super::Page::authors`], this says who wrote which characters.
pub fn text_items(page: &[u8]) -> Result<Vec<TextItem>> {
    Ok(text_block(&File::parse(page)?)?.map(|t| t.items).unwrap_or_default())
}

/// Returns the v6 page `page` with the items of its typed text for which `delete` is true deleted, as the tablet
/// deletes them: each becomes a tombstone of its length, so the text around it keeps its ids. Items already deleted
/// are not offered. Every other value of the page stays as it was.
pub fn delete_text_items(page: &[u8], mut delete: impl FnMut(&TextItem) -> bool) -> Result<Vec<u8>> {
    let mut f = File::parse(page)?;
    let Some(mut t) = text_block(&f)? else { return Ok(page.to_vec()) };
    let mut changed = false;
    for it in t.items.iter_mut().filter(|it| it.deleted == 0) {
        if delete(it) {
            it.deleted = it.len() as u32;
            it.value = TextValue::Empty;
            changed = true;
        }
    }
    if !changed {
        return Ok(page.to_vec());
    }
    set_text(&mut f, &t);
    Ok(f.bytes())
}

/// The highest id counter used on the v6 page `page`: its strokes, layers and every character of its typed text.
/// New ids from [`set_markdown`] and [`crate::ink::write_strokes`] come after it, so comparing the clock before and
/// after a write tells what the write added.
pub fn clock(page: &[u8]) -> Result<u64> {
    file_clock(&File::parse(page)?)
}

#[cfg(test)]
mod tests;
