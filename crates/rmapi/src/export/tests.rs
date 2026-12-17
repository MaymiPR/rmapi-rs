use super::*;
use crate::lines::tests::V6;

/// Renders as rmfakecloud-rs does: every page, no template files.
fn render_pdf(a: &Archive) -> Result<Vec<u8>> {
    render(a, &Templates::none(), &Options { all_pages: true, ..Default::default() })
}

/// A PDF of one notebook sheet.
fn sheet_pdf(template: &str, paper: Paper, page: Page) -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let resources = drawing_resources(&mut doc);
    let s = Sheet { template: template.into(), paper, target: None, drawn: Some(page) };
    let page = new_sheet(&mut doc, &Templates::none(), Fonts::free(), &s, false, &resources).unwrap();
    finish(doc, vec![page], &Options::default()).unwrap()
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

fn files(list: &[(&str, Vec<u8>)]) -> HashMap<String, Vec<u8>> {
    list.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
}

#[test]
fn a_pdf_with_ink_in_page_order() {
    let content = br#"{"fileType":"pdf","formatVersion":2,"cPages":{"pages":[
        {"id":"p2","idx":{"timestamp":"1:1","value":"ba"},"redir":{"timestamp":"1:2","value":1}},
        {"id":"new","idx":{"timestamp":"1:3","value":"bb"}},
        {"id":"gone","idx":{"timestamp":"1:3","value":"bb"},"deleted":{"timestamp":"1:3","value":1}},
        {"id":"p1","idx":{"timestamp":"1:4","value":"bc"},"redir":{"timestamp":"1:5","value":0}}]}}"#;
    let a = Archive::from_files(&files(&[
        ("d.content", content.to_vec()),
        ("d.pdf", tiny_pdf(2)),
        ("d/p2.rm", V6::new().line((0, 11), (1, 2), 17, 7, &[(0.0, 0.0), (100.0, 100.0)]).bytes()),
        // a stroke far left of the page, in the margin
        ("d/p1.rm", V6::new().line((0, 11), (1, 2), 15, 0, &[(-1500.0, 10.0), (-1400.0, 10.0)]).bytes()),
    ]));
    let out = render(&a, &Templates::none(), &Options { page_numbers: true, ..Default::default() }).unwrap();
    let pages = pages_of(&out);
    assert_eq!(pages.len(), 3);
    let (mb, ops) = &pages[0];
    assert_eq!(mb, &[0.0, 0.0, 612.0, 792.0]);
    assert!(
        ops.starts_with(
            "q
"
        ),
        "the PDF's own content is wrapped"
    );
    assert!(ops.contains("306.00 792.00"), "the middle of the paper is the middle of the page, y = 0 the top: {ops}");
    assert!(ops.contains("(1) Tj"), "page number");
    let (w, h) = Paper::CLASSIC.sheet();
    assert_eq!(pages[1].0, [0.0, 0.0, w as f32, h as f32], "an inserted page is a sheet of the tablet's paper");
    assert!(pages[2].0[0] < -100.0, "the page grows to hold the margin stroke: {:?}", pages[2].0);
    assert!(pages[2].1.contains("(3) Tj"));
}

#[test]
fn notebooks_skip_empty_pages_unless_asked() {
    let content = br#"{"fileType":"notebook","formatVersion":2,"cPages":{"pages":[
        {"id":"a","idx":{"timestamp":"1:1","value":"ba"}},{"id":"b","idx":{"timestamp":"1:2","value":"bb"}}]}}"#;
    let page = V6::new()
        .text(&[((1, 10), (0, 0), (0, 0), "Hello (x) \u{e9}\u{4e2d}")], -400.0, 100.0)
        .glyph("w", (0.0, 0.0, 10.0, 10.0), None)
        .bytes();
    let a = Archive::from_files(&files(&[("n.content", content.to_vec()), ("n/b.rm", page.clone())]));
    let out = render(&a, &Templates::none(), &Options::default()).unwrap();
    let pages = pages_of(&out);
    assert_eq!(pages.len(), 1);
    assert!(pages[0].1.contains("BT 3 Tr") && pages[0].1.contains("<48656c6c6f20287829"), "{}", pages[0].1);
    assert!(pages[0].1.contains("/RmHighlight gs"));
    let all = render(&a, &Templates::none(), &Options { all_pages: true, ..Default::default() }).unwrap();
    assert_eq!(pages_of(&all).len(), 2);
    let empty = Archive::from_files(&files(&[("n.content", content.to_vec())]));
    assert!(render(&empty, &Templates::none(), &Options::default()).is_err());
    // an EPUB without a PDF: its pages drawn like a notebook's
    let epub = Archive::from_files(&files(&[("e.epub", b"PK".to_vec()), ("e/b.rm", page)]));
    assert_eq!(pages_of(&render(&epub, &Templates::none(), &Options::default()).unwrap()).len(), 1);
}

#[test]
fn annotations_only_and_legacy_page_lists() {
    let a = Archive::from_files(&files(&[
        ("d.content", br#"{"fileType":"pdf","pages":["x","y"]}"#.to_vec()),
        ("d.pdf", tiny_pdf(2)),
        ("d/x.rm", V6::new().line((0, 11), (1, 2), 17, 0, &[(0.0, 0.0), (9.0, 9.0)]).bytes()),
    ]));
    assert_eq!(a.pages, [("x".to_string(), Some(0)), ("y".to_string(), Some(1))]);
    let out = render(&a, &Templates::none(), &Options { annotations_only: true, ..Default::default() }).unwrap();
    let pages = pages_of(&out);
    assert_eq!(pages.len(), 2);
    assert!(!pages[0].1.contains("0 0 m 10 10 l S"), "the PDF's own content is left out");
    assert!(pages[0].1.contains(" l\n") || pages[0].1.contains(" c\n"));
    // without a page list, the .rm files in the order of their names
    let b = Archive::from_files(&files(&[("d.pdf", tiny_pdf(2)), ("d/x.rm", Vec::new())]));
    assert_eq!(b.pages, [("x".to_string(), Some(0))]);
}

pub fn rm_v5(lines: &[(i32, &[(f32, f32)])]) -> Vec<u8> {
    let mut d = format!("{:<43}", "reMarkable .lines file, version=5").into_bytes();
    d.extend(1i32.to_le_bytes());
    d.extend((lines.len() as i32).to_le_bytes());
    for (brush, pts) in lines {
        d.extend(brush.to_le_bytes());
        d.extend(0i32.to_le_bytes());
        d.extend(0i32.to_le_bytes());
        d.extend(2.0f32.to_le_bytes());
        d.extend(0.0f32.to_le_bytes());
        d.extend((pts.len() as i32).to_le_bytes());
        for (x, y) in *pts {
            for v in [*x, *y, 0.0, 0.0, 2.0, 0.5] {
                d.extend(v.to_le_bytes());
            }
        }
    }
    d
}

pub fn tiny_pdf(pages: usize) -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let kids: Vec<Object> = (0..pages)
        .map(|_| {
            let c = doc.add_object(Stream::new(Dictionary::new(), b"0 0 m 10 10 l S".to_vec()));
            Object::Reference(doc.add_object(dictionary! { "Type" => "Page", "Parent" => pages_id, "Contents" => c }))
        })
        .collect();
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => kids, "Count" => pages as i64,
        "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()] }),
    );
    let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog);
    save(doc).unwrap()
}

/// A one-page PDF of `w` x `h` points.
fn sized_pdf(w: f64, h: f64) -> Vec<u8> {
    let mut doc = Document::load_mem(&tiny_pdf(1)).unwrap();
    let page = *doc.get_pages().values().next().unwrap();
    doc.get_dictionary_mut(page).unwrap().set("MediaBox", vec![0.into(), 0.into(), Object::Real(w), Object::Real(h)]);
    save(doc).unwrap()
}

#[test]
fn v6_ink_on_a_pdf_is_at_227_units_an_inch() {
    // measured on a Paper Pro Move's screen: a box drawn around a line of text on a page as large as the screen
    // (260 x 463 pt), and the scene coordinates the tablet stored for it, x from the middle of the page
    let content = br#"{"fileType":"pdf","formatVersion":2,"cPages":{"pages":[{"id":"p","idx":{"timestamp":"1:1","value":"ba"},"redir":{"timestamp":"1:2","value":0}}]}}"#;
    let box_ = [(-378.1, 49.5), (-159.7, 49.5), (-159.7, 100.6), (-378.1, 100.6)];
    let a = Archive::from_files(&files(&[
        ("d.content", content.to_vec()),
        ("d.pdf", sized_pdf(260.2205, 462.61417)),
        ("d/p.rm", V6::new().line((0, 11), (1, 2), 17, 0, &box_).bytes()),
    ]));
    let (mb, ops) = pages_of(&render_pdf(&a).unwrap()).remove(0);
    assert_eq!(mb, [0.0, 0.0, 260.2205, 462.61417], "nothing beyond the page");
    // on the screen: the box from 38 to 292 px across, 57 to 117 px down the page (954 px = 260.22 pt)
    for corner in ["10.18 446.91 m", "79.46 446.91 l", "79.46 430.71 l", "10.18 430.71 l"] {
        assert!(ops.contains(corner), "{corner}: {ops}");
    }
    // the scale does not depend on the page: the middle of the top of an A4 page is x 0, y 0 (measured on an A4
    // page too: circles carried at 226 units an inch sat 0.4% too close to the top and the middle)
    let a4 = Archive::from_files(&files(&[
        ("d.content", content.to_vec()),
        ("d.pdf", sized_pdf(595.28, 841.89)),
        ("d/p.rm", V6::new().line((0, 11), (1, 2), 17, 0, &[(0.0, 0.0), (227.0, 227.0)]).bytes()),
    ]));
    let (_, ops) = pages_of(&render_pdf(&a4).unwrap()).remove(0);
    assert!(ops.contains("297.64 841.89 m\n369.64 769.89 l"), "one inch right and down: {ops}");
}

#[test]
fn parses_v5_and_knows_its_versions() {
    let d = rm_v5(&[(17, &[(1.0, 2.0), (3.0, 4.0)]), (6, &[(0.0, 0.0)])]);
    let l = lines::parse(&d).unwrap().lines;
    assert_eq!(l.len(), 2);
    assert_eq!(l[0].points[1], Point { x: 3.0, y: 4.0, width: 2.0, pressure: 0.5, ..Default::default() });
    let v7 = format!("{:<43}", "reMarkable .lines file, version=7").into_bytes();
    assert!(lines::parse(&v7).is_err());
    let v6 = format!("{:<43}", "reMarkable .lines file, version=6").into_bytes();
    assert!(lines::parse(&v6).unwrap().is_empty());
    assert!(lines::parse(b"garbage").is_err());
    // truncated and absurd counts are errors, not panics or huge allocations
    assert!(lines::parse(&d[..d.len() - 5]).is_err());
    let mut bad = d[..43].to_vec();
    bad.extend(i32::MAX.to_le_bytes());
    assert!(lines::parse(&bad).is_err());
}

#[test]
fn annotated_pdf_keeps_all_pages() {
    let mut a = Archive { payload: Some(tiny_pdf(3)), payload_ext: ".pdf".into(), ..Default::default() };
    a.pages = vec![("p1".into(), Some(0)), ("p2".into(), Some(1)), ("p3".into(), Some(2))];
    a.rm.insert("p2".into(), rm_v5(&[(17, &[(100.0, 100.0), (200.0, 200.0)]), (18, &[(10.0, 10.0), (50.0, 10.0)])]));
    let out = render_pdf(&a).unwrap();
    let doc = Document::load_mem(&out).unwrap();
    let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
    assert_eq!(pages.len(), 3);
    let content = String::from_utf8_lossy(&doc.get_page_content(pages[1])).into_owned();
    assert!(content.contains("/RmInk gs") && content.contains("/RmHighlight gs"), "{content}");
    assert!(content.starts_with("q\n"));
    assert!(!String::from_utf8_lossy(&doc.get_page_content(pages[0])).contains("RmInk"));
}

#[test]
fn notebook_and_passthrough() {
    let mut a = Archive { pages: vec![("p1".into(), Some(0)), ("p2".into(), Some(1))], ..Default::default() };
    a.rm.insert("p1".into(), rm_v5(&[(17, &[(1.0, 1.0)])]));
    let doc = Document::load_mem(&render_pdf(&a).unwrap()).unwrap();
    assert_eq!(doc.get_pages().len(), 2);

    let plain = Archive { payload: Some(b"raw".to_vec()), payload_ext: ".pdf".into(), ..Default::default() };
    assert_eq!(render_pdf(&plain).unwrap(), b"raw");
    assert!(render_pdf(&Archive::default()).is_err());

    // ink in an unknown format on a pdf: the pdf still comes out
    let mut v7 = Archive {
        payload: Some(tiny_pdf(1)),
        payload_ext: ".pdf".into(),
        pages: vec![("p".into(), Some(0))],
        ..Default::default()
    };
    v7.rm.insert("p".into(), format!("{:<43}", "reMarkable .lines file, version=7").into_bytes());
    assert_eq!(render_pdf(&v7).unwrap(), v7.payload.clone().unwrap());

    // a v6 notebook page renders
    let mut v6 = Archive { pages: vec![("p".into(), Some(0))], ..Default::default() };
    v6.rm.insert(
        "p".into(),
        std::fs::read(format!("{}/tests/fixtures/rm6/writing_tools.rm", env!("CARGO_MANIFEST_DIR"))).unwrap(),
    );
    let out = render_pdf(&v6).unwrap();
    let doc = Document::load_mem(&out).unwrap();
    let page = *doc.get_pages().values().next().unwrap();
    assert!(String::from_utf8_lossy(&doc.get_page_content(page)).matches(" l\n").count() > 100);
}

#[test]
fn landscape_pages_turn_the_ink() {
    let pt = |x: f32, y: f32| Point { x, y, width: 2.0, ..Default::default() };
    let line = Page {
        lines: vec![Line {
            brush: 17,
            color: 0,
            rgb: None,
            alpha: None,
            id: None,
            scale: 2.0,
            points: vec![pt(0.0, 0.0), pt(5.0, 5.0)],
        }],
        ..Default::default()
    };
    // portrait: the device's top left is the page's top left
    assert!(
        draw_ops(&line, &Map::new(0.0, 0.0, 445.0, 594.0, Paper::CLASSIC), Fonts::free()).contains("0.00 594.00 m")
    );
    // landscape: the device's top left is the page's top right
    assert!(
        draw_ops(&line, &Map::new(0.0, 0.0, 792.0, 612.0, Paper::CLASSIC), Fonts::free()).contains("792.00 612.00 m")
    );
}

#[test]
fn landscape_pages_have_their_template() {
    let (w, h, ops, _) = sheet(&Templates::none(), Fonts::free(), "LS Lines medium", Paper::CLASSIC, None, true);
    assert!(w > h, "{w} x {h}");
    // ruled lines across the whole wide sheet, as the tablet shows them in landscape
    let across = format!("0.00 {:.2} m {w:.2} {:.2} l S", h - 10.0, h - 10.0);
    let rows: Vec<&str> = ops.lines().filter(|l| l.starts_with("0.00 ") && l.contains(&format!(" {w:.2} "))).collect();
    assert!(ops.contains("0.78 0.78 0.78 RG") && rows.len() > 10, "{across} {}", &ops[..ops.len().min(400)]);
    let (_, _, blank, _) = sheet(&Templates::none(), Fonts::free(), "Blank", Paper::CLASSIC, None, true);
    assert!(!blank.contains(" l S"));
}

fn v6_notebook(fixture: &str, template: &str) -> Archive {
    let mut a = Archive { pages: vec![("p".into(), Some(0))], ..Default::default() };
    a.rm.insert(
        "p".into(),
        std::fs::read(format!("{}/tests/fixtures/rm6/{fixture}.rm", env!("CARGO_MANIFEST_DIR"))).unwrap(),
    );
    a.templates.insert("p".into(), template.into());
    a
}

fn first_page(pdf: &[u8]) -> (String, f32) {
    let doc = Document::load_mem(pdf).unwrap();
    let page = *doc.get_pages().values().next().unwrap();
    let h = match doc.get_dictionary(page).unwrap().get(b"MediaBox").unwrap() {
        Object::Array(a) => a[3].as_float().unwrap(),
        _ => panic!(),
    };
    (String::from_utf8_lossy(&doc.get_page_content(page)).into_owned(), h)
}

#[test]
fn typed_text_and_templates_reach_the_pdf() {
    let (plain, h) = first_page(&render_pdf(&v6_notebook("Bold_Heading_Bullet_Normal", "Blank")).unwrap());
    // letters as outlines (curves, filled), and the text again, invisible, for search
    assert!(plain.matches(" cm\n").count() > 20 && plain.contains(" c\n") && plain.contains("BT 3 Tr"), "{plain}");
    assert!(plain.contains("<6e6577206c696e65>"), "the invisible copy holds the words: {plain}");
    assert!(!plain.contains("0.78 0.78 0.78 RG"));
    assert!((595.0..598.0).contains(&h), "{h}");
    let count = |t: &str| first_page(&render_pdf(&v6_notebook("dot.stroke", t)).unwrap()).0.matches(" l S\n").count();
    assert_eq!(count("Blank"), 0);
    let (lines, grid) = (count("P Lines medium"), count("P Grid medium"));
    assert!((20..30).contains(&lines), "{lines} ruled lines");
    assert!(grid > 35 && grid > count("P Grid large"), "{grid}");
    assert!(first_page(&render_pdf(&v6_notebook("dot.stroke", "P Dots S")).unwrap()).0.contains(" re f"));
    assert_eq!(count("Some planner nobody knows"), 0);
}

#[test]
fn a_template_file_is_drawn_under_the_page() {
    let dir = tempfile::tempdir().unwrap();
    let template = serde_json::to_vec(&crate::templates::tests::lines_template()).unwrap();
    std::fs::write(dir.path().join("Test lines.template"), template).unwrap();
    let templates = Templates::from_dir(dir.path());
    let a = v6_notebook("Normal_A_stroke_2_layers", "Test lines");
    let (ops, _) = first_page(&render(&a, &templates, &Options { all_pages: true, ..Default::default() }).unwrap());
    // the template's lines, its grey softened, with the colour set before each path
    assert!(
        ops.matches(" l\n").count() >= 26 && ops.contains("0.851 0.851 0.851 RG 0.64 w\n0.00 551.79 m"),
        "{}",
        &ops[..ops.len().min(400)]
    );
    // a name that is not there falls back to the ruled families, then to blank paper
    let (lined, _) = first_page(&render_pdf(&v6_notebook("Normal_A_stroke_2_layers", "P Lines medium")).unwrap());
    assert!(lined.contains("0.78 0.78 0.78 RG"));
}

#[test]
fn templates_come_from_content_or_pagedata() {
    let mut a = Archive::default();
    a.read_content(br#"{"cPages":{"pages":[{"id":"a","template":{"value":"P Grid small"}},{"id":"b"}]}}"#);
    a.add_file("x.pagedata", b"Blank\nP Lines medium\n".to_vec());
    assert_eq!(a.template(0, "a"), "P Grid small");
    assert_eq!(a.template(1, "b"), "P Lines medium");
    assert_eq!(a.template(5, "zz"), "");
}

#[test]
fn text_is_encoded_for_the_standard_fonts() {
    assert_eq!(win_ansi("Año"), "<41f16f>");
    assert_eq!(win_ansi("a\u{4e2d}"), "<613f>");
}

#[test]
fn tools_have_their_character() {
    let pt = |x: f32, pressure: f32| Point { x, y: 100.0, width: 2.0, pressure, ..Default::default() };
    let stroke = |brush: i32| {
        let line = Line {
            brush,
            color: 0,
            rgb: None,
            alpha: None,
            id: None,
            scale: 2.0,
            points: (0..12).map(|i| pt(i as f32 * 10.0, i as f32 / 12.0)).collect(),
        };
        let mut s = String::new();
        stroke_ops(&line, &Map::new(0.0, 0.0, 445.0, 594.0, Paper::CLASSIC), false, &mut s);
        s
    };
    let widths = |s: &str| {
        s.lines()
            .filter(|l| l.ends_with(" w"))
            .map(|l| l.rsplit(' ').nth(1).unwrap().to_string())
            .collect::<std::collections::BTreeSet<_>>()
    };
    // a fineliner is one even line; on a v6 page a ballpoint is as wide and as dark as the tablet stores it
    assert_eq!(stroke(17).matches("S\n").count(), 1);
    let ball = stroke(15);
    assert_eq!(widths(&ball).len(), 1, "{ball}");
    assert!(ball.lines().filter(|l| l.contains(" SC ")).all(|l| l.contains("0.000 0.000 0.000")), "{ball}");
    // pencils are painted with grain, lighter grain for a light touch
    let pencil = stroke(14);
    assert!(pencil.contains("/RmPcs CS") && pencil.contains("/RmG0 SCN") && pencil.contains("/RmG3 SCN"), "{pencil}");
    assert_eq!(stroke(13), pencil, "a mechanical pencil draws as a pencil does");
    // see-through tools stay one path so they do not darken where pieces meet
    assert_eq!(stroke(18).matches("S\n").count(), 1);
    assert!(stroke(23).contains("/RmShade gs"));
    // a shader of a chosen colour is as see-through as it says (128 of 255: half)
    let mut s = String::new();
    let shade = Line {
        brush: 23,
        color: 9,
        rgb: Some([145, 218, 113]),
        alpha: Some(128),
        id: None,
        scale: 2.0,
        points: (0..3).map(|i| pt(i as f32 * 10.0, 0.5)).collect(),
    };
    stroke_ops(&shade, &Map::new(0.0, 0.0, 445.0, 594.0, Paper::CLASSIC), false, &mut s);
    assert!(s.contains("/RmA8 gs"), "{s}");
    assert!(ext_gstates().get(b"RmA8").is_ok());
    // a calligraphy pen is as wide as the tablet stores it, whatever the pressure
    assert_eq!(widths(&stroke(21)).len(), 1, "{}", stroke(21));
    // colours from the tablet's palette
    let red = Line { brush: 17, color: 7, rgb: None, alpha: None, id: None, scale: 2.0, points: vec![] };
    assert_eq!(pen_rgb(&red, false), (194.0 / 255.0, 49.0 / 255.0, 50.0 / 255.0));
    assert!(stroke(6).is_empty() && stroke(8).is_empty());
    // consecutive runs share a point: no gaps in the line
    let runs: Vec<&str> = ball.split("S\n").collect();
    let end = runs[0].lines().rev().find(|l| l.ends_with(" l")).unwrap().trim_end_matches(" l").to_string();
    assert!(runs[1].contains(&format!("{end} m")), "{end}");
}

#[test]
fn grain_is_a_stencil_tile_with_the_asked_cover() {
    let g = grain_pattern(0.3, 42);
    assert_eq!(g.dict.get(b"PaintType").unwrap().as_i64().unwrap(), 2);
    let text = String::from_utf8(g.content.clone()).unwrap();
    let hex = text.split("ID\n").nth(1).unwrap().split('>').next().unwrap();
    assert_eq!(hex.len(), 64 * 64 / 4);
    let painted: u32 = hex.chars().map(|c| 4 - c.to_digit(16).unwrap().count_ones()).sum();
    let share = painted as f64 / (64.0 * 64.0);
    assert!((0.25..0.35).contains(&share), "{share}");
    // every page that gets ink can name the grain
    let mut a = Archive {
        payload: Some(tiny_pdf(1)),
        payload_ext: ".pdf".into(),
        pages: vec![("p".into(), Some(0))],
        ..Default::default()
    };
    a.rm.insert("p".into(), rm_v5(&[(14, &[(100.0, 100.0), (200.0, 200.0)])]));
    let doc = Document::load_mem(&render_pdf(&a).unwrap()).unwrap();
    let page = *doc.get_pages().values().next().unwrap();
    let res = doc.get_dictionary(page).unwrap().get(b"Resources").unwrap().as_dict().unwrap();
    assert!(res.get(b"Pattern").unwrap().as_dict().unwrap().has(b"RmG1"));
    assert!(res.get(b"ColorSpace").unwrap().as_dict().unwrap().has(b"RmPcs"));
}

#[test]
fn sheets_follow_the_tablet_the_page_was_written_on() {
    let dot = |size| Page {
        size,
        lines: vec![Line {
            brush: 17,
            color: 0,
            rgb: None,
            alpha: None,
            id: None,
            scale: 2.0,
            points: vec![
                Point { x: 0.0, y: 0.0, width: 2.0, ..Default::default() },
                Point { x: 954.0, y: 1696.0, width: 2.0, ..Default::default() },
            ],
        }],
        ..Default::default()
    };
    let sheet = |pdf: Vec<u8>| {
        let doc = Document::load_mem(&pdf).unwrap();
        let page = *doc.get_pages().values().next().unwrap();
        let Object::Array(b) = doc.get_dictionary(page).unwrap().get(b"MediaBox").unwrap().clone() else { panic!() };
        (
            b[2].as_float().unwrap(),
            b[3].as_float().unwrap(),
            String::from_utf8_lossy(&doc.get_page_content(page)).into_owned(),
        )
    };
    // a Paper Pro Move page: 954 x 1696 at 264 dpi is a 260 x 463 point sheet, and the far corner of
    // the paper is the far corner of the sheet
    let (w, h, content) = sheet(sheet_pdf("", Paper::of(954.0, 1696.0), dot(Some((954.0, 1696.0)))));
    assert!((259.0..261.5).contains(&w) && (461.0..464.0).contains(&h), "{w} x {h}");
    let end = content.lines().find(|l| l.ends_with(" 0.00 l")).unwrap_or_else(|| panic!("{content}"));
    assert!((end.split(' ').next().unwrap().parse::<f32>().unwrap() - w).abs() < 0.05, "{end}");
    assert_eq!(Paper::of(1620.0, 2160.0).dpi, 229.0);
    assert_eq!(Paper::of(1404.0, 1872.0), Paper::CLASSIC);
    // the document's settings are the fallback for pages that say nothing
    let mut a = Archive::default();
    a.read_content(br#"{"customZoomPageWidth":954,"customZoomPageHeight":1696,"pages":["p"]}"#);
    assert_eq!(a.paper, Some(Paper::of(954.0, 1696.0)));
    // ink on a pdf: a tall pdf page is fitted by the tablet's height, not the classic one
    let m = Map::new(0.0, 0.0, 300.0, 800.0, Paper::of(954.0, 1696.0));
    assert!((m.scale - 300.0 / 954.0).abs() < 1e-9 || (m.scale - 800.0 / 1696.0).abs() < 1e-9);
}

#[test]
fn v6_directions_are_not_tilts() {
    // the same pencil and paintbrush strokes drawn in two directions: in a v6 file the stored angle is the
    // direction, so the width must not change with it; in a v5 file it is the tilt of the pen
    let stroke = |brush: i32, angle: f32, tilted: bool| {
        let pt = |i: i32| Point { x: i as f32 * 10.0, y: 100.0, width: 6.0, pressure: 0.5, tilt: angle, speed: 0.0 };
        let line =
            Line { brush, color: 0, rgb: None, alpha: None, id: None, scale: 2.0, points: (0..6).map(pt).collect() };
        let mut s = String::new();
        stroke_ops(&line, &Map::new(0.0, 0.0, 445.0, 594.0, Paper::CLASSIC), tilted, &mut s);
        s.lines().filter(|l| l.ends_with(" w")).map(str::to_string).collect::<Vec<_>>()
    };
    for brush in [12, 14] {
        assert_eq!(stroke(brush, 0.1, false), stroke(brush, 6.0, false), "brush {brush}");
        assert_ne!(stroke(brush, 0.1, true), stroke(brush, 1.2, true), "brush {brush}");
    }
    // a pencil drawn leftwards (angle near a whole turn) used to be narrowed to nothing
    assert!(stroke(14, 6.0, false).iter().all(|l| !l.ends_with(" 0.25 w")), "{:?}", stroke(14, 6.0, false));
}

#[test]
fn highlights_lie_under_the_text_in_their_colour() {
    let hl = |color: i32, rgb: Option<[u8; 3]>| {
        let pts = (0..3).map(|i| Point { x: i as f32 * 10.0, y: 100.0, width: 30.0, ..Default::default() });
        let line = Line { brush: 18, color, rgb, alpha: Some(255), id: None, scale: 1.0, points: pts.collect() };
        let mut s = String::new();
        stroke_ops(&line, &Map::new(0.0, 0.0, 445.0, 594.0, Paper::CLASSIC), false, &mut s);
        s
    };
    // the stored colour wins; the tablet's palette, its yellow when there is no colour or one the palette does not
    // hold (not grey or black)
    assert!(hl(9, Some([255, 195, 140])).contains("1.000 0.765 0.549 RG"), "{}", hl(9, Some([255, 195, 140])));
    for id in [0, 3, 9, 20] {
        assert!(hl(id, None).contains("/RmHighlight gs 0 J 1.000 0.929 0.459 RG"), "colour {id}: {}", hl(id, None));
    }
    assert!(hl(13, None).contains("0.980 0.906 0.098 RG") && hl(14, None).contains("0.745 0.918 0.996 RG"));
    // the colour stored with a colour of the palette is not the colour: software 3.29 stores opaque black with a
    // yellow text highlight, which the tablet shows yellow
    assert!(hl(3, Some([0, 0, 0])).contains("/RmHighlight gs 0 J 1.000 0.929 0.459 RG"), "{}", hl(3, Some([0, 0, 0])));
    assert!(hl(20, Some([255, 195, 140])).contains("1.000 0.765 0.549 RG"), "an id beyond the palette keeps its own");
    let rect = |color: i32, rgb: Option<[u8; 3]>| {
        let r = crate::lines::Rect { x: 0.0, y: 0.0, w: 100.0, h: 20.0, color, rgb };
        let page = Page { version: 6, rects: vec![r], ..Default::default() };
        draw_ops(&page, &Map::new(0.0, 0.0, 445.0, 594.0, Paper::CLASSIC), Fonts::free())
    };
    let snapped = rect(3, Some([0, 0, 0]));
    assert!(
        snapped.contains("/RmHighlight gs 1.000 0.929 0.459 rg") && !snapped.contains("0.000 0.000 0.000 rg"),
        "{snapped}"
    );
    assert!(rect(9, Some([255, 195, 140])).contains("1.000 0.765 0.549 rg"));
    // the palette's quarter-strength black is laid over the page, not darkening it
    assert!(hl(8, None).contains("/RmOver gs 0 J 0.000 0.000 0.000 RG"), "{}", hl(8, None));
    let line8 = |brush| Line { brush, color: 8, rgb: None, alpha: None, id: None, scale: 1.0, points: vec![] };
    let svg = svg_lines(
        &[Line { points: (0..3).map(|i| Point { x: i as f32, ..Default::default() }).collect(), ..line8(18) }],
        false,
        true,
    );
    assert!(
        svg.contains("stroke=\"#000000\"") && svg.contains("stroke-opacity=\"0.25\"") && !svg.contains("darken"),
        "{svg}"
    );
    // a writing pen in that colour leaves the grey it shows on white
    assert_eq!(pen_rgb(&line8(17), false), (191.0 / 255.0, 191.0 / 255.0, 191.0 / 255.0));
    let g = ext_gstates();
    // on white a highlight shows its colour at full strength, as the tablet draws it
    let d = g.get(b"RmHighlight").unwrap().as_dict().unwrap();
    assert_eq!(d.get(b"ca").unwrap().as_float().unwrap(), 1.0);
}

#[test]
fn taps_are_dots_every_viewer_draws() {
    let tap = Line {
        brush: 17,
        color: 0,
        rgb: None,
        alpha: None,
        id: None,
        scale: 2.0,
        points: vec![Point { x: 100.0, y: 100.0, width: 8.0, ..Default::default() }],
    };
    let mut s = String::new();
    stroke_ops(&tap, &Map::new(0.0, 0.0, 445.0, 594.0, Paper::CLASSIC), false, &mut s);
    assert!(s.contains(" c\n") && s.trim_end().ends_with('f') && !s.contains("S\n"), "{s}");
}

#[test]
fn long_pages_get_a_longer_sheet() {
    let tall = Page {
        lines: vec![Line {
            brush: 17,
            color: 0,
            rgb: None,
            alpha: None,
            id: None,
            scale: 2.0,
            points: vec![Point { x: 10.0, y: 3000.0, width: 2.0, ..Default::default() }],
        }],
        ..Default::default()
    };
    let (content, h) = first_page(&sheet_pdf("P Lines medium", Paper::CLASSIC, tall));
    assert!(h > 900.0, "{h}");
    assert!(content.matches(" l S\n").count() > 35);
}

#[test]
fn content_page_lists() {
    let mut a = Archive::default();
    a.read_content(br#"{"orientation":"landscape","cPages":{"pages":[{"id":"a","redir":{"value":2}},{"id":"gone","deleted":{"value":1}},{"id":"b"}]}}"#);
    assert_eq!(a.pages, vec![("a".to_string(), Some(2)), ("b".to_string(), None)]);
    assert!(a.landscape);
    let mut b = Archive::default();
    b.read_content(br#"{"pages":["x","y"],"textScale":1.5}"#);
    assert_eq!(b.pages, vec![("x".to_string(), Some(0)), ("y".to_string(), Some(1))]);
}

/// Without template files, lines and margins are ruled as the tablet's own files rule them: on a Paper Pro Move as
/// its PDF export of "P Margin medium" shows (lines from 160, 78.7 apart, the margin at 158.85), on the first two
/// tablets from 177.8 with the margin at 244.
#[test]
fn ruled_templates_follow_the_tablets_files() {
    let ruled = |name: &str, w: f64, h: f64| {
        let ops = template_ops(&Templates::none(), name, w, h, h, 1.0, h);
        let mut rows = Vec::new();
        let mut columns = Vec::new();
        for l in ops.lines().filter(|l| l.ends_with(" l S")) {
            let v: Vec<f64> = l.split(' ').take(5).filter_map(|x| x.parse().ok()).collect();
            if v[1] == v[3] {
                rows.push(h - v[1]);
            } else {
                columns.push(v[0]);
            }
        }
        (rows, columns)
    };
    let (rows, columns) = ruled("P Margin medium", 820.0, 1458.3);
    assert!((rows[0] - 160.0).abs() < 0.01 && (rows[1] - rows[0] - 78.7).abs() < 0.01, "{rows:?}");
    assert_eq!(columns.len(), 1);
    assert!((columns[0] - 158.85).abs() < 0.01, "{columns:?}");
    let (rows, columns) = ruled("P Margin medium", 1404.0, 1872.0);
    assert!((rows[0] - 177.8).abs() < 0.01 && (columns[0] - 244.0).abs() < 0.01, "{rows:?} {columns:?}");
    let (rows, columns) = ruled("P Lines small", 1404.0, 1872.0);
    assert!(rows[0].abs() < 0.01 && (rows[1] - 52.0).abs() < 0.01 && columns.is_empty(), "{rows:?}");
    // a grid's columns lie on the square the template is laid on
    let (rows, columns) = ruled("P Grid medium", 1404.0, 1872.0);
    assert!((rows[1] - 78.3).abs() < 0.01, "{rows:?}");
    assert!((columns[0] - (702.0f64 - 936.0).rem_euclid(78.3)).abs() < 0.01, "{columns:?}");
}

/// The pens of software 3 against the tablet's own PDF export (a Paper Pro Move with software 3.29.1) of strokes
/// with a stored width of 4 and pressures from 0.35 to 0.75, measured across the outlines it drew.
#[test]
fn v6_pens_are_as_wide_as_the_tablets_pdf_export_draws_them() {
    let at = |t: Tool, pressure: f32| {
        let p = Point { width: 4.0, pressure, speed: 4.0, ..Default::default() };
        paint_v6(t, &p, (0.0, 0.0, 0.0))
    };
    let near = |t: Tool, pressure: f32, measured: f64, within: f64| {
        let got = at(t, pressure).width;
        assert!((got - measured).abs() <= within, "{t:?} at {pressure}: {got}, the tablet {measured}");
    };
    // the stored width, at every pressure (measured 3.9 to 4.1 along the stroke)
    for t in [Tool::Ballpoint, Tool::Fineliner, Tool::Calligraphy] {
        for pressure in [0.35, 0.55, 0.75] {
            near(t, pressure, 4.0, 0.01);
            assert_eq!(at(t, pressure).grain, None);
        }
    }
    // a marker: 3.0 of 4 at every pressure (measured 2.6 to 3.6, mostly 2.9 to 3.1)
    for pressure in [0.35, 0.55, 0.75] {
        near(Tool::Marker, pressure, 3.0, 0.01);
    }
    // pencils: a band of 3.5, with 16%, 31% and 50% of it graphite at pressure 0.42, 0.55 and 0.68
    for t in [Tool::Pencil, Tool::MechanicalPencil] {
        near(t, 0.55, 3.5, 0.01);
        for (pressure, inked) in [(0.42, 0.16), (0.55, 0.31), (0.68, 0.50)] {
            let cover = GRAIN_COVER[at(t, pressure).grain.unwrap()];
            assert!((cover - inked).abs() <= 0.03, "{t:?} at {pressure}: {cover}, the tablet {inked}");
        }
    }
    // a paintbrush: solid 3.0 to 3.2 from pressure 0.55, about 2 at 0.45, specks only below 0.41
    near(Tool::Brush, 0.6, 3.1, 0.1);
    near(Tool::Brush, 0.7, 3.1, 0.1);
    near(Tool::Brush, 0.45, 2.0, 0.1);
    assert!(at(Tool::Brush, 0.6).grain.is_none() && at(Tool::Brush, 0.38).grain == Some(0));
}

/// Highlights and shading in the tablet's own PDF export: full-strength stored colour, blended with Darken.
#[test]
fn v6_highlights_blend_as_the_tablets_pdf_export_does() {
    let g = ext_gstates();
    for key in [b"RmHighlight".as_slice(), b"RmShade", b"RmA8"] {
        assert_eq!(g.get(key).unwrap().as_dict().unwrap().get(b"BM").unwrap().as_name().unwrap(), b"Darken");
    }
    // the blue ballpoint: 0.188 0.290 0.878 in the tablet's PDF
    let blue = Line { brush: 15, color: 6, rgb: None, alpha: None, id: None, scale: 2.0, points: vec![] };
    assert_eq!(pen_rgb(&blue, false), (48.0 / 255.0, 74.0 / 255.0, 224.0 / 255.0));
}

/// `render_with` draws typed text in the owner's fonts (played by a renamed copy of IBM Plex Sans Bold); `render`
/// keeps the shipped ones.
#[test]
fn the_owners_fonts_reach_the_pdf() {
    let dir = tempfile::tempdir().unwrap();
    let bold = std::fs::read(format!("{}/assets/fonts/IBMPlexSans-Bold.ttf", env!("CARGO_MANIFEST_DIR"))).unwrap();
    std::fs::write(dir.path().join("reMarkableSans-Regular.ttf"), bold).unwrap();
    let own = crate::fonts::Fonts::from_dir(dir.path());
    let a = v6_notebook("Bold_Heading_Bullet_Normal", "Blank");
    let o = Options { all_pages: true, ..Default::default() };
    let mine = render_with(&a, &Templates::none(), &own, &o).unwrap();
    assert_ne!(first_page(&mine).0, first_page(&render_pdf(&a).unwrap()).0);
    assert_eq!(render_with(&a, &Templates::none(), crate::fonts::Fonts::free(), &o).unwrap(), render_pdf(&a).unwrap());
}

/// A one-page PDF of `w` x `h` points turned by `rotate` degrees, on the page or (`inherited`) on its page tree, with
/// a crop box when given.
fn turned_pdf(w: f64, h: f64, rotate: i64, inherited: bool, crop: Option<[f64; 4]>) -> Vec<u8> {
    let mut doc = Document::load_mem(&sized_pdf(w, h)).unwrap();
    let page = *doc.get_pages().values().next().unwrap();
    let parent = doc.get_dictionary(page).unwrap().get(b"Parent").unwrap().as_reference().unwrap();
    let at = if inherited { parent } else { page };
    doc.get_dictionary_mut(at).unwrap().set("Rotate", rotate);
    if let Some(c) = crop {
        let c: Vec<Object> = c.iter().map(|v| Object::Real(*v)).collect();
        doc.get_dictionary_mut(page).unwrap().set("CropBox", c);
    }
    save(doc).unwrap()
}

#[test]
fn a_turned_page_maps_its_shown_corners_to_its_own() {
    let at = |turns: u8| Shown { llx: 50.0, lly: 60.0, w: 400.0, h: 600.0, turns };
    // the shown page's top left corner is, on the page itself: its top left, turned a quarter clockwise its bottom
    // left, turned half its bottom right, turned three quarters its top right
    for (turns, corner) in [(0, (50.0, 660.0)), (1, (50.0, 60.0)), (2, (450.0, 60.0)), (3, (450.0, 660.0))] {
        let s = at(turns);
        let (_, h) = s.size();
        assert_eq!(s.page_point(0.0, h), corner, "{turns} quarter turns");
    }
    assert_eq!(at(1).size(), (600.0, 400.0));
    assert_eq!(
        at(1).box_to_page([0.0, 0.0, 600.0, 400.0]),
        [50.0, 60.0, 450.0, 660.0],
        "the whole shown page is the box"
    );
}

#[test]
fn rotate_is_read_from_the_page_or_its_tree_and_in_quarter_turns() {
    let turns = |pdf: Vec<u8>| {
        let doc = Document::load_mem(&pdf).unwrap();
        rotation(&doc, *doc.get_pages().values().next().unwrap())
    };
    assert_eq!(turns(turned_pdf(612.0, 792.0, 90, false, None)), 1);
    assert_eq!(turns(turned_pdf(612.0, 792.0, 270, true, None)), 3, "inherited from the page tree");
    assert_eq!(turns(turned_pdf(612.0, 792.0, -90, false, None)), 3, "a negative turn counts the other way");
    assert_eq!(turns(turned_pdf(612.0, 792.0, 540, false, None)), 2);
    assert_eq!(turns(turned_pdf(612.0, 792.0, 45, false, None)), 0, "not a quarter turn: none, as viewers do");
}

#[test]
fn page_sizes_are_what_a_viewer_shows_turned_and_cropped() {
    assert_eq!(pdf_page_sizes(&turned_pdf(612.0, 792.0, 90, false, None)).unwrap(), [(792.0, 612.0)]);
    assert_eq!(pdf_page_sizes(&turned_pdf(612.0, 792.0, 180, true, None)).unwrap(), [(612.0, 792.0)]);
    let cropped = turned_pdf(612.0, 792.0, 270, false, Some([36.0, 72.0, 536.0, 772.0]));
    assert_eq!(pdf_page_sizes(&cropped).unwrap(), [(700.0, 500.0)]);
}

/// The first page of an annotated export of `pdf` with v6 ink from the top middle of the shown page, one inch right
/// and down: its MediaBox and content, and its /Rotate.
fn inch_on(pdf: Vec<u8>, annotations_only: bool) -> (Vec<f32>, String, Option<i64>) {
    let content = br#"{"fileType":"pdf","formatVersion":2,"cPages":{"pages":[{"id":"p","idx":{"timestamp":"1:1","value":"ba"},"redir":{"timestamp":"1:2","value":0}}]}}"#;
    let a = Archive::from_files(&files(&[
        ("d.content", content.to_vec()),
        ("d.pdf", pdf),
        ("d/p.rm", V6::new().line((0, 11), (1, 2), 17, 0, &[(0.0, 0.0), (227.0, 227.0)]).bytes()),
    ]));
    let out =
        render(&a, &Templates::none(), &Options { all_pages: true, annotations_only, ..Default::default() }).unwrap();
    let doc = Document::load_mem(&out).unwrap();
    let page = *doc.get_pages().values().next().unwrap();
    let rotate = doc.get_dictionary(page).unwrap().get(b"Rotate").ok().and_then(|r| r.as_i64().ok());
    let (mb, ops) = pages_of(&out).remove(0);
    (mb, ops, rotate)
}

#[test]
fn ink_on_a_turned_page_lands_where_the_tablet_showed_it() {
    // a landscape A4 page turned a quarter: the tablet shows it portrait, 595.28 wide, and the ink is drawn on what it
    // shows: the same strokes as on a portrait A4 page, put on the page by the turn's matrix
    let (mb, ops, rotate) = inch_on(turned_pdf(841.89, 595.28, 90, false, None), false);
    assert_eq!(mb, [0.0, 0.0, 841.89, 595.28], "the page keeps its box");
    assert_eq!(rotate, Some(90), "and its turn");
    assert!(ops.contains("q 0 1 -1 0 841.89 0.00 cm\n"), "{ops}");
    assert!(ops.contains("297.64 841.89 m\n369.64 769.89 l"), "one inch right and down of the shown top middle: {ops}");
    // the shown top middle is, on the page itself, the middle of its left edge
    let s = Shown { llx: 0.0, lly: 0.0, w: 841.89, h: 595.28, turns: 1 };
    let (x, y) = s.page_point(297.64, 841.89);
    assert!(x.abs() < 0.01 && (y - 297.64).abs() < 0.01, "{x} {y}");
    // half a turn and a crop box: the matrix starts from the crop box's far corner
    let (mb, ops, _) = inch_on(turned_pdf(612.0, 792.0, 180, false, Some([36.0, 72.0, 576.0, 772.0])), false);
    assert_eq!(mb, [0.0, 0.0, 612.0, 792.0]);
    assert!(ops.contains("q -1 0 0 -1 576.00 772.00 cm\n"), "{ops}");
    // an export of the ink alone turns its blank pages the same way
    let (_, ops, rotate) = inch_on(turned_pdf(841.89, 595.28, 270, true, None), true);
    assert_eq!(rotate, Some(270), "inherited, and kept on the blank page");
    assert!(ops.contains("q 0 -1 1 0 0.00 595.28 cm\n"), "{ops}");
}

#[test]
fn ink_beyond_a_turned_page_grows_the_right_side() {
    // a stroke left of the shown page: on a page turned a quarter clockwise that is below the page itself
    let content = br#"{"fileType":"pdf","formatVersion":2,"cPages":{"pages":[{"id":"p","idx":{"timestamp":"1:1","value":"ba"},"redir":{"timestamp":"1:2","value":0}}]}}"#;
    let a = Archive::from_files(&files(&[
        ("d.content", content.to_vec()),
        ("d.pdf", turned_pdf(841.89, 595.28, 90, false, None)),
        ("d/p.rm", V6::new().line((0, 11), (1, 2), 17, 0, &[(-1200.0, 300.0), (-1100.0, 400.0)]).bytes()),
    ]));
    let (mb, _) = pages_of(&render_pdf(&a).unwrap()).remove(0);
    assert!(mb[1] < 0.0 && mb[0] == 0.0 && mb[2] >= 841.89 && mb[3] >= 595.28, "{mb:?}");
}

/// A ballpoint of software 3 as the tablet's screen shows it: half ink at the lightest touch, full from pressure 0.7,
/// up to a fifth lighter when moved fast; the PDF stays opaque, as the tablet's own export is.
#[test]
fn ballpoints_are_as_light_on_screen_as_the_tablet_shows_them() {
    let pt = |pressure: f32, speed: f32| Point { x: 0.0, y: 0.0, speed, width: 4.0, tilt: 0.0, pressure };
    let near = |a: f64, b: f64| (a - b).abs() < 1e-3;
    // the grain noise lets half the band through at an ink of 127.5, all of it at 255
    assert!(near(noise_cover(127.5), 0.508) && near(noise_cover(255.0), 1.0) && near(noise_cover(0.0), 0.0));
    assert!(near(screen_ink(15, &pt(0.0, 0.0)), 0.508));
    assert!(near(screen_ink(15, &pt(0.35, 4.0)), noise_cover(255.0 * 0.75)));
    assert!(near(screen_ink(15, &pt(0.7, 4.0)), 1.0) && near(screen_ink(15, &pt(1.0, 4.0)), 1.0));
    assert!(near(screen_ink(15, &pt(1.0, 17.5)), noise_cover(230.0)));
    assert!(near(screen_ink(15, &pt(1.0, 60.0)), 0.95));
    // software 2: a stipple below pressure 0.8
    assert!(near(screen_ink(2, &pt(0.5, 0.0)), STIPPLE) && near(screen_ink(2, &pt(0.8, 0.0)), 1.0));
    // other pens, for now, as before
    assert!(near(screen_ink(17, &pt(0.1, 60.0)), 1.0));
    let line = |pressure: f32| Line {
        brush: 15,
        color: 0,
        rgb: None,
        alpha: None,
        id: None,
        scale: 2.0,
        points: (0..6).map(|i| Point { x: i as f32 * 10.0, ..pt(pressure, 4.0) }).collect(),
    };
    let light = svg_lines(&[line(0.35)], false, true);
    let expected = (screen_ink(15, &pt(0.35, 4.0)) * 1000.0).round() / 1000.0;
    assert!(light.contains(&format!("stroke-opacity=\"{expected}\"")) && (0.89..0.91).contains(&expected), "{light}");
    assert!(!svg_lines(&[line(0.9)], false, true).contains("stroke-opacity"));
    // the PDF's look, on request
    assert!(!svg_lines(&[line(0.35)], false, false).contains("stroke-opacity"));
    // the PDF draws the light stroke as the heavy one
    let ops = |l: Line| {
        let page = Page { version: 6, lines: vec![l], ..Default::default() };
        draw_ops(&page, &Map::new(0.0, 0.0, 445.0, 594.0, Paper::CLASSIC), Fonts::free())
    };
    assert_eq!(ops(line(0.35)), ops(line(0.9)));
}

/// A paintbrush and a marker of software 3 as the tablet's screen shows them: the brush inks by pressure and
/// thins and lightens when moved fast, the marker covers its stored width and lightens when fast; the PDF keeps the
/// widths the tablet's own export draws.
#[test]
fn brushes_and_markers_are_as_the_tablets_screen_shows_them() {
    let pt = |pressure: f32, speed: f32| Point { x: 0.0, y: 0.0, speed, width: 10.0, tilt: 0.0, pressure };
    let near = |a: f64, b: f64| (a - b).abs() < 1e-3;
    assert!(near(screen_ink(12, &pt(0.35, 4.0)), 0.5) && near(screen_ink(12, &pt(0.8, 4.0)), 1.0));
    assert!(near(screen_ink(12, &pt(1.0, 17.5)), (255.0 - 67.5) / 255.0));
    assert!(near(screen_ink(12, &pt(1.0, 40.0)), 120.0 / 255.0));
    assert_eq!((screen_width(12, &pt(0.2, 4.0)), screen_width(12, &pt(1.0, 60.0))), (Some(1.0), Some(0.7)));
    assert!(near(screen_width(12, &pt(1.0, 27.5)).unwrap(), 0.85));
    assert!(near(screen_ink(16, &pt(0.5, 2.0)), 1.0) && near(screen_ink(16, &pt(0.5, 51.5)), 0.8));
    assert!(near(screen_ink(16, &pt(0.5, 200.0)), 0.6));
    assert_eq!(screen_width(16, &pt(0.5, 4.0)), Some(1.0));
    // software 2: a light stipple when slow and not pressed hard, solid otherwise
    assert!(near(screen_ink(3, &pt(0.5, 4.0)), STIPPLE) && near(screen_ink(3, &pt(0.95, 4.0)), 1.0));
    assert!(near(screen_ink(3, &pt(0.5, 20.0)), 1.0) && screen_width(3, &pt(0.5, 4.0)) == Some(1.0));
    let line = |brush: i32, pressure: f32| Line {
        brush,
        color: 0,
        rgb: None,
        alpha: None,
        id: None,
        scale: 2.0,
        points: (0..4).map(|i| Point { x: i as f32 * 10.0, ..pt(pressure, 4.0) }).collect(),
    };
    // on screen: a light brush stroke is a lighter line at full width, not graphite specks; a marker its full width
    let brush = svg_lines(&[line(12, 0.35)], false, true);
    assert!(brush.contains("stroke-width=\"10.00\"") && brush.contains("stroke-opacity=\"0.5\""), "{brush}");
    assert!(svg_lines(&[line(16, 0.5)], false, true).contains("stroke-width=\"10.00\""));
    // in the PDF: the widths of the tablet's own export (0.75 of the stored width for a marker)
    let page = Page { version: 6, lines: vec![line(16, 0.5)], ..Default::default() };
    let ops = draw_ops(&page, &Map::new(0.0, 0.0, 445.0, 594.0, Paper::CLASSIC), Fonts::free());
    assert!(ops.contains(&format!("{:.2} w", 7.5 / crate::ink::UNITS_PER_POINT)), "{ops}");
}

/// A shader of software 3 shades fully when moved slowly and a fifth less when fast, on the tablet's screen.
#[test]
fn shaders_lighten_when_fast_on_screen() {
    let line = |speed: f32| Line {
        brush: 23,
        color: 9,
        rgb: Some([0, 0, 0]),
        alpha: Some(255),
        id: None,
        scale: 2.0,
        points: (0..4)
            .map(|i| Point { x: i as f32 * 10.0, y: 0.0, speed, width: 30.0, tilt: 0.0, pressure: 0.5 })
            .collect(),
    };
    assert!(svg_lines(&[line(1.0)], false, true).contains("stroke-opacity=\"1.00\""));
    assert!(svg_lines(&[line(6.0)], false, true).contains("stroke-opacity=\"0.90\""));
    assert!(svg_lines(&[line(40.0)], false, true).contains("stroke-opacity=\"0.80\""));
}

/// Pencils as the tablet's screen shows them: the grain of software 3 thins out below pressure 0.95, those of
/// software 2 by three masks; the PDF keeps its graphite.
#[test]
fn pencils_are_as_dense_as_the_tablets_screen_shows_them() {
    let pt = |pressure: f32| Point { x: 0.0, y: 0.0, speed: 4.0, width: 6.0, tilt: 0.0, pressure };
    let near = |a: f64, b: f64| (a - b).abs() < 1e-3;
    assert!(near(screen_ink(14, &pt(0.5)), 0.40) && near(screen_ink(14, &pt(0.75)), 0.885));
    assert!(near(screen_ink(14, &pt(0.1)), 0.0) && near(screen_ink(13, &pt(1.0)), 1.0));
    assert!(near(screen_ink(1, &pt(0.5)), 0.140) && near(screen_ink(1, &pt(0.8)), 0.504));
    assert!(near(screen_ink(1, &pt(0.95)), 0.661) && near(screen_ink(7, &pt(0.2)), 0.661));
    let line = |brush: i32| Line {
        brush,
        color: 0,
        rgb: None,
        alpha: None,
        id: None,
        scale: 2.0,
        points: (0..3).map(|i| Point { x: i as f32 * 10.0, ..pt(0.5) }).collect(),
    };
    // on screen: the full stored width, as dense as the grain; in the PDF's look: graphite 0.875 of it
    let screen = svg_lines(&[line(14)], false, true);
    assert!(screen.contains("stroke-width=\"6.00\"") && screen.contains("stroke-opacity=\"0.4\""), "{screen}");
    let pdf = svg_lines(&[line(14)], false, false);
    assert!(pdf.contains("stroke-width=\"5.25\""), "{pdf}");
}
