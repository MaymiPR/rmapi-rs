//! An `.rmdoc` archive of any content is unpacked without a panic or an abort, and no entry it yields has a name
//! that leaves the document.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok((id, files)) = rmapi::upload::read_rmdoc(data) {
        for (name, _) in &files {
            assert!(name.starts_with(&id), "{name:?} is not a file of {id:?}");
            assert!(!name.starts_with('/') && !name.contains('\\'), "{name:?}");
            assert!(name.split('/').all(|part| part != ".." && !part.is_empty()), "{name:?}");
        }
    }
    let _ = rmapi::upload::rmdoc_files("", "fuzz", data);
});
