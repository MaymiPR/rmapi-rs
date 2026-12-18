//! Index blobs (`.docSchema`): the library root and each document's list of files.
//!
//! Schema 3 is a `3` line followed by `hash:type:id:subfiles:size` rows. Schema 4 adds a summary row
//! `0:.:<count>:<total size>` as line 2. Rows are sorted by id; the cloud refuses an unsorted root.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{Error, Result};

/// The row type the tablet writes for a document in the root index.
pub const DOC_TYPE: &str = "80000000";
/// The row type of a file in a document index.
pub const FILE_TYPE: &str = "0";

/// The index format.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Schema {
    /// Rows are `hash:type:id:subfiles:size`.
    #[default]
    V3,
    /// Rows plus a summary row `0:.:<count>:<total size>` as line 2.
    V4,
}

impl Schema {
    /// The schema number as written in the first line.
    pub fn as_str(self) -> &'static str {
        match self {
            Schema::V3 => "3",
            Schema::V4 => "4",
        }
    }

    /// The schema for a first line (`3` or `4`), or `None` for anything else.
    pub fn parse(s: &str) -> Option<Schema> {
        match s.trim() {
            "3" => Some(Schema::V3),
            "4" => Some(Schema::V4),
            _ => None,
        }
    }
}

/// One row of an index.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// The hash of the blob the row points at, 64 hex digits.
    pub hash: String,
    /// The row type: [`DOC_TYPE`] for a document in the root, [`FILE_TYPE`] for a file in a document index.
    #[serde(rename = "type")]
    pub kind: String,
    /// The document id, or the file name (`<id>.metadata`) in a document index.
    pub id: String,
    /// The number of rows in the index this row points at; 0 for a file.
    pub subfiles: u32,
    /// The size in bytes; for a document, the sum of its files' sizes.
    pub size: u64,
}

impl Entry {
    /// A file row for `data` stored as `id` (for example `<doc>.metadata`).
    pub fn for_file(id: &str, data: &[u8]) -> Entry {
        Entry { hash: sha256_hex(data), kind: FILE_TYPE.into(), id: id.into(), subfiles: 0, size: data.len() as u64 }
    }

    fn parse(line: &str) -> Result<Entry> {
        let fields: Vec<&str> = line.split(':').collect();
        if fields.len() != 5 {
            return Err(Error::Format(format!("index row has {} fields, expected 5: '{line}'", fields.len())));
        }
        let num = |s: &str, what: &str| {
            s.parse::<u64>().map_err(|_| Error::Format(format!("index row has a bad {what}: '{line}'")))
        };
        Ok(Entry {
            hash: fields[0].into(),
            kind: fields[1].into(),
            id: fields[2].into(),
            subfiles: num(fields[3], "file count")? as u32,
            size: num(fields[4], "size")?,
        })
    }

    /// Checks that the row can be written and read back as it is: a hash of 64 hex digits, and a type and id that are
    /// not empty and hold no `:`, line break or other control character.
    pub fn check(&self) -> Result<()> {
        if self.hash.len() != 64 || !self.hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Error::Invalid(format!("index row for {:?} has a bad hash {:?}", self.id, self.hash)));
        }
        for (what, v) in [("type", &self.kind), ("id", &self.id)] {
            if v.is_empty() || v.contains(':') || v.chars().any(char::is_control) {
                return Err(Error::Invalid(format!("index row {what} {v:?} cannot be written")));
            }
        }
        Ok(())
    }

    /// The row as written in the index.
    pub fn line(&self) -> String {
        format!("{}:{}:{}:{}:{}", self.hash, self.kind, self.id, self.subfiles, self.size)
    }
}

/// A parsed index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Index {
    /// The schema of the index.
    pub schema: Schema,
    /// The rows, without the schema 4 summary row.
    pub entries: Vec<Entry>,
}

impl Index {
    /// Parses an index. Fails on an unknown schema or a malformed row; a summary row that disagrees with the row count
    /// only logs a warning.
    pub fn parse(data: &[u8]) -> Result<Index> {
        let text = std::str::from_utf8(data).map_err(|_| Error::Format("index is not UTF-8".into()))?;
        let mut lines = text.lines();
        let first = lines.next().ok_or_else(|| Error::Format("empty index".into()))?;
        let schema =
            Schema::parse(first).ok_or_else(|| Error::Format(format!("unsupported index schema '{first}'")))?;
        let mut expected = None;
        if schema == Schema::V4 {
            let summary = lines.next().ok_or_else(|| Error::Format("schema 4 index without a summary row".into()))?;
            let f: Vec<&str> = summary.split(':').collect();
            if f.len() != 4 || f[0] != "0" || f[1] != "." {
                return Err(Error::Format(format!("bad schema 4 summary row '{summary}'")));
            }
            expected = f[2].parse::<usize>().ok();
        }
        let mut entries = Vec::new();
        for line in lines {
            if line.trim().is_empty() {
                continue;
            }
            entries.push(Entry::parse(line.trim_end())?);
        }
        if let Some(n) = expected.filter(|n| *n != entries.len()) {
            log::warn!("index summary says {n} rows, found {}", entries.len());
        }
        Ok(Index { schema, entries })
    }

    /// Serializes with the rows sorted by id. Returns the bytes and the hash the blob is stored under: schema 3
    /// uses the hash of hashes, schema 4 the SHA-256 of the bytes. A row that [`Entry::check`] refuses is an error,
    /// so every index written parses back to the same rows.
    pub fn serialize(schema: Schema, entries: &mut [Entry]) -> Result<(Vec<u8>, String)> {
        entries.iter().try_for_each(Entry::check)?;
        entries.sort_by(|a, b| a.id.cmp(&b.id));
        let mut s = String::new();
        s.push_str(schema.as_str());
        s.push('\n');
        if schema == Schema::V4 {
            let total: u64 = entries.iter().map(|e| e.size).sum();
            s.push_str(&format!("0:.:{}:{}\n", entries.len(), total));
        }
        for e in entries.iter() {
            s.push_str(&e.line());
            s.push('\n');
        }
        let hash = match schema {
            Schema::V3 => hash_of_hashes(entries)?,
            Schema::V4 => sha256_hex(s.as_bytes()),
        };
        Ok((s.into_bytes(), hash))
    }
}

/// The schema 3 hash of an index: SHA-256 over the binary hashes of its rows, sorted by id.
pub fn hash_of_hashes(entries: &mut [Entry]) -> Result<String> {
    entries.sort_by(|a, b| a.id.cmp(&b.id));
    let mut h = Sha256::new();
    for e in entries.iter() {
        h.update(hex::decode(&e.hash).map_err(|_| Error::Format(format!("bad hash '{}' for {}", e.hash, e.id)))?);
    }
    Ok(hex::encode(h.finalize()))
}

/// The SHA-256 of `data` as lowercase hex, the hash of a file blob.
pub fn sha256_hex(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

#[cfg(test)]
mod tests {
    use super::*;

    const H: &str = "1111111111111111111111111111111111111111111111111111111111111111";

    #[test]
    fn parses_schema_3_and_4() {
        let v3 = format!("3\n{H}:80000000:doc1:2:10\n");
        let i = Index::parse(v3.as_bytes()).unwrap();
        assert_eq!(i.schema, Schema::V3);
        assert_eq!(i.entries[0].id, "doc1");
        assert_eq!(i.entries[0].size, 10);

        let v4 = format!("4\n0:.:1:10\n{H}:80000000:doc1:2:10\n");
        let i = Index::parse(v4.as_bytes()).unwrap();
        assert_eq!(i.schema, Schema::V4);
        assert_eq!(i.entries.len(), 1);
    }

    #[test]
    fn rejects_bad_input() {
        assert!(Index::parse(b"").is_err());
        assert!(Index::parse(b"5\n").is_err());
        assert!(Index::parse(b"4\nnot a summary\n").is_err());
        assert!(Index::parse(format!("3\n{H}:0:a:x:1\n").as_bytes()).is_err());
        assert!(Index::parse(format!("3\n{H}:0:a:1\n").as_bytes()).is_err());
    }

    #[test]
    fn rows_that_cannot_be_read_back_are_refused() {
        let ok = Entry { hash: H.into(), kind: DOC_TYPE.into(), id: "a".into(), subfiles: 1, size: 1 };
        for bad in [
            Entry { id: "a\nb".into(), ..ok.clone() },
            Entry { id: "a\r".into(), ..ok.clone() },
            Entry { id: "a:b".into(), ..ok.clone() },
            Entry { id: String::new(), ..ok.clone() },
            Entry { kind: "8\n".into(), ..ok.clone() },
            Entry { hash: "abc".into(), ..ok.clone() },
            Entry { hash: format!("{}\n", &H[1..]), ..ok.clone() },
        ] {
            assert!(Index::serialize(Schema::V4, &mut [ok.clone(), bad.clone()]).is_err(), "{bad:?}");
            assert!(Index::serialize(Schema::V3, &mut [bad]).is_err());
        }
    }

    /// Every index the writer accepts parses back to the same rows, for rows made of awkward characters.
    #[test]
    fn every_written_index_parses_back() {
        const PIECES: [&str; 12] = ["a", "0", "-", "/", ".rm", ":", "\n", "\r", " ", "\t", "é", "\u{2028}"];
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        let (mut written, mut refused) = (0, 0);
        for _ in 0..5000 {
            let word = |next: &mut dyn FnMut(usize) -> usize| {
                (0..next(4)).map(|_| PIECES[next(PIECES.len())]).collect::<String>()
            };
            let rows = next(4);
            let mut entries: Vec<Entry> = (0..rows)
                .map(|_| Entry {
                    hash: if next(10) == 0 { word(&mut next) } else { H.into() },
                    kind: if next(5) == 0 { word(&mut next) } else { DOC_TYPE.into() },
                    id: word(&mut next),
                    subfiles: next(1000) as u32,
                    size: next(1 << 20) as u64,
                })
                .collect();
            let schema = if next(2) == 0 { Schema::V3 } else { Schema::V4 };
            match Index::serialize(schema, &mut entries) {
                Ok((bytes, _)) => {
                    written += 1;
                    let back = Index::parse(&bytes).unwrap();
                    assert_eq!((back.schema, back.entries), (schema, entries));
                }
                Err(_) => refused += 1,
            }
        }
        assert!(written > 500 && refused > 500, "{written} written, {refused} refused");
    }

    #[test]
    fn serialize_sorts_and_sums() {
        let mut e = vec![
            Entry { hash: H.into(), kind: DOC_TYPE.into(), id: "b".into(), subfiles: 3, size: 7 },
            Entry { hash: H.into(), kind: DOC_TYPE.into(), id: "a".into(), subfiles: 2, size: 5 },
        ];
        let (bytes, hash) = Index::serialize(Schema::V4, &mut e).unwrap();
        let text = String::from_utf8(bytes.clone()).unwrap();
        assert_eq!(text, format!("4\n0:.:2:12\n{H}:80000000:a:2:5\n{H}:80000000:b:3:7\n"));
        assert_eq!(hash, sha256_hex(&bytes));
        assert_eq!(Index::parse(&bytes).unwrap().entries, e);
        let (_, v3) = Index::serialize(Schema::V3, &mut e).unwrap();
        assert_eq!(v3, hash_of_hashes(&mut e).unwrap());
    }

    #[test]
    fn hash_of_hashes_is_order_independent() {
        let a = Entry::for_file("x.metadata", b"one");
        let b = Entry::for_file("x.content", b"two");
        let h1 = hash_of_hashes(&mut [a.clone(), b.clone()]).unwrap();
        let h2 = hash_of_hashes(&mut [b.clone(), a.clone()]).unwrap();
        assert_eq!(h1, h2);
        let mut raw = hex::decode(&b.hash).unwrap();
        raw.extend(hex::decode(&a.hash).unwrap());
        assert_eq!(h1, sha256_hex(&raw));
    }
}
