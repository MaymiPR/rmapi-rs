//! The files of a new document: `.metadata` and `.content` the way the current firmware writes them, around a PDF,
//! an EPUB or a `.rm` page, or the files of an `.rmdoc` archive.

use std::io::Read;
use std::path::Path;

use serde_json::{Value, json};

use crate::document::{COLLECTION_TYPE, DOCUMENT_TYPE, JsonObject};
use crate::error::{Error, Result};
use crate::sync::write::now_ms;

/// The kinds of file `put` accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A PDF file.
    Pdf,
    /// An EPUB file.
    Epub,
    /// One notebook page in the `.lines` format.
    Rm,
    /// A document exported by the tablet or by `get`.
    Rmdoc,
}

impl Kind {
    /// The kind for a file extension (any case), or `None` when `put` does not accept it.
    pub fn from_extension(ext: &str) -> Option<Kind> {
        match ext.to_ascii_lowercase().as_str() {
            "pdf" => Some(Kind::Pdf),
            "epub" => Some(Kind::Epub),
            "rm" => Some(Kind::Rm),
            "rmdoc" => Some(Kind::Rmdoc),
            _ => None,
        }
    }
}

/// The document name and kind for a local file: its name without the extension. Splits on both `/` and `\` on
/// Windows, so `dir\file.pdf` becomes `file`.
pub fn name_and_kind(path: &Path) -> Result<(String, Kind)> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    let kind = Kind::from_extension(ext)
        .ok_or_else(|| Error::Invalid(format!("unsupported file extension: {ext} (use pdf, epub, rm or rmdoc)")))?;
    let name = path.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string();
    if name.is_empty() {
        return Err(Error::Invalid("file name is invalid".into()));
    }
    Ok((name, kind))
}

/// Choices for a new document's `.content`.
#[derive(Debug, Clone, Default)]
pub struct ContentOptions {
    /// Show the first page as the cover (`coverPageNumber` 0 instead of -1).
    pub cover_first_page: bool,
    /// The page to open at, 0-based.
    pub current_page: Option<usize>,
    /// `fullpage` or `off`; `None` leaves the tablet's default (adaptive).
    pub contrast: Option<String>,
    /// Tag names to add to the document.
    pub tags: Vec<String>,
    /// Write formatVersion 1 content, as the Go rmapi did.
    pub legacy: bool,
}

/// A fresh `.metadata` for a document or folder.
pub fn new_metadata(name: &str, kind: &str, parent: &str, last_opened_page: usize) -> JsonObject {
    let now = now_ms().to_string();
    let mut m = JsonObject::default();
    m.set("createdTime", now.clone());
    m.set("lastModified", now);
    if kind == DOCUMENT_TYPE {
        m.set("lastOpened", "");
        m.set("lastOpenedPage", last_opened_page);
    }
    m.set("new", false);
    m.set("parent", parent);
    m.set("pinned", false);
    m.set("source", "");
    m.set("type", kind);
    m.set("visibleName", name);
    m.set("version", 1);
    m
}

/// The number of pages of a PDF, when it can be read.
pub fn pdf_page_count(data: &[u8]) -> Option<usize> {
    lopdf::Document::load_mem(data).ok().map(|d| d.get_pages().len())
}

/// A `.content` for a new document of `file_type` (`pdf`, `epub` or `notebook`) whose pages are `page_ids`. For a
/// PDF, page `i` shows PDF page `i`.
pub fn new_content(file_type: &str, page_ids: &[String], size_in_bytes: usize, o: &ContentOptions) -> JsonObject {
    let now = now_ms();
    let tags: Vec<Value> = o.tags.iter().map(|t| json!({"name": t, "timestamp": now})).collect();
    let current = o.current_page.unwrap_or(0).min(page_ids.len().saturating_sub(1));
    let cover = if o.cover_first_page { 0 } else { -1 };
    let mut c = JsonObject::default();
    if o.legacy {
        c.set("coverPageNumber", cover);
        c.set("dummyDocument", false);
        c.set(
            "extraMetadata",
            json!({"LastPen": "Finelinerv2", "LastTool": "Finelinerv2", "LastFinelinerv2Size": "1"}),
        );
        c.set("fileType", file_type);
        c.set("fontName", "");
        c.set("formatVersion", 1);
        c.set("lastOpenedPage", current);
        c.set("lineHeight", -1);
        c.set("margins", 180);
        c.set("orientation", "portrait");
        c.set("pageCount", page_ids.len());
        c.set("pages", page_ids.to_vec());
        if file_type == "pdf" {
            c.set("redirectionPageMap", (0..page_ids.len()).collect::<Vec<_>>());
        }
        c.set("tags", tags);
        c.set("textScale", 1);
        c.set("transform", json!({"m11":1,"m12":0,"m13":0,"m21":0,"m22":1,"m23":0,"m31":0,"m32":0,"m33":1}));
    } else {
        // formatVersion 2: the page list is a CRDT. Every value written here is authored by one new author (index
        // 1 in `uuids`), with counters that start at 1.
        let author = uuid::Uuid::new_v4().to_string();
        let mut counter = 0;
        let mut stamp = || {
            counter += 1;
            format!("1:{counter}")
        };
        let idx = fractional_indexes(page_ids.len());
        let pages: Vec<Value> = page_ids
            .iter()
            .enumerate()
            .map(|(i, id)| {
                let mut p = json!({"id": id, "idx": {"timestamp": stamp(), "value": idx[i]}});
                if file_type == "pdf" {
                    p["redir"] = json!({"timestamp": stamp(), "value": i});
                }
                if file_type == "notebook" {
                    p["template"] = json!({"timestamp": stamp(), "value": "Blank"});
                }
                p
            })
            .collect();
        let last_opened = page_ids.get(current).cloned().unwrap_or_default();
        let original = if file_type == "pdf" { page_ids.len() as i64 } else { -1 };
        c.set(
            "cPages",
            json!({
                "lastOpened": {"timestamp": stamp(), "value": last_opened},
                "original": {"timestamp": stamp(), "value": original},
                "pages": pages,
                "uuids": [{"first": author, "second": 1}],
            }),
        );
        c.set("coverPageNumber", cover);
        c.set("documentMetadata", json!({}));
        c.set("extraMetadata", json!({}));
        c.set("fileType", file_type);
        c.set("fontName", "");
        c.set("formatVersion", 2);
        c.set("lineHeight", -1);
        c.set("orientation", "portrait");
        c.set("pageCount", page_ids.len());
        c.set("pageTags", json!([]));
        c.set("sizeInBytes", size_in_bytes.to_string());
        c.set("tags", tags);
        c.set("textAlignment", "justify");
        c.set("textScale", 1);
        c.set("zoomMode", "bestFit");
    }
    if let Some(f) = &o.contrast {
        c.set("viewBackgroundFilter", f.as_str());
    }
    let mut sorted = JsonObject::default();
    let mut keys: Vec<&String> = c.0.keys().collect();
    keys.sort();
    for k in keys {
        sorted.0.insert(k.clone(), c.0[k].clone());
    }
    sorted
}

/// `n` strings in increasing order for `idx`: `ba`, `bb`, ... `bz`, then a letter longer as needed.
pub fn fractional_indexes(n: usize) -> Vec<String> {
    let mut width = 1;
    while 26usize.pow(width as u32) < n {
        width += 1;
    }
    (0..n)
        .map(|mut i| {
            let mut digits = vec![b'a'; width];
            for d in digits.iter_mut().rev() {
                *d = b'a' + (i % 26) as u8;
                i /= 26;
            }
            format!("b{}", String::from_utf8(digits).expect("ascii"))
        })
        .collect()
}

/// Named file contents.
pub type Files = Vec<(String, Vec<u8>)>;

/// The most a document archive may unpack to, all its files together: 1 GiB.
pub const MAX_UNZIPPED: u64 = 1 << 30;

/// Reads one archive entry, taking its size from `left`, the room still allowed for the archive. An archive that
/// unpacks to more than [`MAX_UNZIPPED`] is an error, whatever its entries' headers claim.
pub(crate) fn read_entry(f: &mut impl Read, left: &mut u64) -> Result<Vec<u8>> {
    let mut buf = Vec::new();
    f.take(*left + 1).read_to_end(&mut buf)?;
    *left = left
        .checked_sub(buf.len() as u64)
        .ok_or_else(|| Error::Invalid(format!("the archive unpacks to more than {MAX_UNZIPPED} bytes")))?;
    Ok(buf)
}

/// The files of an `.rmdoc` (or zip) archive, with the document id they belong to. Entry names that would leave
/// the document (absolute, `..`, backslashes) are refused.
pub fn read_rmdoc(data: &[u8]) -> Result<(String, Files)> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(data))?;
    let mut files = Vec::new();
    let mut id = None;
    let mut left = MAX_UNZIPPED;
    for i in 0..z.len() {
        let mut f = z.by_index(i)?;
        if f.is_dir() {
            continue;
        }
        let name = f.name()?.into_owned();
        if name.starts_with('/') || name.contains('\\') || name.split('/').any(|p| p == ".." || p.is_empty()) {
            return Err(Error::Invalid(format!("archive entry '{name}' is not a document file")));
        }
        if let Some(stem) = name.strip_suffix(".content").filter(|s| !s.contains('/')) {
            id = Some(stem.to_string());
        }
        let buf = read_entry(&mut f, &mut left)?;
        files.push((name, buf));
    }
    let id = id
        .or_else(|| files.iter().find_map(|(n, _)| n.strip_suffix(".metadata").map(str::to_string)))
        .ok_or_else(|| Error::Invalid("could not determine the document id: no .content or .metadata".into()))?;
    if files.iter().any(|(n, _)| !n.starts_with(&id)) {
        return Err(Error::Invalid(format!("the archive holds files of more than one document ({id})")));
    }
    Ok((id, files))
}

/// A new random document or folder id, as the tablet makes them.
pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// The files of a new, empty folder `name` with id `id` inside folder `parent` (`""` is the top).
pub fn folder_files(id: &str, parent: &str, name: &str) -> Files {
    let meta = new_metadata(name, COLLECTION_TYPE, parent, 0);
    vec![(format!("{id}.metadata"), meta.to_bytes()), (format!("{id}.content"), b"{}".to_vec())]
}

/// The files of a new document with id `id` named `name` in folder `parent`, around `data` of kind `kind`: the
/// payload (`<id>.pdf`, `<id>.epub` or one page `<id>/<page>.rm`), a `.metadata` and a formatVersion 2 `.content`
/// (formatVersion 1 with [`ContentOptions::legacy`]). A PDF gets one page id per page. For an `.rmdoc` use
/// [`rmdoc_files`].
pub fn document_files(
    id: &str,
    parent: &str,
    name: &str,
    kind: Kind,
    data: Vec<u8>,
    o: &ContentOptions,
) -> Result<Files> {
    let (file_type, payload_name, pages): (&str, String, Vec<String>) = match kind {
        Kind::Pdf => {
            let n = pdf_page_count(&data).unwrap_or_else(|| {
                log::warn!("cannot read the page count of {name}; the tablet counts the pages");
                0
            });
            ("pdf", format!("{id}.pdf"), (0..n).map(|_| new_id()).collect())
        }
        Kind::Epub => ("epub", format!("{id}.epub"), Vec::new()),
        Kind::Rm => {
            let page = new_id();
            ("notebook", format!("{id}/{page}.rm"), vec![page])
        }
        Kind::Rmdoc => return Err(Error::Invalid("an .rmdoc brings its own files; use rmdoc_files".into())),
    };
    if let Some(p) = o.current_page
        && p >= pages.len().max(1)
    {
        return Err(Error::Invalid(format!("page {} is past the last page ({})", p + 1, pages.len())));
    }
    let content = new_content(file_type, &pages, data.len(), o);
    let meta = new_metadata(name, DOCUMENT_TYPE, parent, o.current_page.unwrap_or(0));
    Ok(vec![
        (payload_name, data),
        (format!("{id}.metadata"), meta.to_bytes()),
        (format!("{id}.content"), content.to_bytes()),
    ])
}

/// The files of an `.rmdoc` archive placed in folder `parent` as `name`, with the id it holds. Every field of its
/// `.metadata` stays except `parent`, `visibleName` and `lastModified`; an archive without one gets a new one.
pub fn rmdoc_files(parent: &str, name: &str, data: &[u8]) -> Result<(String, Files)> {
    let (id, mut files) = read_rmdoc(data)?;
    let meta_name = format!("{id}.metadata");
    let mut meta = match files.iter().find(|(n, _)| *n == meta_name) {
        Some((_, m)) => JsonObject::parse(m)?,
        None => new_metadata(name, DOCUMENT_TYPE, parent, 0),
    };
    meta.set("parent", parent);
    meta.set("visibleName", name);
    meta.set("lastModified", now_ms().to_string());
    files.retain(|(n, _)| *n != meta_name);
    files.push((meta_name, meta.to_bytes()));
    Ok((id, files))
}

#[cfg(test)]
pub(crate) mod tests {
    #[test]
    fn an_archive_unpacks_within_its_room() {
        let mut left = 10;
        assert_eq!(super::read_entry(&mut &[7u8; 10][..], &mut left).unwrap().len(), 10);
        assert_eq!(left, 0);
        let mut left = 5;
        assert!(super::read_entry(&mut &[7u8; 10][..], &mut left).is_err());
    }

    use super::*;
    use std::io::Write;

    #[test]
    fn names_on_every_system() {
        let (n, k) = name_and_kind(Path::new("dir/Report.final.PDF")).unwrap();
        assert_eq!((n.as_str(), k), ("Report.final", Kind::Pdf));
        #[cfg(windows)]
        assert_eq!(name_and_kind(Path::new("_work\\rmapi-test\\rea-sample.pdf")).unwrap().0, "rea-sample");
        assert!(name_and_kind(Path::new("notes.txt")).is_err());
    }

    #[test]
    fn indexes_sort() {
        let i = fractional_indexes(30);
        assert_eq!(i[0], "baa");
        assert_eq!(fractional_indexes(2), ["ba", "bb"]);
        let mut sorted = i.clone();
        sorted.sort();
        assert_eq!(i, sorted);
        assert_eq!(i.iter().collect::<std::collections::HashSet<_>>().len(), 30);
    }

    #[test]
    fn content_v2_for_a_pdf() {
        let ids: Vec<String> = (0..3).map(|i| format!("p{i}")).collect();
        let o = ContentOptions { current_page: Some(1), tags: vec!["work".into()], ..Default::default() };
        let c = crate::document::Content(new_content("pdf", &ids, 1234, &o));
        assert_eq!(c.format_version(), 2);
        let pages = c.pages();
        assert_eq!(pages.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["p0", "p1", "p2"]);
        assert_eq!(pages[2].redirect, Some(2));
        assert_eq!(c.tags(), ["work"]);
        assert_eq!(c.0.str("sizeInBytes"), Some("1234"));
        assert_eq!(c.0.0["cPages"]["lastOpened"]["value"], "p1");
        assert_eq!(c.0.0["cPages"]["original"]["value"], 3);
        assert_eq!(c.0.int("coverPageNumber"), Some(-1));
        let keys: Vec<_> = c.0.0.keys().cloned().collect();
        let mut sorted = keys.clone();
        sorted.sort();
        assert_eq!(keys, sorted, "keys in the tablet's order");
    }

    #[test]
    fn content_v1_on_request() {
        let ids = vec!["p".to_string()];
        let o =
            ContentOptions { legacy: true, cover_first_page: true, contrast: Some("off".into()), ..Default::default() };
        let c = crate::document::Content(new_content("pdf", &ids, 1, &o));
        assert_eq!(c.format_version(), 1);
        assert_eq!(c.pages()[0].redirect, Some(0));
        assert_eq!(c.0.int("coverPageNumber"), Some(0));
        assert_eq!(c.0.str("viewBackgroundFilter"), Some("off"));
    }

    fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (n, d) in entries {
            w.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
            w.write_all(d).unwrap();
        }
        w.finish().unwrap().into_inner()
    }

    #[test]
    fn rmdoc_archives() {
        let (id, files) =
            read_rmdoc(&zip_of(&[("abc.content", b"{}"), ("abc.metadata", b"{}"), ("abc/p1.rm", b"x")])).unwrap();
        assert_eq!(id, "abc");
        assert_eq!(files.len(), 3);
        assert!(read_rmdoc(&zip_of(&[("abc.content", b"{}"), ("../evil", b"x")])).is_err());
        assert!(read_rmdoc(&zip_of(&[("abc.content", b"{}"), ("other.metadata", b"x")])).is_err());
        assert!(read_rmdoc(&zip_of(&[("abc.pdf", b"x")])).is_err());
    }

    #[test]
    fn page_count_of_a_pdf() {
        assert_eq!(pdf_page_count(b"not a pdf"), None);
        assert_eq!(pdf_page_count(&crate::upload::tests::tiny_pdf(2)), Some(2));
    }

    /// A valid PDF with `n` empty pages.
    pub(crate) fn tiny_pdf(n: usize) -> Vec<u8> {
        use lopdf::{Document, Object, Stream, dictionary};
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let mut kids = Vec::new();
        for _ in 0..n {
            let content = doc.add_object(Stream::new(dictionary! {}, Vec::new()));
            let page = doc.add_object(dictionary! {
                "Type" => "Page", "Parent" => pages_id, "Contents" => content,
                "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            });
            kids.push(Object::Reference(page));
        }
        doc.objects
            .insert(pages_id, Object::Dictionary(dictionary! {"Type" => "Pages", "Kids" => kids, "Count" => n as i64}));
        let catalog = doc.add_object(dictionary! {"Type" => "Catalog", "Pages" => pages_id});
        doc.trailer.set("Root", catalog);
        let mut out = Vec::new();
        doc.save_to(&mut out).unwrap();
        out
    }
}
