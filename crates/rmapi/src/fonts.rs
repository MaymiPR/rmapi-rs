//! The fonts typed text is laid out and drawn with.
//!
//! The reMarkable sets typed text in reMarkable Sans and titles in reMarkable Serif, fonts of its notes app that
//! cannot be shipped. Noto Sans and EB Garamond (both SIL Open Font License, in `assets/fonts` with their licences) have nearly the same
//! widths at the tablet's sizes, so lines break where they break on the tablet (measured by rMObsidian on a Paper
//! Pro Move with software 3.29). Letters are drawn as outlines, so a PDF looks the same in every viewer and needs
//! no font of its own; any language these fonts cover is drawn, not only Western European.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use ttf_parser::{Face as TtfFace, GlyphId, OutlineBuilder};

/// A face of the shipped fonts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Face {
    /// Noto Sans: body text and lists.
    Sans,
    /// Noto Sans Italic.
    SansItalic,
    /// Noto Sans SemiBold: second subheadings.
    SansSemiBold,
    /// Noto Sans Bold.
    SansBold,
    /// Noto Sans Bold Italic.
    SansBoldItalic,
    /// EB Garamond: titles and first subheadings.
    Serif,
    /// EB Garamond Italic.
    SerifItalic,
    /// EB Garamond Bold.
    SerifBold,
}

const FILES: [(Face, &[u8]); 8] = [
    (Face::Sans, include_bytes!("../assets/fonts/NotoSans-Regular.ttf")),
    (Face::SansItalic, include_bytes!("../assets/fonts/NotoSans-Italic.ttf")),
    (Face::SansSemiBold, include_bytes!("../assets/fonts/NotoSans-SemiBold.ttf")),
    (Face::SansBold, include_bytes!("../assets/fonts/NotoSans-Bold.ttf")),
    (Face::SansBoldItalic, include_bytes!("../assets/fonts/NotoSans-BoldItalic.ttf")),
    (Face::Serif, include_bytes!("../assets/fonts/EBGaramond-Regular.ttf")),
    (Face::SerifItalic, include_bytes!("../assets/fonts/EBGaramond-Italic.ttf")),
    (Face::SerifBold, include_bytes!("../assets/fonts/EBGaramond-Bold.ttf")),
];

impl Face {
    /// This face made bold (inline bold in a paragraph).
    pub fn bold(self) -> Face {
        match self {
            Face::Sans | Face::SansSemiBold | Face::SansBold => Face::SansBold,
            Face::SansItalic | Face::SansBoldItalic => Face::SansBoldItalic,
            Face::Serif | Face::SerifItalic | Face::SerifBold => Face::SerifBold,
        }
    }

    /// This face made italic. Bold serif italic is not shipped; it stays bold.
    pub fn italic(self) -> Face {
        match self {
            Face::Sans | Face::SansItalic => Face::SansItalic,
            Face::SansSemiBold | Face::SansBold | Face::SansBoldItalic => Face::SansBoldItalic,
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

/// The face and glyph that draw `c`: this face, else Noto Sans, else a question mark.
fn glyph(face: Face, c: char) -> (&'static TtfFace<'static>, GlyphId) {
    let all = faces();
    let f = &all[&face];
    if let Some(g) = f.glyph_index(c) {
        return (f, g);
    }
    let sans = &all[&Face::Sans];
    if let Some(g) = sans.glyph_index(c) {
        return (sans, g);
    }
    (f, f.glyph_index('?').unwrap_or(GlyphId(0)))
}

/// Whether this face or its Noto Sans fallback has a letter for `c`.
pub fn has(face: Face, c: char) -> bool {
    let all = faces();
    all[&face].glyph_index(c).is_some() || all[&Face::Sans].glyph_index(c).is_some()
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
        // Noto Sans: "n" is 0.618 em wide
        assert_eq!(advance(Face::Sans, 'n', 1000.0), 618.0);
        assert!(advance(Face::SansBold, 'n', 30.0) > advance(Face::Sans, 'n', 30.0));
        assert!(width(Face::Serif, "Title", 66.0) > 100.0);
        // letters outside Western European ones are drawn too
        for c in ['ж', 'λ', 'ő', '€'] {
            assert!(!outline(Face::Sans, c).0.is_empty(), "{c}");
        }
        assert!(outline(Face::Sans, ' ').0.is_empty());
        let (a, upm) = outline(Face::SerifItalic, 'a');
        assert!(a.contains(" c\n") && a.ends_with("h\n") && upm == 1000.0);
        // a letter no font has becomes a question mark of the same face
        assert_eq!(advance(Face::Sans, '\u{10FFFD}', 1000.0), advance(Face::Sans, '?', 1000.0));
    }
}
