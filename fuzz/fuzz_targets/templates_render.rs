//! A page template of any content is checked and drawn without a panic, a stack overflow or a drawing that never
//! ends. The file is drawn the way the server draws one: from a folder, by name, portrait and landscape.
#![no_main]

use std::path::PathBuf;
use std::sync::OnceLock;

use libfuzzer_sys::fuzz_target;
use rmapi::templates::{self, Templates};

/// One folder per process, so parallel runs do not share a file.
fn folder() -> &'static PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("rmapi-fuzz-templates-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder for the template");
        dir
    })
}

fuzz_target!(|data: &[u8]| {
    let _ = templates::validate(data);
    let dir = folder();
    std::fs::write(dir.join("fuzz.template"), data).expect("the template file");
    // a new set each time: its cache is keyed on the file's time, which two quick writes can share
    let set = Templates::from_dir(dir.clone());
    let _ = set.render("fuzz", 1404.0, 1872.0, 1872.0);
    let _ = set.render("fuzz", 1872.0, 1404.0, 4000.0);
});
