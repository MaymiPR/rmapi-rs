//! Reading `.rm` pages (the `.lines` format) of versions 3, 5 and 6.
//!
//! Every page comes out in one coordinate space: the tablet's 1404 x 1872 page, with `x` measured from the
//! horizontal center (as version 6 stores it) and `y` from the top. Version 6 strokes inside groups anchored to
//! typed text are moved by the group's anchor, and typed text is read as plain paragraphs.
//!
//! Version 6 is a list of blocks of tagged fields; this reader looks fields up by tag instead of expecting a fixed
//! order, so a field a newer firmware adds is skipped rather than breaking the page.

use std::collections::{BTreeSet, HashMap};

use crate::error::{Error, Result};

/// The page width in the tablet's units.
pub const WIDTH: f64 = 1404.0;
/// The page height in the tablet's units.
pub const HEIGHT: f64 = 1872.0;
/// The height of a line of plain typed text, in the tablet's units.
pub const TEXT_LINE_HEIGHT: f64 = 71.0;

const HEADER_V3: &[u8] = b"reMarkable .lines file, version=3          ";
const HEADER_V5: &[u8] = b"reMarkable .lines file, version=5          ";
const HEADER_V6: &[u8] = b"reMarkable .lines file, version=6          ";
const HEADER_LEN: usize = 43;

/// Tools, as the version 6 files number them (versions 3 and 5 are mapped to these).
pub mod tool {
    /// Paintbrush.
    pub const BRUSH: u32 = 0;
    /// Pencil (tilt).
    pub const TILT_PENCIL: u32 = 1;
    /// Ballpoint pen.
    pub const BALLPOINT: u32 = 2;
    /// Marker.
    pub const MARKER: u32 = 3;
    /// Fineliner.
    pub const FINELINER: u32 = 4;
    /// Highlighter.
    pub const HIGHLIGHTER: u32 = 5;
    /// Eraser (removes whole strokes it touches).
    pub const ERASER: u32 = 6;
    /// Mechanical pencil (sharp).
    pub const SHARP_PENCIL: u32 = 7;
    /// Erase-area tool (erases a selected region).
    pub const ERASE_AREA: u32 = 8;
    /// Calligraphy pen.
    pub const CALLIGRAPHY: u32 = 21;
    /// Shader (a broad, highlighter-like fill).
    pub const SHADER: u32 = 23;

    /// The version 3 tool for a version 5 or 6 one (they renumbered the pens from 12).
    pub fn normalize(t: u32) -> u32 {
        match t {
            12 => BRUSH,
            13 => SHARP_PENCIL,
            14 => TILT_PENCIL,
            15 => BALLPOINT,
            16 => MARKER,
            17 => FINELINER,
            18 => HIGHLIGHTER,
            9 => CALLIGRAPHY,
            other => other,
        }
    }

    /// Whether `t` is one of the two eraser tools.
    pub fn is_eraser(t: u32) -> bool {
        matches!(t, ERASER | ERASE_AREA)
    }

    /// Whether `t` draws as a translucent highlight (the highlighter or the shader).
    pub fn is_highlighter(t: u32) -> bool {
        matches!(t, HIGHLIGHTER | SHADER)
    }
}

/// The color of a stroke or highlight as RGB in 0..=1.
pub fn color_rgb(code: u32, rgba: Option<[u8; 4]>) -> [f64; 3] {
    if let Some([r, g, b, _]) = rgba {
        return [r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0];
    }
    match code {
        0 => [0.0, 0.0, 0.0],
        1 | 8 => [0.5, 0.5, 0.5],
        2 => [1.0, 1.0, 1.0],
        3 | 13 => [1.0, 0.93, 0.0],
        4 | 10 => [0.36, 0.86, 0.36],
        5 | 12 => [1.0, 0.45, 0.75],
        6 => [0.0, 0.38, 0.8],
        7 => [0.85, 0.03, 0.03],
        11 => [0.4, 0.75, 1.0],
        _ => [1.0, 0.93, 0.0],
    }
}

/// One sampled point of a stroke.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    /// Horizontal position in the tablet's units, from the page centre (negative is left of centre).
    pub x: f64,
    /// Vertical position in the tablet's units, from the top of the page.
    pub y: f64,
    /// The stroke's width at this point, in the tablet's units.
    pub width: f64,
    /// The pen pressure at this point, normalised to 0..=1.
    pub pressure: f64,
}

/// One pen stroke: a tool, a color and the points it passes through.
#[derive(Debug, Clone, PartialEq)]
pub struct Stroke {
    /// The tool, as a [`tool`] constant (already normalised to the version 3 numbering).
    pub tool: u32,
    /// The color code (see [`color_rgb`]).
    pub color: u32,
    /// An explicit color, for colors without a code (firmware 3.6 and later).
    pub rgba: Option<[u8; 4]>,
    /// The stroke's base thickness scale in the tablet's units.
    pub thickness: f64,
    /// The sampled points, in drawing order.
    pub points: Vec<Point>,
}

/// A highlight of PDF or EPUB text: rectangles in the page space.
#[derive(Debug, Clone, PartialEq)]
pub struct Highlight {
    /// The color code (see [`color_rgb`]).
    pub color: u32,
    /// An explicit color, when the highlight has no code.
    pub rgba: Option<[u8; 4]>,
    /// The highlighted document text.
    pub text: String,
    /// `(x, y, width, height)`.
    pub rects: Vec<(f64, f64, f64, f64)>,
}

/// Typed text: paragraphs starting at `(x, y)`, `width` wide.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Text {
    /// Left edge of the text box (from the page centre, as for points).
    pub x: f64,
    /// Top edge of the text box, from the top of the page.
    pub y: f64,
    /// Width of the text box.
    pub width: f64,
    /// The paragraphs, joined with newlines.
    pub text: String,
}

/// One `.rm` page, read into the common 1404 x 1872 coordinate space.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Page {
    /// The file format version it was read from (3, 5 or 6).
    pub version: u8,
    /// The pen strokes, in drawing order.
    pub strokes: Vec<Stroke>,
    /// Highlights of PDF or EPUB text.
    pub highlights: Vec<Highlight>,
    /// The typed text, if any.
    pub text: Option<Text>,
}

impl Page {
    /// Whether the page has no strokes, no highlights and no typed text.
    pub fn is_empty(&self) -> bool {
        self.strokes.is_empty() && self.highlights.is_empty() && self.text.as_ref().is_none_or(|t| t.text.is_empty())
    }
}

/// Reads a page.
pub fn parse(data: &[u8]) -> Result<Page> {
    let header = data.get(..HEADER_LEN).ok_or_else(|| bad("the file is shorter than its header"))?;
    match header {
        h if h == HEADER_V6 => parse_v6(&data[HEADER_LEN..]),
        h if h == HEADER_V5 => parse_v3(&data[HEADER_LEN..], 5),
        h if h == HEADER_V3 => parse_v3(&data[HEADER_LEN..], 3),
        _ => Err(bad("not a reMarkable .lines file of version 3, 5 or 6")),
    }
}

fn bad(what: &str) -> Error {
    Error::Format(format!(".rm page: {what}"))
}

/// A little-endian reader over a slice.
struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Reader { data, pos: 0 }
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.pos.checked_add(n).filter(|&e| e <= self.data.len()).ok_or_else(|| bad("truncated"))?;
        let s = &self.data[self.pos..end];
        self.pos = end;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().expect("2 bytes")))
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().expect("4 bytes")))
    }
    fn f32(&mut self) -> Result<f64> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into().expect("4 bytes")) as f64)
    }
    fn f64(&mut self) -> Result<f64> {
        Ok(f64::from_le_bytes(self.take(8)?.try_into().expect("8 bytes")))
    }
    fn varuint(&mut self) -> Result<u64> {
        let mut v = 0u64;
        for shift in (0..64).step_by(7) {
            let b = self.u8()?;
            v |= ((b & 0x7f) as u64) << shift;
            if b & 0x80 == 0 {
                return Ok(v);
            }
        }
        Err(bad("varuint too long"))
    }
    fn done(&self) -> bool {
        self.pos >= self.data.len()
    }
}

fn parse_v3(data: &[u8], version: u8) -> Result<Page> {
    let mut r = Reader::new(data);
    let mut page = Page { version, ..Default::default() };
    for _ in 0..r.u32()? {
        for _ in 0..r.u32()? {
            let t = r.u32()?;
            let color = r.u32()?;
            r.u32()?; // padding
            let size = r.f32()?;
            if version == 5 {
                r.f32()?;
            }
            let n = r.u32()? as usize;
            let mut points = Vec::with_capacity(n.min(r.data.len() / 24));
            for _ in 0..n {
                let (x, y) = (r.f32()?, r.f32()?);
                let (_speed, _direction, width, pressure) = (r.f32()?, r.f32()?, r.f32()?, r.f32()?);
                points.push(Point { x: x - WIDTH / 2.0, y, width, pressure });
            }
            page.strokes.push(Stroke { tool: tool::normalize(t), color, rgba: None, thickness: size, points });
        }
    }
    Ok(page)
}

/// A CRDT id: author and counter.
type Id = (u8, u64);

/// A tagged field of a version 6 block.
#[derive(Debug, Clone, Copy)]
enum Field<'a> {
    Id(Id),
    Sub(&'a [u8]),
    B8(u64),
    B4(u32),
    B1,
}

/// The tagged fields of `data`, by tag index; reading stops at the first byte that is not a field.
fn fields(data: &[u8]) -> HashMap<u64, Field<'_>> {
    let mut r = Reader::new(data);
    let mut out = HashMap::new();
    while !r.done() {
        let Ok(tag) = r.varuint() else { break };
        let field = match tag & 0xf {
            0xf => r.u8().and_then(|a| Ok(Field::Id((a, r.varuint()?)))),
            0xc => r.u32().and_then(|n| Ok(Field::Sub(r.take(n as usize)?))),
            0x8 => r.take(8).map(|b| Field::B8(u64::from_le_bytes(b.try_into().expect("8 bytes")))),
            0x4 => r.u32().map(Field::B4),
            0x1 => r.u8().map(|_| Field::B1),
            _ => break,
        };
        let Ok(field) = field else { break };
        out.entry(tag >> 4).or_insert(field);
    }
    out
}

trait Fields<'a> {
    fn id(&self, i: u64) -> Option<Id>;
    fn sub(&self, i: u64) -> Option<&'a [u8]>;
    fn int(&self, i: u64) -> Option<u32>;
    fn float(&self, i: u64) -> Option<f64>;
    fn double(&self, i: u64) -> Option<f64>;
}

impl<'a> Fields<'a> for HashMap<u64, Field<'a>> {
    fn id(&self, i: u64) -> Option<Id> {
        match self.get(&i)? {
            Field::Id(id) => Some(*id),
            _ => None,
        }
    }
    fn sub(&self, i: u64) -> Option<&'a [u8]> {
        match self.get(&i)? {
            Field::Sub(s) => Some(s),
            _ => None,
        }
    }
    fn int(&self, i: u64) -> Option<u32> {
        match self.get(&i)? {
            Field::B4(v) => Some(*v),
            _ => None,
        }
    }
    fn float(&self, i: u64) -> Option<f64> {
        self.int(i).map(|v| f32::from_bits(v) as f64)
    }
    fn double(&self, i: u64) -> Option<f64> {
        match self.get(&i)? {
            Field::B8(v) => Some(f64::from_bits(*v)),
            _ => None,
        }
    }
}

/// A last-writer-wins value: subblock `i` with a timestamp (1) and the value (2).
fn lww<'a>(f: &HashMap<u64, Field<'a>>, i: u64) -> Option<HashMap<u64, Field<'a>>> {
    f.sub(i).map(fields)
}

/// An explicit color packed as ARGB.
fn unpack_argb(v: u32) -> [u8; 4] {
    [(v >> 16) as u8, (v >> 8) as u8, v as u8, (v >> 24) as u8]
}

/// The header of a scene item: its parent, whether it is deleted, and the value subblock when present.
struct Item<'a> {
    parent: Id,
    deleted: bool,
    value: Option<&'a [u8]>,
}

fn item<'a>(f: &HashMap<u64, Field<'a>>) -> Option<Item<'a>> {
    Some(Item { parent: f.id(1)?, deleted: f.int(5).unwrap_or(0) > 0, value: f.sub(6) })
}

/// What the parse of a version 6 page collects before the strokes are placed.
#[derive(Default)]
struct Scene {
    /// Group node -> (anchor character, anchor x).
    anchors: HashMap<Id, (Option<Id>, f64)>,
    /// Child node -> parent node.
    parents: HashMap<Id, Id>,
    /// (parent node, stroke).
    strokes: Vec<(Id, Stroke)>,
    highlights: Vec<Highlight>,
    text: Option<(Text, Vec<(Id, usize)>)>,
}

fn parse_v6(data: &[u8]) -> Result<Page> {
    let mut r = Reader::new(data);
    let mut s = Scene::default();
    while !r.done() {
        let len = r.u32()? as usize;
        let (_unknown, _min_version, version, kind) = (r.u8()?, r.u8()?, r.u8()?, r.u8()?);
        let Ok(body) = r.take(len) else { break };
        let f = fields(body);
        match kind {
            0x01 => {
                // SceneTreeBlock: node (2) under the parent in subblock 4.
                if let (Some(node), Some(p)) = (f.id(2), f.sub(4).map(fields).and_then(|p| p.id(1))) {
                    s.parents.entry(node).or_insert(p);
                }
            }
            0x02 => {
                if let Some(node) = f.id(1) {
                    let anchor = lww(&f, 7).and_then(|v| v.id(2));
                    let origin = lww(&f, 10).and_then(|v| v.float(2));
                    if let Some(x) = origin {
                        s.anchors.insert(node, (anchor, x));
                    }
                }
            }
            0x03 => {
                if let Some(h) = item(&f).and_then(glyph) {
                    s.highlights.push(h);
                }
            }
            0x04 => {
                if let Some(it) = item(&f).filter(|i| !i.deleted)
                    && let Some(v) = it.value
                    && v.first() == Some(&0x02)
                    && let Some(child) = fields(&v[1..]).id(2)
                {
                    s.parents.insert(child, it.parent);
                }
            }
            0x05 => {
                if let Some(it) = item(&f).filter(|i| !i.deleted)
                    && let Some(st) = it.value.and_then(|v| line(v, version))
                {
                    s.strokes.push((it.parent, st));
                }
            }
            0x07 => s.text = root_text(&f),
            _ => {}
        }
    }
    Ok(place(s))
}

fn glyph(it: Item<'_>) -> Option<Highlight> {
    if it.deleted {
        return None;
    }
    let v = it.value?;
    if v.first() != Some(&0x01) {
        return None;
    }
    let f = fields(&v[1..]);
    let text = f.sub(5).and_then(string).unwrap_or_default();
    let mut r = Reader::new(f.sub(6)?);
    let n = r.varuint().ok()?;
    let mut rects = Vec::new();
    for _ in 0..n {
        rects.push((r.f64().ok()?, r.f64().ok()?, r.f64().ok()?, r.f64().ok()?));
    }
    if rects.is_empty() {
        return None;
    }
    Some(Highlight { color: f.int(4).unwrap_or(3), rgba: f.int(10).map(unpack_argb), text, rects })
}

/// A string subblock: length, an "is ASCII" byte, the UTF-8 bytes.
fn string(sub: &[u8]) -> Option<String> {
    let mut r = Reader::new(sub);
    let n = r.varuint().ok()? as usize;
    r.u8().ok()?;
    Some(String::from_utf8_lossy(r.take(n).ok()?).into_owned())
}

fn line(v: &[u8], version: u8) -> Option<Stroke> {
    if v.first() != Some(&0x03) {
        return None;
    }
    let f = fields(&v[1..]);
    let raw = f.sub(5)?;
    let mut points = Vec::new();
    let mut r = Reader::new(raw);
    if version >= 2 {
        for _ in 0..raw.len() / 14 {
            let (x, y) = (r.f32().ok()?, r.f32().ok()?);
            let (_speed, width, _direction, pressure) = (r.u16().ok()?, r.u16().ok()?, r.u8().ok()?, r.u8().ok()?);
            points.push(Point { x, y, width: width as f64 / 4.0, pressure: pressure as f64 / 255.0 });
        }
    } else {
        for _ in 0..raw.len() / 24 {
            let (x, y) = (r.f32().ok()?, r.f32().ok()?);
            let (_speed, _direction, width, pressure) = (r.f32().ok()?, r.f32().ok()?, r.f32().ok()?, r.f32().ok()?);
            points.push(Point { x, y, width, pressure });
        }
    }
    Some(Stroke {
        tool: tool::normalize(f.int(1)?),
        color: f.int(2).unwrap_or(0),
        rgba: f.int(8).map(unpack_argb),
        thickness: f.double(3).unwrap_or(2.0),
        points,
    })
}

/// The page's typed text, and the position in it of every character id (for anchors).
fn root_text(f: &HashMap<u64, Field<'_>>) -> Option<(Text, Vec<(Id, usize)>)> {
    let pos = f.sub(3)?;
    let mut r = Reader::new(pos);
    let (x, y) = (r.f64().ok()?, r.f64().ok()?);
    let width = f.float(4).unwrap_or(0.0);
    let text = fields(f.sub(2)?);
    let seq = fields(text.sub(1)?);
    let mut r = Reader::new(seq.sub(1)?);
    let n = r.varuint().ok()?;
    let mut items = Vec::new();
    for _ in 0..n {
        let tag = r.varuint().ok()?;
        if tag != 0x0c {
            return None;
        }
        let len = r.u32().ok()? as usize;
        let t = fields(r.take(len).ok()?);
        let value = match t.sub(6) {
            Some(s) => string(s).unwrap_or_default(),
            None => String::new(),
        };
        items.push((t.id(2)?, t.id(3), t.id(4), t.int(5).unwrap_or(0) > 0, value));
    }
    let order = crdt_order(items.iter().map(|i| (i.0, i.1, i.2)).collect());
    let by_id: HashMap<Id, usize> = items.iter().enumerate().map(|(i, it)| (it.0, i)).collect();
    let mut out = String::new();
    let mut chars = Vec::new();
    for id in order {
        let it = &items[by_id[&id]];
        if it.3 {
            continue;
        }
        for (k, c) in it.4.chars().enumerate() {
            chars.push(((id.0, id.1 + k as u64), out.chars().count()));
            out.push(c);
        }
    }
    Some((Text { x, y, width, text: out }, chars))
}

/// The order of a CRDT sequence: each item comes after its left neighbour and before its right one; ties go by
/// id. An id of `(0, 0)` or one not in the sequence is the start (left) or the end (right).
fn crdt_order(items: Vec<(Id, Option<Id>, Option<Id>)>) -> Vec<Id> {
    let known: BTreeSet<Id> = items.iter().map(|i| i.0).collect();
    let mut after: HashMap<Id, BTreeSet<Id>> = HashMap::new();
    let mut incoming: HashMap<Id, usize> = known.iter().map(|&k| (k, 0)).collect();
    for (id, left, right) in &items {
        if let Some(l) = left.filter(|l| known.contains(l))
            && after.entry(l).or_default().insert(*id)
        {
            *incoming.get_mut(id).expect("known") += 1;
        }
        if let Some(rt) = right.filter(|r| known.contains(r))
            && after.entry(*id).or_default().insert(rt)
        {
            *incoming.get_mut(&rt).expect("known") += 1;
        }
    }
    let mut ready: BTreeSet<Id> = incoming.iter().filter(|(_, n)| **n == 0).map(|(k, _)| *k).collect();
    let mut out = Vec::with_capacity(known.len());
    while let Some(next) = ready.pop_first() {
        out.push(next);
        for n in after.get(&next).into_iter().flatten() {
            let c = incoming.get_mut(n).expect("known");
            *c -= 1;
            if *c == 0 {
                ready.insert(*n);
            }
        }
    }
    // A cycle (a damaged file) leaves items out; add them in id order.
    for k in known {
        if !out.contains(&k) {
            out.push(k);
        }
    }
    out
}

/// Moves strokes by the anchors of the groups they are in, and builds the page.
fn place(s: Scene) -> Page {
    let mut line_of: HashMap<Id, f64> = HashMap::new();
    let mut page = Page { version: 6, highlights: s.highlights, ..Default::default() };
    if let Some((text, chars)) = s.text {
        let lines: Vec<usize> = text.text.char_indices().filter(|(_, c)| *c == '\n').map(|(i, _)| i).collect();
        let byte_of: Vec<usize> = text.text.char_indices().map(|(i, _)| i).collect();
        for (id, ci) in chars {
            let b = byte_of[ci];
            let line = lines.iter().take_while(|&&l| l < b).count();
            line_of.insert(id, text.y + line as f64 * TEXT_LINE_HEIGHT);
        }
        page.text = Some(text);
    }
    let offset = |mut node: Id| {
        let (mut dx, mut dy) = (0.0, 0.0);
        for _ in 0..64 {
            if let Some((anchor, x)) = s.anchors.get(&node) {
                dx += x;
                if let Some(y) = anchor.and_then(|a| line_of.get(&a)) {
                    dy += y;
                }
            }
            match s.parents.get(&node) {
                Some(&p) if p != node => node = p,
                _ => break,
            }
        }
        (dx, dy)
    };
    for (parent, mut stroke) in s.strokes {
        let (dx, dy) = offset(parent);
        for p in &mut stroke.points {
            p.x += dx;
            p.y += dy;
        }
        page.strokes.push(stroke);
    }
    page
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Writes version 6 pages for tests.
    #[derive(Default)]
    pub(crate) struct V6 {
        out: Vec<u8>,
    }

    pub(crate) fn tag(out: &mut Vec<u8>, index: u64, kind: u8) {
        varuint(out, (index << 4) | kind as u64);
    }
    pub(crate) fn varuint(out: &mut Vec<u8>, mut v: u64) {
        loop {
            let b = (v & 0x7f) as u8;
            v >>= 7;
            if v == 0 {
                out.push(b);
                return;
            }
            out.push(b | 0x80);
        }
    }
    pub(crate) fn id(out: &mut Vec<u8>, index: u64, (a, b): Id) {
        tag(out, index, 0xf);
        out.push(a);
        varuint(out, b);
    }
    pub(crate) fn sub(out: &mut Vec<u8>, index: u64, body: &[u8]) {
        tag(out, index, 0xc);
        out.extend((body.len() as u32).to_le_bytes());
        out.extend(body);
    }
    pub(crate) fn int(out: &mut Vec<u8>, index: u64, v: u32) {
        tag(out, index, 0x4);
        out.extend(v.to_le_bytes());
    }
    fn item_header(parent: Id, item: Id, deleted: u32) -> Vec<u8> {
        let mut b = Vec::new();
        id(&mut b, 1, parent);
        id(&mut b, 2, item);
        id(&mut b, 3, (0, 0));
        id(&mut b, 4, (0, 0));
        int(&mut b, 5, deleted);
        b
    }

    impl V6 {
        pub(crate) fn new() -> V6 {
            V6 { out: HEADER_V6.to_vec() }
        }
        fn block(&mut self, kind: u8, version: u8, body: &[u8]) -> &mut Self {
            self.out.extend((body.len() as u32).to_le_bytes());
            self.out.extend([0, 1, version, kind]);
            self.out.extend(body);
            self
        }
        pub(crate) fn line(&mut self, parent: Id, item: Id, tool: u32, color: u32, pts: &[(f32, f32)]) -> &mut Self {
            let mut v = vec![0x03];
            int(&mut v, 1, tool);
            int(&mut v, 2, color);
            tag(&mut v, 3, 0x8);
            v.extend(2.0f64.to_le_bytes());
            int(&mut v, 4, 0f32.to_bits());
            let mut p = Vec::new();
            for (x, y) in pts {
                p.extend(x.to_le_bytes());
                p.extend(y.to_le_bytes());
                p.extend(5u16.to_le_bytes());
                p.extend(8u16.to_le_bytes());
                p.extend([0u8, 255]);
            }
            sub(&mut v, 5, &p);
            id(&mut v, 6, (0, 1));
            let mut b = item_header(parent, item, 0);
            sub(&mut b, 6, &v);
            self.block(0x05, 2, &b)
        }
        pub(crate) fn group(&mut self, parent: Id, item: Id, child: Id) -> &mut Self {
            let mut v = vec![0x02];
            id(&mut v, 2, child);
            let mut b = item_header(parent, item, 0);
            sub(&mut b, 6, &v);
            self.block(0x04, 1, &b)
        }
        pub(crate) fn node(&mut self, node: Id, anchor: Option<(Id, f32)>) -> &mut Self {
            let mut b = Vec::new();
            id(&mut b, 1, node);
            if let Some((a, x)) = anchor {
                let mut l = Vec::new();
                id(&mut l, 1, (0, 1));
                id(&mut l, 2, a);
                sub(&mut b, 7, &l);
                let mut l = Vec::new();
                id(&mut l, 1, (0, 1));
                int(&mut l, 2, x.to_bits());
                sub(&mut b, 10, &l);
            }
            self.block(0x02, 2, &b)
        }
        pub(crate) fn glyph(&mut self, text: &str, rect: (f64, f64, f64, f64), argb: Option<u32>) -> &mut Self {
            let mut v = vec![0x01];
            int(&mut v, 4, 9);
            let mut s = Vec::new();
            varuint(&mut s, text.len() as u64);
            s.push(1);
            s.extend(text.as_bytes());
            sub(&mut v, 5, &s);
            let mut r = vec![1];
            for x in [rect.0, rect.1, rect.2, rect.3] {
                r.extend(x.to_le_bytes());
            }
            sub(&mut v, 6, &r);
            if let Some(c) = argb {
                int(&mut v, 10, c);
            }
            let mut b = item_header((0, 11), (2, 99), 0);
            sub(&mut b, 6, &v);
            self.block(0x03, 1, &b)
        }
        /// Text items `(id, left, right, text)`, at `(x, y)`.
        pub(crate) fn text(&mut self, items: &[(Id, Id, Id, &str)], x: f64, y: f64) -> &mut Self {
            let mut seq = Vec::new();
            varuint(&mut seq, items.len() as u64);
            for (i, l, r, t) in items {
                let mut it = Vec::new();
                id(&mut it, 2, *i);
                id(&mut it, 3, *l);
                id(&mut it, 4, *r);
                int(&mut it, 5, 0);
                let mut s = Vec::new();
                varuint(&mut s, t.len() as u64);
                s.push(1);
                s.extend(t.as_bytes());
                sub(&mut it, 6, &s);
                sub(&mut seq, 0, &it);
            }
            let mut inner = Vec::new();
            sub(&mut inner, 1, &seq);
            let mut text = Vec::new();
            sub(&mut text, 1, &inner);
            sub(&mut text, 2, &[0]);
            let mut b = Vec::new();
            id(&mut b, 1, (0, 0));
            sub(&mut b, 2, &text);
            let mut pos = x.to_le_bytes().to_vec();
            pos.extend(y.to_le_bytes());
            sub(&mut b, 3, &pos);
            int(&mut b, 4, 936f32.to_bits());
            self.block(0x07, 1, &b)
        }
        pub(crate) fn unknown(&mut self) -> &mut Self {
            self.block(0x0d, 1, &[0x1c, 7, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 0x2f])
        }
        pub(crate) fn bytes(&self) -> Vec<u8> {
            self.out.clone()
        }
    }

    #[test]
    fn version_6_strokes_highlights_and_text() {
        let page = parse(
            &V6::new()
                .unknown()
                .text(&[((1, 20), (0, 0), (0, 0), "ab\ncd"), ((1, 10), (0, 0), (1, 20), "Title\n")], -400.0, 100.0)
                .node((0, 11), None)
                .node((2, 50), Some(((1, 23), 30.0)))
                .group((0, 11), (2, 49), (2, 50))
                .line((0, 11), (2, 60), 17, 6, &[(0.0, 10.0), (5.0, 20.0)])
                .line((2, 50), (2, 61), 15, 0, &[(1.0, 2.0)])
                .glyph("word", (10.0, 20.0, 30.0, 40.0), Some(0xff112233))
                .bytes(),
        )
        .unwrap();
        assert_eq!(page.version, 6);
        let text = page.text.as_ref().unwrap();
        assert_eq!(text.text, "Title\nab\ncd", "items in CRDT order");
        assert_eq!((text.x, text.y), (-400.0, 100.0));
        assert_eq!(page.strokes.len(), 2);
        let s = &page.strokes[0];
        assert_eq!((s.tool, s.color), (tool::FINELINER, 6));
        assert_eq!(s.points[1], Point { x: 5.0, y: 20.0, width: 2.0, pressure: 1.0 });
        // Anchored to (1, 23): the 'c' on the third line.
        let a = page.strokes[1].points[0];
        assert_eq!((a.x, a.y), (31.0, 2.0 + 100.0 + 2.0 * TEXT_LINE_HEIGHT));
        let h = &page.highlights[0];
        assert_eq!(h.text, "word");
        assert_eq!(h.rects, [(10.0, 20.0, 30.0, 40.0)]);
        assert_eq!(h.rgba, Some([0x11, 0x22, 0x33, 0xff]));
        assert_eq!(color_rgb(h.color, h.rgba)[0], 0x11 as f64 / 255.0);
        assert!(!page.is_empty());
    }

    #[test]
    fn a_damaged_page_keeps_what_it_has() {
        let mut data = V6::new().line((0, 11), (2, 60), 17, 0, &[(0.0, 0.0)]).bytes();
        data.extend([200, 0, 0, 0, 0, 1, 1, 5, 1, 2]);
        assert_eq!(parse(&data).unwrap().strokes.len(), 1);
        assert!(parse(b"something else").is_err());
    }

    #[test]
    fn versions_3_and_5() {
        for (version, header) in [(3u8, HEADER_V3), (5, HEADER_V5)] {
            let mut d = header.to_vec();
            d.extend(1u32.to_le_bytes()); // layers
            d.extend(1u32.to_le_bytes()); // lines
            d.extend([17u32, 7, 0].iter().flat_map(|v| v.to_le_bytes()));
            d.extend(2.0f32.to_le_bytes());
            if version == 5 {
                d.extend(0f32.to_le_bytes());
            }
            d.extend(1u32.to_le_bytes());
            for v in [702.0f32, 50.0, 0.0, 0.0, 3.0, 0.5] {
                d.extend(v.to_le_bytes());
            }
            let p = parse(&d).unwrap();
            assert_eq!(p.version, version);
            let s = &p.strokes[0];
            assert_eq!((s.tool, s.color), (tool::FINELINER, 7));
            assert_eq!(s.points[0], Point { x: 0.0, y: 50.0, width: 3.0, pressure: 0.5 });
        }
    }

    #[test]
    fn crdt_ties_and_cycles() {
        let order = crdt_order(vec![((1, 3), None, None), ((1, 1), None, None), ((1, 2), Some((1, 3)), None)]);
        assert_eq!(order, [(1, 1), (1, 3), (1, 2)]);
        let cyc = crdt_order(vec![((1, 1), Some((1, 2)), None), ((1, 2), Some((1, 1)), None)]);
        assert_eq!(cyc.len(), 2);
    }
}
