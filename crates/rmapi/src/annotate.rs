//! A PDF of a document with its annotations drawn in: the pages of its PDF (or blank pages for a notebook) in the
//! order the tablet shows them, with strokes, highlights and typed text on top.
//!
//! Pages are read from `.content` (`cPages` on current firmware, the `pages` list before), so a document without a
//! `.pagedata` file works. A stroke in the margin beyond the PDF page enlarges the page instead of being cut off.

use std::collections::HashMap;

use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};

use crate::document::Content;
use crate::error::{Error, Result};
use crate::lines::{self, HEIGHT, Page as Lines, TEXT_LINE_HEIGHT, WIDTH, tool};

/// The page size of a notebook, in points: the tablet's page at 226 dpi, as the Go rmapi made it.
const NOTEBOOK_PAGE: (f64, f64) = (445.0, 594.0);
/// Tablet units to points on a PDF page: 226 dpi to 72.
const PDF_SCALE: f64 = 72.0 / 226.0;
/// Typed text size, in the tablet's units.
const TEXT_SIZE: f64 = 34.0;

/// What to draw and which pages to keep.
#[derive(Debug, Clone, Copy, Default)]
pub struct Options {
    /// Number the pages.
    pub page_numbers: bool,
    /// Keep notebook pages without annotations, and the PDF's outline.
    pub all_pages: bool,
    /// Draw the annotations on blank pages instead of the PDF.
    pub annotations_only: bool,
}

/// The files of a document, by name (`<id>.pdf`, `<id>/<page>.rm`, ...).
pub type Files = HashMap<String, Vec<u8>>;

/// Renders document `id` from its files.
pub fn render(id: &str, content: Option<&Content>, files: &Files, o: &Options) -> Result<Vec<u8>> {
    let file_type = content.map(|c| c.file_type()).unwrap_or("notebook");
    let pdf = files.get(&format!("{id}.pdf"));
    if file_type == "epub" && pdf.is_none() {
        return Err(Error::Invalid("only pdf and notebooks supported".into()));
    }
    let pages = page_list(id, content, files, pdf.is_some());
    if pages.is_empty() {
        return Err(Error::Invalid("the document has no pages".into()));
    }

    let (mut doc, source) = match pdf {
        Some(data) => {
            let mut d = Document::load_mem(data).map_err(|e| Error::Format(format!("the document's PDF: {e}")))?;
            if d.is_encrypted() {
                d.decrypt("").map_err(|e| Error::Format(format!("the document's PDF is encrypted: {e}")))?;
            }
            let pages = d.get_pages().into_values().collect::<Vec<_>>();
            (d, pages)
        }
        None => (Document::with_version("1.5"), Vec::new()),
    };
    let originals: HashMap<ObjectId, Dictionary> =
        source.iter().map(|&s| Ok((s, flattened(&doc, s)?))).collect::<Result<_>>()?;
    let pages_root = doc.new_object_id();
    let font = doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica", "Encoding" => "WinAnsiEncoding",
    });
    let gs = |a: f32| dictionary! {"Type" => "ExtGState", "CA" => a, "ca" => a};
    let gs_stroke = doc.add_object(gs(0.5));
    let gs_fill = doc.add_object(gs(0.3));

    let mut kids = Vec::new();
    let mut used = std::collections::HashSet::new();
    let mut last_size = if source.is_empty() { NOTEBOOK_PAGE } else { (612.0, 792.0) };
    for (n, (page_id, redirect)) in pages.iter().enumerate() {
        let data = files.get(&format!("{id}/{page_id}.rm"));
        let lines = match data.map(|d| lines::parse(d)) {
            Some(Ok(l)) => Some(l),
            Some(Err(e)) => {
                log::warn!("page {}: {e}; drawn without its annotations", n + 1);
                None
            }
            None => None,
        };
        if lines.is_none() && !o.all_pages && source.is_empty() {
            continue;
        }
        let src = redirect.and_then(|r| source.get(r).copied());
        let page = match src {
            Some(s) => {
                let mut dict = originals[&s].clone();
                if o.annotations_only {
                    let mut blank = Dictionary::new();
                    for k in [b"MediaBox".as_slice(), b"CropBox"] {
                        if let Ok(v) = dict.get(k) {
                            blank.set(k, v.clone());
                        }
                    }
                    blank.set("Type", "Page");
                    blank.set("Resources", Dictionary::new());
                    dict = blank;
                }
                if used.insert(s) && !o.annotations_only {
                    *doc.get_object_mut(s).map_err(pdf_error)? = Object::Dictionary(dict);
                    s
                } else {
                    doc.add_object(dict)
                }
            }
            None => {
                let (w, h) = last_size;
                doc.add_object(dictionary! {
                    "Type" => "Page", "MediaBox" => vec![0.into(), 0.into(), w.into(), h.into()],
                    "Resources" => Dictionary::new(),
                })
            }
        };
        let (llx, lly, w, h) = page_box(&doc, page)?;
        last_size = (w, h);
        let pdf_backed = src.is_some();
        let v6 = lines.as_ref().is_some_and(|l| l.version == 6);
        let t = if v6 && pdf_backed {
            Transform { scale: PDF_SCALE, x0: llx + w / 2.0, top: lly + h }
        } else {
            let scale = if h / w < 1.33 { w / WIDTH } else { h / HEIGHT };
            Transform { scale, x0: llx + WIDTH / 2.0 * scale, top: lly + h }
        };
        let mut ops = String::new();
        let mut bounds = Bounds::new();
        if let Some(l) = &lines {
            draw(&mut ops, &mut bounds, l, &t);
        }
        if o.page_numbers {
            ops.push_str(&format!(
                "BT /RmF1 8 Tf {:.2} {:.2} Td ({}) Tj ET\n",
                llx + w - 20.0,
                lly + 10.0,
                kids.len() + 1
            ));
        }
        grow_box(&mut doc, page, &bounds, (llx, lly, w, h))?;
        add_overlay(&mut doc, page, ops, font, gs_stroke, gs_fill)?;
        doc.get_dictionary_mut(page).map_err(pdf_error)?.set("Parent", pages_root);
        kids.push(Object::Reference(page));
    }
    if kids.is_empty() {
        return Err(Error::Invalid("the document has no annotated pages (use -a for every page)".into()));
    }
    let count = kids.len() as i64;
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
    let mut out = Vec::new();
    doc.save_to(&mut out).map_err(|e| Error::Format(format!("writing the PDF: {e}")))?;
    Ok(out)
}

fn pdf_error(e: lopdf::Error) -> Error {
    Error::Format(format!("the document's PDF: {e}"))
}

/// The pages in reading order: `(page id, PDF page index)`.
fn page_list(id: &str, content: Option<&Content>, files: &Files, has_pdf: bool) -> Vec<(String, Option<usize>)> {
    let pages = content.map(|c| c.pages()).unwrap_or_default();
    if !pages.is_empty() {
        let legacy = content.is_some_and(|c| c.format_version() < 2) && pages.iter().all(|p| p.redirect.is_none());
        return pages
            .into_iter()
            .enumerate()
            .map(|(i, p)| {
                let r =
                    p.redirect.and_then(|r| usize::try_from(r).ok()).or(if legacy && has_pdf { Some(i) } else { None });
                (p.id, r)
            })
            .collect();
    }
    // No page list: the `.rm` files in name order, then the PDF's pages.
    let prefix = format!("{id}/");
    let mut ids: Vec<String> = files
        .keys()
        .filter_map(|k| k.strip_prefix(&prefix)?.strip_suffix(".rm").filter(|s| !s.contains('/')).map(str::to_string))
        .collect();
    ids.sort();
    ids.into_iter().enumerate().map(|(i, p)| (p, has_pdf.then_some(i))).collect()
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

/// `(llx, lly, width, height)` of what a viewer shows of the page: its crop box, else its media box.
fn page_box(doc: &Document, page: ObjectId) -> Result<(f64, f64, f64, f64)> {
    let d = doc.get_dictionary(page).map_err(pdf_error)?;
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
        return Ok((0.0, 0.0, 612.0, 792.0));
    }
    Ok((r[0], r[1], w, h))
}

/// Tablet units to PDF points.
struct Transform {
    scale: f64,
    /// Where `x = 0` (the page's center line) lands.
    x0: f64,
    /// Where `y = 0` (the top) lands.
    top: f64,
}

impl Transform {
    fn at(&self, x: f64, y: f64) -> (f64, f64) {
        (self.x0 + x * self.scale, self.top - y * self.scale)
    }
}

struct Bounds([f64; 4]);

impl Bounds {
    fn new() -> Bounds {
        Bounds([f64::MAX, f64::MAX, f64::MIN, f64::MIN])
    }
    fn add(&mut self, x: f64, y: f64, pad: f64) {
        let b = &mut self.0;
        b[0] = b[0].min(x - pad);
        b[1] = b[1].min(y - pad);
        b[2] = b[2].max(x + pad);
        b[3] = b[3].max(y + pad);
    }
}

fn draw(ops: &mut String, bounds: &mut Bounds, l: &Lines, t: &Transform) {
    use std::fmt::Write;
    for h in &l.highlights {
        let [r, g, b] = lines::color_rgb(h.color, h.rgba);
        let _ = writeln!(ops, "q /RmGsF gs {r:.3} {g:.3} {b:.3} rg");
        for &(x, y, w, hh) in &h.rects {
            let (x1, y1) = t.at(x, y + hh);
            let _ = writeln!(ops, "{x1:.2} {y1:.2} {:.2} {:.2} re f", w * t.scale, hh * t.scale);
            bounds.add(x1, y1, 0.0);
            bounds.add(x1 + w * t.scale, y1 + hh * t.scale, 0.0);
        }
        ops.push_str("Q\n");
    }
    for s in &l.strokes {
        if s.points.is_empty() || tool::is_eraser(s.tool) {
            continue;
        }
        let [r, g, b] = lines::color_rgb(s.color, s.rgba);
        let avg = s.points.iter().map(|p| p.width).sum::<f64>() / s.points.len() as f64;
        let highlighter = tool::is_highlighter(s.tool);
        let width = match (l.version, highlighter) {
            (6, _) => avg * t.scale,
            (_, true) => 30.0 * t.scale,
            _ => s.thickness * 6.0 - 10.8,
        }
        .max(0.1);
        let style = if highlighter { "/RmGsS gs 0 J 1 j" } else { "1 J 1 j" };
        let _ = writeln!(ops, "q {style} {width:.2} w {r:.3} {g:.3} {b:.3} RG");
        for (i, p) in s.points.iter().enumerate() {
            let (x, y) = t.at(p.x, p.y);
            bounds.add(x, y, 0.0);
            let _ = writeln!(ops, "{x:.2} {y:.2} {}", if i == 0 { "m" } else { "l" });
        }
        if s.points.len() == 1 {
            let (x, y) = t.at(s.points[0].x, s.points[0].y);
            let _ = writeln!(ops, "{:.2} {y:.2} l", x + 0.01);
        }
        ops.push_str("S Q\n");
    }
    if let Some(text) = l.text.as_ref().filter(|t| !t.text.trim().is_empty()) {
        let size = TEXT_SIZE * t.scale;
        let _ = writeln!(ops, "q 0 g BT /RmF1 {size:.2} Tf");
        for (i, line) in text.text.split('\n').enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let (x, y) = t.at(text.x, text.y + i as f64 * TEXT_LINE_HEIGHT + TEXT_LINE_HEIGHT * 0.7);
            bounds.add(x, y, 0.0);
            let _ = writeln!(ops, "1 0 0 1 {x:.2} {y:.2} Tm ({}) Tj", pdf_text(line));
        }
        ops.push_str("ET Q\n");
    }
}

/// A PDF string literal body in WinAnsi: Latin-1 characters as they are, others as `?`.
fn pdf_text(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '(' | ')' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            ' '..='~' => out.push(c),
            '\u{a0}'..='\u{ff}' => out.push_str(&format!("\\{:03o}", c as u32)),
            '\t' => out.push(' '),
            _ => out.push('?'),
        }
    }
    out
}

/// Enlarges the page to hold annotations drawn beyond it (where the points of a stroke lie outside).
fn grow_box(doc: &mut Document, page: ObjectId, b: &Bounds, (llx, lly, w, h): (f64, f64, f64, f64)) -> Result<()> {
    let b = b.0;
    if b[0] > b[2] {
        return Ok(());
    }
    let (ux, uy) = (llx + w, lly + h);
    if b[0] >= llx && b[1] >= lly && b[2] <= ux && b[3] <= uy {
        return Ok(());
    }
    // A margin of a few points, for the width of the strokes at the edge.
    let m = 4.0;
    let r: Vec<Object> = [(b[0] - m).min(llx), (b[1] - m).min(lly), (b[2] + m).max(ux), (b[3] + m).max(uy)]
        .iter()
        .map(|v| Object::Real((v * 100.0).round() / 100.0))
        .collect();
    let d = doc.get_dictionary_mut(page).map_err(pdf_error)?;
    d.set("MediaBox", r.clone());
    if d.has(b"CropBox") {
        d.set("CropBox", r);
    }
    Ok(())
}

/// Puts the page's own content inside `q ... Q` and the annotations after it, and adds the resources they use.
fn add_overlay(
    doc: &mut Document,
    page: ObjectId,
    ops: String,
    font: ObjectId,
    gs_s: ObjectId,
    gs_f: ObjectId,
) -> Result<()> {
    let d = doc.get_dictionary(page).map_err(pdf_error)?.clone();
    let mut contents: Vec<Object> = match d.get(b"Contents") {
        Ok(Object::Array(a)) => a.clone(),
        Ok(Object::Reference(r)) => match doc.get_object(*r) {
            Ok(Object::Array(a)) => a.clone(),
            _ => vec![Object::Reference(*r)],
        },
        _ => Vec::new(),
    };
    let open = doc.add_object(Stream::new(Dictionary::new(), b"q\n".to_vec()));
    let close = doc.add_object(Stream::new(Dictionary::new(), format!("\nQ\n{ops}").into_bytes()));
    contents.insert(0, Object::Reference(open));
    contents.push(Object::Reference(close));

    let deref_dict = |o: Option<&Object>| -> Dictionary {
        match o {
            Some(Object::Dictionary(d)) => d.clone(),
            Some(Object::Reference(r)) => doc.get_dictionary(*r).cloned().unwrap_or_default(),
            _ => Dictionary::new(),
        }
    };
    let mut res = deref_dict(d.get(b"Resources").ok());
    let mut fonts = deref_dict(res.get(b"Font").ok());
    fonts.set("RmF1", font);
    let mut states = deref_dict(res.get(b"ExtGState").ok());
    states.set("RmGsS", gs_s);
    states.set("RmGsF", gs_f);
    res.set("Font", fonts);
    res.set("ExtGState", states);

    let page = doc.get_dictionary_mut(page).map_err(pdf_error)?;
    page.set("Contents", contents);
    page.set("Resources", res);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lines::tests::V6;

    fn content(json: &str) -> Content {
        Content::parse(json.as_bytes()).unwrap()
    }

    fn pages_of(pdf: &[u8]) -> Vec<(Vec<f32>, String)> {
        let d = Document::load_mem(pdf).unwrap();
        d.get_pages()
            .into_values()
            .map(|p| {
                let mb = d.get_dictionary(p).unwrap().get(b"MediaBox").unwrap().as_array().unwrap();
                let content = String::from_utf8_lossy(&d.get_page_content(p)).into_owned();
                (mb.iter().map(|v| v.as_float().unwrap()).collect(), content)
            })
            .collect()
    }

    #[test]
    fn a_pdf_with_strokes_in_page_order() {
        let pdf = crate::upload::tests::tiny_pdf(2);
        let c = content(
            r#"{"fileType":"pdf","formatVersion":2,"cPages":{"pages":[
            {"id":"p2","idx":{"timestamp":"1:1","value":"ba"},"redir":{"timestamp":"1:2","value":1}},
            {"id":"new","idx":{"timestamp":"1:3","value":"bb"}},
            {"id":"p1","idx":{"timestamp":"1:4","value":"bc"},"redir":{"timestamp":"1:5","value":0}}]}}"#,
        );
        let mut files = Files::new();
        files.insert("d.pdf".into(), pdf);
        files.insert("d/p2.rm".into(), V6::new().line((0, 11), (1, 2), 17, 7, &[(0.0, 0.0), (100.0, 100.0)]).bytes());
        // A stroke far left of the page, in the margin.
        files.insert("d/p1.rm".into(), V6::new().line((0, 11), (1, 2), 15, 0, &[(-1500.0, 10.0)]).bytes());
        let out = render("d", Some(&c), &files, &Options { page_numbers: true, ..Default::default() }).unwrap();
        let pages = pages_of(&out);
        assert_eq!(pages.len(), 3);
        let (mb, ops) = &pages[0];
        assert_eq!(mb, &[0.0, 0.0, 612.0, 792.0]);
        assert!(ops.starts_with("q\n"), "the PDF's own content is wrapped");
        assert!(ops.contains("306.00 792.00 m"), "x = 0 is the page center, y = 0 the top: {ops}");
        assert!(ops.contains("0.850 0.030 0.030 RG"), "red");
        assert!(ops.contains("(1) Tj"), "page number");
        assert_eq!(pages[1].0, [0.0, 0.0, 612.0, 792.0], "an inserted page is blank, the size of the one before");
        assert!(pages[2].0[0] < -100.0, "the page grows to hold the margin stroke: {:?}", pages[2].0);
        assert!(pages[2].1.contains("(3) Tj"));
    }

    #[test]
    fn notebooks_skip_empty_pages_unless_asked() {
        let c = content(
            r#"{"fileType":"notebook","formatVersion":2,"cPages":{"pages":[
            {"id":"a","idx":{"timestamp":"1:1","value":"ba"}},{"id":"b","idx":{"timestamp":"1:2","value":"bb"}}]}}"#,
        );
        let mut files = Files::new();
        files.insert(
            "n/b.rm".into(),
            V6::new()
                .text(&[((1, 10), (0, 0), (0, 0), "Hello (x) \u{e9}\u{4e2d}")], -400.0, 100.0)
                .glyph("w", (0.0, 0.0, 10.0, 10.0), None)
                .bytes(),
        );
        let out = render("n", Some(&c), &files, &Options::default()).unwrap();
        let pages = pages_of(&out);
        assert_eq!(pages.len(), 1);
        assert_eq!(pages[0].0, [0.0, 0.0, 445.0, 594.0]);
        assert!(pages[0].1.contains(r"(Hello \(x\) \351?) Tj"), "{}", pages[0].1);
        assert!(pages[0].1.contains("re f"));
        let all = render("n", Some(&c), &files, &Options { all_pages: true, ..Default::default() }).unwrap();
        assert_eq!(pages_of(&all).len(), 2);
        assert!(render("n", Some(&c), &Files::new(), &Options::default()).is_err());
        let epub = content(r#"{"fileType":"epub"}"#);
        assert!(render("e", Some(&epub), &files, &Options::default()).is_err());
    }

    #[test]
    fn annotations_only_and_legacy_page_lists() {
        let mut files = Files::new();
        files.insert("d.pdf".into(), crate::upload::tests::tiny_pdf(2));
        files.insert("d/x.rm".into(), V6::new().line((0, 11), (1, 2), 17, 0, &[(0.0, 0.0)]).bytes());
        let c = content(r#"{"fileType":"pdf","pages":["x","y"]}"#);
        let out = render("d", Some(&c), &files, &Options { annotations_only: true, ..Default::default() }).unwrap();
        let pages = pages_of(&out);
        assert_eq!(pages.len(), 2);
        assert!(pages[0].1.contains(" m\n"));
        assert!(!pages[1].1.contains(" m\n"));
        assert_eq!(page_list("d", None, &files, true), [("x".to_string(), Some(0))]);
    }
}
