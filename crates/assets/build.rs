//! Embeds the built web client in release binaries. Debug builds read it from disk,
//! so rebuilding the client never rebuilds the programs that serve it.
//!
//! Files that shrink are kept compressed only, as well as can be: that takes seconds, too
//! long for the first visitor.

use std::{
    env,
    fmt::Write as _,
    fs,
    io::{self, Write as _},
    path::{Path, PathBuf},
};

fn main() -> io::Result<()> {
    println!("cargo::rustc-check-cfg=cfg(embed_web)");
    println!("cargo::rerun-if-changed=build.rs");
    if env::var("PROFILE").as_deref() != Ok("release") {
        return Ok(());
    }
    println!("cargo::rustc-cfg=embed_web");

    let web = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap_or_default()).join("../web");
    let dist = web.join("dist");
    let mut files = Vec::new();
    if dist.is_dir() {
        println!("cargo::rerun-if-changed={}", dist.display());
        collect(&dist, &mut files)?;
        files.sort();
    } else {
        println!("cargo::rerun-if-changed={}", web.display());
        println!(
            "cargo::warning=crates/web/dist is missing: run `trunk build --release` in crates/web first, or the binary has no web client"
        );
    }

    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap_or_default());
    let mut code = String::from(
        "type File = (&'static str, fn() -> Stored);\npub static FILES: &[File] = &[\n",
    );
    for (at, file) in files.into_iter().enumerate() {
        let relative = file.strip_prefix(&dist).map_err(io::Error::other)?;
        let name = relative.to_string_lossy().replace('\\', "/");
        let path = file.canonicalize()?;
        let stored = if name != "index.html" && shrinks(&name) {
            let bytes = fs::read(&path)?;
            let (br, gz) = (out.join(format!("{at}.br")), out.join(format!("{at}.gz")));
            fs::write(&br, brotli(&bytes)?)?;
            fs::write(&gz, gzip(&bytes)?)?;
            format!(
                "|| Stored::Packed {{ br: include_bytes!({br:?}), gzip: include_bytes!({gz:?}) }}"
            )
        } else {
            format!("|| Stored::Plain(include_bytes!({path:?}).as_slice().into())")
        };
        writeln!(code, "    ({name:?}, {stored}),").map_err(io::Error::other)?;
    }
    code.push_str("];\n");
    fs::write(out.join("web.rs"), code)
}

/// Fonts and pictures are compressed already.
fn shrinks(name: &str) -> bool {
    [".wasm", ".js", ".css", ".svg"]
        .iter()
        .any(|end| name.ends_with(end))
}

fn brotli(bytes: &[u8]) -> io::Result<Vec<u8>> {
    let params = brotli::enc::BrotliEncoderParams {
        quality: 11,
        lgwin: 24,
        size_hint: bytes.len(),
        ..Default::default()
    };
    let mut out = Vec::new();
    brotli::BrotliCompress(&mut &bytes[..], &mut out, &params)?;
    Ok(out)
}

fn gzip(bytes: &[u8]) -> io::Result<Vec<u8>> {
    let mut out = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    out.write_all(bytes)?;
    out.finish()
}

fn collect(folder: &Path, files: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        if path.is_dir() {
            collect(&path, files)?;
        } else {
            files.push(path);
        }
    }
    Ok(())
}
