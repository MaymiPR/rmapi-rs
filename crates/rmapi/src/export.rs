//! A PDF of a document with what was drawn on it: the pages of its PDF (or sheets for a notebook) in the order the
//! tablet shows them, with highlights, typed text and handwriting on top.
//!
//! Pages of every `.rm` version are read by [`crate::lines`]. Pens are drawn with models of the tablet's tools
//! (pressure, tilt, speed, graphite grain), typed text as the outlines of the letters with an invisible copy a viewer
//! can search. Notebook pages get their template: from the template files of a [`Templates`] when there is one, else
//! ruled from the name for lines, grids and dots. A page that can not be read is drawn without its ink.
//!
//! Pages are read from `.content` (`cPages` on current software, the `pages` list before), so a document without a
//! `.pagedata` file works. Ink beyond the edge of a page enlarges the page instead of being cut off.
//!
//! On a PDF page, software 3 (`.rm` version 6) places ink at a fixed 226 units per inch, whatever the size of the page
//! and of the tablet's screen: with scene coordinates `(x, y)`, x from the middle of the page and y down from its
//! top, a point lands at `(llx + w / 2 + x * 72 / 227, lly + h - y * 72 / 227)` on a page box `(llx, lly, w, h)`.
//! Checked against a Paper Pro Move's screen, which shows a 260 x 463 pt page across its 954 pixels, and the same
//! rule as the reMarkable 2 and Paper Pro use. Older pages, and landscape pages the tablet turns, are fitted to the
//! paper instead.

use crate::error::{Error, Result};
use crate::fonts::Fonts;
use crate::lines::{self, Line, Page, Point, TextRun};
use crate::templates::{Drawn, Seg, Shape, Templates};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// The paper of a tablet, in the units pages are drawn in, with the density of its screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Paper {
    /// The width, in device units.
    pub w: f64,
    /// The height, in device units.
    pub h: f64,
    /// Device units per inch.
    pub dpi: f64,
}

impl Paper {
    /// reMarkable 1 and 2; also what pages without a stated size are taken to be.
    pub const CLASSIC: Paper = Paper { w: 1404.0, h: 1872.0, dpi: 226.0 };

    /// The paper of `w` x `h` device units, with the density of the tablet that has it (Paper Pro: 1620 x 2160,
    /// Paper Pro Move: 954 x 1696; anything else is taken as 226 dpi).
    pub fn of(w: f64, h: f64) -> Paper {
        let dpi = match (w.min(h) as u32, w.max(h) as u32) {
            (1620, 2160) => 229.0, // Paper Pro
            (954, 1696) => 264.0,  // Paper Pro Move
            _ => 226.0,
        };
        Paper { w, h, dpi }
    }

    /// A size written as `954x1696`, at least 200 on each side.
    pub fn parse(v: &str) -> Option<Paper> {
        let (w, h) = v.trim().split_once(['x', 'X'])?;
        let (w, h) = (w.trim().parse::<f64>().ok()?, h.trim().parse::<f64>().ok()?);
        (w >= 200.0 && h >= 200.0).then(|| Paper::of(w, h))
    }

    /// Size in pdf points of a sheet as large as the tablet's screen.
    fn sheet(&self) -> (f64, f64) {
        (self.w / self.dpi * 72.0, self.h / self.dpi * 72.0)
    }
}

/// The files of a document that an export needs, read from their names (`<id>.content`, `<id>.pdf`,
/// `<id>/<page>.rm`, `<id>.pagedata`); other files are left out.
#[derive(Debug, Default, Clone)]
pub struct Archive {
    /// The document's PDF or EPUB.
    pub payload: Option<Vec<u8>>,
    /// `.pdf` or `.epub`, the extension of the payload.
    pub payload_ext: String,
    /// Page ids in document order, with the PDF page each one shows (None for inserted pages).
    pub pages: Vec<(String, Option<usize>)>,
    /// Page id to its `.rm` file.
    pub rm: HashMap<String, Vec<u8>>,
    /// Whether the document is in landscape.
    pub landscape: bool,
    /// Page id to its template name ("P Lines medium", "Blank" ...).
    pub templates: HashMap<String, String>,
    /// Old documents: one template name per page, in page order.
    pagedata: Vec<String>,
    /// The paper the document was laid out for, when its settings say.
    pub paper: Option<Paper>,
}

fn stem(name: &str) -> &str {
    let base = name.rsplit('/').next().unwrap_or(name);
    base.rsplit_once('.').map(|x| x.0).unwrap_or(base)
}

impl Archive {
    /// An archive of the files of a document, by name.
    pub fn from_files(files: &HashMap<String, Vec<u8>>) -> Archive {
        let mut names: Vec<&String> = files.keys().collect();
        // the .content first: it says which pages there are
        names.sort_by_key(|n| (!n.ends_with(".content"), n.as_str()));
        let mut a = Archive::default();
        for n in names {
            a.add_file(n, files[n].clone());
        }
        a.finish();
        a
    }

    /// A sync 1.0 document zip.
    pub fn from_zip(path: &Path) -> Result<Archive> {
        let mut zr = zip::ZipArchive::new(std::fs::File::open(path)?)?;
        let mut a = Archive::default();
        let mut left = crate::upload::MAX_UNZIPPED;
        for i in 0..zr.len() {
            let mut f = zr.by_index(i)?;
            let name = f.name().unwrap_or_default().to_string();
            if name.ends_with("-metadata.json") {
                continue;
            }
            let buf = crate::upload::read_entry(&mut f, &mut left)?;
            a.add_file(&name, buf);
        }
        a.finish();
        Ok(a)
    }

    /// Adds one file of the document; a file the export does not use is left out. Call [`Archive::finish`] after the
    /// last one.
    pub fn add_file(&mut self, name: &str, data: Vec<u8>) {
        if name.ends_with(".content") {
            self.read_content(&data);
        } else if name.ends_with(".pdf") || name.ends_with(".epub") {
            self.payload_ext = if name.ends_with(".pdf") { ".pdf".into() } else { ".epub".into() };
            self.payload = Some(data);
        } else if name.ends_with(".rm") {
            self.rm.insert(stem(name).to_string(), data);
        } else if name.ends_with(".pagedata") {
            self.pagedata = String::from_utf8_lossy(&data).lines().map(|l| l.trim().to_string()).collect();
        }
    }

    /// Without a list of pages in the `.content`, the `.rm` files are the pages: in the order of their names (very
    /// old notebooks number them), one to one with the pages of the PDF.
    pub fn finish(&mut self) {
        if self.pages.is_empty() {
            let mut ids: Vec<String> = self.rm.keys().cloned().collect();
            ids.sort_by_key(|k| (k.parse::<u32>().unwrap_or(u32::MAX), k.clone()));
            self.pages = ids.into_iter().enumerate().map(|(i, id)| (id, Some(i))).collect();
        }
    }

    fn read_content(&mut self, content: &[u8]) {
        let v: Value = serde_json::from_slice(content).unwrap_or(Value::Null);
        self.landscape = v.get("orientation").and_then(|o| o.as_str()) == Some("landscape");
        let side = |k: &str| v.get(k).and_then(|n| n.as_f64()).filter(|n| *n >= 200.0);
        if let (Some(w), Some(h)) = (side("customZoomPageWidth"), side("customZoomPageHeight")) {
            self.paper = Some(Paper::of(w, h));
        }
        if let Some(pages) = v.pointer("/cPages/pages").and_then(|p| p.as_array()) {
            // current format: page objects, `redir.value` is the page of the source pdf
            for p in pages {
                if p.get("deleted").is_some() {
                    continue;
                }
                if let Some(id) = p.get("id").and_then(|i| i.as_str()) {
                    if let Some(t) = p.pointer("/template/value").and_then(|t| t.as_str()) {
                        self.templates.insert(id.to_string(), t.to_string());
                    }
                    let redir = p.pointer("/redir/value").and_then(|r| r.as_u64()).map(|r| r as usize);
                    self.pages.push((id.to_string(), redir));
                }
            }
            // documents without redirections map pages one to one
            if self.pages.iter().all(|p| p.1.is_none()) {
                for (i, p) in self.pages.iter_mut().enumerate() {
                    p.1 = Some(i);
                }
            }
        } else if let Some(pages) = v.get("pages").and_then(|p| p.as_array()) {
            self.pages =
                pages.iter().filter_map(|p| p.as_str()).enumerate().map(|(i, id)| (id.to_string(), Some(i))).collect();
        }
    }

    /// Template of the page at `index`.
    fn template(&self, index: usize, id: &str) -> &str {
        self.templates.get(id).or_else(|| self.pagedata.get(index)).map(|s| s.as_str()).unwrap_or("")
    }
}

/// What to draw and which pages to keep.
#[derive(Debug, Clone, Copy, Default)]
pub struct Options {
    /// Number the pages.
    pub page_numbers: bool,
    /// Keep notebook pages without ink, and the PDF's outline.
    pub all_pages: bool,
    /// Draw on blank pages the size of the PDF's instead of on the PDF.
    pub annotations_only: bool,
    /// The paper of pages and documents that do not state theirs (the first two tablets' when None).
    pub paper: Option<Paper>,
}

fn pdf_error(e: lopdf::Error) -> Error {
    Error::Format(format!("the document's PDF: {e}"))
}

/// `(llx, lly, width, height)` of what a viewer shows of the page: its crop box, else its media box.
fn page_box(doc: &Document, page: ObjectId) -> (f64, f64, f64, f64) {
    let Ok(d) = doc.get_dictionary(page) else { return (0.0, 0.0, 612.0, 792.0) };
    let rect = |k: &[u8]| -> Option<[f64; 4]> {
        let o = d.get(k).ok()?;
        let (_, o) = doc.dereference(o).ok()?;
        let a = o.as_array().ok()?;
        let v: Vec<f64> = a.iter().filter_map(|x| doc.dereference(x).ok()?.1.as_float().ok().map(f64::from)).collect();
        (v.len() == 4).then(|| [v[0].min(v[2]), v[1].min(v[3]), v[0].max(v[2]), v[1].max(v[3])])
    };
    let r = rect(b"CropBox").or_else(|| rect(b"MediaBox")).unwrap_or([0.0, 0.0, 612.0, 792.0]);
    let (w, h) = (r[2] - r[0], r[3] - r[1]);
    if w <= 0.0 || h <= 0.0 {
        return (0.0, 0.0, 612.0, 792.0);
    }
    (r[0], r[1], w, h)
}

/// How a page is shown: its box as [`page_box`] gives it, and the quarter turns of its `/Rotate` (inherited from its
/// parents), clockwise, 0 to 3.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Shown {
    llx: f64,
    lly: f64,
    w: f64,
    h: f64,
    turns: u8,
}

impl Shown {
    fn of(doc: &Document, page: ObjectId) -> Shown {
        let (llx, lly, w, h) = page_box(doc, page);
        Shown { llx, lly, w, h, turns: rotation(doc, page) }
    }

    /// The width and height a viewer shows, in points.
    fn size(&self) -> (f64, f64) {
        if self.turns % 2 == 1 { (self.h, self.w) } else { (self.w, self.h) }
    }

    /// The matrix from the shown page (origin at its lower left, y up) to the page's own space, `a b c d e f`.
    fn matrix(&self) -> [f64; 6] {
        let (x, y, w, h) = (self.llx, self.lly, self.w, self.h);
        match self.turns {
            1 => [0.0, 1.0, -1.0, 0.0, x + w, y],
            2 => [-1.0, 0.0, 0.0, -1.0, x + w, y + h],
            3 => [0.0, -1.0, 1.0, 0.0, x, y + h],
            _ => [1.0, 0.0, 0.0, 1.0, x, y],
        }
    }

    /// `matrix` as a content stream operator.
    fn cm(&self) -> String {
        let m = self.matrix();
        format!("{} {} {} {} {:.2} {:.2} cm", m[0], m[1], m[2], m[3], m[4], m[5])
    }

    /// A point of the shown page in the page's own space.
    fn page_point(&self, x: f64, y: f64) -> (f64, f64) {
        let m = self.matrix();
        (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
    }

    /// A box of the shown page, `[x0, y0, x1, y1]`, in the page's own space.
    fn box_to_page(&self, b: [f64; 4]) -> [f64; 4] {
        let (a, c) = (self.page_point(b[0], b[1]), self.page_point(b[2], b[3]));
        [a.0.min(c.0), a.1.min(c.1), a.0.max(c.0), a.1.max(c.1)]
    }
}

/// The quarter turns of a page's `/Rotate`, inherited from its parents; a value that is not a multiple of 90 counts
/// as none, as viewers do.
fn rotation(doc: &Document, page: ObjectId) -> u8 {
    let mut at = Some(page);
    let mut guard = 0;
    while let Some(id) = at {
        let Ok(d) = doc.get_dictionary(id) else { break };
        if let Ok(v) = d.get(b"Rotate") {
            let deg = doc.dereference(v).ok().and_then(|(_, o)| o.as_i64().ok()).unwrap_or(0);
            return if deg % 90 == 0 { (deg / 90).rem_euclid(4) as u8 } else { 0 };
        }
        at = d.get(b"Parent").and_then(Object::as_reference).ok();
        guard += 1;
        if guard > 64 {
            break;
        }
    }
    0
}

/// A copy of page `id` with the attributes it inherits from its parents written into it.
fn flattened(doc: &Document, id: ObjectId) -> Result<Dictionary> {
    let mut dict = doc.get_dictionary(id).map_err(pdf_error)?.clone();
    let mut parent = dict.get(b"Parent").and_then(Object::as_reference).ok();
    let mut guard = 0;
    while let Some(p) = parent {
        let Ok(pd) = doc.get_dictionary(p) else { break };
        for key in [b"MediaBox".as_slice(), b"CropBox", b"Resources", b"Rotate"] {
            if !dict.has(key)
                && let Ok(v) = pd.get(key)
            {
                dict.set(key, v.clone());
            }
        }
        parent = pd.get(b"Parent").and_then(Object::as_reference).ok();
        guard += 1;
        if guard > 64 {
            break;
        }
    }
    if !dict.has(b"MediaBox") {
        dict.set("MediaBox", vec![0.into(), 0.into(), 612.into(), 792.into()]);
    }
    Ok(dict)
}

/// How device units land on a page of `w` x `h` points with origin (`ox`, `oy`).
///
/// A landscape page does not fit the portrait screen the right way up, so the tablet turns it a quarter
/// turn and the ink is written turned with it (upstream PR #483, issue #286).
struct Map {
    ox: f64,
    oy: f64,
    h: f64,
    scale: f64,
    turned: bool,
    /// height of the tablet's paper, for turned pages
    paper_h: f64,
}

impl Map {
    fn new(ox: f64, oy: f64, w: f64, h: f64, paper: Paper) -> Map {
        let turned = w > h;
        let scale = if turned {
            w / paper.h
        } else if h / w < paper.h / paper.w - 0.003 {
            w / paper.w
        } else {
            h / paper.h
        };
        Map { ox, oy, h, scale, turned, paper_h: paper.h }
    }
    fn at(&self, x: f64, y: f64) -> (f64, f64) {
        if self.turned {
            (self.ox + (self.paper_h - y) * self.scale, self.oy + self.h - x * self.scale)
        } else {
            (self.ox + x * self.scale, self.oy + self.h - y * self.scale)
        }
    }
}

type Rgb = (f64, f64, f64);

/// The tablet's palette, by colour id, as ARGB (software 3.29). Id 8 is black at a quarter strength, which
/// highlighters lay over the page instead of darkening it ([`lays_over`]); id 9 stands for the colour a stroke stores
/// with it.
const PALETTE: [u32; 17] = [
    0xFF00_0000,
    0xFF90_9090,
    0xFFFF_FFFF,
    0xFFFF_ED75,
    0xFFAC_FF85,
    0xFFF2_9EFF,
    0xFF30_4AE0,
    0xFFC2_3132,
    0x4000_0000,
    0xFF00_0000,
    0xFF91_DA71,
    0xFF74_D2E8,
    0xFFC0_7FD2,
    0xFFFA_E719,
    0xFFBE_EAFE,
    0xFFFF_C38C,
    0xFFC7_C7C6,
];

/// The colour id a highlighter is drawn in when it has none (0) or one the palette does not hold: the
/// highlighter's yellow.
const HIGHLIGHT_DEFAULT: usize = 3;

/// The exact colour stored with a stroke or a highlight, where it is the colour the tablet shows: for colour id 9,
/// the colour tablets' "any colour", and for an id the palette does not hold. With a colour of the palette the
/// stored value is not the colour: software 3.29 stores opaque black with a yellow (id 3) text highlight.
fn own_rgb(line: &Line) -> Option<[u8; 3]> {
    line.rgb.filter(|_| line.color == 9 || line.color < 0 || line.color as usize >= PALETTE.len())
}

/// The colour a stroke is drawn in: the one stored with it (colour id 9, which tablets use for every highlight),
/// else the tablet's palette. A highlighter of colour 0 is yellow, as on the tablet. A colour id beyond the palette
/// is black, as on the tablet, except for a highlighter, which stays yellow instead of hiding the page. Black at a
/// quarter strength (8) is, on a pen that writes, the grey it leaves on white.
fn pen_rgb(line: &Line, highlighter: bool) -> Rgb {
    let id = line.color.max(0) as usize;
    let argb = match own_rgb(line) {
        Some([r, g, b]) => return (r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0),
        None if highlighter && (id == 0 || id == 9 || id >= PALETTE.len()) => PALETTE[HIGHLIGHT_DEFAULT],
        None if id >= PALETTE.len() => PALETTE[0],
        None => PALETTE[id],
    };
    let a = (argb >> 24) as f64 / 255.0;
    let c = |shift: u32| ((argb >> shift) & 0xff) as f64 / 255.0;
    if highlighter && lays_over(line) {
        return (c(16), c(8), c(0));
    }
    // a colour of less than full strength, as it shows on white
    let on_white = |v: f64| v * a + (1.0 - a);
    (on_white(c(16)), on_white(c(8)), on_white(c(0)))
}

/// Whether a highlighter's colour is laid over the page at its own strength (the palette's black at a quarter, id 8),
/// as the tablet draws it, instead of darkening the page.
fn lays_over(line: &Line) -> bool {
    own_rgb(line).is_none() && line.color == 8
}

/// Mixes a colour towards white: `ink` 1 keeps it, 0 leaves `least` of it.
fn thin(c: Rgb, ink: f64, least: f64) -> Rgb {
    let k = (1.0 - ink.clamp(0.0, 1.0)) * (1.0 - least);
    (c.0 + (1.0 - c.0) * k, c.1 + (1.0 - c.1) * k, c.2 + (1.0 - c.2) * k)
}

/// The writing tools, by the numbers the tablets store (two generations of ids each).
#[derive(Clone, Copy, PartialEq, Debug)]
enum Tool {
    Brush,
    Pencil,
    Ballpoint,
    Marker,
    Fineliner,
    Highlighter,
    MechanicalPencil,
    Calligraphy,
    Shader,
    Eraser,
}

/// Whether a stroke of this pen is writing (not a highlighter, a shader or the eraser).
/// Whether a pen draws (the erasers do not).
pub fn is_writing(brush: i32) -> bool {
    !matches!(tool(brush), Tool::Highlighter | Tool::Shader | Tool::Eraser)
}

fn tool(brush: i32) -> Tool {
    match brush {
        0 | 12 => Tool::Brush,
        1 | 14 => Tool::Pencil,
        2 | 15 => Tool::Ballpoint,
        3 | 16 => Tool::Marker,
        5 | 18 => Tool::Highlighter,
        6 | 8 => Tool::Eraser,
        7 | 13 => Tool::MechanicalPencil,
        21 => Tool::Calligraphy,
        23 => Tool::Shader,
        _ => Tool::Fineliner,
    }
}

/// How a piece of a stroke is painted.
struct Paint {
    width: f64,
    color: Rgb,
    /// graphite grain, an index into [`GRAIN_COVER`]
    grain: Option<usize>,
}

/// The character of each tool, after the pen models of rmc (and maxio before it): a ballpoint gets
/// thicker and darker with pressure, a paintbrush thins out when it moves fast, and pencils leave graphite grain
/// instead of a solid line. The calligraphy pen and the marker are drawn at the width the tablet stores, which
/// already holds the pressure and the angle of the nib (compared with a Paper Pro Move's screen).
///
/// Those models narrow a stroke by the tilt of the pen. Only v3 and v5 files store a tilt (`tilted`): the angle a
/// v6 file stores is the direction the stroke moves in, and narrowing by it made pencil and paintbrush strokes
/// change width, or vanish, with the direction they were drawn in.
fn paint(t: Tool, line: &Line, p: &Point, tilted: bool, base: Rgb) -> Paint {
    if !tilted {
        return paint_v6(t, p, base);
    }
    let tilt = if tilted { p.tilt as f64 } else { 0.0 };
    let (w, pressure, speed) = (p.width as f64, p.pressure.clamp(0.0, 1.0) as f64, p.speed as f64);
    let scale = if line.scale > 0.0 { line.scale as f64 } else { 2.0 };
    let solid = |width: f64, color: Rgb| Paint { width, color, grain: None };
    match t {
        Tool::Ballpoint => {
            let ink = -0.1 * speed / 35.0 + 1.2 * pressure + 0.5;
            solid(0.5 + pressure + w - 0.5 * speed / 50.0, thin(base, ink, 0.76))
        }
        // the stored width is wider than the line a marker leaves, less so the harder it is pressed (measured on a
        // Paper Pro Move: 0.75 of it at half pressure, 0.9 pressed firmly)
        Tool::Marker => solid(w * (0.57 + 0.385 * pressure), base),
        // the stored width already holds the pressure and the angle of the nib (measured on a Paper Pro Move)
        Tool::Calligraphy => solid(w.max(0.6), base),
        Tool::Brush => {
            let ink = (pressure.powf(1.5) - 0.2 * speed / 50.0) * 1.5;
            // the stored width already carries most of the pressure: never much wider than that
            solid((0.7 * ((1.0 + 1.4 * pressure) * w - 0.5 * tilt - speed / 50.0)).min(w * 1.15), thin(base, ink, 0.25))
        }
        Tool::Pencil => {
            let width =
                0.7 * ((0.8 * scale + 0.5 * pressure) * w - 0.25 * tilt.max(0.0).powf(1.8) - 0.6 * speed / 50.0);
            let dark = (-0.1 * speed / 35.0 + pressure).clamp(0.0, 1.0) - 0.1;
            let grain = if dark < 0.35 {
                1
            } else if dark < 0.65 {
                2
            } else {
                3
            };
            Paint { width: width.min(scale * 10.0), color: base, grain: Some(grain) }
        }
        // a mechanical pencil leaves about a third of the graphite a ballpoint leaves ink (a Paper Pro Move's screen)
        Tool::MechanicalPencil => Paint { width: w.max(1.2), color: base, grain: Some(2) },
        _ => solid(w, base),
    }
}

/// The share of a graphite stroke's band that takes graphite, per grain level.
const GRAIN_COVER: [f64; 4] = [0.15, 0.3, 0.5, 0.72];

/// The grain level closest to a cover.
fn grain_for(cover: f64) -> usize {
    (0..GRAIN_COVER.len())
        .min_by(|a, b| (GRAIN_COVER[*a] - cover).abs().total_cmp(&(GRAIN_COVER[*b] - cover).abs()))
        .unwrap()
}

/// The pens of software 3 (`.rm` v6), as the tablet draws them in its own PDF export (a Paper Pro Move with
/// software 3.29.1, measured on strokes of known width and pressure). The stored width already holds what
/// pressure and nib do to a ballpoint, a fineliner and a calligraphy pen; the others are measured against it:
/// - a marker leaves 0.75 of the stored width, whatever the pressure;
/// - a pencil and a mechanical pencil leave a grainy band 0.875 of the stored width, of which about
///   1.3 * (pressure - 0.3) takes graphite (16% at pressure 0.42, 50% at 0.68);
/// - a paintbrush is solid ink 0.78 of the stored width from pressure 0.55, thinning to 0.5 of it at 0.45, and
///   below 0.41 leaves only specks.
fn paint_v6(t: Tool, p: &Point, base: Rgb) -> Paint {
    let (w, pressure) = (p.width as f64, p.pressure.clamp(0.0, 1.0) as f64);
    let solid = |width: f64| Paint { width, color: base, grain: None };
    let graphite = |width: f64| Paint { width, color: base, grain: Some(grain_for(1.3 * (pressure - 0.3))) };
    match t {
        Tool::Marker => solid(0.75 * w),
        Tool::Pencil | Tool::MechanicalPencil => graphite(0.875 * w),
        Tool::Brush if pressure < 0.41 => graphite(0.875 * w),
        Tool::Brush => solid(w * (2.6 * (pressure - 0.26)).clamp(0.3, 0.78)),
        _ => solid(w.max(0.6)),
    }
}

/// Smoothstep: 0 at `t` 0, 1 at `t` 1, flat at both ends.
fn smooth(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The share of pixels a threshold `t` (0 to 255) lets ink through in the tablet's one-octave grain noise, as
/// measured over the noise's own table (not pixel data); between the samples it is linear.
fn noise_cover(t: f64) -> f64 {
    const AT: [(f64, f64); 12] = [
        (0.0, 0.0),
        (25.0, 0.01),
        (35.0, 0.03),
        (50.0, 0.06),
        (75.0, 0.17),
        (100.0, 0.32),
        (125.0, 0.49),
        (150.0, 0.67),
        (175.0, 0.83),
        (200.0, 0.94),
        (225.0, 0.99),
        (255.0, 1.0),
    ];
    follow(&AT, t)
}

/// The value of the piecewise linear curve through `at` (sorted by x) at `x`, flat beyond its ends.
fn follow(at: &[(f64, f64)], x: f64) -> f64 {
    let i = at.iter().position(|(ax, _)| *ax >= x).unwrap_or(at.len());
    if i == 0 {
        return at[0].1;
    }
    if i == at.len() {
        return at[at.len() - 1].1;
    }
    let ((x0, y0), (x1, y1)) = (at[i - 1], at[i]);
    y0 + (y1 - y0) * (x - x0) / (x1 - x0)
}

/// The share of a stroke's band that a point of a software 3 stroke inks on the tablet's screen, 0 to 1. The
/// tablet's own PDF export draws every pen solid, so only [`svg_lines`] uses this, unless it is asked for the PDF's
/// look.
///
/// - The ballpoint (15) has an amount of ink, `a`, from 0 to 255: full when pressed from 0.7 and slowly (stored
///   speed below 5), never less than half as lightly touched (`0.5 + 0.5 * smooth(p / 0.7)` of it), and up to a
///   fifth less when moved fast (`205 / 255` of it from speed 30). Its grain lets ink through where the noise is
///   below `a` ([`noise_cover`]): half the band at the lightest touch, 95% when pressed but fast.
/// - The ballpoint of software 2 (2, and 24, drawn as it) is solid when pressed from 0.8; below, its stipple mask
///   drops about 8% of the band.
/// - The paintbrush (12) inks `smooth(p / 0.7)`, full from pressure 0.7, and moving fast takes up to 135 / 255 of
///   that away (from speed 30).
/// - The marker (16) inks fully below speed 3 and loses up to two fifths of it by speed 100. The marker of software 2
///   (3) drops about 8% of the band through its stipple mask when moved slowly (speed 10 at most) and pressed below
///   0.9.
/// - The shader (23) shades fully below speed 2 and loses a fifth of it from speed 10.
/// - The pencil (14) and the mechanical pencil (13) let ink through where their grain noise is below
///   `35 + 165 * p`: a fifth of the band at pressure 0.4, 83% at 0.7, all of it from about 0.95 ([`PENCIL_COVER`]).
///   A mechanical pencil stores pressures from 0.7, so it is always dense.
/// - The pencil of software 2 (1) draws through one of three masks by pressure: 14% of the band below 0.75, 50%
///   below 0.9, 66% above; its mechanical pencil (7) always through the densest.
fn screen_ink(brush: i32, p: &Point) -> f64 {
    let (pressure, speed) = (p.pressure.clamp(0.0, 1.0) as f64, p.speed.max(0.0) as f64);
    match brush {
        12 => {
            let touch = if pressure <= 0.7 { smooth(pressure / 0.7) } else { 1.0 };
            touch * (255.0 - 135.0 * smooth((speed - 5.0) / 25.0)) / 255.0
        }
        16 => 1.0 - 0.4 * smooth((speed - 3.0) / 97.0),
        23 => 1.0 - 0.2 * smooth((speed - 2.0) / 8.0),
        15 => {
            let touch = if pressure <= 0.7 { 0.5 + 0.5 * smooth(pressure / 0.7) } else { 1.0 };
            let pace = (255.0 - 50.0 * smooth((speed - 5.0) / 25.0)) / 255.0;
            noise_cover(255.0 * touch * pace)
        }
        2 | 24 if pressure < 0.8 => STIPPLE,
        3 if speed <= 10.0 && pressure < 0.9 => STIPPLE,
        13 | 14 => follow(&PENCIL_COVER, pressure),
        1 if pressure < 0.75 => 0.140,
        1 if pressure < 0.9 => 0.504,
        1 | 7 => 0.661,
        _ => 1.0,
    }
}

/// The share of pixels the stipple mask of the ballpoint and marker of software 2 inks (the mean of its four
/// variants, 91% to 94%).
const STIPPLE: f64 = 0.924;

/// The share of a software 3 pencil's band its grain inks on the tablet's screen, by pressure (from the noise's
/// distribution; the band's edges are sparser still).
const PENCIL_COVER: [(f64, f64); 11] = [
    (0.0, 0.0),
    (0.1, 0.0),
    (0.2, 0.02),
    (0.3, 0.07),
    (0.4, 0.21),
    (0.5, 0.40),
    (0.6, 0.64),
    (0.7, 0.83),
    (0.8, 0.94),
    (0.9, 0.99),
    (1.0, 1.0),
];

/// The share of the stored width a point of a stroke covers on the tablet's screen, for the pens whose
/// screen width differs from the PDF export's: the paintbrush (12) narrows to 0.7 of it between speeds 5 and 50,
/// whatever the pressure; a marker and a pencil (1, 3, 7, 13, 14, 16) cover all of it, their grain thinning
/// the ink ([`screen_ink`]), not the width. Others: `None`, the PDF export's width.
fn screen_width(brush: i32, p: &Point) -> Option<f64> {
    match brush {
        12 => Some(1.0 - 0.3 * smooth((p.speed as f64 - 5.0) / 45.0)),
        1 | 3 | 7 | 13 | 14 | 16 => Some(1.0),
        _ => None,
    }
}

/// Points painted with one setting, per tool: short runs follow pressure and tilt closely.
fn run_length(t: Tool) -> usize {
    match t {
        Tool::Ballpoint => 5,
        Tool::Marker => 3,
        // graphite follows the pressure closely (a mechanical pencil's grain does too, on software 3)
        Tool::Pencil | Tool::MechanicalPencil | Tool::Brush | Tool::Calligraphy => 2,
        _ => usize::MAX,
    }
}

fn stroke_ops(line: &Line, m: &Map, tilted: bool, s: &mut String) {
    let t = tool(line.brush);
    if line.points.is_empty() || t == Tool::Eraser {
        return;
    }
    let scale = m.scale;
    let path = |s: &mut String, pts: &[Point]| {
        for (i, p) in pts.iter().enumerate() {
            let (x, y) = m.at(p.x as f64, p.y as f64);
            s.push_str(&format!("{x:.2} {y:.2} {}\n", if i == 0 { "m" } else { "l" }));
        }
        if pts.len() == 1 {
            let (x, y) = m.at(pts[0].x as f64, pts[0].y as f64);
            s.push_str(&format!("{x:.2} {y:.2} l\n"));
        }
        s.push_str("S\n");
    };
    if matches!(t, Tool::Highlighter | Tool::Shader) {
        // see-through tools are one path: pieces would show darker where they overlap
        let (r, g, b) = pen_rgb(line, true);
        let mean = line.points.iter().map(|p| p.width as f64).sum::<f64>() / line.points.len() as f64;
        // a shader of a chosen colour stores its opacity with it (a Paper Pro Move draws 128 at half)
        let (gs, cap) = match (t, own_rgb(line).and(line.alpha)) {
            (Tool::Shader, Some(a)) => (format!("RmA{}", ((a as f64 / 255.0 * 16.0).round() as u8).clamp(1, 16)), 1),
            (Tool::Shader, None) => ("RmShade".to_string(), 1),
            _ if lays_over(line) => ("RmOver".to_string(), 0),
            _ => ("RmHighlight".to_string(), 0),
        };
        s.push_str(&format!("/{gs} gs {cap} J {r:.3} {g:.3} {b:.3} RG {:.2} w\n", mean.max(20.0) * scale));
        path(s, &line.points);
        s.push_str("1 J\n");
        return;
    }
    let base = pen_rgb(line, false);
    let first = &line.points[0];
    if line.points.iter().all(|p| (p.x - first.x).abs() < 0.05 && (p.y - first.y).abs() < 0.05) {
        // a tap of the pen: a line of no length is skipped by some pdf viewers, a filled dot is not
        let ink = paint(t, line, first, tilted, base);
        let r = (ink.width * scale).clamp(0.25, 30.0) / 2.0;
        let (x, y) = m.at(first.x as f64, first.y as f64);
        let k = r * 0.5523;
        let (cr, cg, cb) = ink.color;
        s.push_str(&format!(
            "/RmInk gs {cr:.3} {cg:.3} {cb:.3} rg\n{:.2} {y:.2} m\n{:.2} {:.2} {:.2} {:.2} {x:.2} {:.2} c\n{:.2} {:.2} {:.2} {:.2} {:.2} {y:.2} c\n{:.2} {:.2} {:.2} {:.2} {x:.2} {:.2} c\n{:.2} {:.2} {:.2} {:.2} {:.2} {y:.2} c\nf\n",
            x + r, x + r, y + k, x + k, y + r, y + r,
            x - k, y + r, x - r, y + k, x - r,
            x - r, y - k, x - k, y - r, y - r,
            x + k, y - r, x + r, y - k, x + r,
        ));
        return;
    }
    let step = run_length(t);
    let mut from = 0;
    s.push_str("/RmInk gs\n");
    while from < line.points.len() {
        // each run starts on the last point of the one before, so the stroke has no gaps
        let to = from.saturating_add(step).saturating_add(1).min(line.points.len());
        let ink = paint(t, line, &line.points[from], tilted, base);
        let width = (ink.width * scale).clamp(0.25, 30.0);
        let (r, g, b) = ink.color;
        match ink.grain {
            Some(level) => s.push_str(&format!("/RmPcs CS {r:.3} {g:.3} {b:.3} /RmG{level} SCN {width:.2} w\n")),
            None => s.push_str(&format!("/DeviceRGB CS {r:.3} {g:.3} {b:.3} SC {width:.2} w\n")),
        }
        path(s, &line.points[from..to]);
        if to == line.points.len() {
            break;
        }
        from = to - 1;
    }
}

/// Text for a pdf string in WinAnsi encoding; characters outside it become `?`.
fn win_ansi(text: &str) -> String {
    let mut out = String::from("<");
    for c in text.chars() {
        let b = match c {
            ' '..='~' | '\u{a0}'..='\u{ff}' => c as u32 as u8,
            '€' => 0x80,
            '…' => 0x85,
            '‘' => 0x91,
            '’' => 0x92,
            '“' => 0x93,
            '”' => 0x94,
            '•' => 0x95,
            '–' => 0x96,
            '—' => 0x97,
            '\t' => b' ',
            _ => b'?',
        };
        out.push_str(&format!("{b:02x}"));
    }
    out.push('>');
    out
}

/// Content stream operators drawing a page's highlights, typed text and ink.
fn draw_ops(page: &Page, m: &Map, fonts: &Fonts) -> String {
    let mut s = String::from("q 1 J 1 j\n");
    for r in &page.rects {
        let line = Line { brush: 5, color: r.color, rgb: r.rgb, alpha: None, id: None, scale: 0.0, points: vec![] };
        let (cr, cg, cb) = pen_rgb(&line, true);
        let gs = if lays_over(&line) { "RmOver" } else { "RmHighlight" };
        s.push_str(&format!("/{gs} gs {cr:.3} {cg:.3} {cb:.3} rg\n"));
        let corners = [(r.x, r.y), (r.x + r.w, r.y), (r.x + r.w, r.y + r.h), (r.x, r.y + r.h)];
        for (i, (x, y)) in corners.iter().enumerate() {
            let (x, y) = m.at(*x as f64, *y as f64);
            s.push_str(&format!("{x:.2} {y:.2} {}\n", if i == 0 { "m" } else { "l" }));
        }
        s.push_str("f\n");
    }
    if !page.shapes.is_empty() {
        s.push_str(&shape_ops(&page.shapes, m));
    }
    if !page.text.is_empty() {
        s.push_str(&text_ops(&page.text, m, fonts));
    }
    for line in &page.lines {
        stroke_ops(line, m, page.version < 6, &mut s);
    }
    s.push_str("Q\n");
    s
}

/// How dark a template's black is on the sheet: templates are a quiet background, as on the tablet.
const TEMPLATE_INK: f64 = 0.3;

/// A template drawn from the tablet's own `.template` file (see `templates`).
fn template_file_ops(d: &Drawn, scale: f64, page_h: f64) -> String {
    let soft = |(r, g, b): (f64, f64, f64)| {
        let f = |c: f64| 1.0 - TEMPLATE_INK * (1.0 - c);
        (f(r), f(g), f(b))
    };
    let pt = |x: f64, y: f64| (x * scale, page_h - y * scale);
    let mut s = String::from("q 1 J 1 j\n");
    for shape in &d.shapes {
        if let Some(c) = shape.stroke {
            let (r, g, b) = soft(c);
            s.push_str(&format!("{r:.3} {g:.3} {b:.3} RG {:.2} w\n", (shape.width * scale).max(0.25)));
        }
        if let Some(c) = shape.fill {
            let (r, g, b) = soft(c);
            s.push_str(&format!("{r:.3} {g:.3} {b:.3} rg\n"));
        }
        for seg in &shape.segs {
            match *seg {
                Seg::M(x, y) => {
                    let (x, y) = pt(x, y);
                    s.push_str(&format!("{x:.2} {y:.2} m\n"));
                }
                Seg::L(x, y) => {
                    let (x, y) = pt(x, y);
                    s.push_str(&format!("{x:.2} {y:.2} l\n"));
                }
                Seg::C(a, b, c, d, e, f) => {
                    let ((a, b), (c, d), (e, f)) = (pt(a, b), pt(c, d), pt(e, f));
                    s.push_str(&format!("{a:.2} {b:.2} {c:.2} {d:.2} {e:.2} {f:.2} c\n"));
                }
                Seg::Z => s.push_str("h\n"),
            }
        }
        s.push_str(match (shape.stroke.is_some(), shape.fill.is_some()) {
            (true, true) => "B\n",
            (false, true) => "f\n",
            _ => "S\n",
        });
    }
    if !d.labels.is_empty() {
        let g = 1.0 - TEMPLATE_INK;
        s.push_str(&format!("{g:.3} {g:.3} {g:.3} rg BT\n"));
        for l in &d.labels {
            let (x, y) = pt(l.x, l.y);
            s.push_str(&format!("/RmF0 {:.2} Tf 1 0 0 1 {x:.2} {y:.2} Tm {} Tj\n", l.size * scale, win_ansi(&l.text)));
        }
        s.push_str("ET\n");
    }
    s.push_str("Q\n");
    s
}

/// The background of a notebook page. A template file of the tablet's is used when there is one (see
/// `templates`); otherwise the families lines, margin, checklist, grid and dots are ruled from the name
/// ("P Lines medium", "P Grid small", "LS Dots S" ...), and anything else stays blank. `height` is the page's
/// height in device units, `screen_h` the screen's.
fn template_ops(
    templates: &Templates,
    name: &str,
    width: f64,
    screen_h: f64,
    height: f64,
    scale: f64,
    page_h: f64,
) -> String {
    if let Some(d) = templates.render(name, width, screen_h, height) {
        return template_file_ops(&d, scale, page_h);
    }
    let n = name.to_lowercase();
    let size = |small: f64, medium: f64, large: f64| {
        if n.contains("small") || n.ends_with(" s") {
            small
        } else if n.contains("large") || n.ends_with(" l") {
            large
        } else {
            medium
        }
    };
    let pt = |x: f64, y: f64| (x * scale, page_h - y * scale);
    let mut s = String::from("q 0.78 0.78 0.78 RG 0.78 0.78 0.78 rg 0.5 w\n");
    let hline = |s: &mut String, y: f64, x0: f64, x1: f64| {
        let (a, b) = (pt(x0, y), pt(x1, y));
        s.push_str(&format!("{:.2} {:.2} m {:.2} {:.2} l S\n", a.0, a.1, b.0, b.1));
    };
    let vline = |s: &mut String, x: f64| {
        let (a, b) = (pt(x, 0.0), pt(x, height));
        s.push_str(&format!("{:.2} {:.2} m {:.2} {:.2} l S\n", a.0, a.1, b.0, b.1));
    };
    let steps =
        |first: f64, pitch: f64, end: f64| (0..).map(move |i| first + i as f64 * pitch).take_while(move |v| *v < end);
    // rows and columns are laid on a square as wide as the screen is high, centred on the paper (the tablet's
    // template files of software 3.29)
    let origin = width / 2.0 - screen_h / 2.0;
    if n.contains("grid") {
        let (pitch, shift) = (size(52.0, 78.3, 104.0), size(-25.0, 0.0, -78.0));
        for y in steps(0.0, pitch, height) {
            hline(&mut s, y, 0.0, width);
        }
        let first = (origin + shift).rem_euclid(pitch);
        for x in steps(first, pitch, width) {
            vline(&mut s, x);
        }
    } else if n.contains("dots") {
        let pitch = size(39.0, 52.0, 78.0);
        let r = 1.6 * scale;
        for y in steps(pitch, pitch, height) {
            for x in steps(pitch, pitch, width) {
                let (px, py) = pt(x, y);
                s.push_str(&format!("{:.2} {:.2} {:.2} {:.2} re f\n", px - r / 2.0, py - r / 2.0, r, r));
            }
        }
    } else if n.contains("checklist") {
        let pitch = 94.0;
        for y in steps(234.0, pitch, height - 60.0) {
            hline(&mut s, y, 190.0, width - 100.0);
            let b = 40.0;
            let (x, top) = (110.0, y - b - 8.0);
            let (p0, p1) = (pt(x, top + b), pt(x + b, top));
            s.push_str(&format!("{:.2} {:.2} {:.2} {:.2} re S\n", p0.0, p0.1, p1.0 - p0.0, p1.1 - p0.1));
        }
    } else if n.contains("lines") || n.contains("lined") || n.contains("margin") {
        let margin = n.contains("margin");
        let pitch = size(52.0, 78.7, 97.0);
        // the first line: 160 on a paper up to 1000 wide, else where each template puts it
        let first = if width <= 1000.0 {
            160.0
        } else if margin {
            size(154.0, 177.8, 162.0)
        } else {
            size(0.0, 177.8, 162.0)
        };
        for y in steps(first, pitch, height) {
            hline(&mut s, y, 0.0, width);
        }
        if margin {
            vline(&mut s, origin + 478.0);
        }
    } else {
        if !n.is_empty() && n != "blank" {
            log::info!("page template {name:?} is not among the template files, the page stays blank");
        }
        return String::new();
    }
    s.push_str("Q\n");
    s
}

/// Shapes in device units (y down), in their own colours.
fn shape_ops(shapes: &[Shape], m: &Map) -> String {
    let mut s = String::from("q 1 J 1 j\n");
    for shape in shapes {
        if let Some((r, g, b)) = shape.stroke {
            s.push_str(&format!("{r:.3} {g:.3} {b:.3} RG {:.2} w\n", (shape.width * m.scale).max(0.25)));
        }
        if let Some((r, g, b)) = shape.fill {
            s.push_str(&format!("{r:.3} {g:.3} {b:.3} rg\n"));
        }
        for seg in &shape.segs {
            let at = |x: f64, y: f64| m.at(x, y);
            match *seg {
                Seg::M(x, y) => {
                    let (x, y) = at(x, y);
                    s.push_str(&format!("{x:.2} {y:.2} m\n"));
                }
                Seg::L(x, y) => {
                    let (x, y) = at(x, y);
                    s.push_str(&format!("{x:.2} {y:.2} l\n"));
                }
                Seg::C(a, b, c, d, e, f) => {
                    let ((a, b), (c, d), (e, f)) = (at(a, b), at(c, d), at(e, f));
                    s.push_str(&format!("{a:.2} {b:.2} {c:.2} {d:.2} {e:.2} {f:.2} c\n"));
                }
                Seg::Z => s.push_str("h\n"),
            }
        }
        s.push_str(match (shape.stroke.is_some(), shape.fill.is_some()) {
            (true, true) => "B\n",
            (false, true) => "f\n",
            _ => "S\n",
        });
    }
    s.push_str("Q\n");
    s
}

/// Typed text: every letter drawn as its outline, and the same text invisible on top, so a viewer can search and
/// select it (in the standard font, where letters outside Western European ones are `?`).
fn text_ops(runs: &[TextRun], m: &Map, fonts: &Fonts) -> String {
    let (r, g, b) = crate::lines::v6::TEXT_INK;
    let mut s = format!("q /RmInk gs {r:.3} {g:.3} {b:.3} rg\n");
    for t in runs {
        let mut x = t.x;
        for c in t.text.chars() {
            if !c.is_whitespace() {
                let (path, upm) = fonts.outline(t.face, c);
                if !path.is_empty() {
                    let (px, py) = m.at(x as f64, t.y as f64);
                    let k = t.size as f64 / upm as f64 * m.scale;
                    let matrix =
                        if m.turned { format!("0 {:.5} {:.5} 0", -k, k) } else { format!("{k:.5} 0 0 {k:.5}") };
                    s.push_str(&format!("q {matrix} {px:.2} {py:.2} cm\n{path}f\nQ\n"));
                }
            }
            x += fonts.advance(t.face, c, t.size);
        }
    }
    // the invisible copy, each run stretched to the width it is drawn at
    s.push_str("BT 3 Tr\n");
    for t in runs {
        let (x, y) = m.at(t.x as f64, t.y as f64);
        let size = t.size as f64 * m.scale;
        let drawn = fonts.width(t.face, &t.text, t.size) as f64 * m.scale;
        let standard: f64 = t.text.chars().map(|c| helvetica_width(c) as f64).sum::<f64>() / 1000.0 * size;
        let stretch = if standard > 0.0 { (drawn / standard * 100.0).clamp(10.0, 1000.0) } else { 100.0 };
        let matrix = if m.turned { "0 -1 1 0" } else { "1 0 0 1" };
        s.push_str(&format!("/RmF0 {size:.2} Tf {stretch:.1} Tz {matrix} {x:.2} {y:.2} Tm {} Tj\n", win_ansi(&t.text)));
    }
    s.push_str("ET\nQ\n");
    s
}

/// Helvetica advance widths for the printable ascii characters, in 1/1000 of the font size.
const HELVETICA: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556, 556, 556, 556, 556,
    556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833,
    722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 278, 278, 278, 469, 556, 333, 556, 556, 500, 556,
    556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334,
    260, 334, 584,
];

fn helvetica_width(c: char) -> u16 {
    if (' '..='~').contains(&c) { HELVETICA[c as usize - 32] } else { 556 }
}

fn fonts() -> Dictionary {
    let font = |base: &str| dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => base, "Encoding" => "WinAnsiEncoding" };
    dictionary! {
        "RmF0" => font("Helvetica"),
    }
}

fn ext_gstates() -> Dictionary {
    let mut d = dictionary! {
        "RmInk" => dictionary! { "Type" => "ExtGState", "CA" => 1.0, "ca" => 1.0 },
        // highlights and shading darken the page, as the tablet's own PDF export blends them (software 3.29.1): a
        // highlight shows its colour at full strength on white, and the text under it stays as dark as it was
        "RmHighlight" => dictionary! { "Type" => "ExtGState", "CA" => 1.0, "ca" => 1.0, "BM" => "Darken" },
        "RmShade" => dictionary! { "Type" => "ExtGState", "CA" => 0.25, "ca" => 0.25, "BM" => "Darken" },
        // the palette's black at a quarter, which a highlighter lays over the page
        "RmOver" => dictionary! { "Type" => "ExtGState", "CA" => 0.25, "ca" => 0.25 },
    };
    // opacities in sixteenths, for shaders that store their own
    for k in 1..=16 {
        let a = k as f32 / 16.0;
        d.set(format!("RmA{k}"), dictionary! { "Type" => "ExtGState", "CA" => a, "ca" => a, "BM" => "Darken" });
    }
    d
}

const GRAIN_TILE: i64 = 24;
const GRAIN_CELLS: usize = 64;

/// Graphite grain: a tile of random specks used as the "colour" of pencil strokes. It is a stencil,
/// so one tile serves every pencil colour. `cover` is the share of the tile that takes graphite.
fn grain_pattern(cover: f64, seed: u64) -> Stream {
    let mut state = seed;
    let mut hex = String::with_capacity(GRAIN_CELLS * GRAIN_CELLS / 4 + 1);
    for _ in 0..GRAIN_CELLS * GRAIN_CELLS / 4 {
        let mut nibble = 0u8;
        for _ in 0..4 {
            // xorshift; in an image mask a 0 bit is painted
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let painted = (state % 1000) as f64 / 1000.0 < cover;
            nibble = nibble << 1 | u8::from(!painted);
        }
        hex.push(char::from_digit(nibble as u32, 16).unwrap());
    }
    let content = format!(
        "q {GRAIN_TILE} 0 0 {GRAIN_TILE} 0 0 cm\nBI /IM true /W {GRAIN_CELLS} /H {GRAIN_CELLS} /BPC 1 /F /AHx ID\n{hex}>\nEI\nQ\n"
    );
    Stream::new(
        dictionary! {
            "Type" => "Pattern", "PatternType" => 1, "PaintType" => 2, "TilingType" => 1,
            "BBox" => vec![0.into(), 0.into(), GRAIN_TILE.into(), GRAIN_TILE.into()],
            "XStep" => GRAIN_TILE, "YStep" => GRAIN_TILE,
            "Resources" => Dictionary::new(),
        },
        content.into_bytes(),
    )
}

/// Everything the drawing operators refer to by name. The grain tiles are added to the document once.
fn drawing_resources(doc: &mut Document) -> Vec<(&'static str, Dictionary)> {
    let mut patterns = Dictionary::new();
    for (i, cover) in GRAIN_COVER.into_iter().enumerate() {
        let id = doc.add_object(grain_pattern(cover, 0x9E37_79B9_7F4A_7C15 ^ ((i as u64 + 1) * 7919)));
        patterns.set(format!("RmG{i}"), Object::Reference(id));
    }
    let pattern_space: Vec<Object> = vec![Object::Name(b"Pattern".to_vec()), Object::Name(b"DeviceRGB".to_vec())];
    vec![
        ("ExtGState", ext_gstates()),
        ("Font", fonts()),
        ("Pattern", patterns),
        ("ColorSpace", dictionary! { "RmPcs" => pattern_space }),
    ]
}

/// Makes the graphics states, fonts and grain available on a page, leaving shared (inherited)
/// resources untouched.
fn add_resources(doc: &mut Document, page: ObjectId, ours: &[(&'static str, Dictionary)]) -> Result<()> {
    // resolve the effective resources (own or inherited) into a private copy
    let mut res: Dictionary = {
        let mut id = page;
        let mut found = None;
        for _ in 0..32 {
            let d = doc.get_dictionary(id).map_err(pdf_error)?;
            match d.get(b"Resources") {
                Ok(Object::Dictionary(r)) => {
                    found = Some(r.clone());
                    break;
                }
                Ok(Object::Reference(r)) => {
                    found = doc.get_dictionary(*r).ok().cloned();
                    break;
                }
                _ => {}
            }
            match d.get(b"Parent").and_then(|p| p.as_reference()) {
                Ok(p) => id = p,
                Err(_) => break,
            }
        }
        found.unwrap_or_default()
    };
    for (key, ours) in ours {
        let mut d: Dictionary = match res.get(key.as_bytes()) {
            Ok(Object::Dictionary(d)) => d.clone(),
            Ok(Object::Reference(r)) => doc.get_dictionary(*r).ok().cloned().unwrap_or_default(),
            _ => Dictionary::new(),
        };
        for (k, v) in ours.iter() {
            d.set(k.clone(), v.clone());
        }
        res.set(*key, Object::Dictionary(d));
    }
    doc.get_dictionary_mut(page).map_err(pdf_error)?.set("Resources", Object::Dictionary(res));
    Ok(())
}

fn overlay(doc: &mut Document, page: ObjectId, ops: String, resources: &[(&'static str, Dictionary)]) -> Result<()> {
    add_resources(doc, page, resources)?;
    let existing: Vec<Object> = match doc.get_dictionary(page).map_err(pdf_error)?.get(b"Contents") {
        Ok(Object::Reference(r)) => match doc.get_object(*r) {
            Ok(Object::Array(a)) => a.clone(),
            _ => vec![Object::Reference(*r)],
        },
        Ok(Object::Array(a)) => a.clone(),
        _ => vec![],
    };
    // isolate whatever graphics state the page leaves behind
    let open = doc.add_object(Stream::new(Dictionary::new(), b"q\n".to_vec()));
    let ours = doc.add_object(Stream::new(Dictionary::new(), format!("\nQ\n{ops}").into_bytes()));
    let mut contents = vec![Object::Reference(open)];
    contents.extend(existing);
    contents.push(Object::Reference(ours));
    doc.get_dictionary_mut(page).map_err(pdf_error)?.set("Contents", Object::Array(contents));
    Ok(())
}

fn save(mut doc: Document) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    doc.save_to(&mut out).map_err(|e| Error::Format(format!("writing the PDF: {e}")))?;
    Ok(out)
}
/// One notebook page drawn on a sheet as large as the tablet's screen, with its template: the sheet's width and
/// height, and its PDF content stream, in points with y up. A page scrolled further down than the screen gets a
/// longer sheet. The stream names the resources of [`render`]'s pages (`/RmInk`, `/RmF0` ...).
pub fn sheet_ops(
    templates: &Templates,
    template: &str,
    paper: Paper,
    drawn: Option<&Page>,
    landscape: bool,
) -> (f64, f64, String) {
    let (w, h, ops, _) = sheet(templates, Fonts::free(), template, paper, drawn, landscape);
    (w, h, ops)
}

/// The paper of a page: what the page states, else what the document says, else the first two tablets'.
pub fn paper_of(page: Option<&Page>, document: Option<Paper>) -> Paper {
    match page.and_then(|p| p.size) {
        Some((w, h)) => Paper::of(w as f64, h as f64),
        None => document.unwrap_or(Paper::CLASSIC),
    }
}

/// [`sheet_ops`], with the map of device units to the sheet.
fn sheet(
    templates: &Templates,
    fonts: &Fonts,
    template: &str,
    paper: Paper,
    drawn: Option<&Page>,
    landscape: bool,
) -> (f64, f64, String, Map) {
    let (mut w, mut h) = paper.sheet();
    let mut ops;
    if landscape {
        (w, h) = (h, w);
        let m = Map::new(0.0, 0.0, w, h, paper);
        // the template lies in the turned view: the paper's long side across, as the tablet shows it
        let scale = w / paper.h;
        ops = template_ops(templates, template, paper.h, paper.w, paper.w, scale, h);
        if let Some(p) = drawn {
            ops.push_str(&draw_ops(p, &m, fonts));
        }
        (w, h, ops, m)
    } else {
        let scale = w / paper.w;
        let bottom = drawn.map(|p| p.bottom()).unwrap_or(0.0);
        let height = if bottom > paper.h + 1.0 { (bottom + 60.0).min(paper.h * 20.0) } else { paper.h };
        h = height * scale;
        ops = template_ops(templates, template, paper.w, paper.h, height, scale, h);
        let m = Map { ox: 0.0, oy: 0.0, h, scale, turned: false, paper_h: paper.h };
        if let Some(p) = drawn {
            ops.push_str(&draw_ops(p, &m, fonts));
        }
        (w, h, ops, m)
    }
}

/// The area the ink of a page covers on the PDF page, padded by the half width of the widest stroke.
fn ink_bounds(page: &Page, m: &Map, fonts: &Fonts) -> Option<[f64; 4]> {
    let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    let mut add = |x: f64, y: f64| {
        let (x, y) = m.at(x, y);
        b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
    };
    for l in page.lines.iter().filter(|l| is_writing(l.brush)) {
        for p in &l.points {
            add(p.x as f64, p.y as f64);
        }
    }
    for r in &page.rects {
        add(r.x as f64, r.y as f64);
        add((r.x + r.w) as f64, (r.y + r.h) as f64);
    }
    for t in &page.text {
        add(t.x as f64, (t.y - t.size) as f64);
        add((t.x + fonts.width(t.face, &t.text, t.size)) as f64, t.y as f64);
    }
    (b[0] <= b[2]).then_some(b)
}

/// Enlarges the page to hold ink drawn beyond it, with a margin of a few points for the width of the strokes.
fn grow_box(doc: &mut Document, page: ObjectId, ink: Option<[f64; 4]>, (llx, lly, w, h): (f64, f64, f64, f64)) {
    let Some(b) = ink else { return };
    let (ux, uy) = (llx + w, lly + h);
    if b[0] >= llx && b[1] >= lly && b[2] <= ux && b[3] <= uy {
        return;
    }
    let m = 4.0;
    let r: Vec<Object> = [(b[0] - m).min(llx), (b[1] - m).min(lly), (b[2] + m).max(ux), (b[3] + m).max(uy)]
        .iter()
        .map(|v| Object::Real((v * 100.0).round() / 100.0))
        .collect();
    if let Ok(d) = doc.get_dictionary_mut(page) {
        d.set("MediaBox", r.clone());
        if d.has(b"CropBox") {
            d.set("CropBox", r);
        }
    }
}

/// A page of the export, before it is added to the PDF.
struct Sheet {
    template: String,
    paper: Paper,
    /// the page of the PDF it shows
    target: Option<usize>,
    drawn: Option<Page>,
}

/// Renders a document to a PDF: its PDF with the ink on top, or a notebook of sheets as large as the screen of the
/// tablet each page was written on. An EPUB without a PDF is drawn like a notebook.
///
/// With [`Options::all_pages`] and a PDF that nothing was drawn on, the PDF comes back as it is.
pub fn render(a: &Archive, templates: &Templates, o: &Options) -> Result<Vec<u8>> {
    render_with(a, templates, Fonts::free(), o)
}

/// [`render`], with typed text set in `fonts` (the owner's own reMarkable fonts, see [`Fonts::from_dir`]).
pub fn render_with(a: &Archive, templates: &Templates, fonts: &Fonts, o: &Options) -> Result<Vec<u8>> {
    let pdf = a.payload.as_ref().filter(|_| a.payload_ext == ".pdf");
    let plain = o.all_pages && !o.page_numbers && !o.annotations_only;
    if let Some(data) = pdf.filter(|_| plain && a.rm.is_empty()) {
        // nothing drawn: the PDF as it is
        return Ok(data.clone());
    }
    // the paper of each page: what the page states, else the document's settings, else the options, else the
    // classic tablets'
    let fallback = a.paper.or(o.paper).unwrap_or(Paper::CLASSIC);
    let (mut unsupported, mut said) = (0, None);
    let mut sheets: Vec<Sheet> = Vec::new();
    for (i, (id, target)) in a.pages.iter().enumerate() {
        let drawn = match a.rm.get(id).map(|d| lines::parse_with(d, fonts)) {
            Some(Ok(p)) => Some(p),
            Some(Err(e)) => {
                if lines::version(&a.rm[id]).is_some_and(|v| !matches!(v, 3 | 5 | 6)) {
                    unsupported += 1;
                } else {
                    log::warn!("page {}: {e}; drawn without its ink", i + 1);
                }
                None
            }
            None => None,
        };
        let paper = drawn.as_ref().and_then(|p| p.size).map(|(w, h)| Paper::of(w as f64, h as f64)).unwrap_or(fallback);
        if drawn.is_some() && said != Some(paper) {
            log::debug!("page {}: paper {}x{}", i + 1, paper.w, paper.h);
            said = Some(paper);
        }
        sheets.push(Sheet { template: a.template(i, id).to_string(), paper, target: *target, drawn });
    }
    if unsupported > 0 {
        log::warn!("{unsupported} page(s) use an unknown .rm format and are exported without ink");
    }
    match pdf {
        Some(data) => pdf_with_ink(data, sheets, templates, fonts, a.landscape, o),
        None => {
            let kept: Vec<Sheet> = sheets.into_iter().filter(|s| o.all_pages || s.drawn.is_some()).collect();
            if kept.is_empty() {
                if unsupported > 0 {
                    return Err(Error::Format(
                        "this notebook uses an .rm format that can not be rendered to pdf yet".into(),
                    ));
                }
                if a.pages.is_empty() || o.all_pages {
                    return Err(Error::Invalid("the document has no pages".into()));
                }
                return Err(Error::Invalid("the document has no annotated pages (use -a for every page)".into()));
            }
            let mut doc = Document::with_version("1.5");
            let resources = drawing_resources(&mut doc);
            let kids = kept.iter().map(|s| new_sheet(&mut doc, templates, fonts, s, a.landscape, &resources)).collect();
            finish(doc, kids, o)
        }
    }
}

/// A new page for a notebook page or a page inserted into a PDF document.
fn new_sheet(
    doc: &mut Document,
    templates: &Templates,
    fonts: &Fonts,
    s: &Sheet,
    landscape: bool,
    resources: &[(&'static str, Dictionary)],
) -> ObjectId {
    let (w, h, ops, m) = sheet(templates, fonts, &s.template, s.paper, s.drawn.as_ref(), landscape);
    let content = doc.add_object(Stream::new(Dictionary::new(), ops.into_bytes()));
    let mut res = Dictionary::new();
    for (key, d) in resources {
        res.set(*key, Object::Dictionary(d.clone()));
    }
    let page = doc.add_object(dictionary! {
        "Type" => "Page",
        "MediaBox" => vec![0.into(), 0.into(), Object::Real(w), Object::Real(h)],
        "Resources" => res,
        "Contents" => content,
    });
    grow_box(doc, page, s.drawn.as_ref().and_then(|p| ink_bounds(p, &m, fonts)), (0.0, 0.0, w, h));
    page
}

/// The document's PDF, its pages in the order of the document, with the ink of each page on it.
fn pdf_with_ink(
    data: &[u8],
    sheets: Vec<Sheet>,
    templates: &Templates,
    fonts: &Fonts,
    landscape: bool,
    o: &Options,
) -> Result<Vec<u8>> {
    let mut doc = Document::load_mem(data).map_err(pdf_error)?;
    if doc.is_encrypted() {
        doc.decrypt("").map_err(|e| Error::Format(format!("the document's PDF is encrypted: {e}")))?;
    }
    let source: Vec<ObjectId> = doc.get_pages().into_values().collect();
    // a document of the PDF's own pages, nothing drawn and nothing to add: the PDF as it is
    let as_is = sheets.len() == source.len() && sheets.iter().enumerate().all(|(i, s)| s.target == Some(i));
    let plain = o.all_pages && !o.page_numbers && !o.annotations_only;
    if plain && as_is && sheets.iter().all(|s| s.drawn.is_none()) {
        return Ok(data.to_vec());
    }
    let originals: HashMap<ObjectId, Dictionary> =
        source.iter().map(|&s| Ok((s, flattened(&doc, s)?))).collect::<Result<_>>()?;
    let resources = drawing_resources(&mut doc);
    let mut kids = Vec::new();
    let mut used = HashSet::new();
    for s in &sheets {
        let Some(src) = s.target.and_then(|t| source.get(t).copied()) else {
            kids.push(new_sheet(&mut doc, templates, fonts, s, landscape, &resources));
            continue;
        };
        let mut dict = originals[&src].clone();
        if o.annotations_only {
            let mut blank = Dictionary::new();
            for k in [b"MediaBox".as_slice(), b"CropBox", b"Rotate"] {
                if let Ok(v) = dict.get(k) {
                    blank.set(k, v.clone());
                }
            }
            blank.set("Type", "Page");
            blank.set("Resources", Dictionary::new());
            dict = blank;
        }
        // a PDF page shown twice is copied
        let page = if used.insert(src) && !o.annotations_only {
            *doc.get_object_mut(src).map_err(pdf_error)? = Object::Dictionary(dict);
            src
        } else {
            doc.add_object(dict)
        };
        // the ink is drawn on the page as it is shown, turned by its /Rotate, and placed with a matrix
        let shown = Shown::of(&doc, page);
        let (w, h) = shown.size();
        let mut m = Map::new(0.0, 0.0, w, h, s.paper);
        if s.drawn.as_ref().is_some_and(|p| p.version == 6) && !m.turned {
            // software 3.x measures x from the middle of the PDF page and y from its top, at a fixed scale (see the
            // module docs); the reader counts x from the left of the paper, so its middle is the page's middle
            let f = crate::ink::Frame::pdf_page(w, h);
            m.scale = w / f.w;
            m.ox = -(f.x + s.paper.w / 2.0) * m.scale;
        }
        let ops = s.drawn.as_ref().map(|p| draw_ops(p, &m, fonts)).unwrap_or_default();
        let ops = if ops.is_empty() { ops } else { format!("q {}\n{ops}\nQ\n", shown.cm()) };
        overlay(&mut doc, page, ops, &resources)?;
        let ink = s.drawn.as_ref().and_then(|p| ink_bounds(p, &m, fonts)).map(|b| shown.box_to_page(b));
        grow_box(&mut doc, page, ink, (shown.llx, shown.lly, shown.w, shown.h));
        kids.push(page);
    }
    if kids.is_empty() {
        return Err(Error::Invalid("the document has no pages".into()));
    }
    finish(doc, kids, o)
}

/// The size in points of each page of a PDF, in page order: what a viewer shows of it (its crop box, else its media
/// box), turned by its `/Rotate`: a page of 612 x 792 points turned a quarter is 792 wide. With
/// [`crate::ink::Frame::pdf_page`], where each page lies in page units.
pub fn pdf_page_sizes(pdf: &[u8]) -> Result<Vec<(f64, f64)>> {
    let mut doc = Document::load_mem(pdf).map_err(pdf_error)?;
    if doc.is_encrypted() {
        doc.decrypt("").map_err(|e| Error::Format(format!("the PDF is encrypted: {e}")))?;
    }
    Ok(doc.get_pages().into_values().map(|p| Shown::of(&doc, p).size()).collect())
}

/// SVG elements drawing `lines`, in the units of their points, with the pen models of the PDF export, and pens as
/// light as the tablet's screen shows them ([`screen_ink`]) when `screen`. `tilted` says the points store the tilt of the pen (v3
/// and v5 pages), not the direction of the stroke.
/// A colour as `#rrggbb`.
fn svg_hex((r, g, b): Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", (r * 255.0).round() as u8, (g * 255.0).round() as u8, (b * 255.0).round() as u8)
}

/// The marks of typed text (bullets, check boxes, the line through a ticked item) as SVG paths, in the page's units
/// (y down), in their own colours.
pub(crate) fn svg_shapes(shapes: &[Shape]) -> String {
    let mut s = String::new();
    for shape in shapes {
        let mut d = String::new();
        for seg in &shape.segs {
            match *seg {
                Seg::M(x, y) => d.push_str(&format!("M{x:.2} {y:.2}")),
                Seg::L(x, y) => d.push_str(&format!("L{x:.2} {y:.2}")),
                Seg::C(a, b, c, e, f, g) => d.push_str(&format!("C{a:.2} {b:.2} {c:.2} {e:.2} {f:.2} {g:.2}")),
                Seg::Z => d.push('Z'),
            }
        }
        let fill = shape.fill.map_or("none".to_string(), svg_hex);
        let stroke = shape.stroke.map_or(String::new(), |c| {
            format!(
                " stroke=\"{}\" stroke-width=\"{:.2}\" stroke-linecap=\"round\" stroke-linejoin=\"round\"",
                svg_hex(c),
                shape.width
            )
        });
        s.push_str(&format!("<path d=\"{d}\" fill=\"{fill}\"{stroke}/>\n"));
    }
    s
}

/// Typed text as SVG, every letter drawn as its outline in `fonts`, as the PDF export draws it: each letter's
/// outline once in `defs`, then placed where the layout puts it. The text itself is not in the SVG, only the shapes
/// of its letters.
pub(crate) fn svg_text(runs: &[TextRun], fonts: &Fonts) -> String {
    let mut defs = String::new();
    let mut uses = String::new();
    let mut ids: HashMap<(crate::fonts::Face, char), Option<(usize, f32)>> = HashMap::new();
    for t in runs {
        let mut x = t.x;
        for c in t.text.chars() {
            if !c.is_whitespace() {
                let next = ids.len();
                let glyph = *ids.entry((t.face, c)).or_insert_with(|| {
                    let (path, upm) = fonts.outline(t.face, c);
                    let d = svg_path_of_pdf(&path);
                    if d.is_empty() || upm <= 0.0 {
                        return None;
                    }
                    defs.push_str(&format!("<path id=\"g{next}\" d=\"{d}\"/>\n"));
                    Some((next, upm))
                });
                if let Some((id, upm)) = glyph {
                    let k = t.size / upm;
                    uses.push_str(&format!(
                        "<use href=\"#g{id}\" transform=\"matrix({k:.5} 0 0 {:.5} {x:.2} {:.2})\"/>\n",
                        -k, t.y
                    ));
                }
            }
            x += fonts.advance(t.face, c, t.size);
        }
    }
    if uses.is_empty() {
        return String::new();
    }
    format!("<defs>\n{defs}</defs>\n<g fill=\"{}\">\n{uses}</g>\n", svg_hex(crate::lines::v6::TEXT_INK))
}

/// A path of pdf operators (`x y m`, `x y l`, `x1 y1 x2 y2 x y c`, `h`) as SVG path data; empty for anything else.
fn svg_path_of_pdf(ops: &str) -> String {
    let mut d = String::new();
    let mut nums: Vec<&str> = Vec::new();
    for tok in ops.split_whitespace() {
        let (op, want) = match tok {
            "m" => ('M', 2),
            "l" => ('L', 2),
            "c" => ('C', 6),
            "h" => ('Z', 0),
            n if n.parse::<f32>().is_ok() => {
                nums.push(n);
                continue;
            }
            _ => return String::new(),
        };
        if nums.len() != want {
            return String::new();
        }
        d.push(op);
        d.push_str(&nums.join(" "));
        nums.clear();
    }
    d
}

pub(crate) fn svg_lines(lines: &[Line], tilted: bool, screen: bool) -> String {
    let hex = |(r, g, b): Rgb| {
        format!("#{:02x}{:02x}{:02x}", (r * 255.0).round() as u8, (g * 255.0).round() as u8, (b * 255.0).round() as u8)
    };
    let path = |pts: &[Point]| {
        let mut d = String::new();
        for (i, p) in pts.iter().enumerate() {
            d.push_str(&format!("{}{:.1} {:.1}", if i == 0 { "M" } else { " L" }, p.x, p.y));
        }
        if pts.len() == 1 {
            d.push_str(&format!(" L{:.1} {:.1}", pts[0].x, pts[0].y));
        }
        d
    };
    let mut s = String::new();
    for line in lines {
        let t = tool(line.brush);
        if line.points.is_empty() || t == Tool::Eraser {
            continue;
        }
        if matches!(t, Tool::Highlighter | Tool::Shader) {
            let mean = line.points.iter().map(|p| p.width as f64).sum::<f64>() / line.points.len() as f64;
            // a shader is one path, so its shading follows the stroke's mean speed
            let pace = if tilted || !screen || t != Tool::Shader {
                1.0
            } else {
                line.points.iter().map(|p| screen_ink(line.brush, p)).sum::<f64>() / line.points.len() as f64
            };
            let over = t == Tool::Highlighter && lays_over(line);
            let opacity = pace
                * match (t, own_rgb(line).and(line.alpha)) {
                    (Tool::Shader, Some(a)) => a as f64 / 255.0,
                    (Tool::Shader, None) => 0.25,
                    _ if over => (PALETTE[8] >> 24) as f64 / 255.0,
                    _ => 1.0,
                };
            let cap = if t == Tool::Shader { "round" } else { "butt" };
            s.push_str(&format!(
                "<path d=\"{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{:.1}\" stroke-linecap=\"{cap}\" stroke-linejoin=\"round\" stroke-opacity=\"{opacity:.2}\"{}/>\n",
                path(&line.points),
                hex(pen_rgb(line, true)),
                mean.max(20.0),
                if over { "" } else { " style=\"mix-blend-mode:darken\"" }
            ));
            continue;
        }
        let base = pen_rgb(line, false);
        let step = run_length(t);
        let mut from = 0;
        while from < line.points.len() {
            let to = from.saturating_add(step).saturating_add(1).min(line.points.len());
            let ink = paint(t, line, &line.points[from], tilted, base);
            // graphite is drawn as a lighter solid line, as dark as its grain is dense; pens as light as the screen
            // shows them
            let at = &line.points[from];
            let (shown, screen) = if tilted || !screen {
                (1.0, None)
            } else {
                (screen_ink(line.brush, at), screen_width(line.brush, at))
            };
            // where the screen has its own width it has no grain either: the pen is a lighter solid line
            let (width, grain) = match screen {
                Some(k) => (k * at.width as f64, None),
                None => (ink.width, ink.grain),
            };
            let opacity = ((grain.map_or(1.0, |g| GRAIN_COVER[g]) * shown) * 1000.0).round() / 1000.0;
            s.push_str(&format!(
                "<path d=\"{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{:.2}\" stroke-linecap=\"round\" stroke-linejoin=\"round\"{}/>\n",
                path(&line.points[from..to]),
                hex(ink.color),
                width.clamp(0.8, 100.0),
                if opacity < 1.0 { format!(" stroke-opacity=\"{opacity}\"") } else { String::new() }
            ));
            if to == line.points.len() {
                break;
            }
            from = to - 1;
        }
    }
    s
}

/// Puts the pages in a new page tree, numbers them if asked, and writes the PDF.
fn finish(mut doc: Document, kids: Vec<ObjectId>, o: &Options) -> Result<Vec<u8>> {
    if o.page_numbers {
        for (n, &page) in kids.iter().enumerate() {
            // in the lower right corner of the page as it is shown
            let shown = Shown::of(&doc, page);
            let (w, _) = shown.size();
            let ops = format!("q {} 0 g BT /RmF0 8 Tf {:.2} 10.00 Td ({}) Tj ET Q\n", shown.cm(), w - 20.0, n + 1);
            let content = doc.add_object(Stream::new(Dictionary::new(), ops.into_bytes()));
            let d = doc.get_dictionary_mut(page).map_err(pdf_error)?;
            let mut contents = match d.get(b"Contents") {
                Ok(Object::Array(a)) => a.clone(),
                Ok(c) => vec![c.clone()],
                Err(_) => Vec::new(),
            };
            contents.push(Object::Reference(content));
            d.set("Contents", contents);
        }
    }
    let pages_root = doc.new_object_id();
    for &page in &kids {
        doc.get_dictionary_mut(page).map_err(pdf_error)?.set("Parent", pages_root);
    }
    let count = kids.len() as i64;
    let kids: Vec<Object> = kids.into_iter().map(Object::Reference).collect();
    doc.objects
        .insert(pages_root, Object::Dictionary(dictionary! {"Type" => "Pages", "Kids" => kids, "Count" => count}));
    let catalog_id = match doc.trailer.get(b"Root").and_then(Object::as_reference) {
        Ok(id) => id,
        Err(_) => {
            let id = doc.add_object(dictionary! {"Type" => "Catalog"});
            doc.trailer.set("Root", id);
            id
        }
    };
    let catalog = doc.get_dictionary_mut(catalog_id).map_err(pdf_error)?;
    catalog.set("Pages", pages_root);
    for key in [b"PageLabels".as_slice(), b"StructTreeRoot", b"AcroForm"] {
        catalog.remove(key);
    }
    if !o.all_pages {
        catalog.remove(b"Outlines");
    }
    doc.prune_objects();
    doc.compress();
    save(doc)
}

#[cfg(test)]
mod tests;
