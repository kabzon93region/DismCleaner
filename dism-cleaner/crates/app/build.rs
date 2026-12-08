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
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");

    if !rc_file.exists() {
        println!("cargo:warning=icons: {} не найден, иконка не встроена", rc_file.display());
        return;
    }
    let Some(rc_exe) = find_rc() else {
        println!("cargo:warning=icons: rc.exe не найден (нет Windows SDK), иконка не встроена");
        return;
    };

    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap_or_default());
    // The version in `app.rc` must never drift away from `Cargo.toml`, so the
    // template is filled here and the generated copy is compiled instead.
    let rc_source = match generated_rc(&rc_file, &ico_file, &out_dir) {
        Ok(path) => path,
        Err(error) => {
            println!("cargo:warning=icons: {error}; используется app.rc как есть");
            rc_file.clone()
        }
    };
    let res = out_dir.join("app_icon.res");
    let output = Command::new(&rc_exe)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res)
        .arg(&rc_source)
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

/// Fill `app.rc` with the numeric and dotted version from `Cargo.toml`.
///
/// The icon path is made absolute, because the generated file lives in
/// `OUT_DIR` and a relative path would resolve against the wrong folder.
fn generated_rc(template: &Path, icon: &Path, out_dir: &Path) -> Result<PathBuf, String> {
    let text = std::fs::read_to_string(template)
        .map_err(|e| format!("не удалось прочитать {}: {e}", template.display()))?;
    let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".to_string());
    let parts: Vec<u32> = version
        .split('.')
        .take(3)
        .map(|part| part.parse::<u32>().unwrap_or(0))
        .collect();
    let major = parts.first().copied().unwrap_or(0);
    let minor = parts.get(1).copied().unwrap_or(0);
    let patch = parts.get(2).copied().unwrap_or(0);
    let numeric = format!("{major},{minor},{patch},0");
    let dotted = format!("{major}.{minor}.{patch}.0");
    let icon_path = icon.to_string_lossy().replace('\\', "/");

    let text = text
        .replace("FILEVERSION 1,0,0,0", &format!("FILEVERSION {numeric}"))
        .replace("PRODUCTVERSION 1,0,0,0", &format!("PRODUCTVERSION {numeric}"))
        .replace("\"1.0.0.0\"", &format!("\"{dotted}\""))
        .replace("1 ICON \"appicon.ico\"", &format!("1 ICON \"{icon_path}\""));
    let generated = out_dir.join("app_generated.rc");
    std::fs::write(&generated, text)
        .map_err(|e| format!("не удалось записать {}: {e}", generated.display()))?;
    Ok(generated)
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
