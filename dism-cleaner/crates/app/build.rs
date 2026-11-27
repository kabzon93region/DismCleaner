//! Embed the program icon and version info into the binaries.
//!
//! `cargo` has no built-in way to attach a Windows resource section, so the build
//! script compiles `assets/app.rc` with the platform resource compiler and hands
//! the resulting `.res` to the linker. When the Windows SDK is not installed the
//! script only warns: the program still builds, it just keeps the default icon.

use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let assets = manifest.join("../../assets");
    let rc_file = assets.join("app.rc");
    let ico_file = assets.join("appicon.ico");

    println!("cargo:rerun-if-changed={}", rc_file.display());
    println!("cargo:rerun-if-changed={}", ico_file.display());
    println!("cargo:rerun-if-env-changed=ProgramFiles(x86)");

    if !rc_file.exists() {
        println!("cargo:warning=icons: {} не найден, иконка не встроена", rc_file.display());
        return;
    }
    let Some(rc_exe) = find_rc() else {
        println!("cargo:warning=icons: rc.exe не найден (нет Windows SDK), иконка не встроена");
        return;
    };

    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap_or_default());
    let res = out_dir.join("app_icon.res");
    let output = Command::new(&rc_exe)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res)
        .arg(&rc_file)
        .output();
    match output {
        Ok(o) if o.status.success() && res.exists() => {
            println!("cargo:rustc-link-arg={}", res.display());
            println!("cargo:warning=icons: иконка встроена через {}", rc_exe.display());
        }
        Ok(o) => {
            let text = String::from_utf8_lossy(&o.stderr);
            println!(
                "cargo:warning=icons: rc.exe код {:?}: {}",
                o.status.code(),
                text.trim()
            );
        }
        Err(e) => println!("cargo:warning=icons: rc.exe не запустился: {e}"),
    }
}

/// Newest `rc.exe` of the Windows SDK for the host architecture.
fn find_rc() -> Option<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    for var in ["ProgramFiles(x86)", "ProgramFiles"] {
        if let Ok(base) = std::env::var(var) {
            roots.push(PathBuf::from(base).join("Windows Kits").join("10").join("bin"));
        }
    }
    let mut versions: Vec<PathBuf> = Vec::new();
    for root in roots {
        if let Ok(entries) = std::fs::read_dir(&root) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    versions.push(path);
                }
            }
        }
    }
    // Newest SDK first: the directory names are version numbers.
    versions.sort();
    versions.reverse();
    for version in versions {
        for arch in ["x64", "x86"] {
            let candidate = version.join(arch).join("rc.exe");
            if candidate.exists() {
                return Some(candidate);
            }
        }
    }
    None
}

#[allow(dead_code)]
fn exists(path: &Path) -> bool {
    path.exists()
}
