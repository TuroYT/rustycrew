//! The icon, the version and the manifest of the program on Windows, shared with the app.

const SHARED: &str = "../desktop/windows";

fn main() -> std::io::Result<()> {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed={SHARED}");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return Ok(());
    }
    winresource::WindowsResource::new()
        .set("ProductName", "RustyCrew")
        .set("FileDescription", "RustyCrew server")
        .set("OriginalFilename", "rustycrew.exe")
        .set("LegalCopyright", "MIT License")
        .set_icon(&format!("{SHARED}/rustycrew.ico"))
        .set_manifest_file(&format!("{SHARED}/app.manifest"))
        .compile()
}
