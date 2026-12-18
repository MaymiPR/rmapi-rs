//! The blocks of a v6 page kept as read, and a writer of tagged values: what the writers of strokes ([`crate::ink`])
//! and of typed text ([`super::text`]) share. A block a writer does not change is written back byte for byte.

use super::v6::{self, Id, Reader};
use crate::error::{Error, Result};
use uuid::Uuid;

pub(crate) const HEADER: &[u8] = b"reMarkable .lines file, version=6";
/// Ids from here up are the anchors of typed text (its top and its bottom), not counters.
pub(crate) const ANCHOR_LIMIT: u64 = 0xFFFF_FFFF_0000;

/// One block of a page, kept as read.
pub(crate) struct Block {
    /// unknown byte, minimum version, current version, block type
    pub(crate) head: [u8; 4],
    pub(crate) body: Vec<u8>,
}

impl Block {
    pub(crate) fn kind(&self) -> u8 {
        self.head[3]
    }
}

/// A v6 page as its blocks.
pub(crate) struct File {
    pub(crate) header: Vec<u8>,
    pub(crate) blocks: Vec<Block>,
}

impl File {
    pub(crate) fn parse(data: &[u8]) -> Result<File> {
        if super::version(data) != Some(6) || data.len() < v6::HEADER_LEN {
            return Err(Error::Invalid("only .rm pages of version 6 can be written".into()));
        }
        let mut r = Reader { d: data, p: v6::HEADER_LEN };
        let mut blocks = Vec::new();
        while r.remaining() >= 8 {
            let len = r.u32()? as usize;
            let head: [u8; 4] = r.take(4)?.try_into().expect("four bytes");
            blocks.push(Block { head, body: r.take(len)?.to_vec() });
        }
        if r.remaining() != 0 {
            return Err(Error::Format("the page ends inside a block".into()));
        }
        Ok(File { header: data[..v6::HEADER_LEN].to_vec(), blocks })
    }

    pub(crate) fn bytes(&self) -> Vec<u8> {
        let mut out = self.header.clone();
        for b in &self.blocks {
            out.extend((b.body.len() as u32).to_le_bytes());
            out.extend(b.head);
            out.extend(&b.body);
        }
        out
    }

    /// Puts `block` after the last block of one of `kinds`, else at the end.
    pub(crate) fn insert_after(&mut self, kinds: &[u8], block: Block) -> usize {
        let at =
            self.blocks.iter().rposition(|b| kinds.contains(&b.kind())).map(|i| i + 1).unwrap_or(self.blocks.len());
        self.blocks.insert(at, block);
        at
    }

    /// The authors of the page: (number, uuid as stored).
    pub(crate) fn authors(&self) -> Result<Vec<(u16, [u8; 16])>> {
        let Some(b) = self.blocks.iter().find(|b| b.kind() == v6::BLOCK_AUTHOR_IDS) else { return Ok(Vec::new()) };
        let mut r = Reader { d: &b.body, p: 0 };
        let n = r.varuint()?;
        let mut out = Vec::new();
        for _ in 0..n.min(1024) {
            let mut s = r.subblock(0)?;
            if s.varuint()? != 16 {
                return Err(Error::Format("an author id of the page is not a uuid".into()));
            }
            let id: [u8; 16] = s.take(16)?.try_into().expect("sixteen bytes");
            out.push((s.u16()?, id));
        }
        Ok(out)
    }

    /// The number `author` writes as on this page, added to the page's authors when it is not one yet.
    pub(crate) fn author_number(&mut self, author: Uuid) -> Result<u8> {
        let mut authors = self.authors()?;
        let raw = *author.as_bytes();
        if let Some((n, _)) = authors.iter().find(|(_, u)| *u == raw) {
            return u8::try_from(*n).map_err(|_| Error::Format("an author number of the page is too large".into()));
        }
        // above every author the page lists and every author number its ids use
        let mut used = 0u8;
        for b in &self.blocks {
            scan_ids(&b.body, 0, &mut 0, &mut used);
        }
        let n = u32::from(authors.iter().map(|a| a.0).max().unwrap_or(0).max(u16::from(used))) + 1;
        let n = u8::try_from(n).map_err(|_| Error::Invalid("the page has too many authors".into()))?;
        authors.push((u16::from(n), raw));
        let mut w = W::default();
        w.varuint(authors.len() as u64);
        for (n, id) in &authors {
            w.sub(0, |w| {
                w.varuint(16);
                w.d.extend(id);
                w.d.extend(n.to_le_bytes());
            });
        }
        match self.blocks.iter_mut().find(|b| b.kind() == v6::BLOCK_AUTHOR_IDS) {
            Some(b) => b.body = w.d,
            None => self.blocks.insert(0, Block { head: [0, 1, 1, v6::BLOCK_AUTHOR_IDS], body: w.d }),
        }
        Ok(n)
    }

    /// The largest id counter on the page, the characters of typed text included.
    pub(crate) fn clock(&self) -> u64 {
        let mut best = 0;
        for b in &self.blocks {
            match b.kind() {
                // a list of uuids and a few counts: no ids
                v6::BLOCK_AUTHOR_IDS | v6::BLOCK_PAGE_INFO => {}
                v6::BLOCK_ROOT_TEXT => {
                    if let Ok(t) = v6::root_text(Reader { d: &b.body, p: 0 }) {
                        best = t.chars.iter().map(|c| c.0.1).filter(|c| *c < ANCHOR_LIMIT).fold(best, u64::max);
                    }
                    scan_ids(&b.body, 0, &mut best, &mut 0);
                }
                _ => scan_ids(&b.body, 0, &mut best, &mut 0),
            }
        }
        best
    }
}

/// Ids in tagged values, two levels of sub-blocks deep: the largest counter and the largest author number.
pub(crate) fn scan_ids(d: &[u8], depth: u8, best: &mut u64, author: &mut u8) {
    let mut r = Reader { d, p: 0 };
    while r.remaining() > 0 {
        let Ok(tag) = r.varuint() else { return };
        let ok = match (tag & 0xF) as u8 {
            v6::TAG_ID => r.raw_id().map(|id| {
                if id.1 < ANCHOR_LIMIT {
                    *best = (*best).max(id.1);
                    *author = (*author).max(id.0);
                }
            }),
            v6::TAG_LENGTH4 => r.u32().and_then(|n| r.take(n as usize)).map(|inner| {
                if depth < 2 {
                    scan_ids(inner, depth + 1, best, author);
                }
            }),
            typ => r.skip(typ),
        };
        if ok.is_err() {
            return;
        }
    }
}

/// Writes tagged values.
#[derive(Default)]
pub(crate) struct W {
    pub(crate) d: Vec<u8>,
}

impl W {
    pub(crate) fn varuint(&mut self, mut v: u64) {
        loop {
            let b = (v & 0x7F) as u8;
            v >>= 7;
            if v == 0 {
                self.d.push(b);
                return;
            }
            self.d.push(b | 0x80);
        }
    }
    pub(crate) fn tag(&mut self, index: u64, typ: u8) {
        self.varuint(index << 4 | typ as u64);
    }
    /// An id without a tag, as the list of paragraph styles keys them.
    pub(crate) fn raw_id(&mut self, id: Id) {
        self.d.push(id.0);
        self.varuint(id.1);
    }
    pub(crate) fn id(&mut self, index: u64, id: Id) {
        self.tag(index, v6::TAG_ID);
        self.raw_id(id);
    }
    pub(crate) fn byte(&mut self, index: u64, v: u8) {
        self.tag(index, v6::TAG_BYTE1);
        self.d.push(v);
    }
    pub(crate) fn int(&mut self, index: u64, v: u32) {
        self.tag(index, v6::TAG_BYTE4);
        self.d.extend(v.to_le_bytes());
    }
    pub(crate) fn float(&mut self, index: u64, v: f32) {
        self.tag(index, v6::TAG_BYTE4);
        self.d.extend(v.to_le_bytes());
    }
    pub(crate) fn double(&mut self, index: u64, v: f64) {
        self.tag(index, v6::TAG_BYTE8);
        self.d.extend(v.to_le_bytes());
    }
    pub(crate) fn sub(&mut self, index: u64, f: impl FnOnce(&mut W)) {
        let mut inner = W::default();
        f(&mut inner);
        self.tag(index, v6::TAG_LENGTH4);
        self.d.extend((inner.d.len() as u32).to_le_bytes());
        self.d.extend(inner.d);
    }
    pub(crate) fn string(&mut self, s: &str) {
        self.varuint(s.len() as u64);
        self.d.push(s.is_ascii() as u8);
        self.d.extend(s.as_bytes());
    }
}
