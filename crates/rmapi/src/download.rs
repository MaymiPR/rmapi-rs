//! Downloading documents as `.rmdoc` files or as plain files, and turning library names into safe local file names.

use std::io::Write;
use std::path::{Path, PathBuf};

use crate::error::{Error, Result};
use crate::sync::{Doc, Remote};

/// Every file of `doc`, by name.
pub fn fetch_files(remote: &dyn Remote, doc: &Doc) -> Result<std::collections::HashMap<String, Vec<u8>>> {
    doc.files.iter().map(|f| Ok((f.id.clone(), remote.get_blob(&f.hash, &f.id)?))).collect()
}

/// Writes `data` to `dest` through a temporary file, so `dest` is complete or absent.
pub fn write_atomic(dest: &Path, data: &[u8]) -> Result<()> {
    let tmp = dest.with_file_name(format!(
        ".{}.part",
        dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "download".into())
    ));
    let result = std::fs::write(&tmp, data).and_then(|_| std::fs::rename(&tmp, dest));
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    Ok(result?)
}

/// Writes `doc` as an `.rmdoc`: a zip of its files, each named as the cloud stores it (`<id>.metadata`,
/// `<id>.content`, `<id>/<page>.rm`, ...). The file appears at `dest` only when it is complete.
pub fn write_rmdoc(remote: &dyn Remote, doc: &Doc, dest: &Path) -> Result<()> {
    let tmp = dest.with_file_name(format!(
        ".{}.part",
        dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "download".into())
    ));
    let result = (|| -> Result<()> {
        let file = std::fs::File::create(&tmp)?;
        let mut zip = zip::ZipWriter::new(std::io::BufWriter::new(file));
        let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for f in &doc.files {
            let data = remote.get_blob(&f.hash, &f.id)?;
            zip.start_file(f.id.as_str(), options)?;
            zip.write_all(&data)?;
        }
        zip.finish()?.flush()?;
        Ok(())
    })();
    match result {
        Ok(()) => {
            std::fs::rename(&tmp, dest)?;
            Ok(())
        }
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

/// Writes every file of `doc` into the folder `dir` (created when missing) under the name the cloud stores it by:
/// `dir/<id>.metadata`, `dir/<id>.content`, `dir/<id>/<page>.rm`, ..., the layout of an unzipped `.rmdoc`. Each file
/// is complete or absent. Returns the paths written. A stored name that would leave `dir` (absolute, `..`, a
/// backslash or a drive), or with a part that is not a safe file name (a control character, a reserved Windows name
/// such as `CON`, a trailing dot or space), is refused before anything is written.
pub fn write_extracted(remote: &dyn Remote, doc: &Doc, dir: &Path) -> Result<Vec<PathBuf>> {
    for f in &doc.files {
        let bad = f.id.contains(['\\', ':'])
            || f.id.split('/').any(|p| p.is_empty() || p == "." || p == ".." || safe_file_name(p) != p);
        if bad {
            return Err(Error::Format(format!(
                "document {} holds a file named '{}'",
                doc.id().escape_debug(),
                f.id.escape_debug()
            )));
        }
    }
    let mut written = Vec::new();
    for f in &doc.files {
        let dest = dir.join(&f.id);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        write_atomic(&dest, &remote.get_blob(&f.hash, &f.id)?)?;
        written.push(dest);
    }
    Ok(written)
}

/// A file name for a library name that is valid on Windows, macOS and Linux and cannot leave its folder: `/`, `\`,
/// `:`, `*`, `?`, `"`, `<`, `>`, `|` and control characters become `_`, trailing dots and spaces go, and `.`, `..`,
/// an empty name and the reserved Windows device names get a `_`.
pub fn safe_file_name(name: &str) -> String {
    let mut s: String =
        name.chars()
            .map(|c| {
                if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() {
                    '_'
                } else {
                    c
                }
            })
            .collect();
    while s.ends_with('.') || s.ends_with(' ') {
        s.pop();
    }
    let stem = s.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit());
    if s.is_empty() || reserved {
        s.insert(0, '_');
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::Tree;
    use crate::sync::memory::MemoryRemote;
    use crate::sync::tree::tests::{meta, put_doc, put_root};
    use std::io::Read;

    #[test]
    fn names_stay_in_their_folder() {
        assert_eq!(safe_file_name("notebook 5/7/2023"), "notebook 5_7_2023");
        assert_eq!(safe_file_name(".."), "_");
        assert_eq!(safe_file_name("."), "_");
        assert_eq!(safe_file_name("a\\..\\b"), "a_.._b");
        assert_eq!(safe_file_name("What? Now: yes."), "What_ Now_ yes");
        assert_eq!(safe_file_name("con"), "_con");
        assert_eq!(safe_file_name("COM1.txt"), "_COM1.txt");
        assert_eq!(safe_file_name("Console"), "Console");
        assert_eq!(safe_file_name("tab\there"), "tab_here");
    }

    #[test]
    fn rmdoc_holds_every_file() {
        let r = MemoryRemote::new();
        let row = put_doc(&r, "d", &meta("D", "DocumentType", ""), Some("{\"fileType\":\"pdf\"}"));
        put_root(&r, crate::sync::Schema::V3, vec![row]);
        let mut t = Tree::default();
        t.mirror(&r, 1).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("D.rmdoc");
        write_rmdoc(&r, t.doc("d").unwrap(), &dest).unwrap();
        let mut z = zip::ZipArchive::new(std::fs::File::open(&dest).unwrap()).unwrap();
        let mut names: Vec<String> = z.file_names().map(|n| n.unwrap().into_owned()).collect();
        names.sort();
        assert_eq!(names, ["d.content", "d.metadata"]);
        let mut s = String::new();
        z.by_name("d.content").unwrap().read_to_string(&mut s).unwrap();
        assert_eq!(s, "{\"fileType\":\"pdf\"}");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1, "no partial file is left");
    }

    #[test]
    fn extracted_files_keep_their_stored_names() {
        let r = MemoryRemote::new();
        let row = put_doc(&r, "d", &meta("D", "DocumentType", ""), Some("{}"));
        put_root(&r, crate::sync::Schema::V3, vec![row]);
        let mut t = Tree::default();
        t.mirror(&r, 1).unwrap();
        t.commit(&r, false, 1, |t, r| t.patch(r, "d", &[("d/p1.rm".into(), b"page".to_vec())], &[])).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("D");
        let written = write_extracted(&r, t.doc("d").unwrap(), &out).unwrap();
        assert_eq!(written.len(), 3);
        assert_eq!(std::fs::read(out.join("d").join("p1.rm")).unwrap(), b"page");
        assert_eq!(std::fs::read(out.join("d.content")).unwrap(), b"{}");

        let doc = t.doc_mut("d").unwrap();
        doc.files[0].id = "../escape.rm".into();
        assert!(matches!(write_extracted(&r, t.doc("d").unwrap(), &out), Err(Error::Format(_))));
        assert!(!dir.path().join("escape.rm").exists());
        for bad in ["d/CON.rm", "d/aux", "d/p1.rm.", "d/p\u{1b}.rm", "d/a*b.rm"] {
            t.doc_mut("d").unwrap().files[0].id = bad.into();
            let e = write_extracted(&r, t.doc("d").unwrap(), &out).unwrap_err().to_string();
            assert!(!e.chars().any(char::is_control), "the error shows no control character: {e}");
        }
    }
}
