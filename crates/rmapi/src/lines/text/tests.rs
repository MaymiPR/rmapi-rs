use super::*;
use crate::lines;

const AUTHOR: &str = "0f0e0d0c-0b0a-0908-0706-050403020100";

fn author() -> Uuid {
    Uuid::parse_str(AUTHOR).unwrap()
}

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/tests/fixtures/rm6/{name}.rm", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

fn md_of(page: &[u8]) -> String {
    lines::markdown(page).unwrap().unwrap_or_default()
}

fn text_of(page: &[u8]) -> TextBlock {
    text_block(&File::parse(page).unwrap()).unwrap().unwrap()
}

/// The pages of the fixtures with typed text, and their text as rmObsidian reads it.
const FIXTURES: [(&str, &str); 8] = [
    ("Bold_Heading_Bullet_Normal", "### A\n# new line\n- B is a letter of the alphabet\nC"),
    ("Normal_AB", "AB"),
    ("abcd.text", "abc"),
    (
        "keyboard-checkboxes-and-bullets",
        "# This is a text test file\n- [ ] checkbox\n- bullet\nsmall\n### medium\n# large\n- [x] crossed check",
    ),
    (
        "move_lists",
        "Lists, 3 levels\n- Fcd\n\t- Gbfg\n\t\t- Gvb\n1. Fg\n\t1. Fff\n\t\t1. V\n- [ ] Gdg\n\t- [ ] Bgfd\n\t\t- [ ] Cgfb",
    ),
    ("text_and_strokes", "abed"),
    ("text_multiple_lines", "# text 1\ntext 2\ntext 3\n        text 4\ntext 5\n\n\ntext 8\n\n\n\n\ntext 13"),
    ("writing_tools_with_text", "# text"),
];

#[test]
fn a_text_block_reads_and_writes_back_byte_for_byte() {
    // rmscene's simple_text_document("Hi"): its RootTextBlock
    let body = hex::decode("1f00002c3e0000001c220000001c1d000000010c170000002f01103f00004f000054000000006c04000000020148692c120000001c0d0000000100001f010f2c0200000011013c100000000000000000407dc00000000000406d404400006a44").unwrap();
    let t = TextBlock::parse(&body).unwrap();
    assert_eq!(t.items.len(), 1);
    assert_eq!(t.items[0].value, TextValue::Text("Hi".into()));
    assert_eq!(t.paragraphs().iter().map(Para::plain).collect::<Vec<_>>(), ["Hi"]);
    assert_eq!(t.bytes(), body);
    // a value the writer does not know is refused, not dropped
    let mut odd = body.clone();
    odd.extend([0x51, 7]);
    assert!(TextBlock::parse(&odd).is_ok(), "a value after the width is kept as it is");
    let mut inner = body.clone();
    inner[0] = 0x0f;
    assert!(TextBlock::parse(&inner).is_err());
}

#[test]
fn the_fixtures_are_written_back_as_read() {
    for (name, md) in FIXTURES {
        let raw = fixture(name);
        assert_eq!(md_of(&raw), md, "{name}");
        let f = File::parse(&raw).unwrap();
        assert_eq!(f.bytes(), raw, "{name}: written back as read");
        let t = text_block(&f).unwrap().unwrap();
        let blk = f.blocks.iter().find(|b| b.kind() == v6::BLOCK_ROOT_TEXT).unwrap();
        assert_eq!(t.bytes(), blk.body, "{name}: the text block");
        // the text as it is keeps the page's characters and their ids. A paragraph without a stored style gets one,
        // an empty last line goes (the Markdown has none), and an indented line of body text loses its indent, as in
        // rmObsidian.
        let same = set_markdown(&raw, md, author()).unwrap();
        if name != "text_multiple_lines" {
            assert_eq!(md_of(&same), md, "{name}");
            let kept = text_of(&raw).visible();
            assert!(text_of(&same).visible().iter().all(|c| kept.contains(c)), "{name}");
            assert_eq!(set_markdown(&same, md, author()).unwrap(), same, "{name}: nothing to change the second time");
        }
    }
    // a page without typed text and no text to write stays as it is
    let ink = fixture("writing_tools");
    assert_eq!(set_markdown(&ink, "", author()).unwrap(), ink);
    assert_eq!(set_markdown(&ink, "  \n", author()).unwrap(), ink);
}

#[test]
fn a_blank_page_takes_text_and_reads_it_back() {
    let md = "# Title\nBody with **bold** and *italic*\n- one\n\t- two\n- [ ] open\n- [x] done\n1. first\n2. second\n## Sub one\n### Sub two";
    let raw = page_with_markdown(md, author()).unwrap();
    let p = lines::parse(&raw).unwrap();
    assert!(p.lines.is_empty() && !p.text.is_empty());
    assert_eq!(p.size, Some((820.0, 1458.0)));
    assert_eq!(p.authors, vec![(1, AUTHOR.to_string())], "one author, as the tablet stores it");
    // formatting codes arrive with the words when the page is made in one go
    assert_eq!(md_of(&raw), md);
    // the count of characters and lines the tablet keeps
    let plain = "Title\nBody with bold and italic\none\ntwo\nopen\ndone\nfirst\nsecond\nSub one\nSub two";
    let f = File::parse(&raw).unwrap();
    let info = &f.blocks.iter().find(|b| b.kind() == v6::BLOCK_PAGE_INFO).unwrap().body;
    let mut r = Reader { d: info, p: 0 };
    let counts: Vec<u32> = (1..=5).map(|i| r.int(i).unwrap()).collect();
    assert_eq!(counts[2..4], [plain.chars().count() as u32 + 1, 10]);
    // an empty text is a blank page
    assert_eq!(page_with_markdown("", author()).unwrap(), crate::ink::blank_page(820, 1458, author()));
}

/// What rmObsidian writes comes back as it was written, from a blank page and as an edit of another text.
#[test]
fn markdown_round_trips() {
    let texts = [
        "Plain text",
        "# Title\n## Subheading\n### Small heading\nBody",
        "- one\n\t- two\n\t\t- three\n- four",
        "1. first\n2. second\n\t1. inner\n\t2. inner two\n3. third",
        "- [x] done\n\t- [x] done below\n- [ ] open\n\t- [ ] open below",
        "Some **bold**, some *italic* and ***both*** words",
        "Lines\n\nwith empty ones\n\n\nbetween",
        "Lists, 3 levels\n- Fcd\n\t- Gbfg\n\t\t- Gvb\n1. Fg\n\t1. Fff\n\t\t1. V\n- [ ] Gdg\n\t- [ ] Bgfd\n\t\t- [ ] Cgfb",
        "Ünïcödé and emoji 🎉 stay",
    ];
    let mut page = page_with_markdown("", author()).unwrap();
    for md in texts {
        assert_eq!(md_of(&page_with_markdown(md, author()).unwrap()), md, "from a blank page");
        page = set_markdown(&page, md, author()).unwrap();
        assert_eq!(md_of(&page), md, "as an edit");
        assert_eq!(set_markdown(&page, md, author()).unwrap(), page, "nothing to change the second time");
        lines::parse(&page).unwrap();
    }
    // the fixtures' pages, written by the tablet, take another text and give it back
    for (name, _) in FIXTURES {
        let out = set_markdown(&fixture(name), texts[3], author()).unwrap();
        assert_eq!(md_of(&out), texts[3], "{name}");
    }
}

#[test]
fn edits_keep_what_did_not_change() {
    let first = "Hello world\nSecond line";
    let page = page_with_markdown(first, author()).unwrap();
    let before: HashMap<char, Id> = text_of(&page).visible().into_iter().collect();
    let low = clock(&page).unwrap();
    let page = set_markdown(&page, "Hello there world\nSecond line\nThird", author()).unwrap();
    assert_eq!(md_of(&page), "Hello there world\nSecond line\nThird");
    // the letters that stayed kept their ids, the new ones come after the clock
    let t = text_of(&page);
    let after: HashMap<char, Id> = t.visible().into_iter().collect();
    assert_eq!(before[&'H'], after[&'H']);
    assert_eq!(before[&'S'], after[&'S']);
    assert!(after[&'T'].1 > low && after[&'T'].0 == 1);
    // a deletion leaves a tombstone
    let page = set_markdown(&page, "Hello world\nThird", author()).unwrap();
    let t = text_of(&page);
    assert_eq!(md_of(&page), "Hello world\nThird");
    assert!(t.items.iter().any(|i| i.deleted > 0));
    // and the page still parses for the export
    lines::parse(&page).unwrap();
    // the clock moved past everything
    assert!(clock(&page).unwrap() >= 10);
}

#[test]
fn check_boxes_follow_the_tablets_rules() {
    let md = "- [ ] parent\n\t- [ ] child one\n\t- [ ] child two";
    let page = page_with_markdown(md, author()).unwrap();
    // ticking the parent ticks the children through it
    let ticked = set_markdown(&page, "- [x] parent\n\t- [ ] child one\n\t- [ ] child two", author()).unwrap();
    assert_eq!(md_of(&ticked), "- [x] parent\n\t- [x] child one\n\t- [x] child two");
    // and unticking it unticks them
    let unticked = set_markdown(&ticked, "- [ ] parent\n\t- [x] child one\n\t- [x] child two", author()).unwrap();
    assert_eq!(md_of(&unticked), md);
    // one child ticked on its own: the parent is partly done
    let part = set_markdown(&page, "- [ ] parent\n\t- [x] child one\n\t- [ ] child two", author()).unwrap();
    let t = text_of(&part);
    let paras = t.paragraphs();
    let (code, extra, _) = t.style(paras[0].start).unwrap();
    assert_eq!((code, extra.get(&3).map(|v| v >> 8)), (6, Some(2)));
    assert_eq!(md_of(&part), "- [ ] parent\n\t- [x] child one\n\t- [ ] child two");
}

/// What the server of a self-hosted cloud does with the public items: who wrote which text since a clock.
#[test]
fn whose_text_is_whose() {
    let raw = page_with_markdown("Base", author()).unwrap();
    let low = clock(&raw).unwrap();
    // someone else (the tablet) adds a word
    let other = Uuid::new_v4();
    let raw2 = set_markdown(&raw, "Base tablet", other).unwrap();
    let number = |who: &str| {
        lines::parse(&raw2).unwrap().authors.iter().find(|a| a.1 == who).map(|a| a.0 as u8).expect("an author")
    };
    let (me, them) = (number(AUTHOR), number(&other.to_string()));
    assert_ne!(me, them);
    let items = text_items(&raw2).unwrap();
    let apart: Vec<&TextItem> = items
        .iter()
        .filter(|i| i.deleted == 0 && matches!(&i.value, TextValue::Text(s) if !s.is_empty()) && i.id.0 != me)
        .filter(|i| i.id.1 > low)
        .collect();
    assert_eq!(apart.len(), 1);
    assert_eq!(apart[0].value, TextValue::Text(" tablet".into()));
    let without = |who: Option<u8>| {
        let out =
            delete_text_items(&raw2, |i| who.is_none_or(|w| i.id.0 == w) && low < i.id.1 && i.id.1 < ANCHOR_LIMIT)
                .unwrap();
        md_of(&out)
    };
    assert_eq!(without(Some(them)), "Base");
    assert_eq!(without(None), "Base");
    assert_eq!(without(Some(me)), "Base tablet");
    assert_eq!(delete_text_items(&raw2, |_| false).unwrap(), raw2, "nothing deleted, nothing changed");
    assert!(text_items(&fixture("writing_tools")).unwrap().is_empty());
}

#[test]
fn a_page_with_ink_takes_text_and_keeps_its_ink() {
    let raw = fixture("writing_tools");
    let before = lines::parse(&raw).unwrap();
    let out = set_markdown(&raw, "Typed on top", author()).unwrap();
    let after = lines::parse(&out).unwrap();
    assert_eq!(before.lines, after.lines);
    assert_eq!(md_of(&out), "Typed on top");
    // the blocks of the page are all there, as they were, with the text block after the scene's own
    let (old, new) = (File::parse(&raw).unwrap(), File::parse(&out).unwrap());
    for b in old.blocks.iter().filter(|b| b.kind() != v6::BLOCK_AUTHOR_IDS && b.kind() != v6::BLOCK_PAGE_INFO) {
        assert!(new.blocks.iter().any(|n| n.head == b.head && n.body == b.body));
    }
    assert_eq!(new.blocks.len(), old.blocks.len() + 1 + usize::from(old.authors().unwrap().is_empty()));
}

#[test]
fn not_a_v6_page() {
    assert!(set_markdown(b"reMarkable .lines file, version=5          ", "x", author()).is_err());
    assert!(set_markdown(b"short", "x", author()).is_err());
    assert!(text_items(b"short").is_err());
}

#[test]
fn opcodes_by_line() {
    let a: Vec<char> = "one\ntwo\nthree".chars().collect();
    let b: Vec<char> = "one\ntwo!\nfour\nthree".chars().collect();
    let ops = flat_opcodes(&a, &b);
    // every old and new character is accounted for, in order
    let (mut i, mut j) = (0, 0);
    for (_, i1, i2, j1, j2) in &ops {
        assert_eq!((*i1, *j1), (i, j));
        i = *i2;
        j = *j2;
    }
    assert_eq!((i, j), (a.len(), b.len()));
    // the edited line keeps what stayed: "two" is equal, "!" inserted
    assert!(ops.iter().any(|o| o.0 == Tag::Insert && b[o.3..o.4] == ['!']));
}
