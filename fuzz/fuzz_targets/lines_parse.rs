//! A `.rm` page of any content is read, its typed text taken as Markdown and written back, without a panic, an abort
//! or an allocation out of proportion to its size.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = rmapi::lines::parse(data);
    let _ = rmapi::lines::markdown(data);
    let _ = rmapi::lines::set_markdown(data, "# A\nb", Default::default());
});
