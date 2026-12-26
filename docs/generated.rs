//! Keeps the generated parts of `docs/guide/` equal to the code they describe.
//!
//! Included by the tests of the crates that know the facts. A page marks the place with
//! `<!-- generated: name -->` and `<!-- end of name -->`. After a change in the code, write
//! the pages again with `RUSTYCREW_WRITE_GUIDE=1 cargo test guide`.

use std::{env, fs, path::Path};

/// Fails when `page` does not hold `wanted` between the marks of `name`.
#[track_caller]
pub fn check(page: &str, name: &str, wanted: &str) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/guide")
        .join(page);
    let text = fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
        .replace("\r\n", "\n");
    let begin = format!("<!-- generated: {name} -->\n");
    let end = format!("<!-- end of {name} -->");
    let (before, rest) = text
        .split_once(&begin)
        .unwrap_or_else(|| panic!("{page} has no line {begin}"));
    let (found, after) = rest
        .split_once(&end)
        .unwrap_or_else(|| panic!("{page} has no line {end}"));
    let wanted = format!("\n{}\n\n", wanted.trim());
    if found == wanted {
        return;
    }
    if env::var_os("RUSTYCREW_WRITE_GUIDE").is_some() {
        fs::write(&path, format!("{before}{begin}{wanted}{end}{after}")).unwrap();
        return;
    }
    panic!(
        "docs/guide/{page} no longer says what the code does. Write it again with \
         `RUSTYCREW_WRITE_GUIDE=1 cargo test guide`.\n\nExpected {name}:\n{wanted}"
    );
}

/// Text for one cell of a table.
#[allow(dead_code)]
pub fn cell(text: &str) -> String {
    text.trim().replace('|', "\\|").replace('\n', " ")
}
