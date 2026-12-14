//! `.metadata` and `.content` files as JSON objects.
//!
//! Both are kept as the object the tablet wrote, so a change touches only the fields it means to change and every
//! other field (`createdTime`, `new`, `source`, `cPages`, `customZoom*`, fields a later firmware adds) survives.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// The `type` of a folder.
pub const COLLECTION_TYPE: &str = "CollectionType";
/// The `type` of a document.
pub const DOCUMENT_TYPE: &str = "DocumentType";
/// The `type` of a template.
pub const TEMPLATE_TYPE: &str = "TemplateType";
/// The `parent` id of an entry in the trash.
pub const TRASH_ID: &str = "trash";

/// A JSON object that keeps every field and their order.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct JsonObject(pub Map<String, Value>);

impl JsonObject {
    /// Parses a JSON object; fails when the data is not an object.
    pub fn parse(data: &[u8]) -> serde_json::Result<JsonObject> {
        serde_json::from_slice(data)
    }

    /// Pretty-printed with two spaces, the way the tablet writes these files.
    pub fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec_pretty(&self.0).expect("a JSON object serializes")
    }

    /// The string at `key`, if there is one.
    pub fn str(&self, key: &str) -> Option<&str> {
        self.0.get(key).and_then(Value::as_str)
    }

    /// Integers may be stored as numbers or as strings.
    pub fn int(&self, key: &str) -> Option<i64> {
        match self.0.get(key)? {
            Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
            Value::String(s) => s.trim().parse().ok(),
            _ => None,
        }
    }

    /// The boolean at `key`; a string `true` or `false` counts too.
    pub fn bool(&self, key: &str) -> Option<bool> {
        match self.0.get(key)? {
            Value::Bool(b) => Some(*b),
            Value::String(s) => s.parse().ok(),
            _ => None,
        }
    }

    /// Sets `key`, leaving every other field and its position as it was.
    pub fn set(&mut self, key: &str, v: impl Into<Value>) {
        self.0.insert(key.to_string(), v.into());
    }
}

/// The `.metadata` file.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Metadata(pub JsonObject);

impl Metadata {
    /// Parses a `.metadata` file.
    pub fn parse(data: &[u8]) -> serde_json::Result<Metadata> {
        JsonObject::parse(data).map(Metadata)
    }

    /// The name shown in the library, or empty.
    pub fn visible_name(&self) -> &str {
        self.0.str("visibleName").unwrap_or("")
    }

    /// The `type` (`CollectionType` or `DocumentType`); a missing type is a document.
    pub fn kind(&self) -> &str {
        self.0.str("type").unwrap_or(DOCUMENT_TYPE)
    }

    /// The id of the parent folder; empty is the root and `trash` is the trash.
    pub fn parent(&self) -> &str {
        self.0.str("parent").unwrap_or("")
    }

    /// True for a folder.
    pub fn is_folder(&self) -> bool {
        self.kind() == COLLECTION_TYPE
    }

    /// True when the entry is marked deleted.
    pub fn deleted(&self) -> bool {
        self.0.bool("deleted").unwrap_or(false)
    }

    /// True when the entry is pinned (a favorite).
    pub fn pinned(&self) -> bool {
        self.0.bool("pinned").unwrap_or(false)
    }

    /// The `version` counter, 0 when absent.
    pub fn version(&self) -> i64 {
        self.0.int("version").unwrap_or(0)
    }

    /// The page the document was last opened at, 0 when absent.
    pub fn last_opened_page(&self) -> i64 {
        self.0.int("lastOpenedPage").unwrap_or(0)
    }

    /// `lastModified` in milliseconds since the epoch. Some writers stored nanoseconds; those are scaled down.
    pub fn last_modified_ms(&self) -> Option<i64> {
        let raw = self
            .0
            .str("lastModified")
            .map(str::to_string)
            .or_else(|| self.0.int("lastModified").map(|n| n.to_string()))?;
        let mut n: i64 = raw.trim().parse().ok()?;
        if raw.trim().len() > 18 {
            n /= 1_000_000;
        }
        Some(n)
    }
}

/// The `.content` file.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Content(pub JsonObject);

impl Content {
    /// Parses a `.content` file.
    pub fn parse(data: &[u8]) -> serde_json::Result<Content> {
        JsonObject::parse(data).map(Content)
    }

    /// `pdf`, `epub`, `notebook` or empty.
    pub fn file_type(&self) -> &str {
        self.0.str("fileType").unwrap_or("")
    }

    /// Document tag names.
    pub fn tags(&self) -> Vec<String> {
        tag_names(self.0.0.get("tags"))
    }

    /// Page tags as (page id, name).
    pub fn page_tags(&self) -> Vec<(String, String)> {
        let Some(Value::Array(a)) = self.0.0.get("pageTags") else { return Vec::new() };
        a.iter()
            .filter_map(|t| Some((t.get("pageId")?.as_str()?.to_string(), t.get("name")?.as_str()?.to_string())))
            .collect()
    }

    /// The `formatVersion`, 1 when absent.
    pub fn format_version(&self) -> i64 {
        self.0.int("formatVersion").unwrap_or(1)
    }

    /// The pages in order: `cPages.pages` (formatVersion 2, without deleted pages, sorted by `idx`), else `pages`.
    pub fn pages(&self) -> Vec<Page> {
        if let Some(Value::Array(list)) = self.0.0.get("cPages").and_then(|c| c.get("pages")) {
            let mut pages: Vec<(String, Page)> = list
                .iter()
                .filter(|p| p.get("deleted").and_then(|d| d.get("value")).and_then(Value::as_i64).unwrap_or(0) == 0)
                .filter_map(|p| {
                    let id = p.get("id")?.as_str()?.to_string();
                    let idx =
                        p.get("idx").and_then(|i| i.get("value")).and_then(Value::as_str).unwrap_or("").to_string();
                    let template =
                        p.get("template").and_then(|t| t.get("value")).and_then(Value::as_str).map(str::to_string);
                    let redirect = p.get("redir").and_then(|r| r.get("value")).and_then(Value::as_i64);
                    Some((idx, Page { id, template, redirect }))
                })
                .collect();
            pages.sort_by(|a, b| a.0.cmp(&b.0));
            return pages.into_iter().map(|(_, p)| p).collect();
        }
        let ids: Vec<String> = match self.0.0.get("pages") {
            Some(Value::Array(a)) => a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect(),
            _ => Vec::new(),
        };
        let redirects: Vec<i64> = match self.0.0.get("redirectionPageMap") {
            Some(Value::Array(a)) => a.iter().map(|v| v.as_i64().unwrap_or(-1)).collect(),
            _ => Vec::new(),
        };
        ids.into_iter()
            .enumerate()
            .map(|(i, id)| Page { id, template: None, redirect: redirects.get(i).copied().filter(|r| *r >= 0) })
            .collect()
    }
}

/// One page of a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    /// The page id (the name of its `.rm` file).
    pub id: String,
    /// The background template, from `cPages` (formatVersion 2).
    pub template: Option<String>,
    /// The page of the PDF or EPUB this page shows, when it shows one.
    pub redirect: Option<i64>,
}

fn tag_names(v: Option<&Value>) -> Vec<String> {
    let Some(Value::Array(a)) = v else { return Vec::new() };
    a.iter()
        .filter_map(|t| match t {
            Value::String(s) => Some(s.clone()),
            Value::Object(o) => o.get("name").and_then(Value::as_str).map(str::to_string),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const FOLDER: &[u8] = include_bytes!("../tests/fixtures/folder.metadata");
    const NOTEBOOK_META: &[u8] = include_bytes!("../tests/fixtures/notebook-new.metadata");
    const NOTEBOOK_CONTENT: &[u8] = include_bytes!("../tests/fixtures/notebook-new.content");
    const PDF_META: &[u8] = include_bytes!("../tests/fixtures/pdf-uploaded-by-rmapi.metadata");
    const PDF_CONTENT: &[u8] = include_bytes!("../tests/fixtures/pdf-uploaded-by-rmapi.content");

    #[test]
    fn reads_tablet_metadata() {
        let f = Metadata::parse(FOLDER).unwrap();
        assert!(f.is_folder());
        assert_eq!(f.parent(), "");
        assert_eq!(f.version(), 1);
        assert_eq!(f.last_modified_ms(), Some(1797049820083));

        let n = Metadata::parse(NOTEBOOK_META).unwrap();
        assert_eq!(n.kind(), DOCUMENT_TYPE);
        assert_eq!(n.last_opened_page(), -1);

        let p = Metadata::parse(PDF_META).unwrap();
        assert_eq!(p.parent(), TRASH_ID);
        assert!(!p.deleted());
    }

    #[test]
    fn keeps_every_field_and_its_order() {
        for f in [FOLDER, NOTEBOOK_META, NOTEBOOK_CONTENT, PDF_META, PDF_CONTENT] {
            let parsed = JsonObject::parse(f).unwrap();
            let again = JsonObject::parse(&parsed.to_bytes()).unwrap();
            assert_eq!(parsed, again);
            let keys: Vec<_> = parsed.0.keys().cloned().collect();
            let original: serde_json::Map<String, Value> = serde_json::from_slice(f).unwrap();
            assert_eq!(keys, original.keys().cloned().collect::<Vec<_>>());
        }
    }

    #[test]
    fn notebook_pages_and_templates_come_from_cpages() {
        let c = Content::parse(NOTEBOOK_CONTENT).unwrap();
        assert_eq!(c.format_version(), 2);
        let pages = c.pages();
        assert_eq!(pages.len(), 1);
        assert_eq!(pages[0].template.as_deref(), Some("P Margin small"));
    }

    #[test]
    fn legacy_pages_and_tags() {
        let c = Content::parse(
            br#"{"pages":["a","b"],"redirectionPageMap":[0,-1],"tags":[{"name":"x","timestamp":1}],
                 "pageTags":[{"name":"t","pageId":"a","timestamp":2}]}"#,
        )
        .unwrap();
        let p = c.pages();
        assert_eq!(p.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(p[0].redirect, Some(0));
        assert_eq!(p[1].redirect, None);
        assert_eq!(c.tags(), ["x"]);
        assert_eq!(c.page_tags(), [("a".to_string(), "t".to_string())]);
    }

    #[test]
    fn nanosecond_timestamps_are_scaled() {
        let m = Metadata::parse(br#"{"lastModified":"1797049820083000000"}"#).unwrap();
        assert_eq!(m.last_modified_ms(), Some(1797049820083));
    }
}
