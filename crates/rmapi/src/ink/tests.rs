use super::*;

fn author(n: u8) -> Uuid {
    Uuid::from_bytes([n; 16])
}

fn pt(x: f32, y: f32) -> Point {
    // values the page stores exactly: quarters, 256 steps
    Point { x, y, width: 2.5, speed: 1.25, tilt: std::f32::consts::TAU * 64.0 / 255.0, pressure: 128.0 / 255.0 }
}

fn stroke(tool: u32, pts: &[(f32, f32)]) -> Stroke {
    Stroke {
        layer: String::new(),
        tool,
        color: 0,
        argb: None,
        thickness: 2.0,
        points: pts.iter().map(|(x, y)| pt(*x, *y)).collect(),
    }
}

#[test]
fn a_blank_page_is_the_tablets() {
    // a new page of a Paper Pro Move (software 3.29), as rmfakecloud-rs keeps it, its author 1111...5555
    const MOVE: &str = "72654d61726b61626c65202e6c696e65732066696c652c2076657273696f6e3d36202020202020202020201900000000010109010c130000001011111111222233334444555555555555010007000000000101001f010121013100190000000000010a140100000024000000003400000000440000000054000000002c0000000000010d1c060000001f00002f000b2c050000001f000021013c050000001f000021015c0800000034030000b205000010000000000101011f000b2f000031014c030000001f00011c000000000102021f00012c0a0000001f00002c0200000000013c050000001f0000210123000000000102021f000b2c110000001f000c2c0900000007014c6179657220313c050000001f000021011a000000000101041f00012f000d3f00004f000054000000006c04000000022f000b";
    let who = Uuid::parse_str("11111111-2222-3333-4444-555555555555").unwrap();
    let hex: String = blank_page(820, 1458, who).iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(hex, MOVE);
    assert_eq!(lines::parse(&blank_page(820, 1458, who)).unwrap().size, Some((820.0, 1458.0)));
}

#[test]
fn strokes_round_trip_in_their_own_layer() {
    let page = blank_page(820, 1458, author(1));
    let mut box_ = stroke(17, &[(-100.0, 50.0), (100.0, 50.0), (100.0, 120.0)]);
    box_.argb = Some(0xFF11_2233);
    let line = stroke(15, &[(-120.0, 130.0), (120.0, 130.0)]);
    let out = write_strokes(&page, "Carried", &[box_.clone(), line.clone()], author(7)).unwrap();
    let read = read_strokes(&out).unwrap();
    assert_eq!(read.len(), 2);
    assert_eq!(read[0], Stroke { layer: "Carried".into(), ..box_ });
    assert_eq!(read[1], Stroke { layer: "Carried".into(), ..line });
    // the tablet's reader draws it, the new layer above "Layer 1"
    let drawn = lines::parse(&out).unwrap();
    assert_eq!(drawn.lines.len(), 2);
    assert_eq!(drawn.lines[0].points[0].x, -100.0 + 410.0, "x from the middle of the page");
    // every block of the page is still there as it was, apart from the authors
    let (old, new) = (File::parse(&page).unwrap(), File::parse(&out).unwrap());
    for b in old.blocks.iter().filter(|b| b.head[3] != v6::BLOCK_AUTHOR_IDS) {
        assert!(new.blocks.iter().any(|n| n.head == b.head && n.body == b.body), "block {:?} changed", b.head);
    }
    let authors = new.authors().unwrap();
    assert_eq!(authors.iter().map(|a| a.0).collect::<Vec<_>>(), [1, 2]);
    assert_eq!(authors[1].1, *author(7).as_bytes());
}

#[test]
fn writing_a_layer_again_replaces_it() {
    let page = blank_page(820, 1458, author(1));
    let once = write_strokes(&page, "Carried", &[stroke(17, &[(0.0, 0.0), (10.0, 10.0)])], author(7)).unwrap();
    let twice = write_strokes(&once, "Carried", &[stroke(15, &[(5.0, 5.0), (20.0, 20.0)])], author(7)).unwrap();
    let read = read_strokes(&twice).unwrap();
    assert_eq!(read.len(), 1, "{read:?}");
    assert_eq!(read[0].tool, 15);
    let f = File::parse(&twice).unwrap();
    // one layer group added, not two; the first stroke is a tombstone
    assert_eq!(f.blocks.iter().filter(|b| b.head[3] == v6::BLOCK_GROUP_ITEM).count(), 2);
    let lines: Vec<&Block> = f.blocks.iter().filter(|b| b.head[3] == v6::BLOCK_LINE_ITEM).collect();
    assert_eq!(lines.len(), 2);
    let mut r = Reader { d: &lines[0].body, p: 0 };
    assert!(v6::item_head(&mut r).unwrap().1.is_none(), "the old stroke is deleted");
    // the same author keeps its number, and every new id comes after every id before
    assert_eq!(f.authors().unwrap().len(), 2);
    let ids: Vec<Id> = items(&f).iter().filter(|p| p.seq.id.0 == 2).map(|p| p.seq.id).collect();
    assert!(ids.windows(2).all(|w| w[0].1 < w[1].1), "{ids:?}");
    assert!(ids.iter().all(|id| id.1 > File::parse(&page).unwrap().clock()));
}

#[test]
fn other_layers_and_the_tablets_strokes_stay() {
    // a page another program wrote, with a stroke in a layer without a label
    let tablet = crate::lines::tests::V6::new().line((0, 11), (1, 2), 17, 0, &[(1.0, 2.0), (3.0, 4.0)]).bytes();
    let out = write_strokes(&tablet, "Carried", &[stroke(15, &[(0.0, 0.0), (9.0, 9.0)])], author(9)).unwrap();
    let read = read_strokes(&out).unwrap();
    assert_eq!(read.iter().map(|s| (s.layer.as_str(), s.tool)).collect::<Vec<_>>(), [("", 17), ("Carried", 15)]);
    // the page lists no authors, but its stroke is by author 1: we write as another number
    let f = File::parse(&out).unwrap();
    let mine = f.authors().unwrap().iter().find(|a| a.1 == *author(9).as_bytes()).unwrap().0;
    assert_eq!(mine, 2);
    let tablet_ids: Vec<Id> = items(&File::parse(&tablet).unwrap()).iter().map(|p| p.seq.id).collect();
    assert!(items(&f).iter().filter(|p| p.seq.id.0 == 2).all(|p| !tablet_ids.contains(&p.seq.id)));
    assert!(write_strokes(b"reMarkable .lines file, version=5          ", "x", &[], author(1)).is_err());
}

#[test]
fn strokes_move_between_frames() {
    let s = stroke(17, &[(0.0, 0.0), (100.0, 0.0)]);
    // a PDF page as large as a Move's screen onto the Move's notebook paper
    let pdf = Frame::pdf_page(260.2205, 462.61417);
    assert!((pdf.w - 820.42).abs() < 0.01 && (pdf.x + 410.21).abs() < 0.01 && pdf.y == 0.0);
    let paper = Frame::paper(820.0, 1458.0);
    let t = pdf.onto(&paper);
    let moved = s.transformed(t);
    let k = 820.0 / pdf.w;
    assert!((moved.points[1].x as f64 - 100.0 * k).abs() < 1e-3, "{moved:?}");
    assert!((moved.thickness - 2.0 * k).abs() < 1e-9 && (moved.points[0].width as f64 - 2.5 * k).abs() < 1e-5);
    // and back
    let back = moved.transformed(paper.onto(&pdf));
    assert!((back.points[1].x - 100.0).abs() < 1e-3);
    // a quarter turn turns the direction with it
    let turned = s.transformed([0.0, 1.0, -1.0, 0.0, 0.0, 0.0]);
    let expected = (s.points[0].tilt + std::f32::consts::FRAC_PI_2).rem_euclid(std::f32::consts::TAU);
    assert!((turned.points[0].tilt - expected).abs() < 1e-4);
    assert_eq!(turned.points[1].y, 100.0);
    assert_eq!(Frame::of_page(&blank_page(820, 1458, author(1))), paper);
}

#[test]
fn the_ink_of_a_page_as_svg() {
    let page = blank_page(820, 1458, author(1));
    let out = write_strokes(&page, "Carried", &[stroke(17, &[(-50.0, 10.0), (50.0, 10.0)])], author(2)).unwrap();
    let svg = svg(&out, Frame::of_page(&out)).unwrap();
    assert!(svg.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"-410.0 0.0 820.0 1458.0\""), "{svg}");
    assert!(svg.contains("<path d=\"M-50.0 10.0 L50.0 10.0\""), "{svg}");
    assert!(svg.trim_end().ends_with("</svg>"));
    assert_eq!(svg, svg_with(&out, Frame::of_page(&out), Look::Screen).unwrap());
    assert!(svg_with(&out, Frame::of_page(&out), Look::Pdf).unwrap().contains("<path d=\"M-50.0 10.0 L50.0 10.0\""));
}

#[test]
fn a_page_with_typed_text_as_svg_draws_its_letters_marks_and_ink() {
    let fonts = crate::fonts::Fonts::free();
    let typed = crate::lines::page_with_markdown("# Shopping\n- Bread", author(1)).unwrap();
    let page = write_strokes(&typed, "Carried", &[stroke(17, &[(-50.0, 900.0), (50.0, 900.0)])], author(2)).unwrap();
    let frame = Frame::of_page(&page);
    let svg = page_svg(&page, frame, fonts).unwrap();
    assert!(svg.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"-410.0 0.0 820.0 1458.0\""), "{svg}");
    // every letter that is not a space is placed once, each different letter outlined once
    let letters = "ShoppingBread";
    assert_eq!(svg.matches("<use href=\"#g").count(), letters.len(), "{svg}");
    let distinct: std::collections::HashSet<char> = letters.chars().collect();
    assert_eq!(svg.matches("<path id=\"g").count(), distinct.len(), "{svg}");
    // placed where the layout puts them: the first letter at the start of the title's first run, on its baseline
    let laid = crate::lines::v6::scene_with(&page, fonts).unwrap().0.text;
    let first = &laid[0];
    let k = first.size / fonts.outline(first.face, 'S').1;
    assert!(
        svg.contains(&format!("transform=\"matrix({k:.5} 0 0 {:.5} {:.2} {:.2})\"", -k, first.x, first.y)),
        "{svg}"
    );
    // the bullet of the list item is drawn, and the ink lies on top of the text
    assert!(!crate::lines::v6::scene_with(&page, fonts).unwrap().0.shapes.is_empty());
    let marks = svg.find("<path d=").unwrap();
    assert!(marks < svg.find("<defs>").unwrap(), "{svg}");
    assert!(svg.rfind("<path d=\"M-50.0 900.0 L50.0 900.0\"").unwrap() > svg.find("</g>").unwrap(), "{svg}");
    // the text itself is not in the SVG: only the shapes of its letters
    assert!(!svg.contains("Shopping") && !svg.contains("Bread") && !svg.contains("<text"), "{svg}");
    // the ink alone, as before, has none of it
    let ink = svg_with(&page, frame, Look::Screen).unwrap();
    assert!(!ink.contains("<use") && ink.contains("<path d=\"M-50.0 900.0 L50.0 900.0\""), "{ink}");
    assert!(page_svg(&[0u8; 40], frame, fonts).is_err());
}

#[test]
fn authors_are_stored_in_the_order_the_content_writes_them() {
    // A Paper Pro Move's page whose .content names its author f33d7d92-15ac-579f-bdf2-004a26398e22 stores that
    // uuid's 16 bytes as they are written, not swapped (the AuthorIds block of a real page).
    let real = hex::decode("010c1300000010f33d7d9215ac579fbdf2004a26398e220100").unwrap();
    let who = Uuid::parse_str("f33d7d92-15ac-579f-bdf2-004a26398e22").unwrap();
    let page = blank_page(820, 1458, who);
    assert!(page.windows(real.len()).any(|w| w == real), "the author block is the tablet's");
    assert_eq!(crate::lines::parse(&page).unwrap().authors, vec![(1, who.to_string())]);

    // an author added by write_strokes reads back as itself too
    let other = Uuid::parse_str("0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d").unwrap();
    let written = write_strokes(&page, "Carried", &[], other).unwrap();
    let authors = crate::lines::parse(&written).unwrap().authors;
    assert!(authors.contains(&(2, other.to_string())), "{authors:?}");
}

/// `page` with the strokes of its layer `layer` moved into a group of their own inside that layer, as software 3.29
/// keeps strokes the owner grouped.
fn nested(page: &[u8], layer: Id) -> Vec<u8> {
    let mut f = File::parse(page).unwrap();
    let (node, item) = ((0, 200), (0, 201));
    let left = last_in(&items(&f), layer);
    let id_bytes = |id: Id| {
        let mut w = W::default();
        w.id(1, id);
        w.d
    };
    let (old, new) = (id_bytes(layer), id_bytes(node));
    for b in f.blocks.iter_mut().filter(|b| b.head[3] == v6::BLOCK_LINE_ITEM && b.body.starts_with(&old)) {
        b.body.splice(..old.len(), new.iter().copied());
    }
    let mut tree = W::default();
    tree.id(1, node);
    tree.id(2, v6::END);
    tree.byte(3, 1);
    tree.sub(4, |w| w.id(1, layer));
    f.insert_after(&[BLOCK_SCENE_TREE], Block { head: [0, 1, 1, BLOCK_SCENE_TREE], body: tree.d });
    let mut n = W::default();
    n.id(1, node);
    n.sub(2, |w| {
        w.id(1, (0, 0));
        w.sub(2, |w| w.string(""));
    });
    f.insert_after(&[v6::BLOCK_TREE_NODE], Block { head: [0, 1, 2, v6::BLOCK_TREE_NODE], body: n.d });
    let mut g = W::default();
    item_head(&mut g, &v6::Seq { parent: layer, id: item, left, right: v6::END }, 0);
    g.sub(6, |w| {
        w.d.push(v6::ITEM_GROUP);
        w.id(2, node);
    });
    f.insert_after(&[v6::BLOCK_GROUP_ITEM], Block { head: [0, 1, 1, v6::BLOCK_GROUP_ITEM], body: g.d });
    f.bytes()
}

#[test]
fn strokes_in_a_group_inside_the_layer_are_replaced_too() {
    let page = blank_page(820, 1458, author(1));
    let two = [stroke(17, &[(0.0, 0.0), (10.0, 10.0)]), stroke(15, &[(5.0, 5.0), (20.0, 20.0)])];
    let flat = write_strokes(&page, "Layer 1", &two, author(1)).unwrap();
    let grouped = nested(&flat, (0, 11));
    let read = read_strokes(&grouped).unwrap();
    assert!(read.len() == 2 && read.iter().all(|s| s.layer == "Layer 1"), "{read:?}");
    // emptying the layer takes the grouped strokes off too
    assert!(read_strokes(&write_strokes(&grouped, "Layer 1", &[], author(7)).unwrap()).unwrap().is_empty());
    // and writing it replaces them
    let out = write_strokes(&grouped, "Layer 1", &[stroke(2, &[(1.0, 1.0), (2.0, 2.0)])], author(7)).unwrap();
    let read = read_strokes(&out).unwrap();
    assert_eq!(read.iter().map(|s| (s.layer.as_str(), s.tool)).collect::<Vec<_>>(), [("Layer 1", 2)]);
}
