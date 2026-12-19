//! Reading `.rm` pages (the `.lines` format) of versions 3, 5 and 6 into one model: what is drawn on a page.
//!
//! Every page comes out in device units of the paper it was written on (1404 x 1872 on the first two tablets), `x`
//! from the left edge and `y` from the top, bottom layer first. Version 6 pages (software 3.x) also carry typed text,
//! laid out as the tablet lays it out (see [`TextRun`]), the marks of its lists, the paper size the page states and
//! its authors. Strokes inside groups anchored to typed text are moved to the line they belong to.
//!
//! The typed text of a version 6 page is also written: [`set_markdown`] changes it to match Markdown the way the
//! tablet changes it, and [`page_with_markdown`] makes a new page holding it.
//!
//! Version 6 is a list of blocks of tagged fields. The reader skips a field it does not know and a block it can not
//! read, so a field a newer firmware adds does not break the page.

use crate::error::{Error, Result};
use crate::fonts::{Face, Fonts};
use crate::templates::Shape;

pub(crate) mod blocks;
mod text;
pub(crate) mod v6;

pub use text::{TextItem, TextValue, clock, delete_text_items, page_with_markdown, set_markdown, text_items};
pub use v6::{Id, sequence};

const HEADER_LEN: usize = 43;
const PREFIX: &[u8] = b"reMarkable .lines file, version=";

/// One sampled point of a stroke.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Point {
    /// From the left edge of the paper, in device units.
    pub x: f32,
    /// From the top of the paper, in device units.
    pub y: f32,
    /// The width of the stroke here.
    pub width: f32,
    /// How fast the pen moved, in the unit the pen models expect.
    pub speed: f32,
    /// An angle in radians: the tilt of the pen in v3 and v5 files; in v6 files the direction the stroke moves
    /// in, around the whole circle, which says nothing about how the pen is held.
    pub tilt: f32,
    /// The pressure, 0 to 1.
    pub pressure: f32,
}

/// A stroke.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    /// The pen, as the file numbers it (versions 5 and 6 number pens from 12; see `export`).
    pub brush: i32,
    /// The colour, as the tablet's palette numbers it.
    pub color: i32,
    /// The exact colour, which the colour tablets store for some pens.
    pub rgb: Option<[u8; 3]>,
    /// The opacity stored with that colour (0 to 255).
    pub alpha: Option<u8>,
    /// The stroke's id in the page's scene (author, counter), on pages of software 3.x.
    pub id: Option<(u8, u64)>,
    /// The thickness setting of the pen.
    pub scale: f32,
    /// The points, in the order they were drawn.
    pub points: Vec<Point>,
}

/// A rectangle of highlighted PDF text.
#[derive(Debug, Clone, PartialEq)]
pub struct Rect {
    /// The left edge.
    pub x: f32,
    /// The top edge.
    pub y: f32,
    /// The width.
    pub w: f32,
    /// The height.
    pub h: f32,
    /// The colour, as the tablet's palette numbers it.
    pub color: i32,
    /// The exact colour, which the colour tablets store.
    pub rgb: Option<[u8; 3]>,
}

/// A piece of typed text on one line, in one face; `y` is its baseline. Its letters follow each other by their
/// advance in that face (see [`crate::fonts`]).
#[derive(Debug, Clone, PartialEq)]
pub struct TextRun {
    /// Where the text starts.
    pub x: f32,
    /// Its baseline.
    pub y: f32,
    /// The font size, in device units.
    pub size: f32,
    /// The face.
    pub face: Face,
    /// The text.
    pub text: String,
}

/// What is drawn on a page, in device units, bottom layer first.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Page {
    /// The version of the file: 3, 5 or 6.
    pub version: u8,
    /// The paper size the page states (tablets other than the first two write it).
    pub size: Option<(f32, f32)>,
    /// The strokes, erasers included.
    pub lines: Vec<Line>,
    /// Highlighted PDF text.
    pub rects: Vec<Rect>,
    /// The words of each highlight, in the order of the page.
    pub highlights: Vec<String>,
    /// Typed text, laid out.
    pub text: Vec<TextRun>,
    /// The marks of typed text: bullets, check boxes, the line through a ticked item.
    pub shapes: Vec<Shape>,
    /// Who wrote on the page: the author numbers of the stroke ids, and the uuid each stands for.
    pub authors: Vec<(u16, String)>,
}

impl Page {
    /// Whether nothing is drawn on the page.
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty() && self.rects.is_empty() && self.text.is_empty() && self.shapes.is_empty()
    }

    /// The lowest point drawn: pages of software 3.x can be scrolled beyond the screen.
    pub fn bottom(&self) -> f64 {
        let ink = self.lines.iter().flat_map(|l| l.points.iter().map(|p| p.y));
        let text = self.text.iter().map(|t| t.y + t.size * 0.3);
        ink.chain(text).fold(0.0f32, f32::max) as f64
    }
}

/// The version of a `.rm` file, from its header.
pub fn version(data: &[u8]) -> Option<u8> {
    if data.len() < HEADER_LEN || !data.starts_with(PREFIX) {
        return None;
    }
    (data[PREFIX.len()] as char).to_digit(10).map(|v| v as u8)
}

/// Reads a `.rm` page of version 3, 5 or 6. A version this reader does not know is an [`Error::Format`].
pub fn parse(data: &[u8]) -> Result<Page> {
    parse_with(data, Fonts::free())
}

/// [`parse`], with typed text laid out in `fonts` (the owner's own reMarkable fonts, see [`Fonts::from_dir`]).
pub fn parse_with(data: &[u8], fonts: &Fonts) -> Result<Page> {
    match version(data) {
        Some(6) => v6::parse(data, fonts),
        Some(v @ (3 | 5)) => parse_v3(data, v),
        Some(v) => Err(Error::Format(format!("the .rm format version {v} is not known"))),
        None => Err(Error::Format("not a .rm lines file".into())),
    }
}

/// The typed text of a page as Markdown, the way rmObsidian writes page notes: `#` for the title, `##` and `###` for
/// the two subheadings, `-` for bullets, `- [ ]` and `- [x]` for check boxes, numbered items as the tablet numbers
/// them, a tab per list level, and `**bold**` and `*italic*`. None when the page has no typed text (pages before
/// version 6 have none). [`set_markdown`] writes it back.
pub fn markdown(data: &[u8]) -> Result<Option<String>> {
    match version(data) {
        Some(6) => v6::markdown(data),
        Some(3 | 5) => Ok(None),
        Some(v) => Err(Error::Format(format!("the .rm format version {v} is not known"))),
        None => Err(Error::Format("not a .rm lines file".into())),
    }
}

struct Cursor<'a> {
    d: &'a [u8],
    p: usize,
}

impl Cursor<'_> {
    fn bytes4(&mut self) -> Result<[u8; 4]> {
        let b = self.d.get(self.p..self.p + 4).ok_or_else(|| Error::Format("rm file truncated".into()))?;
        self.p += 4;
        Ok([b[0], b[1], b[2], b[3]])
    }
    fn i32(&mut self) -> Result<i32> {
        Ok(i32::from_le_bytes(self.bytes4()?))
    }
    fn f32(&mut self) -> Result<f32> {
        Ok(f32::from_le_bytes(self.bytes4()?))
    }
    fn count(&mut self, what: &str, item_size: usize) -> Result<usize> {
        let n = self.i32()?;
        // every item takes at least `item_size` bytes, so a count beyond the remaining data is corrupt
        if n < 0 || (n as usize).saturating_mul(item_size) > self.d.len() - self.p {
            return Err(Error::Format(format!("rm file: bad {what} count {n}")));
        }
        Ok(n as usize)
    }
}

/// Versions 3 and 5: layers of strokes, `x` already from the left edge.
fn parse_v3(data: &[u8], version: u8) -> Result<Page> {
    let mut c = Cursor { d: data, p: HEADER_LEN };
    let mut lines = Vec::new();
    let layers = c.count("layer", 4)?;
    for _ in 0..layers {
        let nlines = c.count("line", 20)?;
        for _ in 0..nlines {
            let brush = c.i32()?;
            let color = c.i32()?;
            let _padding = c.i32()?;
            let scale = c.f32()?;
            if version == 5 {
                let _unknown = c.f32()?;
            }
            let npoints = c.count("point", 24)?;
            let mut points = Vec::with_capacity(npoints);
            for _ in 0..npoints {
                let x = c.f32()?;
                let y = c.f32()?;
                let speed = c.f32()?;
                let tilt = c.f32()?;
                let width = c.f32()?;
                let pressure = c.f32()?;
                points.push(Point { x, y, width, speed, tilt, pressure });
            }
            lines.push(Line { brush, color, rgb: None, alpha: None, id: None, scale, points });
        }
    }
    Ok(Page { version, lines, ..Default::default() })
}

#[cfg(test)]
pub(crate) mod tests;
