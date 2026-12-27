//! Windows manifest, Explorer metadata and a separately named taskbar recovery program.
use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn resource(name: &str, file: &str) -> winresource::WindowsResource {
    let mut r = winresource::WindowsResource::new();
    r.set_manifest_file("res/desktop-bar.manifest").set("ProductName", name).set("FileDescription", name).set("OriginalFilename", &format!("{file}.exe")).set("InternalName", file);
    r
}

fn build_recovery(out: &Path) {
    // winresource writes linker directives on stdout. Isolate those for this
    // image so its version information never gets linked into the UI.
    let status = Command::new(env::current_exe().unwrap()).arg("--recovery-resource").output().unwrap();
    let mut rust = Command::new(env::var_os("RUSTC").unwrap());
    rust.args(["--crate-name", "desktop_bar_recovery", "--edition=2021", "--target"]).arg(env::var_os("TARGET").unwrap()).args(["-Copt-level=s", "-Cpanic=abort", "-Cstrip=symbols", "-Dwarnings"]);
    if let Some(linker) = env::var_os("RUSTC_LINKER") {
        rust.arg("-C").arg(format!("linker={}", linker.to_string_lossy()));
    }
    if status.status.success() {
        let obj = if env::var("CARGO_CFG_TARGET_ENV").unwrap() == "msvc" { "recovery_res.res" } else { "recovery_res.o" };
        rust.arg("-C").arg(format!("link-arg={}", out.join(obj).display()));
    } else {
        println!("cargo:warning=Windows resources unavailable for taskbar recovery");
    }
    if let Some(home) = env::var_os("USERPROFILE") {
        rust.arg(format!("--remap-path-prefix={}=/build", home.to_string_lossy()));
    }
    let status = rust.arg("recovery.rs").arg("-o").arg(out.join("desktop-bar-recovery.exe")).status().unwrap();
    assert!(status.success(), "taskbar recovery could not be compiled");
}

fn main() {
    if env::args_os().nth(1).is_some_and(|a| a == "--recovery-resource") {
        resource("Desktop Bar Recovery", "desktop-bar-recovery").compile_for("recovery").unwrap();
        return;
    }
    println!("cargo:rerun-if-changed=res");
    println!("cargo:rerun-if-changed=recovery.rs");
    build_recovery(&PathBuf::from(env::var_os("OUT_DIR").unwrap()));
    if let Err(e) = resource("Desktop Bar", "desktop-bar").compile() {
        println!("cargo:warning=Windows resources unavailable: {e}");
    }
}
