//! The strokes of a `.rm` page of any content are read without a panic, an abort or an allocation out of proportion
//! to its size.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = rmapi::ink::read_strokes(data);
});
