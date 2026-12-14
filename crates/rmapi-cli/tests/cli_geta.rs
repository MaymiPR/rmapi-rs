//! `geta` with the `rmapi` binary against a fake cloud: a PDF with the annotations, without a `.pagedata`.

mod common;

use common::{FakeCloud, meta};

/// A version 6 page with one stroke from the top center.
fn page_v6() -> Vec<u8> {
    fn varuint(out: &mut Vec<u8>, mut v: u64) {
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
    fn id(out: &mut Vec<u8>, index: u64, a: u8, b: u64) {
        varuint(out, (index << 4) | 0xf);
        out.push(a);
        varuint(out, b);
    }
    fn int(out: &mut Vec<u8>, index: u64, v: u32) {
        varuint(out, (index << 4) | 0x4);
        out.extend(v.to_le_bytes());
    }
    fn sub(out: &mut Vec<u8>, index: u64, body: &[u8]) {
        varuint(out, (index << 4) | 0xc);
        out.extend((body.len() as u32).to_le_bytes());
        out.extend(body);
    }
    let mut value = vec![0x03];
    int(&mut value, 1, 17);
    int(&mut value, 2, 6);
    varuint(&mut value, (3 << 4) | 0x8);
    value.extend(2.0f64.to_le_bytes());
    int(&mut value, 4, 0);
    let mut points = Vec::new();
    for (x, y) in [(0.0f32, 0.0f32), (200.0, 300.0)] {
        points.extend(x.to_le_bytes());
        points.extend(y.to_le_bytes());
        points.extend([0, 0, 8, 0, 0, 255]);
    }
    sub(&mut value, 5, &points);
    let mut body = Vec::new();
    id(&mut body, 1, 0, 11);
    id(&mut body, 2, 1, 5);
    id(&mut body, 3, 0, 0);
    id(&mut body, 4, 0, 0);
    int(&mut body, 5, 0);
    sub(&mut body, 6, &value);
    let mut out = b"reMarkable .lines file, version=6          ".to_vec();
    out.extend((body.len() as u32).to_le_bytes());
    out.extend([0, 1, 2, 5]);
    out.extend(body);
    out
}

fn tiny_pdf(n: usize) -> Vec<u8> {
    use lopdf::{Document, Object, Stream, dictionary};
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let kids: Vec<Object> = (0..n)
        .map(|_| {
            let content = doc.add_object(Stream::new(dictionary! {}, b"0 0 m 1 1 l S".to_vec()));
            Object::Reference(doc.add_object(dictionary! {
                "Type" => "Page", "Parent" => pages_id, "Contents" => content,
            }))
        })
        .collect();
    let mb = vec![0.into(), 0.into(), 595.into(), 842.into()];
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {"Type" => "Pages", "Kids" => kids, "Count" => n as i64, "MediaBox" => mb}),
    );
    let catalog = doc.add_object(dictionary! {"Type" => "Catalog", "Pages" => pages_id});
    doc.trailer.set("Root", catalog);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

#[test]
fn geta_draws_on_the_pdf() {
    let c = FakeCloud::start();
    let content = br#"{"fileType":"pdf","formatVersion":2,"cPages":{"pages":[
        {"id":"p1","idx":{"timestamp":"1:1","value":"ba"},"redir":{"timestamp":"1:2","value":0}},
        {"id":"p2","idx":{"timestamp":"1:3","value":"bb"},"redir":{"timestamp":"1:4","value":1}}]}}"#;
    let pdf = tiny_pdf(2);
    let page = page_v6();
    let row = c.doc(
        "d1",
        &[(".metadata", &meta("Paper", "DocumentType", "")), (".content", content), (".pdf", &pdf), ("/p2.rm", &page)],
    );
    let notebook = c.doc("n1", &[(".metadata", &meta("Empty", "DocumentType", "")), (".content", b"{}")]);
    c.set_root(&[row, notebook]);

    let (code, out, err) = c.rmapi(&["-ni", "geta", "-p", "Paper"]);
    assert_eq!(code, 0, "{out}{err}");
    let dest = std::path::Path::new(".").join("Paper-annotations.pdf");
    assert_eq!(out, format!("downloading: [Paper]...\nAnnotations generated in: {}\n", dest.display()));
    let doc = lopdf::Document::load(c.dir.path().join("Paper-annotations.pdf")).unwrap();
    let pages: Vec<_> = doc.get_pages().into_values().collect();
    assert_eq!(pages.len(), 2);
    let ops = String::from_utf8_lossy(&doc.get_page_content(pages[1])).into_owned();
    assert!(ops.contains("297.50 842.00 m"), "the stroke starts at the top center of the inherited page box: {ops}");
    assert!(ops.contains("0 0 m 1 1 l S"), "the PDF's own drawing stays");
    assert!(ops.contains("(2) Tj"));
    assert!(!c.dir.path().join("Paper.zip").exists(), "no archive is left behind");

    let (code, _, err) = c.rmapi(&["-ni", "geta", "Empty"]);
    assert_eq!(code, 1);
    assert!(err.contains("no pages") || err.contains("no annotated pages"), "{err}");
    let (code, _, err) = c.rmapi(&["-ni", "geta", "Nothing"]);
    assert_eq!(code, 3, "not found");
    assert!(err.contains("file doesn't exist"), "{err}");
}
