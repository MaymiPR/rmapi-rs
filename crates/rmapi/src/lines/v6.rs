//! Reader for `.rm` version 6 pages (reMarkable software 3.x).
//!
//! The file is a list of blocks; each has a small header and tagged values. Read here: the scene tree
//! (layers and groups, their order and visibility), pen strokes, highlighted pdf text, and the typed
//! text with its paragraph styles. The typed text is laid out as the tablet lays it out, with open fonts of nearly
//! the same widths as its own (see `fonts`).
//!
//! Values are looked up by their tag: a value of a lower index that this reader does not know is skipped, so a
//! value a newer firmware adds does not break the page.

use super::{Line, Page, Point, Rect, TextRun};
use crate::error::{Error, Result};
use crate::fonts::{Face, Fonts};
use crate::templates::{Rgb, Seg, Shape};
use std::collections::{BTreeSet, HashMap};

fn bad(what: String) -> Error {
    Error::Format(format!("rm v6: {what}"))
}

pub(crate) const HEADER_LEN: usize = 43;
pub(crate) const BLOCK_MIGRATION: u8 = 0x00;
pub(crate) const BLOCK_SCENE_TREE: u8 = 0x01;
pub(crate) const BLOCK_TREE_NODE: u8 = 0x02;
pub(crate) const BLOCK_GLYPH_ITEM: u8 = 0x03;
pub(crate) const BLOCK_GROUP_ITEM: u8 = 0x04;
pub(crate) const BLOCK_LINE_ITEM: u8 = 0x05;
pub(crate) const BLOCK_ROOT_TEXT: u8 = 0x07;
pub(crate) const BLOCK_AUTHOR_IDS: u8 = 0x09;
pub(crate) const BLOCK_PAGE_INFO: u8 = 0x0A;
pub(crate) const BLOCK_SCENE_INFO: u8 = 0x0D;
const ITEM_GLYPH: u8 = 0x01;
pub(crate) const ITEM_GROUP: u8 = 0x02;
pub(crate) const ITEM_LINE: u8 = 0x03;
/// The paper of the first two tablets, for pages that do not state their size. v6 puts x = 0 in the
/// middle of the paper.
pub(crate) const DEFAULT_PAPER: (f32, f32) = (1404.0, 1872.0);

pub(crate) const TAG_ID: u8 = 0xF;
pub(crate) const TAG_LENGTH4: u8 = 0xC;
pub(crate) const TAG_BYTE8: u8 = 0x8;
pub(crate) const TAG_BYTE4: u8 = 0x4;
pub(crate) const TAG_BYTE1: u8 = 0x1;

/// An id in a page's scene or text: the author number and a counter.
pub type Id = (u8, u64);
pub(crate) const END: Id = (0, 0);
pub(crate) const ROOT: Id = (0, 1);
/// Anchors of groups that hang on the top and the bottom of the text instead of a character.
const ANCHOR_TOP: Id = (0, 281474976710654);
const ANCHOR_BOTTOM: Id = (0, 281474976710655);

pub(crate) struct Reader<'a> {
    pub(crate) d: &'a [u8],
    pub(crate) p: usize,
}

impl<'a> Reader<'a> {
    pub(crate) fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.p.checked_add(n).filter(|e| *e <= self.d.len()).ok_or_else(|| bad("truncated".into()))?;
        let s = &self.d[self.p..end];
        self.p = end;
        Ok(s)
    }
    pub(crate) fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    pub(crate) fn u16(&mut self) -> Result<u16> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
    pub(crate) fn u32(&mut self) -> Result<u32> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    pub(crate) fn f32(&mut self) -> Result<f32> {
        Ok(f32::from_bits(self.u32()?))
    }
    pub(crate) fn f64(&mut self) -> Result<f64> {
        let b = self.take(8)?;
        Ok(f64::from_le_bytes(b.try_into().unwrap()))
    }
    pub(crate) fn varuint(&mut self) -> Result<u64> {
        let mut v = 0u64;
        for shift in (0..64).step_by(7) {
            let b = self.u8()?;
            v |= ((b & 0x7F) as u64) << shift;
            if b & 0x80 == 0 {
                return Ok(v);
            }
        }
        Err(bad("bad varuint".into()))
    }
    pub(crate) fn remaining(&self) -> usize {
        self.d.len() - self.p
    }
    /// Consumes the tag when it is the expected one, skipping the values of lower indexes before it (values a
    /// newer firmware adds). Values come in the order of their index.
    pub(crate) fn has_tag(&mut self, index: u64, typ: u8) -> bool {
        let start = self.p;
        loop {
            match self.varuint() {
                Ok(t) if t >> 4 == index && (t & 0xF) as u8 == typ => return true,
                Ok(t) if t >> 4 < index && self.skip((t & 0xF) as u8).is_ok() => {}
                _ => {
                    self.p = start;
                    return false;
                }
            }
        }
    }
    /// Skips a value of type `typ`.
    pub(crate) fn skip(&mut self, typ: u8) -> Result<()> {
        match typ {
            TAG_BYTE1 => self.take(1).map(drop),
            TAG_BYTE4 => self.take(4).map(drop),
            TAG_BYTE8 => self.take(8).map(drop),
            TAG_LENGTH4 => {
                let n = self.u32()? as usize;
                self.take(n).map(drop)
            }
            TAG_ID => self.raw_id().map(drop),
            _ => Err(bad(format!("unknown value type {typ:#x}"))),
        }
    }
    pub(crate) fn tag(&mut self, index: u64, typ: u8) -> Result<()> {
        if self.has_tag(index, typ) { Ok(()) } else { Err(bad(format!("expected tag {index}/{typ:#x}"))) }
    }
    pub(crate) fn raw_id(&mut self) -> Result<Id> {
        Ok((self.u8()?, self.varuint()?))
    }
    pub(crate) fn id(&mut self, index: u64) -> Result<Id> {
        self.tag(index, TAG_ID)?;
        self.raw_id()
    }
    pub(crate) fn int(&mut self, index: u64) -> Result<u32> {
        self.tag(index, TAG_BYTE4)?;
        self.u32()
    }
    pub(crate) fn float(&mut self, index: u64) -> Result<f32> {
        self.tag(index, TAG_BYTE4)?;
        self.f32()
    }
    pub(crate) fn double(&mut self, index: u64) -> Result<f64> {
        self.tag(index, TAG_BYTE8)?;
        self.f64()
    }
    pub(crate) fn has_subblock(&mut self, index: u64) -> Result<Option<Reader<'a>>> {
        if !self.has_tag(index, TAG_LENGTH4) {
            return Ok(None);
        }
        let len = self.u32()? as usize;
        Ok(Some(Reader { d: self.take(len)?, p: 0 }))
    }
    pub(crate) fn subblock(&mut self, index: u64) -> Result<Reader<'a>> {
        self.has_subblock(index)?.ok_or_else(|| bad(format!("expected subblock {index}")))
    }
    /// A length-prefixed string as stored inside a subblock.
    pub(crate) fn string(&mut self) -> Result<String> {
        let len = self.varuint()? as usize;
        let _is_ascii = self.u8()?;
        Ok(String::from_utf8_lossy(self.take(len)?).into_owned())
    }
}

/// The position of an item in the sequence of its parent.
pub(crate) struct Seq {
    pub(crate) parent: Id,
    pub(crate) id: Id,
    pub(crate) left: Id,
    pub(crate) right: Id,
}

enum Item {
    Group(Id),
    Line(Line),
    /// highlighted pdf text: its words and rectangles
    Glyph(String, Vec<Rect>),
}

#[derive(Default)]
pub(crate) struct Node {
    /// the name a layer shows on the tablet
    pub(crate) label: String,
    hidden: bool,
    anchor: Option<Id>,
    anchor_x: f32,
}

/// The common head of scene items; the value reader is None for deleted items.
pub(crate) fn item_head<'a>(r: &mut Reader<'a>) -> Result<(Seq, Option<Reader<'a>>)> {
    let seq = Seq { parent: r.id(1)?, id: r.id(2)?, left: r.id(3)?, right: r.id(4)? };
    let deleted_length = r.int(5)?;
    let value = r.has_subblock(6)?;
    Ok((seq, value.filter(|_| deleted_length == 0)))
}

fn line_value(mut v: Reader, version: u8) -> Result<Line> {
    let brush = v.int(1)? as i32;
    let color = v.int(2)? as i32;
    let scale = v.double(3)? as f32;
    let _starting_length = v.float(4)?;
    let mut pts = v.subblock(5)?;
    let point_size = if version == 1 { 24 } else { 14 };
    let n = pts.remaining() / point_size;
    let mut points = Vec::with_capacity(n);
    for _ in 0..n {
        let x = pts.f32()?;
        let y = pts.f32()?;
        let (speed, tilt, width, pressure) = if version == 1 {
            (pts.f32()?, pts.f32()?, pts.f32()?, pts.f32()?)
        } else {
            // the compact form: quarter units, the direction as a byte around the circle, pressure as a byte
            let speed = pts.u16()? as f32 / 4.0;
            let width = pts.u16()? as f32 / 4.0;
            let tilt = pts.u8()? as f32 * std::f32::consts::TAU / 255.0;
            let pressure = pts.u8()? as f32 / 255.0;
            (speed, tilt, width, pressure)
        };
        points.push(Point { x, y, width, speed, tilt, pressure });
    }
    // optional tail: timestamp, move id, and the exact colour the colour tablets store (b, g, r, a)
    let (mut rgb, mut alpha) = (None, None);
    if v.has_tag(8, TAG_BYTE4) {
        let c = v.take(4)?;
        rgb = Some([c[2], c[1], c[0]]);
        alpha = Some(c[3]);
    }
    Ok(Line { brush, color, rgb, alpha, id: None, scale, points })
}

/// Highlighted text of a pdf: its words and the rectangles around it.
fn glyph_value(mut v: Reader) -> Result<(String, Vec<Rect>)> {
    if v.has_tag(2, TAG_BYTE4) {
        v.u32()?;
    }
    if v.has_tag(3, TAG_BYTE4) {
        v.u32()?;
    }
    let color = v.int(4)? as i32;
    let text = v.subblock(5)?.string().unwrap_or_default();
    let mut r = v.subblock(6)?;
    // the exact colour the colour tablets store, as a, r, g, b from the high byte down
    let rgb = if v.has_tag(10, TAG_BYTE4) {
        let c = v.u32()?;
        Some([(c >> 16) as u8, (c >> 8) as u8, c as u8])
    } else {
        None
    };
    let n = r.varuint()? as usize;
    let mut rects = Vec::new();
    for _ in 0..n.min(r.remaining() / 32) {
        let (x, y, w, h) = (r.f64()?, r.f64()?, r.f64()?, r.f64()?);
        rects.push(Rect { x: x as f32, y: y as f32, w: w as f32, h: h as f32, color, rgb });
    }
    Ok((text, rects))
}

/// The paper size a page states (tablets other than the first two write it).
fn scene_info(mut r: Reader) -> Result<Option<(f32, f32)>> {
    let _current_layer = r.subblock(1)?;
    let _background_visible = r.has_subblock(2)?;
    let _root_document_visible = r.has_subblock(3)?;
    let Some(mut size) = r.has_subblock(5)? else { return Ok(None) };
    let (w, h) = (size.u32()?, size.u32()?);
    Ok(((200..20000).contains(&w) && (200..40000).contains(&h)).then_some((w as f32, h as f32)))
}

/// The authors of a page: the number its stroke ids use, and the uuid, written as the tablet writes it in the
/// document's .content (the 16 bytes in their stored order).
fn author_ids(mut r: Reader) -> Result<Vec<(u16, String)>> {
    let n = r.varuint()?;
    let mut out = Vec::new();
    for _ in 0..n.min(1024) {
        let mut s = r.subblock(0)?;
        let len = s.varuint()? as usize;
        let raw = s.take(len)?;
        let author = s.u16()?;
        if let Ok(b) = <[u8; 16]>::try_from(raw) {
            out.push((author, uuid::Uuid::from_bytes(b).to_string()));
        }
    }
    Ok(out)
}

pub(crate) fn tree_node(mut r: Reader) -> Result<(Id, Node)> {
    let id = r.id(1)?;
    let mut node = Node::default();
    if let Some(mut label) = r.has_subblock(2)? {
        // a label that can not be read leaves the layer without a name, it does not lose the layer
        let mut text = || -> Result<String> {
            label.id(1)?;
            match label.has_subblock(2)? {
                Some(mut s) => s.string(),
                None => Ok(String::new()),
            }
        };
        node.label = text().unwrap_or_default();
    }
    if let Some(mut vis) = r.has_subblock(3)? {
        vis.id(1)?;
        vis.tag(2, TAG_BYTE1)?;
        node.hidden = vis.u8()? == 0;
    }
    if let Some(mut a) = r.has_subblock(7)? {
        a.id(1)?;
        node.anchor = Some(a.id(2)?);
        let _type = r.has_subblock(8)?;
        let _threshold = r.has_subblock(9)?;
        if let Some(mut x) = r.has_subblock(10)? {
            x.id(1)?;
            node.anchor_x = x.float(2)?;
        }
    }
    Ok((id, node))
}

/// Puts the items of a CRDT sequence in order: each item is `(id, left neighbour, right neighbour)`, `(0, 0)` for
/// none. Returns indexes into `items`. Follows rmscene: layer by layer, ids ascending within a layer; a cycle, which
/// only a damaged file has, keeps the rest in file order.
pub fn sequence(items: &[(Id, Id, Id)]) -> Vec<usize> {
    let index: HashMap<Id, usize> = items.iter().enumerate().map(|(i, it)| (it.0, i)).collect();
    let mut waiting = vec![0usize; items.len()];
    let mut after: HashMap<usize, Vec<usize>> = HashMap::new();
    for (i, (_, left, right)) in items.iter().enumerate() {
        // an unknown neighbour holds nothing back
        if *left != END
            && let Some(&l) = index.get(left)
            && l != i
        {
            after.entry(l).or_default().push(i);
            waiting[i] += 1;
        }
        if *right != END
            && let Some(&r) = index.get(right)
            && r != i
        {
            after.entry(i).or_default().push(r);
            waiting[r] += 1;
        }
    }
    let mut out = Vec::with_capacity(items.len());
    let mut done = vec![false; items.len()];
    let mut layer: BTreeSet<(Id, usize)> =
        (0..items.len()).filter(|i| waiting[*i] == 0).map(|i| (items[i].0, i)).collect();
    while !layer.is_empty() {
        let mut next = BTreeSet::new();
        for (_, i) in layer {
            if done[i] {
                continue;
            }
            done[i] = true;
            out.push(i);
            for &n in after.get(&i).map(|v| v.as_slice()).unwrap_or(&[]) {
                waiting[n] = waiting[n].saturating_sub(1);
                if waiting[n] == 0 && !done[n] {
                    next.insert((items[n].0, n));
                }
            }
        }
        layer = next;
    }
    // a cycle can only come from a damaged file: keep what is left in file order
    out.extend((0..items.len()).filter(|i| !done[*i]));
    out
}

// ---------------------------------------------------------------- typed text

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Glyph {
    Char(char),
    /// Inline format switch: 1/2 bold on/off, 3/4 italic on/off.
    Format(u32),
    Deleted,
}

/// The characters of one text item that a page keeps, as `(offset, id, left, right)`. Shown characters are all kept.
/// A run of `len` deleted characters keeps only its two ends and the characters another item is anchored to, chained
/// in order, so the length a file claims for a deleted run costs nothing. Fails when the ids would pass the counter's
/// end.
pub(crate) fn run_ids(
    id: Id,
    left: Id,
    right: Id,
    len: u64,
    shown: bool,
    anchors: &BTreeSet<Id>,
) -> Result<Vec<(u64, Id, Id, Id)>> {
    let len = len.max(1);
    let end = id.1.checked_add(len - 1).ok_or_else(|| bad("a text item's ids pass the end of the counter".into()))?;
    let offsets: Vec<u64> = if shown {
        (0..len).collect()
    } else {
        let mut keep: BTreeSet<u64> = [0, len - 1].into();
        keep.extend(anchors.range((id.0, id.1)..=(id.0, end)).map(|a| a.1 - id.1));
        keep.into_iter().collect()
    };
    let at = |k: u64| (id.0, id.1 + k);
    Ok(offsets
        .iter()
        .enumerate()
        .map(|(i, &k)| {
            let l = if i == 0 { left } else { at(offsets[i - 1]) };
            let r = offsets.get(i + 1).map_or(right, |&n| at(n));
            (k, at(k), l, r)
        })
        .collect())
}

pub(crate) struct RootText {
    /// (id, left, right, glyph), one entry per character
    pub(crate) chars: Vec<(Id, Id, Id, Glyph)>,
    /// paragraph style by the id of the newline before the paragraph (END for the first)
    styles: HashMap<Id, Style>,
    x: f32,
    y: f32,
    width: f32,
}

pub(crate) fn root_text(mut r: Reader) -> Result<RootText> {
    r.id(1)?;
    let mut outer = r.subblock(2)?;
    let mut t = RootText { chars: Vec::new(), styles: HashMap::new(), x: -468.0, y: 234.0, width: 936.0 };
    let mut items = outer.subblock(1)?.subblock(1)?;
    let n = items.varuint()?;
    let mut read: Vec<(Id, Id, Id, u64, Vec<Glyph>)> = Vec::new();
    for _ in 0..n {
        let mut it = items.subblock(0)?;
        let (id, left, right) = (it.id(2)?, it.id(3)?, it.id(4)?);
        let deleted = it.int(5)? as u64;
        let mut glyphs: Vec<Glyph> = Vec::new();
        if let Some(mut v) = it.has_subblock(6)? {
            glyphs.extend(v.string()?.chars().map(Glyph::Char));
            if v.has_tag(2, TAG_BYTE4) {
                glyphs = vec![Glyph::Format(v.u32()?)];
            }
        }
        read.push((id, left, right, deleted, glyphs));
    }
    let anchors: BTreeSet<Id> = read.iter().flat_map(|r| [r.1, r.2]).collect();
    for (id, left, right, deleted, glyphs) in read {
        // a run of characters is a chain: every character has the id after the one before it
        let shown = !glyphs.is_empty();
        let len = if shown { glyphs.len() as u64 } else { deleted };
        for (k, cid, l, r) in run_ids(id, left, right, len, shown, &anchors)? {
            let g = if shown { glyphs[k as usize] } else { Glyph::Deleted };
            t.chars.push((cid, l, r, g));
        }
    }
    // paragraph styles: a damaged list of styles leaves the text in body style, it does not lose the text
    if let Some(fm) = outer.has_subblock(2)?
        && let Err(e) = styles(fm, &mut t.styles)
    {
        log::debug!("the paragraph styles of a page are not readable: {e}");
    }
    if let Some(mut pos) = r.has_subblock(3)? {
        t.x = pos.f64()? as f32;
        t.y = pos.f64()? as f32;
    }
    if let Ok(w) = r.float(4) {
        t.width = w;
    }
    Ok(t)
}

/// Reads the paragraph styles of typed text into `styles`, by the id of the newline before each paragraph.
fn styles(mut fm: Reader, styles: &mut HashMap<Id, Style>) -> Result<()> {
    let mut f = fm.subblock(1)?;
    let n = f.varuint()?;
    for _ in 0..n {
        let char_id = f.raw_id()?;
        let stamp = f.id(1)?;
        let mut v = f.subblock(2)?;
        v.tag(1, TAG_BYTE1)?;
        let code = v.u8()?;
        // newer software adds two values: a kind and a word holding the list depth and a check box's state
        let (mut kind, mut word) = (None, None);
        if v.has_tag(2, TAG_BYTE1) {
            kind = Some(v.u8()?);
            if v.has_tag(3, TAG_BYTE4) {
                word = Some(v.u32()?);
            }
        }
        // the newest write wins
        if styles.get(&char_id).is_none_or(|old| stamp >= old.stamp) {
            styles.insert(char_id, Style { stamp, code, kind, word });
        }
    }
    Ok(())
}

/// A paragraph's style as stored: the style code, and on newer software a kind and a word with more (for kind 3:
/// the list depth in the low four bits, a check box's state from bit 8).
#[derive(Clone, Copy, Debug)]
struct Style {
    stamp: Id,
    code: u8,
    kind: Option<u8>,
    word: Option<u32>,
}

/// What a paragraph is. Codes 0 to 7 are in rmscene; 8 to 11 and the extra values were read off pages written on a
/// Paper Pro Move with software 3.29 (rmObsidian), where each list kind has a second code for indented items.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Body,
    Title,
    Subheading1,
    Subheading2,
    Bullet,
    Number,
    Check(Tick),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Tick {
    Open,
    Done,
    /// a box with some of the boxes under it ticked
    Part,
}

/// The kind and list level of a paragraph.
fn kind_of(style: Option<&Style>) -> (Kind, usize) {
    let Some(st) = style else { return (Kind::Body, 0) };
    let (code, word) = (st.code, st.word.unwrap_or(0));
    let extended = st.kind == Some(3);
    let level = if extended {
        (word & 0xF) as usize
    } else if matches!(code, 5 | 8 | 9 | 11) {
        1
    } else {
        0
    };
    let state = if extended { word >> 8 } else { 0 };
    let kind = match code {
        0 | 1 => Kind::Body,
        2 => Kind::Title,
        3 if st.kind == Some(2) && st.word == Some(3) => Kind::Subheading1,
        3 => Kind::Subheading2,
        4 | 5 => Kind::Bullet,
        10 | 11 => Kind::Number,
        6..=9 if matches!(code, 7 | 9) || state & 1 == 1 => Kind::Check(Tick::Done),
        6..=9 if state == 2 => Kind::Check(Tick::Part),
        6..=9 => Kind::Check(Tick::Open),
        other => {
            log::info!("text style code {other} is not known to this server, the paragraph is drawn as plain text");
            Kind::Body
        }
    };
    (kind, level.min(8))
}

/// The label of a numbered item: 1. 2. 3. on the first level, a. b. c. on the second, i. ii. iii. below.
fn number_label(depth: usize, n: usize) -> String {
    match depth {
        0 => format!("{n}."),
        1 => {
            let mut n = n;
            let mut s = String::new();
            while n > 0 {
                s.insert(0, (b'a' + ((n - 1) % 26) as u8) as char);
                n = (n - 1) / 26;
            }
            s + "."
        }
        _ => {
            let mut n = n.min(3999);
            let mut s = String::new();
            for (v, r) in [
                (1000, "m"),
                (900, "cm"),
                (500, "d"),
                (400, "cd"),
                (100, "c"),
                (90, "xc"),
                (50, "l"),
                (40, "xl"),
                (10, "x"),
                (9, "ix"),
                (5, "v"),
                (4, "iv"),
                (1, "i"),
            ] {
                while n >= v {
                    s.push_str(r);
                    n -= v;
                }
            }
            s + "."
        }
    }
}

/// How a kind of paragraph is set, in page units: the face, the size, the baseline below the text's top when the
/// paragraph comes first, from the top of a line to its baseline, from the baseline to the next paragraph's line
/// top, and the distance between the baselines of a paragraph that wraps.
struct Set {
    face: Face,
    size: f32,
    first: f32,
    above: f32,
    below: f32,
    pitch: f32,
}

/// The tablet lays text out with Qt, inside a margin of 4 on every side of the text box; a first line's baseline
/// lies the margin and the font's ascent (0.925 of its size) below the box's top. Its own PDF export (a Paper Pro
/// Move, software 3.29.1) sets titles in reMarkable Serif at 64, first subheadings in it at 46, second subheadings in
/// reMarkable Sans Medium at 36 and body text in reMarkable Sans at 32, and puts the baselines of a title, a first
/// subheading, a second subheading and body text 115.36, 85.75 and 63.29 apart, and paragraphs of body text and of
/// lists 69.55 apart. These are the sizes laid out at; each face is drawn at its scale ([`Fonts::scale`]). A first line of body text has its
/// baseline 32.5 below the top and the lines of a paragraph that wraps are 45.5 apart (two screenshots of the same
/// tablet); body text to a title is 169 (rmObsidian).
const BODY: Set = Set { face: Face::Sans, size: 32.0, first: 32.5, above: 32.5, below: 37.05, pitch: 45.5 };
const TITLE: Set =
    Set { face: Face::Serif, size: 64.0, first: 4.0 + 0.925 * 64.0, above: 132.0, below: 34.36, pitch: 86.0 };
const SUB1: Set =
    Set { face: Face::Serif, size: 46.0, first: 4.0 + 0.925 * 46.0, above: 81.0, below: 19.75, pitch: 66.0 };
const SUB2: Set =
    Set { face: Face::SansMedium, size: 36.0, first: 4.0 + 0.925 * 36.0, above: 66.0, below: 30.79, pitch: 48.0 };
/// An empty title is a line of body text 31 higher (measured on the same tablet); other empty paragraphs are
/// lines of body text.
const EMPTY_TITLE_EXTRA: f32 = 31.0;
/// the margin Qt keeps inside the text box
const MARGIN: f32 = 4.0;
/// list text, from the left of the text box, and more per level
const LIST_X: f32 = 52.0;
const LEVEL_X: f32 = 48.0;
/// from the right of a list number to its text
const NUMBER_GAP: f32 = 16.8;
/// the colour of typed text and its marks (black in the tablet's PDF export)
pub(crate) const TEXT_INK: Rgb = (0.0, 0.0, 0.0);

fn set_of(kind: Kind) -> &'static Set {
    match kind {
        Kind::Title => &TITLE,
        Kind::Subheading1 => &SUB1,
        Kind::Subheading2 => &SUB2,
        _ => &BODY,
    }
}

/// A letter as stored: its id, the character, bold, italic.
type Letter = (Id, char, bool, bool);

struct Cell {
    id: Id,
    c: char,
    face: Face,
}

/// Splits a paragraph into lines that fit `room`, breaking after spaces (a word longer than a line is cut).
fn wrap<'c>(cells: &'c [Cell], room: f32, size: f32, fonts: &Fonts) -> Vec<&'c [Cell]> {
    let advance = |c: &Cell| fonts.advance(c.face, c.c, size * fonts.scale(c.face));
    let mut lines = Vec::new();
    let (mut from, mut width, mut last_space) = (0usize, 0.0f32, None::<usize>);
    for i in 0..cells.len() {
        let a = advance(&cells[i]);
        if i > from && width + a > room && cells[i].c != ' ' {
            let cut = last_space.filter(|s| *s >= from).map(|s| s + 1).unwrap_or(i);
            lines.push(&cells[from..cut]);
            from = cut;
            width = cells[from..i].iter().map(advance).sum();
            last_space = cells[from..i].iter().rposition(|c| c.c == ' ').map(|p| p + from);
        }
        width += a;
        if cells[i].c == ' ' {
            last_space = Some(i);
        }
    }
    lines.push(&cells[from..]);
    lines
}

fn shape(segs: Vec<Seg>, stroke: Option<(Rgb, f64)>, fill: Option<Rgb>) -> Shape {
    Shape { segs, stroke: stroke.map(|s| s.0), fill, width: stroke.map(|s| s.1).unwrap_or(0.0) }
}

/// A circle as four curves.
fn circle(cx: f64, cy: f64, r: f64) -> Vec<Seg> {
    let k = 0.5523 * r;
    vec![
        Seg::M(cx + r, cy),
        Seg::C(cx + r, cy + k, cx + k, cy + r, cx, cy + r),
        Seg::C(cx - k, cy + r, cx - r, cy + k, cx - r, cy),
        Seg::C(cx - r, cy - k, cx - k, cy - r, cx, cy - r),
        Seg::C(cx + k, cy - r, cx + r, cy - k, cx + r, cy),
        Seg::Z,
    ]
}

/// The mark in front of a list item whose text starts at `x`, where the tablet's PDF export draws it: a dot, a ring
/// (both 8 across, 10.6 above the baseline), then a dash for deeper levels; a check box 26.67 across with a frame of
/// 2.5, ending 14.67 before the text (ticked: filled with a white tick; partly: with a dash).
fn marker(kind: Kind, level: usize, x: f32, baseline: f32, out: &mut Vec<Shape>) {
    let (x, b) = (x as f64, baseline as f64);
    match kind {
        Kind::Bullet => {
            let (cx, cy) = (x - 22.2, b - 10.6);
            out.push(match level {
                0 => shape(circle(cx, cy, 4.0), None, Some(TEXT_INK)),
                1 => shape(circle(cx, cy, 3.2), Some((TEXT_INK, 1.6)), None),
                _ => shape(vec![Seg::M(x - 26.6, b - 9.2), Seg::L(x - 18.5, b - 9.2)], Some((TEXT_INK, 2.4)), None),
            });
        }
        Kind::Check(tick) => {
            let (s, bx, by) = (26.67, x - 14.67 - 26.67, b - 24.93);
            let k = s / 23.0;
            let rect = |inset: f64| {
                vec![
                    Seg::M(bx + inset, by + inset),
                    Seg::L(bx + s - inset, by + inset),
                    Seg::L(bx + s - inset, by + s - inset),
                    Seg::L(bx + inset, by + s - inset),
                    Seg::Z,
                ]
            };
            if tick == Tick::Done {
                out.push(shape(rect(0.0), None, Some(TEXT_INK)));
                out.push(shape(
                    // drawn for a box of 23, scaled to this one
                    vec![
                        Seg::M(bx + 5.0 * k, by + 12.0 * k),
                        Seg::L(bx + 9.5 * k, by + 16.5 * k),
                        Seg::L(bx + 18.0 * k, by + 7.0 * k),
                    ],
                    Some(((1.0, 1.0, 1.0), 2.6 * k)),
                    None,
                ));
            } else {
                out.push(shape(rect(1.25), Some((TEXT_INK, 2.5)), None));
                if tick == Tick::Part {
                    out.push(shape(
                        vec![Seg::M(bx + 6.0, by + s / 2.0), Seg::L(bx + s - 6.0, by + s / 2.0)],
                        Some((TEXT_INK, 2.4)),
                        None,
                    ));
                }
            }
        }
        _ => {}
    }
}

/// Lays the text out like the tablet does. Returns the lines of text, the marks of lists (and the line through
/// ticked items), and for every character the baseline of its line, which ink written on that line is stored
/// relative to (a newline belongs to the line it ends).
fn layout(t: &RootText, fonts: &Fonts) -> (Vec<TextRun>, Vec<Shape>, HashMap<Id, f32>) {
    let seq: Vec<(Id, Id, Id)> = t.chars.iter().map(|c| (c.0, c.1, c.2)).collect();
    let order = sequence(&seq);
    // paragraphs: (id of the newline before it, its letters with their inline bold and italic)
    let mut paragraphs: Vec<(Id, Vec<Letter>)> = vec![(END, Vec::new())];
    let (mut bold, mut italic) = (false, false);
    for &i in &order {
        let (id, _, _, g) = t.chars[i];
        match g {
            Glyph::Deleted => {}
            Glyph::Format(1) => bold = true,
            Glyph::Format(2) => bold = false,
            Glyph::Format(3) => italic = true,
            Glyph::Format(4) => italic = false,
            Glyph::Format(_) => {}
            Glyph::Char('\n') => paragraphs.push((id, Vec::new())),
            Glyph::Char(c) => paragraphs.last_mut().unwrap().1.push((id, c, bold, italic)),
        }
    }
    let (mut runs, mut marks, mut anchors) = (Vec::new(), Vec::new(), HashMap::new());
    let mut counters: Vec<usize> = Vec::new();
    let mut baseline: Option<f32> = None;
    let mut below = 0.0;
    for (start, chars) in &paragraphs {
        let (kind, level) = kind_of(t.styles.get(start));
        // an empty paragraph is as high as a line of body text, whatever its style (the tablet's own layout)
        let set = if chars.is_empty() { &BODY } else { set_of(kind) };
        let b = match baseline {
            None => t.y + set.first,
            Some(b) => b + below + set.above,
        };
        let cells: Vec<Cell> = chars
            .iter()
            .map(|&(id, c, bo, it)| {
                let mut face = set.face;
                if bo {
                    face = face.bold();
                }
                if it {
                    face = face.italic();
                }
                Cell { id, c, face }
            })
            .collect();
        let listed = matches!(kind, Kind::Bullet | Kind::Number | Kind::Check(_));
        let label = if kind == Kind::Number {
            counters.truncate(level + 1);
            counters.resize(level + 1, 0);
            counters[level] += 1;
            Some(number_label(level, counters[level]))
        } else {
            if kind != Kind::Body || !cells.is_empty() {
                counters.clear();
            }
            None
        };
        let left = t.x + if listed { LIST_X + level as f32 * LEVEL_X } else { MARGIN };
        let room = t.x + t.width - MARGIN - left;
        let lines = if cells.is_empty() { vec![&cells[..]] } else { wrap(&cells, room, set.size, fonts) };
        // the newline that starts this paragraph ends the line before it: ink anchored to it stays on that line
        if let Some(prev) = baseline {
            anchors.insert(*start, prev);
        }
        let mut line_base = b;
        for (n, line) in lines.iter().enumerate() {
            if n > 0 {
                line_base += set.pitch;
            }
            if n == 0 {
                marker(kind, level, left, line_base, &mut marks);
                if let Some(label) = &label {
                    let size = set.size * fonts.scale(Face::Sans);
                    let w = fonts.width(Face::Sans, label, size);
                    runs.push(TextRun {
                        x: left - NUMBER_GAP - w,
                        y: line_base,
                        size,
                        face: Face::Sans,
                        text: label.clone(),
                    });
                }
            }
            let mut x = left;
            let mut end = left;
            let mut run: Option<TextRun> = None;
            for cell in line.iter() {
                anchors.insert(cell.id, line_base);
                if run.as_ref().is_some_and(|r| r.face != cell.face) {
                    runs.extend(run.take());
                }
                run.get_or_insert_with(|| TextRun {
                    x,
                    y: line_base,
                    size: set.size * fonts.scale(cell.face),
                    face: cell.face,
                    text: String::new(),
                })
                .text
                .push(cell.c);
                let a = fonts.advance(cell.face, cell.c, set.size * fonts.scale(cell.face));
                if !cell.c.is_whitespace() {
                    end = x + a;
                }
                x += a;
            }
            runs.extend(run.filter(|r| !r.text.trim().is_empty()));
            if kind == Kind::Check(Tick::Done) && end > left {
                let y = (line_base - set.size * 0.3) as f64;
                marks.push(shape(vec![Seg::M(left as f64, y), Seg::L(end as f64, y)], Some((TEXT_INK, 2.0)), None));
            }
        }
        baseline = Some(line_base);
        below = set.below + if chars.is_empty() && kind == Kind::Title { EMPTY_TITLE_EXTRA } else { 0.0 };
    }
    let last = baseline.unwrap_or(t.y);
    // ink can be anchored to a letter that was deleted later, or to a formatting code: the tablet keeps them in
    // place, so the ink stays on the line of the next letter still there
    let mut pending = Vec::new();
    let mut seen: Option<f32> = None;
    for &i in &order {
        let id = t.chars[i].0;
        match anchors.get(&id).copied() {
            Some(y) => {
                seen = Some(y);
                for p in pending.drain(..) {
                    anchors.insert(p, y);
                }
            }
            None => pending.push(id),
        }
    }
    let fill = seen.unwrap_or(last);
    for p in pending {
        anchors.insert(p, fill);
    }
    anchors.insert(ANCHOR_TOP, t.y);
    anchors.insert(ANCHOR_BOTTOM, last);
    (runs, marks, anchors)
}

// ---------------------------------------------------------------- page

struct Tree {
    nodes: HashMap<Id, Node>,
    children: HashMap<Id, Vec<usize>>,
    anchors: HashMap<Id, f32>,
}

impl Tree {
    /// Draws a group: its strokes and sub groups in sequence order, moved by the group's anchor. The label of the
    /// layer each stroke is in goes to `layers`, one per stroke of `page`.
    #[allow(clippy::too_many_arguments)]
    fn walk(
        &self,
        group: Id,
        layer: &str,
        dx: f32,
        dy: f32,
        depth: u8,
        items: &mut [Option<Item>],
        page: &mut Page,
        layers: &mut Vec<String>,
    ) {
        for &i in self.children.get(&group).map(|v| v.as_slice()).unwrap_or(&[]) {
            match items[i].take() {
                Some(Item::Line(mut l)) => {
                    for p in &mut l.points {
                        p.x += dx;
                        p.y += dy;
                    }
                    page.lines.push(l);
                    layers.push(layer.to_string());
                }
                Some(Item::Glyph(text, rects)) => {
                    page.highlights.push(text);
                    page.rects.extend(rects.into_iter().map(|mut r| {
                        r.x += dx;
                        r.y += dy;
                        r
                    }));
                }
                Some(Item::Group(id)) => {
                    let node = self.nodes.get(&id);
                    if depth >= 16 || node.is_some_and(|n| n.hidden) {
                        continue;
                    }
                    let (mut x, mut y) = (dx, dy);
                    if let Some(a) = node.and_then(|n| n.anchor) {
                        x += node.map(|n| n.anchor_x).unwrap_or(0.0);
                        y += self.anchors.get(&a).copied().unwrap_or(0.0);
                    }
                    // a group right under the root is a layer; groups inside it belong to it
                    let label = if group == ROOT { node.map(|n| n.label.as_str()).unwrap_or("") } else { layer };
                    self.walk(id, label, x, y, depth + 1, items, page, layers);
                }
                None => {}
            }
        }
    }
}

// ---------------------------------------------------------------- typed text as Markdown

/// The typed text of a v6 page, if it has any.
fn page_text(data: &[u8]) -> Result<Option<RootText>> {
    if data.len() < HEADER_LEN {
        return Err(bad("too short".into()));
    }
    let mut r = Reader { d: data, p: HEADER_LEN };
    let mut text = None;
    while r.remaining() >= 8 {
        let len = r.u32()? as usize;
        let (_unknown, _min_version, _version, block_type) = (r.u8()?, r.u8()?, r.u8()?, r.u8()?);
        let Ok(d) = r.take(len) else { break };
        if block_type == BLOCK_ROOT_TEXT {
            match root_text(Reader { d, p: 0 }) {
                Ok(t) => text = Some(t),
                Err(e) => log::debug!("the typed text of a page is not readable: {e}"),
            }
        }
    }
    Ok(text)
}

/// A run of text with its bold and italic.
type Span = (String, bool, bool);

/// A run of text in Markdown: `**bold**`, `*italic*`, `***both***`, with the marks inside its outer spaces.
pub(crate) fn span_md(text: &str, bold: bool, italic: bool) -> String {
    let core = text.trim();
    if core.is_empty() {
        return text.to_string();
    }
    let lead = &text[..text.len() - text.trim_start().len()];
    let trail = &text[text.trim_end().len()..];
    let mark = match (bold, italic) {
        (true, true) => "***",
        (true, false) => "**",
        (false, true) => "*",
        _ => "",
    };
    format!("{lead}{mark}{core}{mark}{trail}")
}

/// The typed text of a v6 page as Markdown, the way rmObsidian writes page notes: `#` for the title, `##` and `###`
/// for the two subheadings, `-` for bullets, `- [ ]` and `- [x]` for check boxes, numbers as the tablet shows them,
/// a tab per list level, and bold and italic. None when the page has no typed text.
pub(super) fn markdown(data: &[u8]) -> Result<Option<String>> {
    let Some(t) = page_text(data)? else { return Ok(None) };
    let seq: Vec<(Id, Id, Id)> = t.chars.iter().map(|c| (c.0, c.1, c.2)).collect();
    // paragraphs: the id of the newline before each, and its runs of text with their bold and italic
    let mut paragraphs: Vec<(Id, Vec<Span>)> = vec![(END, Vec::new())];
    let (mut bold, mut italic) = (false, false);
    for i in sequence(&seq) {
        let (id, _, _, g) = t.chars[i];
        match g {
            Glyph::Format(1) => bold = true,
            Glyph::Format(2) => bold = false,
            Glyph::Format(3) => italic = true,
            Glyph::Format(4) => italic = false,
            Glyph::Char('\n') => paragraphs.push((id, Vec::new())),
            Glyph::Char(c) => {
                let spans = &mut paragraphs.last_mut().expect("there is always a paragraph").1;
                match spans.last_mut() {
                    Some(last) if last.1 == bold && last.2 == italic => last.0.push(c),
                    _ => spans.push((c.to_string(), bold, italic)),
                }
            }
            Glyph::Format(_) | Glyph::Deleted => {}
        }
    }
    let mut lines = Vec::new();
    let mut counters: std::collections::BTreeMap<usize, u32> = std::collections::BTreeMap::new();
    for (start, spans) in &paragraphs {
        let body: String = spans.iter().map(|(text, b, i)| span_md(text, *b, *i)).collect();
        let (kind, level) = kind_of(t.styles.get(start));
        let mut prefix = match kind {
            Kind::Body => String::new(),
            Kind::Title => "# ".into(),
            Kind::Subheading1 => "## ".into(),
            Kind::Subheading2 => "### ".into(),
            Kind::Bullet => "- ".into(),
            Kind::Number => "1. ".into(),
            Kind::Check(Tick::Done) => "- [x] ".into(),
            Kind::Check(_) => "- [ ] ".into(),
        };
        // the tablet stores "a numbered item", not its number: counted here as it shows them
        if body.trim().is_empty() {
            counters.clear();
        } else if kind == Kind::Number {
            *counters.entry(level).or_insert(0) += 1;
            counters.retain(|k, _| *k <= level);
            prefix = format!("{}. ", counters[&level]);
        } else {
            counters.retain(|k, _| *k < level);
        }
        if body.trim().is_empty() {
            lines.push(String::new());
        } else {
            lines.push(format!("{}{prefix}{body}", "\t".repeat(level)));
        }
    }
    Ok(Some(lines.join("\n").trim_matches('\n').to_string()))
}

/// Everything drawn on a v6 page: layers from bottom to top, hidden layers left out, strokes moved to
/// the text line they belong to.
pub(super) fn parse(data: &[u8], fonts: &Fonts) -> Result<Page> {
    let (mut page, _) = scene_with(data, fonts)?;
    let half = page.size.unwrap_or(DEFAULT_PAPER).0 / 2.0;
    // from "x = 0 is the middle" to "x = 0 is the left edge"
    page.lines.iter_mut().flat_map(|l| l.points.iter_mut()).for_each(|p| p.x += half);
    page.rects.iter_mut().for_each(|r| r.x += half);
    page.text.iter_mut().for_each(|t| t.x += half);
    let h = half as f64;
    for seg in page.shapes.iter_mut().flat_map(|s| s.segs.iter_mut()) {
        match seg {
            Seg::M(x, _) | Seg::L(x, _) => *x += h,
            Seg::C(a, _, c, _, e, _) => {
                *a += h;
                *c += h;
                *e += h;
            }
            Seg::Z => {}
        }
    }
    Ok(page)
}

/// A v6 page in the scene's own coordinates (x = 0 in the middle of the page), with the label of the layer of each
/// of its strokes.
pub(crate) fn scene(data: &[u8]) -> Result<(Page, Vec<String>)> {
    scene_with(data, Fonts::free())
}

pub(crate) fn scene_with(data: &[u8], fonts: &Fonts) -> Result<(Page, Vec<String>)> {
    if data.len() < HEADER_LEN {
        return Err(bad("too short".into()));
    }
    let mut r = Reader { d: data, p: HEADER_LEN };
    let mut nodes: HashMap<Id, Node> = HashMap::new();
    let mut items: Vec<(Seq, Item)> = Vec::new();
    let mut text: Option<RootText> = None;
    let mut paper: Option<(f32, f32)> = None;
    let mut authors = Vec::new();
    while r.remaining() >= 8 {
        let len = r.u32()? as usize;
        let _unknown = r.u8()?;
        let _min_version = r.u8()?;
        let version = r.u8()?;
        let block_type = r.u8()?;
        // a block cut short is the end of what can be read; what came before it is kept
        let Ok(d) = r.take(len) else {
            log::debug!("a block of type {block_type} is cut short");
            break;
        };
        let mut body = Reader { d, p: 0 };
        // a block this reader does not understand is skipped, the rest of the page still renders
        let res: Result<()> = (|| {
            match block_type {
                BLOCK_TREE_NODE => {
                    let (id, node) = tree_node(body)?;
                    nodes.insert(id, node);
                }
                BLOCK_ROOT_TEXT => text = Some(root_text(body)?),
                BLOCK_SCENE_INFO => paper = scene_info(body)?.or(paper),
                BLOCK_AUTHOR_IDS => authors = author_ids(body)?,
                BLOCK_GROUP_ITEM | BLOCK_LINE_ITEM | BLOCK_GLYPH_ITEM => {
                    let (seq, value) = item_head(&mut body)?;
                    let Some(mut v) = value else { return Ok(()) };
                    let item = match (block_type, v.u8()?) {
                        (BLOCK_GROUP_ITEM, ITEM_GROUP) => Item::Group(v.id(2)?),
                        (BLOCK_LINE_ITEM, ITEM_LINE) => {
                            Item::Line(Line { id: Some(seq.id), ..line_value(v, version)? })
                        }
                        (BLOCK_GLYPH_ITEM, ITEM_GLYPH) => {
                            let (text, rects) = glyph_value(v)?;
                            Item::Glyph(text, rects)
                        }
                        _ => return Ok(()),
                    };
                    items.push((seq, item));
                }
                _ => {}
            }
            Ok(())
        })();
        if let Err(e) = res {
            log::debug!("skipping a block of type {block_type}: {e}");
        }
    }

    let mut page = Page { version: 6, size: paper, authors, ..Default::default() };
    let (_, paper_h) = paper.unwrap_or(DEFAULT_PAPER);
    let mut anchors = HashMap::new();
    match &text {
        Some(t) => {
            let (runs, marks, a) = layout(t, fonts);
            page.text = runs;
            page.shapes = marks;
            anchors = a;
        }
        None => {
            anchors.insert(ANCHOR_TOP, 0.0);
            anchors.insert(ANCHOR_BOTTOM, paper_h);
        }
    }

    // children of every group, in sequence order
    let mut children: HashMap<Id, Vec<usize>> = HashMap::new();
    for (i, (seq, _)) in items.iter().enumerate() {
        children.entry(seq.parent).or_default().push(i);
    }
    for list in children.values_mut() {
        let seq: Vec<(Id, Id, Id)> =
            list.iter().map(|i| (items[*i].0.id, items[*i].0.left, items[*i].0.right)).collect();
        *list = sequence(&seq).into_iter().map(|n| list[n]).collect();
    }
    let mut taken: Vec<Option<Item>> = Vec::with_capacity(items.len());
    taken.extend(items.into_iter().map(|i| Some(i.1)));
    let tree = Tree { nodes, children, anchors };
    let mut layers = Vec::new();
    tree.walk(ROOT, "", 0.0, 0.0, 0, &mut taken, &mut page, &mut layers);
    // items of a group the root does not reach (a page another program wrote without its layer under the root):
    // drawn after the rest, unless their group is hidden
    let mut rest: Vec<Id> = tree
        .children
        .iter()
        .filter(|(g, list)| **g != ROOT && list.iter().any(|i| taken[*i].is_some()))
        .map(|(g, _)| *g)
        .collect();
    rest.sort();
    for g in rest {
        let node = tree.nodes.get(&g);
        if !node.is_some_and(|n| n.hidden) {
            let label = node.map(|n| n.label.clone()).unwrap_or_default();
            tree.walk(g, &label, 0.0, 0.0, 1, &mut taken, &mut page, &mut layers);
        }
    }
    Ok((page, layers))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(d: &[u8]) -> Result<Page> {
        super::parse(d, Fonts::free())
    }

    fn page(name: &str) -> Page {
        parse(&std::fs::read(format!("{}/tests/fixtures/rm6/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()).unwrap()
    }

    fn fixture(name: &str) -> Vec<Line> {
        page(name).lines
    }

    fn words(p: &Page) -> String {
        p.text.iter().map(|r| r.text.trim()).collect::<Vec<_>>().join("|")
    }

    fn extent(lines: &[Line]) -> (f32, f32, f32, f32) {
        let pts = || lines.iter().flat_map(|l| l.points.iter());
        (
            pts().map(|p| p.x).fold(f32::MAX, f32::min),
            pts().map(|p| p.x).fold(f32::MIN, f32::max),
            pts().map(|p| p.y).fold(f32::MAX, f32::min),
            pts().map(|p| p.y).fold(f32::MIN, f32::max),
        )
    }

    #[test]
    fn reads_real_pages() {
        let dot = fixture("dot.stroke.rm");
        assert_eq!(dot.len(), 1);
        assert!(!dot[0].points.is_empty());

        let lines = fixture("Lines_v2.rm");
        assert!(lines.len() >= 2, "{} strokes", lines.len());
        assert!(lines.iter().all(|l| !l.points.is_empty()));
        // every stroke has its id in the scene, and the page names its author (for the tablet's search)
        assert!(lines.iter().all(|l| l.id.is_some_and(|(a, _)| a > 0)));
        let authors = page("Lines_v2.rm").authors;
        assert!(!authors.is_empty() && authors.iter().all(|(_, u)| uuid::Uuid::parse_str(u).is_ok()), "{authors:?}");

        let two_layers = fixture("Normal_A_stroke_2_layers.rm");
        assert!(!two_layers.is_empty());

        let tools = fixture("writing_tools.rm");
        let brushes: std::collections::BTreeSet<i32> = tools.iter().map(|l| l.brush).collect();
        assert!(brushes.len() >= 5, "pen types {brushes:?}");
        assert!(
            tools
                .iter()
                .flat_map(|l| l.points.iter())
                .all(|p| p.width.is_finite() && p.width >= 0.0 && p.width < 200.0)
        );
    }

    #[test]
    fn page_coordinates_fit_the_screen() {
        // a page drawn up to its edges: after shifting x the strokes span the 1404 x 1872 screen
        let (x0, x1, y0, y1) = extent(&fixture("page_limits.rm"));
        assert!((-5.0..120.0).contains(&x0) && (1280.0..1410.0).contains(&x1), "x {x0}..{x1}");
        assert!((-5.0..120.0).contains(&y0) && (1750.0..1880.0).contains(&y1), "y {y0}..{y1}");
    }

    #[test]
    fn garbage_is_an_error_or_empty_never_a_panic() {
        assert!(parse(b"short").is_err());
        let mut d = std::fs::read(format!("{}/tests/fixtures/rm6/dot.stroke.rm", env!("CARGO_MANIFEST_DIR"))).unwrap();
        d.truncate(d.len() - 7);
        let _ = parse(&d);
        let mut bad = d[..43].to_vec();
        bad.extend([0xff, 0xff, 0xff, 0x7f, 0, 1, 1, 5]);
        // a block longer than the file: what came before it, here nothing
        assert!(parse(&bad).is_ok_and(|p| p.is_empty()));
    }

    #[test]
    fn markdown_as_rmobsidian_reads_it() {
        let want = [
            ("Bold_Heading_Bullet_Normal", "### A\n# new line\n- B is a letter of the alphabet\nC"),
            ("Normal_AB", "AB"),
            ("abcd.text", "abc"),
            (
                "keyboard-checkboxes-and-bullets",
                "# This is a text test file\n- [ ] checkbox\n- bullet\nsmall\n### medium\n# large\n- [x] crossed check",
            ),
            (
                "move_lists",
                "Lists, 3 levels\n- Fcd\n\t- Gbfg\n\t\t- Gvb\n1. Fg\n\t1. Fff\n\t\t1. V\n- [ ] Gdg\n\t- [ ] Bgfd\n\t\t- [ ] Cgfb",
            ),
            ("text_and_strokes", "abed"),
            ("text_multiple_lines", "# text 1\ntext 2\ntext 3\n        text 4\ntext 5\n\n\ntext 8\n\n\n\n\ntext 13"),
            ("writing_tools_with_text", "# text"),
        ];
        for (name, md) in want {
            let raw = std::fs::read(format!("{}/tests/fixtures/rm6/{name}.rm", env!("CARGO_MANIFEST_DIR"))).unwrap();
            assert_eq!(markdown(&raw).unwrap().as_deref(), Some(md), "{name}");
        }
        let ink = std::fs::read(format!("{}/tests/fixtures/rm6/writing_tools.rm", env!("CARGO_MANIFEST_DIR"))).unwrap();
        assert_eq!(markdown(&ink).unwrap(), None, "a page without typed text");
        assert_eq!(span_md(" bold ", true, false), " **bold** ");
        assert_eq!(span_md("both", true, true), "***both***");
    }

    #[test]
    fn typed_text_is_read_in_order() {
        assert_eq!(words(&page("abcd.text.rm")), "abc");
        let p = page("Normal_AB.rm");
        assert_eq!(words(&p), "AB");
        // first line of text sits near the top of the page, left of the middle
        assert!((100.0..300.0).contains(&p.text[0].y) && (150.0..400.0).contains(&p.text[0].x), "{:?}", p.text[0]);
        let p = page("text_multiple_lines.rm");
        assert!(p.text.len() >= 2, "{}", words(&p));
        assert!(p.text.windows(2).all(|w| w[1].y > w[0].y));
    }

    #[test]
    fn paragraph_styles() {
        let p = page("Bold_Heading_Bullet_Normal.rm");
        let w = words(&p);
        assert_eq!(w, "A|new line|B is a letter of the alphabet|C");
        assert!(p.text.iter().any(|r| r.size > BODY.size), "a heading is bigger");
        assert!(p.text.iter().any(|r| r.face != Face::Sans) && p.text.iter().any(|r| r.face == Face::Sans));
        // the bullet is drawn as a mark, not as ink
        assert!(!p.shapes.is_empty() && p.lines.is_empty());
        let boxes = page("keyboard-checkboxes-and-bullets.rm");
        let rects = |p: &Page| p.shapes.iter().filter(|s| s.segs.len() == 5).count();
        assert_eq!(rects(&boxes), 3, "check boxes are drawn");
        assert_eq!(
            boxes.shapes.iter().filter(|s| s.segs.len() == 6 && s.fill.is_some()).count(),
            1,
            "the bullet is a dot"
        );
        assert_eq!(boxes.shapes.iter().filter(|s| s.stroke == Some((1.0, 1.0, 1.0))).count(), 2, "two are ticked");
    }

    #[test]
    fn long_paragraphs_wrap_inside_the_text_width() {
        let chars: Vec<(Id, Id, Id, Glyph)> = "word "
            .repeat(60)
            .chars()
            .enumerate()
            .map(|(i, c)| ((1, 10 + i as u64), END, END, Glyph::Char(c)))
            .collect();
        let chars = chars
            .iter()
            .enumerate()
            .map(|(i, c)| (c.0, if i == 0 { END } else { (1, 9 + i as u64) }, END, c.3))
            .collect();
        let t = RootText { chars, styles: HashMap::new(), x: -468.0, y: 234.0, width: 936.0 };
        let (runs, _, anchors) = layout(&t, Fonts::free());
        assert!(runs.len() > 3, "{} lines", runs.len());
        for r in &runs {
            let w = Fonts::free().width(r.face, r.text.trim_end(), r.size);
            assert!(r.x + w <= -468.0 + 936.0 + 1.0, "line too wide: {}", r.text);
        }
        // the first baseline is 32.5 below the text's top, ink is anchored to the baseline, wrapped lines are 45.5
        // apart (a new paragraph's are 69.5)
        assert_eq!(runs[0].y, 234.0 + 32.5);
        assert_eq!(anchors[&(1, 10)], 234.0 + 32.5);
        assert!(anchors.values().any(|y| *y == 234.0 + 32.5 + 2.0 * 45.5));
        assert_eq!(runs[1].y - runs[0].y, 45.5);
        assert_eq!(anchors[&ANCHOR_TOP], 234.0);
    }

    #[test]
    fn numbered_paragraphs_count_up_and_restart() {
        let text = "one\ntwo\nplain\nagain";
        let chars: Vec<(Id, Id, Id, Glyph)> = text
            .chars()
            .enumerate()
            .map(|(i, c)| ((1, 10 + i as u64), if i == 0 { END } else { (1, 9 + i as u64) }, END, Glyph::Char(c)))
            .collect();
        let newline = |n: usize| (1, 10 + text.match_indices('\n').nth(n).unwrap().0 as u64);
        let mut styles = HashMap::new();
        let numbered = |n| Style { stamp: (1, n), code: 10, kind: None, word: None };
        styles.insert(END, numbered(1));
        styles.insert(newline(0), numbered(2));
        styles.insert(newline(2), numbered(3));
        let t = RootText { chars, styles, x: -468.0, y: 234.0, width: 936.0 };
        let (runs, _, _) = layout(&t, Fonts::free());
        let shown: Vec<&str> = runs.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(shown, ["1.", "one", "2.", "two", "plain", "1.", "again"]);
        // the number sits in the indent, the text right of it
        assert!(runs[0].x < runs[1].x && runs[1].x > runs[4].x);
    }

    /// An empty title on top, as the tablet places it: a body line 31 higher. Ink anchored to a letter sits on that
    /// letter's baseline, ink anchored to a newline on the line the newline ends.
    #[test]
    fn empty_title_and_ink_anchors() {
        let text = "\nab";
        let chars: Vec<(Id, Id, Id, Glyph)> = text
            .chars()
            .enumerate()
            .map(|(i, c)| ((1, 10 + i as u64), if i == 0 { END } else { (1, 9 + i as u64) }, END, Glyph::Char(c)))
            .collect();
        let mut styles = HashMap::new();
        styles.insert(END, Style { stamp: (1, 1), code: 2, kind: None, word: None });
        let t = RootText { chars, styles, x: -370.0, y: 234.0, width: 740.0 };
        let (runs, _, anchors) = layout(&t, Fonts::free());
        assert_eq!(runs.iter().map(|r| (r.text.as_str(), r.y)).collect::<Vec<_>>(), [("ab", 234.0 + 32.5 + 100.55)]);
        assert_eq!(anchors[&(1, 10)], 234.0 + 32.5, "the newline ends the empty title's line");
        assert_eq!(anchors[&(1, 11)], 367.05);
    }

    /// Every paragraph style once, as the tablet's own PDF export lays it out (a Paper Pro Move, software 3.29.1, a
    /// text box at y 234, 740 wide): baselines below the box's top and where each line starts.
    #[test]
    fn styles_sit_where_the_tablets_pdf_export_puts_them() {
        let md = "# Title\n## Subheading 1\n### Subheading 2\nBody text\n- Dot\n\t- Dot2\n\t\t- Dot3\n1. Number\n\t1. Number2\n\t\t1. Number3\n- [ ] Check\n\t- [ ] Check2\n\t\t- [ ] Check3";
        let p = crate::lines::parse(&crate::lines::page_with_markdown(md, uuid::Uuid::nil()).unwrap()).unwrap();
        let top = 234.0;
        let left = p.text.iter().find(|r| r.text == "Title").unwrap().x - 4.0;
        let measured = [
            ("Title", 63.19, 4.0),
            ("Subheading 1", 178.55, 4.0),
            ("Subheading 2", 264.30, 4.0),
            ("Body text", 327.59, 4.0),
            ("Dot", 397.14, 52.0),
            ("Dot2", 466.69, 100.0),
            ("Dot3", 536.23, 148.0),
            ("Number", 605.78, 52.0),
            ("Number2", 675.33, 100.0),
            ("Number3", 744.88, 148.0),
            ("Check", 814.42, 52.0),
            ("Check2", 883.97, 100.0),
            ("Check3", 953.52, 148.0),
        ];
        for (word, baseline, x) in measured {
            let r = p.text.iter().find(|r| r.text == word).unwrap_or_else(|| panic!("no {word}"));
            assert!((r.y - top - baseline).abs() < 0.05, "{word}: {} against {baseline}", r.y - top);
            assert!((r.x - left - x).abs() < 0.01, "{word}: x {} against {x}", r.x - left);
        }
        // the first check box: 26.67 across, from 41.34 to 14.67 left of the text, 24.93 above the baseline to 1.74
        // below it
        let check = p.text.iter().find(|r| r.text == "Check").unwrap();
        let boxes: Vec<_> = p.shapes.iter().filter(|s| s.segs.len() == 5).collect();
        let Seg::M(bx, by) = boxes[0].segs[0] else { panic!() };
        let (bx, by) = (bx - 1.25, by - 1.25);
        assert!((check.x as f64 - bx - 41.34).abs() < 0.01 && (check.y as f64 - by - 24.93).abs() < 0.01, "{bx} {by}");
    }

    /// With the owner's own Sans (played by a renamed copy of IBM Plex Sans), body text is set at the tablet's size
    /// and the shipped serif keeps its scale; the baselines stay where the tablet puts them.
    #[test]
    fn the_owners_fonts_are_set_at_the_tablets_sizes() {
        let dir = tempfile::tempdir().unwrap();
        let plex =
            std::fs::read(format!("{}/assets/fonts/IBMPlexSans-Regular.ttf", env!("CARGO_MANIFEST_DIR"))).unwrap();
        std::fs::write(dir.path().join("reMarkableSans-Regular.ttf"), plex).unwrap();
        let own = Fonts::from_dir(dir.path());
        let page = crate::lines::page_with_markdown("# Title\nBody text\n1. Number", uuid::Uuid::nil()).unwrap();
        let (mine, free) = (crate::lines::parse_with(&page, &own).unwrap(), crate::lines::parse(&page).unwrap());
        let run = |p: &Page, w: &str| p.text.iter().find(|r| r.text == w).map(|r| (r.size, r.y)).unwrap();
        assert_eq!(run(&mine, "Body text"), (32.0, run(&free, "Body text").1));
        assert_eq!(run(&free, "Body text").0, 32.4);
        assert_eq!(run(&mine, "Title"), run(&free, "Title"));
        assert!((run(&mine, "Title").0 - 64.0 * 0.92).abs() < 1e-4);
        // the list number is set in the owner's Sans too, and still ends the same gap before its text
        let (n, t) = (mine.text.iter().find(|r| r.text == "1.").unwrap(), run(&mine, "Number"));
        assert_eq!((n.size, n.y), (32.0, t.1));
    }

    /// A page written on a Paper Pro Move (software 3.29) with every list kind at three depths.
    #[test]
    fn lists_of_a_paper_pro_move() {
        let p = page("move_lists.rm");
        assert_eq!(p.size, Some((820.0, 1458.0)));
        let line =
            |word: &str| p.text.iter().find(|r| r.text == word).unwrap_or_else(|| panic!("no {word} in {}", words(&p)));
        // bullets: each depth starts further right
        assert!(line("Fcd").x < line("Gbfg").x && line("Gbfg").x < line("Gvb").x);
        // where the tablet's screen shows them (a screenshot of the same page, in page units, to a unit): an empty
        // title on top is as high as a body line, and lines are 69.55 apart
        let (fcd, v) = (line("Fcd").y, line("V").y);
        assert!((fcd - 784.0).abs() < 1.0 && (v - 1131.5).abs() < 1.0, "{fcd} {v}");
        // the three bullet marks: a dot, a ring, a dash, each on the line of its text, left of it
        let mark_at = |word: &str, segs: usize, filled: bool| {
            p.shapes.iter().any(|s| {
                let (x, y) = match s.segs[0] {
                    Seg::M(x, y) => (x, y),
                    _ => (f64::MAX, 0.0),
                };
                s.segs.len() == segs
                    && s.fill.is_some() == filled
                    && (y - (line(word).y as f64 - 10.6)).abs() < 5.0
                    && x < line(word).x as f64
            })
        };
        assert!(mark_at("Fcd", 6, true) && mark_at("Gbfg", 6, false) && mark_at("Gvb", 2, false));
        // numbered: 1. then a. then i., each in front of its text
        for (label, text) in [("1.", "Fg"), ("a.", "Fff"), ("i.", "V")] {
            let (l, t) = (line(label), line(text));
            assert!(l.y == t.y && l.x < t.x, "{label} {text}");
        }
        // check boxes: three boxes, and the text of the indented ones moves right
        assert_eq!(p.shapes.iter().filter(|s| s.segs.len() == 5).count(), 3);
        assert!(line("Gdg").x < line("Bgfd").x && line("Bgfd").x < line("Cgfb").x);
        // everything is on the paper
        assert!(
            p.text.iter().all(|r| r.x >= 0.0 && r.x < 820.0),
            "{:?}",
            p.text.iter().map(|r| r.x).collect::<Vec<_>>()
        );
        assert_eq!(number_label(1, 27), "aa.");
        assert_eq!(number_label(2, 4), "iv.");
    }

    #[test]
    fn pages_that_state_their_paper_are_centred_on_it() {
        // a page with one stroke at x = 0 (the middle) and a scene info block giving the paper size
        let mut d = std::fs::read(format!("{}/tests/fixtures/rm6/dot.stroke.rm", env!("CARGO_MANIFEST_DIR"))).unwrap();
        let before = parse(&d).unwrap();
        assert_eq!(before.size, None);
        let body: Vec<u8> = [
            &[0x1c, 4, 0, 0, 0, 0x1f, 0, 0, 0x2f][..0],
            &[0x1c, 6, 0, 0, 0, 0x1f, 0, 0, 0x2f, 0, 0x0b][..],
            &[0x5c, 8, 0, 0, 0][..],
            &954u32.to_le_bytes()[..],
            &1696u32.to_le_bytes()[..],
        ]
        .concat();
        d.extend((body.len() as u32).to_le_bytes());
        d.extend([0, 0, 1, BLOCK_SCENE_INFO]);
        d.extend(body);
        let after = parse(&d).unwrap();
        assert_eq!(after.size, Some((954.0, 1696.0)));
        let shift = before.lines[0].points[0].x - after.lines[0].points[0].x;
        assert_eq!(shift, 702.0 - 477.0);
    }

    #[test]
    fn sequences_follow_their_neighbours() {
        // c names b as its left neighbour, b names a: file order does not matter
        let items = [((1, 3), (1, 2), END), ((1, 1), END, END), ((1, 2), (1, 1), END)];
        let order: Vec<Id> = sequence(&items).into_iter().map(|i| items[i].0).collect();
        assert_eq!(order, vec![(1, 1), (1, 2), (1, 3)]);
        // a loop does not hang
        let looped = [((1, 1), (1, 2), END), ((1, 2), (1, 1), END)];
        assert_eq!(sequence(&looped).len(), 2);
    }

    #[test]
    fn layers_and_text_with_strokes() {
        let layers = page("layers.stroke.rm");
        assert!(layers.lines.len() > 3);
        let mixed = page("text_and_strokes.rm");
        assert!(!mixed.text.is_empty() && !mixed.lines.is_empty());
        // strokes anchored to text land on the page, not above it
        let ys: Vec<f32> = mixed.lines.iter().flat_map(|l| l.points.iter().map(|p| p.y)).collect();
        assert!(ys.iter().all(|y| (-50.0..4000.0).contains(y)), "{:?}", ys.iter().cloned().fold(f32::MAX, f32::min));
        let hl = page("Highlighter.rm");
        assert!(!hl.lines.is_empty() || !hl.rects.is_empty());
    }
}
