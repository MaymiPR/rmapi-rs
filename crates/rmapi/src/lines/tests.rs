//! Tests of the reader, and a writer of version 6 pages for the tests of this crate.

use super::*;

/// An id in a version 6 scene: author, counter.
pub(crate) type Id = (u8, u64);

const HEADER_V6: &[u8] = b"reMarkable .lines file, version=6          ";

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
    /// A page with its first layer, (0, 11), under the root.
    pub(crate) fn new() -> V6 {
        let mut v = V6 { out: HEADER_V6.to_vec() };
        v.group((0, 1), (0, 12), (0, 11));
        v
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
        let items: Vec<_> = items.iter().map(|&(i, l, r, t)| (i, l, r, 0, t)).collect();
        self.text_runs(&items, x, y)
    }
    /// Text items `(id, left, right, deleted, text)`, at `(x, y)`: an item with a deleted count has no text.
    pub(crate) fn text_runs(&mut self, items: &[(Id, Id, Id, u32, &str)], x: f64, y: f64) -> &mut Self {
        let mut seq = Vec::new();
        varuint(&mut seq, items.len() as u64);
        for (i, l, r, deleted, t) in items {
            let mut it = Vec::new();
            id(&mut it, 2, *i);
            id(&mut it, 3, *l);
            id(&mut it, 4, *r);
            int(&mut it, 5, *deleted);
            if *deleted == 0 {
                let mut s = Vec::new();
                varuint(&mut s, t.len() as u64);
                s.push(1);
                s.extend(t.as_bytes());
                sub(&mut it, 6, &s);
            }
            sub(&mut seq, 0, &it);
        }
        let mut inner = Vec::new();
        sub(&mut inner, 1, &seq);
        let mut text = Vec::new();
        sub(&mut text, 1, &inner);
        let mut styles = Vec::new();
        sub(&mut styles, 1, &[0]);
        sub(&mut text, 2, &styles);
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
    let words: Vec<&str> = page.text.iter().map(|r| r.text.as_str()).collect();
    assert_eq!(words, ["Title", "ab", "cd"], "items in CRDT order");
    // x = 0 is the middle of the paper in the file, the left edge in the model; text starts inside a margin of 4
    assert_eq!(page.text[0].x, 306.0);
    assert_eq!(page.lines.len(), 2);
    // in the order of the layer: the group (2, 49) before the stroke (2, 60)
    let s = &page.lines[1];
    assert_eq!((s.brush, s.color, s.id), (17, 6, Some((2, 60))));
    assert_eq!((s.points[1].x, s.points[1].y, s.points[1].width, s.points[1].pressure), (707.0, 20.0, 2.0, 1.0));
    // anchored to (1, 23): the 'c' on the third line, 30 to the right of the anchor
    let a = page.lines[0].points[0];
    assert_eq!((a.x, a.y), (733.0, page.text[2].y + 2.0));
    assert_eq!(page.highlights, ["word"]);
    let h = &page.rects[0];
    assert_eq!((h.x, h.y, h.w, h.h), (712.0, 20.0, 30.0, 40.0));
    assert_eq!(h.rgb, Some([0x11, 0x22, 0x33]));
    assert!(!page.is_empty());
}

#[test]
fn a_damaged_page_keeps_what_it_has() {
    let mut data = V6::new().line((0, 11), (2, 60), 17, 0, &[(0.0, 0.0)]).bytes();
    data.extend([200, 0, 0, 0, 0, 1, 1, 5, 1, 2]);
    assert_eq!(parse(&data).unwrap().lines.len(), 1);
    assert!(parse(b"something else").is_err());
    let mut v7 = HEADER_V6.to_vec();
    v7[32] = b'7';
    assert!(matches!(parse(&v7), Err(Error::Format(_))));
    assert_eq!(version(&v7), Some(7));
}

#[test]
fn values_a_newer_firmware_adds_are_skipped() {
    // a stroke whose value has an extra byte value (index 5, before the points of index 5's neighbour 6 ...)
    let mut v = vec![0x03];
    int(&mut v, 1, 17);
    int(&mut v, 2, 0);
    tag(&mut v, 3, 0x8);
    v.extend(2.0f64.to_le_bytes());
    // unknown values between the known ones
    tag(&mut v, 3, 0x1);
    v.push(7);
    int(&mut v, 4, 0f32.to_bits());
    let mut p = Vec::new();
    for b in [0f32, 0.0] {
        p.extend(b.to_le_bytes());
    }
    p.extend([5, 0, 8, 0, 0, 255]);
    sub(&mut v, 5, &p);
    let mut ext = Vec::new();
    ext.extend(9u64.to_le_bytes());
    sub(&mut v, 6, &ext);
    int(&mut v, 8, 0x80_10_20_30);
    let mut b = Vec::new();
    id(&mut b, 1, (0, 11));
    id(&mut b, 2, (1, 5));
    id(&mut b, 3, (0, 0));
    id(&mut b, 4, (0, 0));
    int(&mut b, 5, 0);
    sub(&mut b, 6, &v);
    let mut page = V6::new().bytes();
    page.extend((b.len() as u32).to_le_bytes());
    page.extend([0, 1, 2, 0x05]);
    page.extend(&b);
    let p = parse(&page).unwrap();
    assert_eq!(p.lines.len(), 1);
    assert_eq!((p.lines[0].rgb, p.lines[0].alpha), (Some([0x10, 0x20, 0x30]), Some(0x80)));
}

#[test]
fn a_layer_outside_the_root_is_drawn_and_a_hidden_one_is_not() {
    let mut header = b"reMarkable .lines file, version=6          ".to_vec();
    let line = V6::new().line((0, 30), (2, 60), 17, 0, &[(0.0, 0.0)]).bytes();
    header.extend(&line[HEADER_V6.len()..]);
    assert_eq!(parse(&header).unwrap().lines.len(), 1);
    let mut hidden = V6::new();
    hidden.line((0, 30), (2, 60), 17, 0, &[(0.0, 0.0)]);
    let mut node = Vec::new();
    id(&mut node, 1, (0, 30));
    sub(&mut node, 2, &[0]);
    let mut vis = Vec::new();
    id(&mut vis, 1, (0, 1));
    tag(&mut vis, 2, 0x1);
    vis.push(0);
    sub(&mut node, 3, &vis);
    let mut data = hidden.bytes();
    data.extend((node.len() as u32).to_le_bytes());
    data.extend([0, 1, 2, 0x02]);
    data.extend(&node);
    assert_eq!(parse(&data).unwrap().lines.len(), 0);
}

#[test]
fn deleted_items_are_left_out() {
    let mut v = V6::new();
    v.line((0, 11), (2, 60), 17, 0, &[(0.0, 0.0)]);
    let mut deleted = Vec::new();
    id(&mut deleted, 1, (0, 11));
    id(&mut deleted, 2, (2, 61));
    id(&mut deleted, 3, (0, 0));
    id(&mut deleted, 4, (0, 0));
    int(&mut deleted, 5, 1);
    let mut data = v.bytes();
    data.extend((deleted.len() as u32).to_le_bytes());
    data.extend([0, 1, 2, 0x05]);
    data.extend(&deleted);
    assert_eq!(parse(&data).unwrap().lines.len(), 1);
}

/// A page whose 64 deleted runs each claim the most characters a count can hold, around one shown word.
pub(crate) fn long_deleted_runs() -> Vec<u8> {
    let mut items = Vec::new();
    let run = u64::from(u32::MAX);
    let mut left = (0, 0);
    for k in 0..64u64 {
        let first = (2, 100 + k * run);
        items.push((first, left, (0, 0), u32::MAX, ""));
        left = (2, first.1 + run - 1);
    }
    // the word sits inside the last run, so a run must keep a character another item is anchored to
    let inside = (2, 100 + 63 * run + 5);
    items.push(((3, 1), inside, (inside.0, inside.1 + 1), 0, "hi"));
    let mut v = V6::new();
    v.text_runs(&items, -468.0, 234.0);
    v.bytes()
}

#[test]
fn a_deleted_run_costs_nothing_for_its_length() {
    let data = long_deleted_runs();
    assert!(data.len() < 4096);
    assert_eq!(markdown(&data).unwrap().as_deref(), Some("hi"));
    assert!(parse(&data).is_ok());
    let edited = set_markdown(&data, "hi there", uuid::Uuid::nil()).unwrap();
    assert_eq!(markdown(&edited).unwrap().as_deref(), Some("hi there"));
}

#[test]
fn text_ids_past_the_end_of_the_counter_are_an_error_not_a_panic() {
    let mut v = V6::new();
    v.text_runs(&[((2, u64::MAX - 1), (0, 0), (0, 0), 5, ""), ((3, 1), (0, 0), (0, 0), 0, "ok")], -468.0, 234.0);
    let data = v.bytes();
    let _ = parse(&data);
    let _ = markdown(&data);
    let _ = set_markdown(&data, "new", uuid::Uuid::nil());
}

/// The first seed of the `lines_parse` fuzz target is [`long_deleted_runs`]. `RMAPI_WRITE_SEEDS=1` writes it again.
#[test]
fn the_fuzz_seed_is_current() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/seeds/lines_parse/long-deleted-runs.rm");
    if std::env::var_os("RMAPI_WRITE_SEEDS").is_some() {
        std::fs::write(&path, long_deleted_runs()).unwrap();
    }
    assert_eq!(std::fs::read(&path).unwrap(), long_deleted_runs());
}

#[test]
fn versions_3_and_5() {
    for version in [3u8, 5] {
        let mut d = format!("{:<43}", format!("reMarkable .lines file, version={version}")).into_bytes();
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
        let s = &p.lines[0];
        assert_eq!((s.brush, s.color), (17, 7));
        assert_eq!((s.points[0].x, s.points[0].y, s.points[0].width, s.points[0].pressure), (702.0, 50.0, 3.0, 0.5));
    }
}

#[test]
fn every_fuzz_seed_is_read_and_written_without_a_panic() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/seeds/lines_parse");
    for e in std::fs::read_dir(dir).unwrap() {
        let data = std::fs::read(e.unwrap().path()).unwrap();
        let _ = crate::lines::parse(&data);
        let _ = crate::lines::markdown(&data);
        let _ = crate::lines::set_markdown(&data, "# A\nb", Default::default());
    }
}
