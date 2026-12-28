//! Windows resources and the two single-purpose programs embedded in the bar.
use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn resource(name: &str, file: &str) -> winresource::WindowsResource {
    let mut r = winresource::WindowsResource::new();
    r.set_manifest_file("res/desktop-bar.manifest").set("ProductName", name).set("FileDescription", name).set("OriginalFilename", &format!("{file}.exe")).set("InternalName", file);
    r
}

const HELPERS: &[(&str, &str, &str)] = &[("recovery", "desktop-bar-recovery", "Desktop Bar Recovery"), ("win_key", "desktop-bar-win-key", "Desktop Bar Windows Key")];

fn build_helper(out: &Path, source: &str, file: &str) {
    // winresource writes linker directives on stdout. Isolate those for this
    // image so its version information never gets linked into the UI.
    let status = Command::new(env::current_exe().unwrap()).arg(source).output().unwrap();
    let mut rust = Command::new(env::var_os("RUSTC").unwrap());
    rust.arg("--crate-name").arg(file.replace('-', "_")).args(["--edition=2021", "--target"]).arg(env::var_os("TARGET").unwrap()).args([
        "-Copt-level=s",
        "-Cpanic=abort",
        "-Cstrip=symbols",
        "-Dwarnings",
    ]);
    if let Some(linker) = env::var_os("RUSTC_LINKER") {
        rust.arg("-C").arg(format!("linker={}", linker.to_string_lossy()));
    }
    if status.status.success() {
        let ext = if env::var("CARGO_CFG_TARGET_ENV").unwrap() == "msvc" { "res" } else { "o" };
        let obj = format!("{source}_res.{ext}");
        rust.arg("-C").arg(format!("link-arg={}", out.join(obj).display()));
    } else {
        println!("cargo:warning=Windows resources unavailable for {file}");
    }
    if let Some(home) = env::var_os("USERPROFILE") {
        rust.arg(format!("--remap-path-prefix={}=/build", home.to_string_lossy()));
    }
    let status = rust.arg(format!("{source}.rs")).arg("-o").arg(out.join(format!("{file}.exe"))).status().unwrap();
    assert!(status.success(), "{file} could not be compiled");
}

fn main() {
    println!("cargo:rerun-if-changed=res");
    println!("cargo:rerun-if-changed=win_tap.rs");
    println!("cargo:rerun-if-changed=win_events.rs");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    for &(source, file, name) in HELPERS {
        if env::args_os().nth(1).is_some_and(|a| a == source) {
            resource(name, file).compile_for(source).unwrap();
            return;
        }
    }
    for &(source, file, _) in HELPERS {
        println!("cargo:rerun-if-changed={source}.rs");
        build_helper(&out, source, file);
    }
    if let Err(e) = resource("Desktop Bar", "desktop-bar").compile() {
        println!("cargo:warning=Windows resources unavailable: {e}");
    }
}
