//! Windows manifest and Explorer metadata.
fn main() {
    println!("cargo:rerun-if-changed=res");
    let mut r = winresource::WindowsResource::new();
    r.set_manifest_file("res/desktop-bar.manifest")
        .set("ProductName", "Desktop Bar")
        .set("FileDescription", "Desktop Bar")
        .set("OriginalFilename", "desktop-bar.exe")
        .set("InternalName", "desktop-bar");
    if let Err(e) = r.compile() {
        // Building without the resource compiler omits the manifest and file details.
        println!("cargo:warning=Windows resources unavailable: {e}");
    }
}
