//! The fonts typed text is laid out and drawn with.
//!
//! The reMarkable sets typed text in reMarkable Sans and titles in reMarkable Serif, fonts of its notes app that
//! cannot be shipped. IBM Plex Sans and Noto Serif (both SIL Open Font License, in `assets/fonts` with their
//! licences) stand in for them, chosen by measuring the tablet's own PDF export (a Paper Pro Move, software 3.29.1):
//! Plex Sans has the tablet's x-height and cap height at the tablet's sizes, and its letters are within a few
//! percent of the tablet's widths; Noto Serif has the nearest x-height of the free serifs measured. Letters these
//! faces lack come from Noto Sans. Letters are drawn as outlines, so a PDF looks the same in every viewer and needs
//! no font of its own; any language these fonts cover is drawn, not only Western European.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use ttf_parser::{Face as TtfFace, GlyphId, OutlineBuilder};

/// A face of the shipped fonts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Face {
    /// IBM Plex Sans: body text and lists.
    Sans,
    /// IBM Plex Sans Italic.
    SansItalic,
    /// IBM Plex Sans SemiBold.
    SansSemiBold,
    /// IBM Plex Sans Bold.
    SansBold,
    /// IBM Plex Sans Bold Italic.
    SansBoldItalic,
    /// Noto Serif: titles and first subheadings.
    Serif,
    /// Noto Serif Italic.
    SerifItalic,
    /// Noto Serif Bold.
    SerifBold,
    /// IBM Plex Sans Medium: second subheadings.
    SansMedium,
}

const FILES: [(Face, &[u8]); 9] = [
    (Face::Sans, include_bytes!("../assets/fonts/IBMPlexSans-Regular.ttf")),
    (Face::SansItalic, include_bytes!("../assets/fonts/IBMPlexSans-Italic.ttf")),
    (Face::SansSemiBold, include_bytes!("../assets/fonts/IBMPlexSans-SemiBold.ttf")),
    (Face::SansBold, include_bytes!("../assets/fonts/IBMPlexSans-Bold.ttf")),
    (Face::SansBoldItalic, include_bytes!("../assets/fonts/IBMPlexSans-BoldItalic.ttf")),
    (Face::Serif, include_bytes!("../assets/fonts/NotoSerif-Regular.ttf")),
    (Face::SerifItalic, include_bytes!("../assets/fonts/NotoSerif-Italic.ttf")),
    (Face::SerifBold, include_bytes!("../assets/fonts/NotoSerif-Bold.ttf")),
    (Face::SansMedium, include_bytes!("../assets/fonts/IBMPlexSans-Medium.ttf")),
];

/// Noto Sans, for letters the faces above lack.
const FALLBACK: &[u8] = include_bytes!("../assets/fonts/NotoSans-Regular.ttf");

impl Face {
    /// This face made bold (inline bold in a paragraph).
    pub fn bold(self) -> Face {
        match self {
            Face::Sans | Face::SansMedium | Face::SansSemiBold | Face::SansBold => Face::SansBold,
            Face::SansItalic | Face::SansBoldItalic => Face::SansBoldItalic,
            Face::Serif | Face::SerifItalic | Face::SerifBold => Face::SerifBold,
        }
    }

    /// This face made italic. Bold serif italic is not shipped; it stays bold.
    pub fn italic(self) -> Face {
        match self {
            Face::Sans | Face::SansItalic => Face::SansItalic,
            Face::SansMedium | Face::SansSemiBold | Face::SansBold | Face::SansBoldItalic => Face::SansBoldItalic,
            Face::Serif | Face::SerifItalic => Face::SerifItalic,
            Face::SerifBold => Face::SerifBold,
        }
    }
}

fn faces() -> &'static HashMap<Face, TtfFace<'static>> {
    static FACES: OnceLock<HashMap<Face, TtfFace<'static>>> = OnceLock::new();
    FACES.get_or_init(|| {
        FILES.iter().map(|(f, data)| (*f, TtfFace::parse(data, 0).expect("a font in assets/fonts is broken"))).collect()
    })
}

fn fallback() -> &'static TtfFace<'static> {
    static FALLBACK_FACE: OnceLock<TtfFace<'static>> = OnceLock::new();
    FALLBACK_FACE.get_or_init(|| TtfFace::parse(FALLBACK, 0).expect("a font in assets/fonts is broken"))
}

/// The face and glyph that draw `c`: this face, else IBM Plex Sans, else Noto Sans, else a question mark.
fn glyph(face: Face, c: char) -> (&'static TtfFace<'static>, GlyphId) {
    let all = faces();
    let f = &all[&face];
    for font in [f, &all[&Face::Sans], fallback()] {
        if let Some(g) = font.glyph_index(c) {
            return (font, g);
        }
    }
    (f, f.glyph_index('?').unwrap_or(GlyphId(0)))
}

/// Whether this face or its fallbacks have a letter for `c`.
pub fn has(face: Face, c: char) -> bool {
    let all = faces();
    [&all[&face], &all[&Face::Sans], fallback()].iter().any(|f| f.glyph_index(c).is_some())
}

/// How far `c` moves the pen at `size` (in the units `size` is in).
pub fn advance(face: Face, c: char, size: f32) -> f32 {
    if c == '\t' {
        return advance(face, ' ', size) * 4.0;
    }
    let (f, g) = glyph(face, c);
    f.glyph_hor_advance(g).unwrap_or(0) as f32 * size / f.units_per_em() as f32
}

/// How far `text` moves the pen at `size`.
pub fn width(face: Face, text: &str, size: f32) -> f32 {
    text.chars().map(|c| advance(face, c, size)).sum()
}

/// Writes pdf path operators in font units, quadratic curves turned into cubic ones.
struct PdfPath {
    out: String,
    at: (f32, f32),
}

impl OutlineBuilder for PdfPath {
    fn move_to(&mut self, x: f32, y: f32) {
        self.out.push_str(&format!("{x} {y} m\n"));
        self.at = (x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.out.push_str(&format!("{x} {y} l\n"));
        self.at = (x, y);
    }
    fn quad_to(&mut self, qx: f32, qy: f32, x: f32, y: f32) {
        let (x0, y0) = self.at;
        let c1 = (x0 + 2.0 / 3.0 * (qx - x0), y0 + 2.0 / 3.0 * (qy - y0));
        let c2 = (x + 2.0 / 3.0 * (qx - x), y + 2.0 / 3.0 * (qy - y));
        self.out.push_str(&format!("{:.1} {:.1} {:.1} {:.1} {x} {y} c\n", c1.0, c1.1, c2.0, c2.1));
        self.at = (x, y);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.out.push_str(&format!("{x1} {y1} {x2} {y2} {x} {y} c\n"));
        self.at = (x, y);
    }
    fn close(&mut self) {
        self.out.push_str("h\n");
    }
}

/// The outline of `c` as pdf path operators in font units (y up), and the font's units per em. Empty for a space.
pub fn outline(face: Face, c: char) -> (Arc<str>, f32) {
    type Cache = HashMap<(Face, char), (Arc<str>, f32)>;
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(hit) = cache.lock().ok().and_then(|map| map.get(&(face, c)).cloned()) {
        return hit;
    }
    let (f, g) = glyph(face, c);
    let mut path = PdfPath { out: String::new(), at: (0.0, 0.0) };
    f.outline_glyph(g, &mut path);
    let hit: (Arc<str>, f32) = (path.out.into(), f.units_per_em() as f32);
    if let Ok(mut map) = cache.lock() {
        map.insert((face, c), hit.clone());
    }
    hit
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fonts_load_and_measure() {
        // IBM Plex Sans: "n" is 0.568 em wide
        assert_eq!(advance(Face::Sans, 'n', 1000.0), 568.0);
        assert!(advance(Face::SansMedium, 'n', 30.0) > advance(Face::Sans, 'n', 30.0));
        assert!(advance(Face::SansBold, 'n', 30.0) > advance(Face::Sans, 'n', 30.0));
        assert!(width(Face::Serif, "Title", 66.0) > 100.0);
        // letters outside Western European ones are drawn too
        for c in ['ж', 'λ', 'ő', '€'] {
            assert!(!outline(Face::Sans, c).0.is_empty(), "{c}");
        }
        assert!(outline(Face::Sans, ' ').0.is_empty());
        // a letter IBM Plex Sans lacks comes from Noto Sans
        assert!(!outline(Face::Sans, '\u{180}').0.is_empty() && has(Face::Serif, '\u{180}'));
        let (a, upm) = outline(Face::SerifItalic, 'a');
        assert!(a.contains(" c\n") && a.ends_with("h\n") && upm == 1000.0);
        // a letter no font has becomes a question mark of the same face
        assert_eq!(advance(Face::Sans, '\u{10FFFD}', 1000.0), advance(Face::Sans, '?', 1000.0));
    }
}
