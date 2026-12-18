//! `text` with the `rmapi` binary against a fake cloud: the typed text of a notebook as Markdown.

mod common;

use common::{FakeCloud, meta};

fn sample(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/../rmapi/tests/fixtures/rm6/{name}.rm", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

#[test]
fn text_prints_the_typed_text_as_markdown() {
    let c = FakeCloud::start();
    let content = br#"{"fileType":"notebook","formatVersion":2,"cPages":{"pages":[
        {"id":"b","idx":{"timestamp":"1:1","value":"ba"}},
        {"id":"ink","idx":{"timestamp":"1:2","value":"bb"}},
        {"id":"a","idx":{"timestamp":"1:3","value":"bc"}}]}}"#;
    let (first, ink, last) = (sample("keyboard-checkboxes-and-bullets"), sample("writing_tools"), sample("Normal_AB"));
    let row = c.doc(
        "n1",
        &[
            (".metadata", &meta("Notes", "DocumentType", "")),
            (".content", content),
            ("/b.rm", &first),
            ("/ink.rm", &ink),
            ("/a.rm", &last),
        ],
    );
    c.set_root(&[row]);

    let (code, out, err) = c.rmapi(&["-ni", "text", "Notes"]);
    assert_eq!(code, 0, "{out}{err}");
    let want =
        "# This is a text test file\n- [ ] checkbox\n- bullet\nsmall\n### medium\n# large\n- [x] crossed check\n\nAB";
    assert_eq!(out, format!("{want}\n"), "pages with typed text, in the order of the document");

    let (code, out, err) = c.rmapi(&["-ni", "-json", "text", "-o", "notes.md", "Notes"]);
    assert_eq!(code, 0, "{out}{err}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["markdown"], want);
    assert_eq!(v["pages"].as_array().unwrap().len(), 2);
    assert_eq!(v["pages"][1]["id"], "a");
    assert_eq!(v["path"], "/Notes");
    assert_eq!(std::fs::read_to_string(c.dir.path().join("notes.md")).unwrap(), format!("{want}\n"));

    let (code, _, _) = c.rmapi(&["-ni", "text", "Nothing"]);
    assert_eq!(code, 3);
}

#[test]
fn typed_text_and_page_errors_are_printed_without_control_characters() {
    let c = FakeCloud::start();
    let mut page = sample("Normal_AB");
    let at = page.windows(2).position(|w| w == b"AB").unwrap();
    page[at] = 0x1b;
    let content = br#"{"fileType":"notebook","formatVersion":2,"cPages":{"pages":[
        {"id":"a","idx":{"timestamp":"1:1","value":"ba"}},
        {"id":"b","idx":{"timestamp":"1:2","value":"bb"}}]}}"#;
    let row = c.doc(
        "n1",
        &[
            (".metadata", &meta("Notes", "DocumentType", "")),
            (".content", content),
            ("/a.rm", &page),
            ("/b.rm", b"not a page"),
        ],
    );
    c.set_root(&[row]);
    let (code, out, err) = c.rmapi(&["-ni", "text", "Notes"]);
    assert_eq!(code, 0, "{out}{err}");
    assert_eq!(out, "?B\n");
    assert!(err.contains("page b: "), "{err}");
    assert!(!err.chars().any(|c| c.is_control() && c != '\n'), "{err}");
}
