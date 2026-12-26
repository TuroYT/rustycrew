//! The icon, the version and the manifest of the program on Windows.

fn main() -> std::io::Result<()> {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=windows");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return Ok(());
    }
    winresource::WindowsResource::new()
        .set("ProductName", "RustyCrew")
        // The name in the Task Manager and in the list of what opens a file.
        .set("FileDescription", "RustyCrew")
        .set("OriginalFilename", "rustycrew-desktop.exe")
        .set("LegalCopyright", "MIT License")
        .set_icon("windows/rustycrew.ico")
        .set_manifest_file("windows/app.manifest")
        .compile()
}
