//! The fonts typed text is laid out and drawn with.
//!
//! The reMarkable sets typed text in reMarkable Sans and titles in reMarkable Serif, fonts of its notes app that
//! cannot be shipped. IBM Plex Sans and Noto Serif (both SIL Open Font License, in `assets/fonts` with their
//! licences) stand in for them, chosen by measuring the tablet's own PDF export (a Paper Pro Move, software 3.29.1):
//! Plex Sans has the tablet's x-height and cap height at the tablet's sizes, and its letters are within a few
//! percent of the tablet's widths; Noto Serif has the nearest x-height of the free serifs measured. Letters these
//! faces lack come from Noto Sans. Letters are drawn as outlines, so a PDF looks the same in every viewer and needs
//! no font of its own; any language these fonts cover is drawn, not only Western European.
//!
//! An owner who has their own copies of reMarkable Sans and reMarkable Serif Small can put them in a folder and
//! give it as [`Fonts::from_dir`]: typed text is then set in them, exactly as the tablet sets it. Nothing of
//! reMarkable's is part of this project.

use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::raw::TableProvider;
use skrifa::raw::tables::os2::SelectionFlags;
use skrifa::string::StringId;
use skrifa::{FontRef as TtfFace, GlyphId, MetadataProvider, Tag};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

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

/// Every face, in the order a folder's files are reported.
const ALL: [Face; 9] = [
    Face::Sans,
    Face::SansItalic,
    Face::SansMedium,
    Face::SansSemiBold,
    Face::SansBold,
    Face::SansBoldItalic,
    Face::Serif,
    Face::SerifItalic,
    Face::SerifBold,
];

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
        FILES.iter().map(|(f, data)| (*f, parse(data).expect("a font in assets/fonts is broken"))).collect()
    })
}

fn fallback() -> &'static TtfFace<'static> {
    static FALLBACK_FACE: OnceLock<TtfFace<'static>> = OnceLock::new();
    FALLBACK_FACE.get_or_init(|| parse(FALLBACK).expect("a font in assets/fonts is broken"))
}

/// The first font of a font file or collection.
fn parse(data: &[u8]) -> Option<TtfFace<'_>> {
    TtfFace::from_index(data, 0).ok()
}

/// The glyph for `c` in `f`, None when the font has none (glyph 0 is the font's "no glyph").
fn glyph_index(f: &TtfFace<'_>, c: char) -> Option<GlyphId> {
    f.charmap().map(c).filter(|g| g.to_u32() != 0)
}

/// How far glyph `g` moves the pen, in font units.
fn hor_advance(f: &TtfFace<'_>, g: GlyphId) -> f32 {
    f.glyph_metrics(Size::unscaled(), LocationRef::default()).advance_width(g).unwrap_or(0.0)
}

/// The font's units per em.
fn units_per_em(f: &TtfFace<'_>) -> f32 {
    f.head().map(|h| h.units_per_em()).unwrap_or(1000) as f32
}

/// Draws glyph `g` of `f` into `pen`, unhinted in font units.
fn draw(f: &TtfFace<'_>, g: GlyphId, pen: &mut impl OutlinePen) {
    if let Some(glyph) = f.outline_glyphs().get(g) {
        let _ = glyph.draw(DrawSettings::unhinted(Size::unscaled(), LocationRef::default()), pen);
    }
}

/// The face and glyph that draw `c`: this face, else IBM Plex Sans, else Noto Sans, else a question mark.
fn glyph(face: Face, c: char) -> (&'static TtfFace<'static>, GlyphId) {
    let all = faces();
    let f = &all[&face];
    for font in [f, &all[&Face::Sans], fallback()] {
        if let Some(g) = glyph_index(font, c) {
            return (font, g);
        }
    }
    (f, glyph_index(f, '?').unwrap_or(GlyphId::NOTDEF))
}

/// Whether this face or its fallbacks have a letter for `c`.
pub fn has(face: Face, c: char) -> bool {
    let all = faces();
    [&all[&face], &all[&Face::Sans], fallback()].iter().any(|f| glyph_index(f, c).is_some())
}

/// How far `c` moves the pen at `size` (in the units `size` is in).
pub fn advance(face: Face, c: char, size: f32) -> f32 {
    if c == '\t' {
        return advance(face, ' ', size) * 4.0;
    }
    let (f, g) = glyph(face, c);
    hor_advance(f, g) * size / units_per_em(f)
}

/// How far `text` moves the pen at `size`.
pub fn width(face: Face, text: &str, size: f32) -> f32 {
    text.chars().map(|c| advance(face, c, size)).sum()
}

/// The faces typed text is set in: the shipped free fonts, with any of the owner's own reMarkable fonts in their
/// place.
///
/// Typed text is laid out at the tablet's own sizes; each face has a scale it is drawn at. The shipped faces are
/// drawn at the size at which they are as wide as the tablet's (IBM Plex Sans 1.0125, its Medium 1.0139, Noto Serif
/// 0.92 times it), the owner's at the tablet's size.
pub struct Fonts {
    own: HashMap<Face, Arc<[u8]>>,
    found: Vec<(Face, PathBuf)>,
    /// tells two sets apart in the outline cache (0 is the free set)
    id: u64,
}

impl std::fmt::Debug for Fonts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Fonts").field("found", &self.found).finish()
    }
}

/// The most files a font folder is read for, and the largest file read.
const MOST_FILES: usize = 32;
const LARGEST_FILE: u64 = 20 << 20;

/// What a font file is, from its own names: its family, weight and slant. `None` when it is not one of reMarkable's
/// faces typed text uses.
fn face_of(f: &TtfFace<'_>, stem: &str) -> Option<(Face, u8)> {
    let squash = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
    let name = |id: StringId| f.localized_strings(id).english_or_first().map(|s| squash(&s.to_string()));
    let family = name(StringId::TYPOGRAPHIC_FAMILY_NAME).or_else(|| name(StringId::FAMILY_NAME));
    let (weight, italic) = match f.os2() {
        Ok(os2) => (os2.us_weight_class(), os2.fs_selection().contains(SelectionFlags::ITALIC)),
        Err(_) => (400, false),
    };
    // the family in the file's names, else the file's own name ("reMarkableSans-Medium.ttf")
    let (family, weight, italic) = match family.as_deref() {
        Some("remarkablesans" | "remarkableserifsmall" | "remarkableserif") => (family.unwrap(), weight, italic),
        _ => {
            let stem = stem.to_lowercase();
            let (fam, style) = stem.split_once('-')?;
            let weight = match style.trim_end_matches("italic") {
                "" | "regular" => 400,
                "medium" => 500,
                "semibold" => 600,
                "bold" => 700,
                _ => return None,
            };
            (squash(fam), weight, style.ends_with("italic"))
        }
    };
    // a Serif Small is preferred to a Serif: the tablet sets titles in Serif Small
    let (face, rank) = match (family.as_str(), weight, italic) {
        ("remarkablesans", 400, false) => (Face::Sans, 0),
        ("remarkablesans", 400, true) => (Face::SansItalic, 0),
        ("remarkablesans", 500, false) => (Face::SansMedium, 0),
        ("remarkablesans", 600, false) => (Face::SansSemiBold, 0),
        ("remarkablesans", 700, false) => (Face::SansBold, 0),
        ("remarkablesans", 700, true) => (Face::SansBoldItalic, 0),
        ("remarkableserifsmall", 400, false) => (Face::Serif, 0),
        ("remarkableserifsmall", 400, true) => (Face::SerifItalic, 0),
        ("remarkableserifsmall", 700, false) => (Face::SerifBold, 0),
        ("remarkableserif", 400, false) => (Face::Serif, 1),
        ("remarkableserif", 400, true) => (Face::SerifItalic, 1),
        ("remarkableserif", 700, false) => (Face::SerifBold, 1),
        _ => return None,
    };
    Some((face, rank))
}

impl Fonts {
    /// The shipped free fonts: what [`advance`], [`width`], [`outline`] and [`has`] use.
    pub fn free() -> &'static Fonts {
        static FREE: OnceLock<Fonts> = OnceLock::new();
        FREE.get_or_init(|| Fonts { own: HashMap::new(), found: Vec::new(), id: 0 })
    }

    /// The free fonts, with every face of reMarkable Sans and reMarkable Serif Small found in `dir` in their place.
    ///
    /// The folder holds the owner's own copies, as `.ttf`, `.otf` or `.ttc` files directly in it. A file is
    /// recognised by the family, weight and slant in its names (reMarkable Sans Regular, Italic, Medium, SemiBold,
    /// Bold and Bold Italic; reMarkable Serif Small, or else reMarkable Serif, Regular, Italic and Bold), else by its
    /// file name (`reMarkableSans-Medium.ttf`). Never fails: a missing folder, a subfolder, a link, a file of 20 MiB
    /// or more, a file that is not a font with outlines, and a font that is none of these faces are skipped and
    /// logged. At most 32 files are read, once.
    pub fn from_dir(dir: impl AsRef<Path>) -> Fonts {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let dir = dir.as_ref();
        let mut files: Vec<PathBuf> = match std::fs::read_dir(dir) {
            Ok(entries) => entries.flatten().map(|e| e.path()).collect(),
            Err(e) => {
                log::warn!("font folder {}: {e}", dir.display());
                Vec::new()
            }
        };
        files.sort();
        let mut best: HashMap<Face, (u8, Arc<[u8]>, PathBuf)> = HashMap::new();
        let mut read = 0;
        for path in files {
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
            if !matches!(ext.as_str(), "ttf" | "otf" | "ttc") {
                continue;
            }
            let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
            if !meta.is_file() || meta.len() >= LARGEST_FILE {
                log::warn!("font folder: {} is skipped (a link, not a file, or too large)", path.display());
                continue;
            }
            if read == MOST_FILES {
                log::warn!("font folder {}: only the first {MOST_FILES} font files are read", dir.display());
                break;
            }
            read += 1;
            let Ok(data) = std::fs::read(&path) else { continue };
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            let has_outlines =
                |f: &TtfFace<'_>| [b"glyf", b"CFF ", b"CFF2"].iter().any(|t| f.table_data(Tag::new(t)).is_some());
            let face = match parse(&data) {
                Some(f) if has_outlines(&f) => face_of(&f, stem),
                _ => {
                    log::warn!("font folder: {} is not a font with outlines", path.display());
                    continue;
                }
            };
            let Some((face, rank)) = face else {
                log::info!("font folder: {} is not a face typed text uses", path.display());
                continue;
            };
            if best.get(&face).is_none_or(|(r, _, _)| rank < *r) {
                best.insert(face, (rank, data.into(), path));
            }
        }
        let mut found: Vec<(Face, PathBuf)> = best.iter().map(|(f, (_, _, p))| (*f, p.clone())).collect();
        found.sort_by_key(|(f, _)| ALL.iter().position(|a| a == f));
        let own = best.into_iter().map(|(f, (_, d, _))| (f, d)).collect();
        Fonts { own, found, id: NEXT.fetch_add(1, Ordering::Relaxed) }
    }

    /// The faces that came from the folder, and their files.
    pub fn found(&self) -> &[(Face, PathBuf)] {
        &self.found
    }

    /// The scale `face` is drawn at: 1 for the owner's own faces, the measured one for the shipped faces.
    pub fn scale(&self, face: Face) -> f32 {
        if self.own.contains_key(&face) {
            return 1.0;
        }
        match face {
            Face::Serif | Face::SerifItalic | Face::SerifBold => 0.92,
            Face::SansMedium => 36.5 / 36.0,
            _ => 32.4 / 32.0,
        }
    }

    /// Runs `f` with the font and glyph that draw `c` in `face`: the owner's face, else the shipped face, IBM Plex
    /// Sans, Noto Sans; else a question mark of the face.
    fn with_glyph<R>(&self, face: Face, c: char, f: impl FnOnce(&TtfFace<'_>, GlyphId) -> R) -> R {
        if let Some(font) = self.own.get(&face).and_then(|d| parse(&d[..]))
            && let Some(g) = glyph_index(&font, c)
        {
            return f(&font, g);
        }
        let (font, g) = glyph(face, c);
        f(font, g)
    }

    /// Whether `c` is drawn in `face` or a fallback.
    pub fn has(&self, face: Face, c: char) -> bool {
        self.own.get(&face).and_then(|d| parse(&d[..])).is_some_and(|f| glyph_index(&f, c).is_some()) || has(face, c)
    }

    /// How far `c` moves the pen at `size` (the size drawn at, after [`Fonts::scale`]).
    pub fn advance(&self, face: Face, c: char, size: f32) -> f32 {
        if self.id == 0 {
            return advance(face, c, size);
        }
        if c == '\t' {
            return self.advance(face, ' ', size) * 4.0;
        }
        self.with_glyph(face, c, |f, g| hor_advance(f, g) * size / units_per_em(f))
    }

    /// How far `text` moves the pen at `size`.
    pub fn width(&self, face: Face, text: &str, size: f32) -> f32 {
        text.chars().map(|c| self.advance(face, c, size)).sum()
    }

    /// The outline of `c` as pdf path operators in font units (y up), and the font's units per em.
    pub fn outline(&self, face: Face, c: char) -> (Arc<str>, f32) {
        if self.id == 0 {
            return outline(face, c);
        }
        type Cache = HashMap<(u64, Face, char), (Arc<str>, f32)>;
        static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
        let cache = CACHE.get_or_init(Default::default);
        if let Some(hit) = cache.lock().ok().and_then(|map| map.get(&(self.id, face, c)).cloned()) {
            return hit;
        }
        let hit = self.with_glyph(face, c, |f, g| {
            let mut path = PdfPath { out: String::new(), at: (0.0, 0.0) };
            draw(f, g, &mut path);
            let out: Arc<str> = path.out.into();
            (out, units_per_em(f))
        });
        if let Ok(mut map) = cache.lock() {
            map.insert((self.id, face, c), hit.clone());
        }
        hit
    }
}

/// Writes pdf path operators in font units, quadratic curves turned into cubic ones.
struct PdfPath {
    out: String,
    at: (f32, f32),
}

impl OutlinePen for PdfPath {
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
    draw(f, g, &mut path);
    let hit: (Arc<str>, f32) = (path.out.into(), units_per_em(f));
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

    fn shipped(face: Face) -> &'static [u8] {
        FILES.iter().find(|(f, _)| *f == face).unwrap().1
    }

    /// An owner's font folder, played by renamed copies of the shipped fonts (no reMarkable font is used).
    #[test]
    fn a_font_folder_puts_the_owners_faces_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let put = |name: &str, data: &[u8]| std::fs::write(dir.path().join(name), data).unwrap();
        put("reMarkableSans-Regular.ttf", shipped(Face::SansMedium));
        put("reMarkableSans-Medium.TTF", shipped(Face::SansBold));
        put("reMarkableSans-Bold.ttf", b"not a font");
        put("IBMPlexSans-Italic.ttf", shipped(Face::SansItalic));
        put("readme.txt", b"fonts");
        std::fs::create_dir(dir.path().join("reMarkableSerifSmall-Regular.ttf")).unwrap();
        std::fs::File::create(dir.path().join("reMarkableSans-SemiBold.ttf")).unwrap().set_len(LARGEST_FILE).unwrap();
        let own = Fonts::from_dir(dir.path());
        let found: Vec<(Face, String)> =
            own.found().iter().map(|(f, p)| (*f, p.file_name().unwrap().to_string_lossy().into_owned())).collect();
        assert_eq!(
            found,
            [
                (Face::Sans, "reMarkableSans-Regular.ttf".to_string()),
                (Face::SansMedium, "reMarkableSans-Medium.TTF".into())
            ],
            "a broken file, a font of another family, a folder and a file too large are skipped"
        );
        // the owner's faces at the tablet's size, the shipped ones at their own scale
        assert_eq!((own.scale(Face::Sans), own.scale(Face::SansMedium)), (1.0, 1.0));
        assert_eq!((own.scale(Face::Serif), Fonts::free().scale(Face::Sans)), (0.92, 32.4 / 32.0));
        // letters come from the owner's face: here the Medium file stands in for Regular
        assert_eq!(own.advance(Face::Sans, 'n', 1000.0), advance(Face::SansMedium, 'n', 1000.0));
        assert_eq!(own.outline(Face::Sans, 'a'), outline(Face::SansMedium, 'a'));
        // two sets never share outlines, and the free set is unchanged
        assert_eq!(Fonts::free().outline(Face::Sans, 'a'), outline(Face::Sans, 'a'));
        assert_ne!(own.outline(Face::Sans, 'a'), Fonts::free().outline(Face::Sans, 'a'));
        // a face the folder lacks, and a letter the owner's face lacks, come from the shipped fonts
        assert_eq!(own.advance(Face::Serif, 'n', 1000.0), advance(Face::Serif, 'n', 1000.0));
        assert!(!own.outline(Face::Sans, '\u{180}').0.is_empty() && own.has(Face::Sans, '\u{180}'));
        // no folder: the free fonts
        let none = Fonts::from_dir(dir.path().join("missing"));
        assert!(none.found().is_empty());
        assert_eq!(none.advance(Face::Sans, 'n', 1000.0), advance(Face::Sans, 'n', 1000.0));
    }
}
