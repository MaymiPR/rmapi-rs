//! An index of any content is parsed without a panic, and one that parses and can be written is written back to the
//! same rows.
#![no_main]

use libfuzzer_sys::fuzz_target;
use rmapi::sync::index::Index;

fuzz_target!(|data: &[u8]| {
    let Ok(index) = Index::parse(data) else { return };
    let mut rows = index.entries.clone();
    let Ok((bytes, _)) = Index::serialize(index.schema, &mut rows) else { return };
    let again = Index::parse(&bytes).expect("an index this crate wrote parses");
    assert_eq!(again.schema, index.schema);
    assert_eq!(again.entries, rows);
});
