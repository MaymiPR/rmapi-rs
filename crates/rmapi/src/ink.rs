//! Handwriting as data: the strokes of a v6 page (software 3) read out, moved, and written into a page the tablet
//! keeps editing.
//!
//! Strokes are in the page's own units, as the tablet stores them: x from the middle of the page, y down from its
//! top. A [`Frame`] says where a page lies in those units, so strokes move between the forms of a document with
//! [`Stroke::transformed`] and [`Frame::onto`]: a notebook page covers its paper, a PDF page lies at a fixed 226
//! units an inch (the rule [`crate::export`] draws with).
//!
//! [`write_strokes`] puts strokes in a layer of their own and keeps every other byte of the page. Writing to the
//! same layer again replaces what it held, so carrying strokes twice does not double them. The page stays a page
//! the tablet merges as its own:
//! - New items get ids of an author of their own, with counters above every id on the page, so they never clash
//!   with the tablet's.
//! - Strokes that leave the layer stay as deleted items (tombstones), as the tablet leaves them.
//! - A new layer goes above the others.
//!
//! The block format follows rmscene (github.com/ricklupton/rmscene); the block versions are the ones software
//! 3.29 writes.

use crate::error::{Error, Result};
use crate::lines::v6::{self, Reader};
use crate::lines::{self, Id, Point};
use uuid::Uuid;

const HEADER: &[u8] = b"reMarkable .lines file, version=6";
const BLOCK_SCENE_TREE: u8 = 0x01;
const ITEM_LINE_VERSION: [u8; 4] = [0, 2, 2, v6::BLOCK_LINE_ITEM];
/// Ids above this are the anchors of typed text, not counters.
const ANCHOR_LIMIT: u64 = 0xFFFF_FFFF_0000;

/// One stroke, in the page's units (x from the middle of the page, y down from its top).
#[derive(Debug, Clone, PartialEq)]
pub struct Stroke {
    /// The label of the layer the stroke is in ("" for strokes outside any layer).
    pub layer: String,
    /// The pen, by the number the tablet stores (15 ballpoint, 17 fineliner, 18 highlighter ...).
    pub tool: u32,
    /// The colour id (0 black, 9 highlight ...).
    pub color: u32,
    /// The exact colour the colour tablets store, as `0xAARRGGBB`.
    pub argb: Option<u32>,
    /// The pen size the stroke was drawn with (the tablet's thickness scale).
    pub thickness: f64,
    /// The points. `tilt` holds the direction the stroke moves in, `speed` and `width` are in the tablet's
    /// units; they are stored in quarters of a unit, the direction and the pressure in 256 steps.
    pub points: Vec<Point>,
}

impl Stroke {
    /// The stroke moved by the affine map `[a, b, c, d, e, f]`: a point `(x, y)` goes to
    /// `(a·x + c·y + e, b·x + d·y + f)`, as in a PDF matrix. Widths and the pen size scale with the map (by the
    /// square root of its area scale), and directions turn with it.
    pub fn transformed(&self, t: [f64; 6]) -> Stroke {
        let [a, b, c, d, e, f] = t;
        let k = (a * d - b * c).abs().sqrt();
        let points = self
            .points
            .iter()
            .map(|p| {
                let (x, y) = (p.x as f64, p.y as f64);
                let (dx, dy) = ((p.tilt as f64).cos(), (p.tilt as f64).sin());
                let dir = (b * dx + d * dy).atan2(a * dx + c * dy).rem_euclid(std::f64::consts::TAU);
                Point {
                    x: (a * x + c * y + e) as f32,
                    y: (b * x + d * y + f) as f32,
                    width: (p.width as f64 * k) as f32,
                    speed: (p.speed as f64 * k) as f32,
                    tilt: dir as f32,
                    pressure: p.pressure,
                }
            })
            .collect();
        Stroke { thickness: self.thickness * k, points, ..self.clone() }
    }
}

/// Where a page lies in page units: its left and top edges, its width and its height.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    /// The left edge (negative: x = 0 is the middle of the page).
    pub x: f64,
    /// The top edge.
    pub y: f64,
    /// The width.
    pub w: f64,
    /// The height.
    pub h: f64,
}

/// Page units per PDF point on a PDF page: 226 units an inch, on every tablet and page size.
pub const UNITS_PER_POINT: f64 = 226.0 / 72.0;

impl Frame {
    /// A PDF page of `w` x `h` points (its crop box, else its media box), as software 3 lays it out: centred on
    /// x = 0, its top at y = 0, 226 units an inch.
    pub fn pdf_page(w: f64, h: f64) -> Frame {
        Frame { x: -w * UNITS_PER_POINT / 2.0, y: 0.0, w: w * UNITS_PER_POINT, h: h * UNITS_PER_POINT }
    }

    /// A notebook page whose paper is `w` x `h` units (a Paper Pro Move states 820 x 1458, the reMarkable 2 has
    /// 1404 x 1872).
    pub fn paper(w: f64, h: f64) -> Frame {
        Frame { x: -w / 2.0, y: 0.0, w, h }
    }

    /// The frame of a notebook page: the paper the page states, else the reMarkable 2's.
    pub fn of_page(page: &[u8]) -> Frame {
        let (w, h) = lines::parse(page).ok().and_then(|p| p.size).unwrap_or(v6::DEFAULT_PAPER);
        Frame::paper(w as f64, h as f64)
    }

    /// The map that lays this frame onto `to`: scaled to its width, their top left corners together (pages of one
    /// proportion then match exactly, as a notebook page and the PDF page made from it do). For
    /// [`Stroke::transformed`].
    pub fn onto(&self, to: &Frame) -> [f64; 6] {
        let s = to.w / self.w;
        [s, 0.0, 0.0, s, to.x - self.x * s, to.y - self.y * s]
    }
}

/// The strokes of a v6 page, in the order the tablet draws them, with the layer each is in. Hidden layers are left
/// out; strokes in a group anchored to typed text are where the text puts them.
pub fn read_strokes(page: &[u8]) -> Result<Vec<Stroke>> {
    if lines::version(page) != Some(6) {
        return Err(Error::Invalid("strokes are read from .rm pages of version 6".into()));
    }
    let (p, layers) = v6::scene(page)?;
    Ok(p.lines
        .into_iter()
        .zip(layers)
        .map(|(l, layer)| Stroke {
            layer,
            tool: l.brush as u32,
            color: l.color as u32,
            argb: l
                .rgb
                .map(|[r, g, b]| (l.alpha.unwrap_or(255) as u32) << 24 | (r as u32) << 16 | (g as u32) << 8 | b as u32),
            thickness: l.scale as f64,
            points: l.points,
        })
        .collect())
}

/// The ink of a v6 page alone, as an SVG image of `frame` (in page units): for a notebook page its paper
/// ([`Frame::of_page`]), for a PDF page the page ([`Frame::pdf_page`]), which shows the ink over an empty page of
/// the PDF page's proportions. Strokes are drawn with the pen models of the PDF export; typed text and the
/// template are not drawn.
pub fn svg(page: &[u8], frame: Frame) -> Result<String> {
    if lines::version(page) != Some(6) {
        return Err(Error::Invalid("the ink of .rm pages of version 6 is drawn as SVG".into()));
    }
    let (p, _) = v6::scene(page)?;
    let mut out = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{:.1} {:.1} {:.1} {:.1}\" width=\"{:.0}\" height=\"{:.0}\">\n",
        frame.x, frame.y, frame.w, frame.h, frame.w, frame.h
    );
    out.push_str(&crate::export::svg_lines(&p.lines, false));
    out.push_str("</svg>\n");
    Ok(out)
}

// ---------------------------------------------------------------- writing

/// One block of a page, kept as read.
struct Block {
    /// unknown byte, minimum version, current version, block type
    head: [u8; 4],
    body: Vec<u8>,
}

struct File {
    header: Vec<u8>,
    blocks: Vec<Block>,
}

impl File {
    fn parse(data: &[u8]) -> Result<File> {
        if lines::version(data) != Some(6) || data.len() < v6::HEADER_LEN {
            return Err(Error::Invalid("strokes are written into .rm pages of version 6".into()));
        }
        let mut r = Reader { d: data, p: v6::HEADER_LEN };
        let mut blocks = Vec::new();
        while r.remaining() >= 8 {
            let len = r.u32()? as usize;
            let head: [u8; 4] = r.take(4)?.try_into().expect("four bytes");
            blocks.push(Block { head, body: r.take(len)?.to_vec() });
        }
        if r.remaining() != 0 {
            return Err(Error::Format("the page ends inside a block".into()));
        }
        Ok(File { header: data[..v6::HEADER_LEN].to_vec(), blocks })
    }

    fn bytes(&self) -> Vec<u8> {
        let mut out = self.header.clone();
        for b in &self.blocks {
            out.extend((b.body.len() as u32).to_le_bytes());
            out.extend(b.head);
            out.extend(&b.body);
        }
        out
    }

    /// Puts `block` after the last block of one of `kinds`, else at the end.
    fn insert_after(&mut self, kinds: &[u8], block: Block) -> usize {
        let at =
            self.blocks.iter().rposition(|b| kinds.contains(&b.head[3])).map(|i| i + 1).unwrap_or(self.blocks.len());
        self.blocks.insert(at, block);
        at
    }

    /// The authors of the page: (number, uuid as stored).
    fn authors(&self) -> Result<Vec<(u16, [u8; 16])>> {
        let Some(b) = self.blocks.iter().find(|b| b.head[3] == v6::BLOCK_AUTHOR_IDS) else { return Ok(Vec::new()) };
        let mut r = Reader { d: &b.body, p: 0 };
        let n = r.varuint()?;
        let mut out = Vec::new();
        for _ in 0..n.min(1024) {
            let mut s = r.subblock(0)?;
            if s.varuint()? != 16 {
                return Err(Error::Format("an author id of the page is not a uuid".into()));
            }
            let id: [u8; 16] = s.take(16)?.try_into().expect("sixteen bytes");
            out.push((s.u16()?, id));
        }
        Ok(out)
    }

    /// The number `author` writes as on this page, added to the page's authors when it is not one yet.
    fn author_number(&mut self, author: Uuid) -> Result<u8> {
        let mut authors = self.authors()?;
        let le = author.to_bytes_le();
        if let Some((n, _)) = authors.iter().find(|(_, u)| *u == le) {
            return u8::try_from(*n).map_err(|_| Error::Format("an author number of the page is too large".into()));
        }
        // above every author the page lists and every author number its ids use
        let mut used = 0u8;
        for b in &self.blocks {
            scan_ids(&b.body, 0, &mut 0, &mut used);
        }
        let n = authors.iter().map(|a| a.0).max().unwrap_or(0).max(used as u16) + 1;
        if n > 255 {
            return Err(Error::Invalid("the page has too many authors".into()));
        }
        authors.push((n, le));
        let mut w = W::default();
        w.varuint(authors.len() as u64);
        for (n, id) in &authors {
            w.sub(0, |w| {
                w.varuint(16);
                w.d.extend(id);
                w.d.extend(n.to_le_bytes());
            });
        }
        match self.blocks.iter_mut().find(|b| b.head[3] == v6::BLOCK_AUTHOR_IDS) {
            Some(b) => b.body = w.d,
            None => self.blocks.insert(0, Block { head: [0, 1, 1, v6::BLOCK_AUTHOR_IDS], body: w.d }),
        }
        Ok(n as u8)
    }

    /// The largest id counter on the page, the characters of typed text included.
    fn clock(&self) -> u64 {
        let mut best = 0;
        for b in &self.blocks {
            if b.head[3] == v6::BLOCK_ROOT_TEXT
                && let Ok(t) = v6::root_text(Reader { d: &b.body, p: 0 })
            {
                best = t.chars.iter().map(|c| c.0.1).filter(|c| *c < ANCHOR_LIMIT).fold(best, u64::max);
            }
            scan_ids(&b.body, 0, &mut best, &mut 0);
        }
        best
    }
}

/// Ids in tagged values, two levels of sub-blocks deep: the largest counter and the largest author number.
fn scan_ids(d: &[u8], depth: u8, best: &mut u64, author: &mut u8) {
    let mut r = Reader { d, p: 0 };
    while r.remaining() > 0 {
        let Ok(tag) = r.varuint() else { return };
        let ok = match (tag & 0xF) as u8 {
            v6::TAG_ID => r.raw_id().map(|id| {
                if id.1 < ANCHOR_LIMIT {
                    *best = (*best).max(id.1);
                    *author = (*author).max(id.0);
                }
            }),
            v6::TAG_LENGTH4 => r.u32().and_then(|n| r.take(n as usize)).map(|inner| {
                if depth < 2 {
                    scan_ids(inner, depth + 1, best, author);
                }
            }),
            typ => r.skip(typ),
        };
        if ok.is_err() {
            return;
        }
    }
}

/// Writes tagged values.
#[derive(Default)]
struct W {
    d: Vec<u8>,
}

impl W {
    fn varuint(&mut self, mut v: u64) {
        loop {
            let b = (v & 0x7F) as u8;
            v >>= 7;
            if v == 0 {
                self.d.push(b);
                return;
            }
            self.d.push(b | 0x80);
        }
    }
    fn tag(&mut self, index: u64, typ: u8) {
        self.varuint(index << 4 | typ as u64);
    }
    fn id(&mut self, index: u64, id: Id) {
        self.tag(index, v6::TAG_ID);
        self.d.push(id.0);
        self.varuint(id.1);
    }
    fn byte(&mut self, index: u64, v: u8) {
        self.tag(index, v6::TAG_BYTE1);
        self.d.push(v);
    }
    fn int(&mut self, index: u64, v: u32) {
        self.tag(index, v6::TAG_BYTE4);
        self.d.extend(v.to_le_bytes());
    }
    fn float(&mut self, index: u64, v: f32) {
        self.tag(index, v6::TAG_BYTE4);
        self.d.extend(v.to_le_bytes());
    }
    fn double(&mut self, index: u64, v: f64) {
        self.tag(index, v6::TAG_BYTE8);
        self.d.extend(v.to_le_bytes());
    }
    fn sub(&mut self, index: u64, f: impl FnOnce(&mut W)) {
        let mut inner = W::default();
        f(&mut inner);
        self.tag(index, v6::TAG_LENGTH4);
        self.d.extend((inner.d.len() as u32).to_le_bytes());
        self.d.extend(inner.d);
    }
    fn string(&mut self, s: &str) {
        self.varuint(s.len() as u64);
        self.d.push(s.is_ascii() as u8);
        self.d.extend(s.as_bytes());
    }
}

/// An item of a CRDT sequence: (its block, its place, whether it has a value).
struct Placed {
    block: usize,
    seq: v6::Seq,
    value: Option<(u8, Option<Id>)>,
}

/// The scene items of the page: groups, strokes and highlights, with the group each one is in.
fn items(f: &File) -> Vec<Placed> {
    let mut out = Vec::new();
    for (i, b) in f.blocks.iter().enumerate() {
        if ![v6::BLOCK_GROUP_ITEM, v6::BLOCK_LINE_ITEM, v6::BLOCK_GLYPH_ITEM].contains(&b.head[3]) {
            continue;
        }
        let mut r = Reader { d: &b.body, p: 0 };
        let Ok((seq, value)) = v6::item_head(&mut r) else { continue };
        let value = value.and_then(|mut v| {
            let kind = v.u8().ok()?;
            Some((kind, if kind == v6::ITEM_GROUP { v.id(2).ok() } else { None }))
        });
        out.push(Placed { block: i, seq, value });
    }
    out
}

/// The last item of the sequence of `group`, `END` when it has none.
fn last_in(items: &[Placed], group: Id) -> Id {
    let list: Vec<(Id, Id, Id)> =
        items.iter().filter(|p| p.seq.parent == group).map(|p| (p.seq.id, p.seq.left, p.seq.right)).collect();
    lines::sequence(&list).last().map(|i| list[*i].0).unwrap_or(v6::END)
}

/// The labels of the page's layers by their node id.
fn labels(f: &File) -> std::collections::HashMap<Id, String> {
    f.blocks
        .iter()
        .filter(|b| b.head[3] == v6::BLOCK_TREE_NODE)
        .filter_map(|b| v6::tree_node(Reader { d: &b.body, p: 0 }).ok())
        .map(|(id, n)| (id, n.label))
        .collect()
}

fn item_head(w: &mut W, seq: &v6::Seq, deleted: u32) {
    w.id(1, seq.parent);
    w.id(2, seq.id);
    w.id(3, seq.left);
    w.id(4, seq.right);
    w.int(5, deleted);
}

fn line_value(w: &mut W, s: &Stroke) {
    w.d.push(v6::ITEM_LINE);
    w.int(1, s.tool);
    w.int(2, s.color);
    w.double(3, s.thickness);
    w.float(4, 0.0);
    w.sub(5, |w| {
        for p in &s.points {
            let quarter = |v: f32| (v as f64 * 4.0).round().clamp(0.0, u16::MAX as f64) as u16;
            let turn = (p.tilt as f64).rem_euclid(std::f64::consts::TAU) / std::f64::consts::TAU;
            w.d.extend(p.x.to_le_bytes());
            w.d.extend(p.y.to_le_bytes());
            w.d.extend(quarter(p.speed).to_le_bytes());
            w.d.extend(quarter(p.width).to_le_bytes());
            w.d.push(((turn * 255.0).round() as u32 % 256) as u8);
            w.d.push((p.pressure.clamp(0.0, 1.0) as f64 * 255.0).round() as u8);
        }
    });
    // the stroke's time, as the tablet writes it
    w.id(6, (0, 1));
    if let Some(argb) = s.argb {
        w.int(8, argb);
    }
}

/// Writes `strokes` into the layer labelled `layer` of the v6 page `page`, as `author`, and returns the new page.
///
/// What the layer held is replaced (left as deleted items); every other block of the page stays as it was, byte for
/// byte, apart from the list of authors, which gains `author`. A page without such a layer gets one, above the
/// others. Each stroke's own `layer` is not used. Fails on a page that is not a v6 page.
pub fn write_strokes(page: &[u8], layer: &str, strokes: &[Stroke], author: Uuid) -> Result<Vec<u8>> {
    let mut f = File::parse(page)?;
    let me = f.author_number(author)?;
    let mut clock = f.clock();
    let mut next = || {
        clock += 1;
        (me, clock)
    };
    let found = items(&f);
    let labels = labels(&f);
    let existing = found
        .iter()
        .filter(|p| p.seq.parent == v6::ROOT)
        .filter_map(|p| p.value.and_then(|v| v.1))
        .find(|node| labels.get(node).is_some_and(|l| l == layer));
    let group = match existing {
        Some(node) => {
            // the strokes the layer holds become tombstones, as the tablet deletes them
            for p in found.iter().filter(|p| p.seq.parent == node && p.value.is_some()) {
                let mut w = W::default();
                item_head(&mut w, &p.seq, 1);
                f.blocks[p.block].body = w.d;
            }
            node
        }
        None => {
            let (node, stamp, item) = (next(), next(), next());
            let left = last_in(&found, v6::ROOT);
            let mut tree = W::default();
            tree.id(1, node);
            tree.id(2, v6::END);
            tree.byte(3, 1);
            tree.sub(4, |w| w.id(1, v6::ROOT));
            f.insert_after(&[BLOCK_SCENE_TREE], Block { head: [0, 1, 1, BLOCK_SCENE_TREE], body: tree.d });
            let mut n = W::default();
            n.id(1, node);
            n.sub(2, |w| {
                w.id(1, stamp);
                w.sub(2, |w| w.string(layer));
            });
            n.sub(3, |w| {
                w.id(1, v6::END);
                w.byte(2, 1);
            });
            f.insert_after(&[v6::BLOCK_TREE_NODE], Block { head: [0, 1, 2, v6::BLOCK_TREE_NODE], body: n.d });
            let mut g = W::default();
            item_head(&mut g, &v6::Seq { parent: v6::ROOT, id: item, left, right: v6::END }, 0);
            g.sub(6, |w| {
                w.d.push(v6::ITEM_GROUP);
                w.id(2, node);
            });
            f.insert_after(
                &[v6::BLOCK_GROUP_ITEM, v6::BLOCK_TREE_NODE],
                Block { head: [0, 1, 1, v6::BLOCK_GROUP_ITEM], body: g.d },
            );
            node
        }
    };
    let mut left = last_in(&items(&f), group);
    for s in strokes {
        let id = next();
        let mut w = W::default();
        item_head(&mut w, &v6::Seq { parent: group, id, left, right: v6::END }, 0);
        w.sub(6, |w| line_value(w, s));
        f.insert_after(
            &[v6::BLOCK_LINE_ITEM, v6::BLOCK_GLYPH_ITEM, v6::BLOCK_GROUP_ITEM],
            Block { head: ITEM_LINE_VERSION, body: w.d },
        );
        left = id;
    }
    Ok(f.bytes())
}

/// A new, empty v6 page as the tablet makes one: one layer, "Layer 1", on paper of `w` x `h` units (a Paper Pro
/// Move states 820 x 1458), with `author` as the page's first author.
pub fn blank_page(paper_w: u32, paper_h: u32, author: Uuid) -> Vec<u8> {
    let mut header = HEADER.to_vec();
    header.resize(v6::HEADER_LEN, b' ');
    let mut blocks = Vec::new();
    let mut block = |head: [u8; 4], f: &dyn Fn(&mut W)| {
        let mut w = W::default();
        f(&mut w);
        blocks.push(Block { head, body: w.d });
    };
    block([0, 1, 1, v6::BLOCK_AUTHOR_IDS], &|w| {
        w.varuint(1);
        w.sub(0, |w| {
            w.varuint(16);
            w.d.extend(author.to_bytes_le());
            w.d.extend(1u16.to_le_bytes());
        });
    });
    // migration info
    block([0, 1, 1, 0x00], &|w| {
        w.id(1, (1, 1));
        w.byte(2, 1);
        w.byte(3, 0);
    });
    // page info: opened once
    block([0, 0, 1, 0x0A], &|w| {
        w.int(1, 1);
        for i in 2..=5 {
            w.int(i, 0);
        }
    });
    let layer: Id = (0, 11);
    block([0, 0, 1, v6::BLOCK_SCENE_INFO], &|w| {
        w.sub(1, |w| {
            w.id(1, v6::END);
            w.id(2, layer);
        });
        for i in [2, 3] {
            w.sub(i, |w| {
                w.id(1, v6::END);
                w.byte(2, 1);
            });
        }
        w.sub(5, |w| {
            w.d.extend(paper_w.to_le_bytes());
            w.d.extend(paper_h.to_le_bytes());
        });
    });
    block([0, 1, 1, BLOCK_SCENE_TREE], &|w| {
        w.id(1, layer);
        w.id(2, v6::END);
        w.byte(3, 1);
        w.sub(4, |w| w.id(1, v6::ROOT));
    });
    for (node, stamp, label) in [(v6::ROOT, v6::END, ""), (layer, (0, 12), "Layer 1")] {
        block([0, 1, 2, v6::BLOCK_TREE_NODE], &|w| {
            w.id(1, node);
            w.sub(2, |w| {
                w.id(1, stamp);
                w.sub(2, |w| w.string(label));
            });
            w.sub(3, |w| {
                w.id(1, v6::END);
                w.byte(2, 1);
            });
        });
    }
    block([0, 1, 1, v6::BLOCK_GROUP_ITEM], &|w| {
        item_head(w, &v6::Seq { parent: v6::ROOT, id: (0, 13), left: v6::END, right: v6::END }, 0);
        w.sub(6, |w| {
            w.d.push(v6::ITEM_GROUP);
            w.id(2, layer);
        });
    });
    File { header, blocks }.bytes()
}

#[cfg(test)]
mod tests;
