//! Embeds the Glyphbind icon and application manifest in the Windows executable:
//! GNU toolchain with windres; MSVC toolchain with the Windows SDK's rc.exe (the icon) and
//! link.exe's /MANIFESTINPUT (the manifest). Other systems: nothing to do (the macOS and
//! Linux packages carry their own icons).
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::path::{Path, PathBuf};

/// rc.exe of the newest Windows SDK for this host (none outside a Windows SDK install).
fn find_rc() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("RC").map(PathBuf::from).filter(|p| p.exists()) {
        return Some(p);
    }
    let root = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let mut versions: Vec<PathBuf> = std::fs::read_dir(root).ok()?.flatten().map(|e| e.path()).filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("10."))).collect();
    versions.sort();
    versions.into_iter().rev().map(|v| v.join("x64").join("rc.exe")).find(|p| p.exists())
}

fn main() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let ico = dir.join("../../assets/logo/glyphbind.ico");
    let manifest = dir.join("glyphbind.manifest");
    println!("cargo:rerun-if-changed={}", ico.display());
    println!("cargo:rerun-if-changed={}", manifest.display());
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let fwd = |p: &Path| p.display().to_string().replace('\\', "/");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        // The manifest through the linker; the icon through a compiled resource file.
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg-bins=/MANIFESTUAC:NO"); // the manifest has its own trustInfo
        println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}", manifest.display());
        let rc = out.join("glyphbind-icon.rc");
        let res = out.join("glyphbind-icon.res");
        std::fs::write(&rc, format!("1 ICON \"{}\"\n", fwd(&ico))).unwrap();
        match find_rc() {
            Some(rc_exe) if std::process::Command::new(&rc_exe).arg("/nologo").arg("/fo").arg(&res).arg(&rc).status().is_ok_and(|s| s.success()) => {
                println!("cargo:rustc-link-arg-bins={}", res.display());
            }
            _ => println!("cargo:warning=rc.exe (Windows SDK) not found: the .exe gets no embedded icon"),
        }
        return;
    }
    let rc = out.join("glyphbind.rc");
    let obj = out.join("glyphbind-icon.o");
    // 24 = RT_MANIFEST: DPI awareness, long paths, UTF-8, modern common controls.
    std::fs::write(&rc, format!("1 ICON \"{}\"\n1 24 \"{}\"\n", fwd(&ico), fwd(&manifest))).unwrap();
    let ok = std::process::Command::new("windres").arg(&rc).args(["-O", "coff", "-o"]).arg(&obj).status().is_ok_and(|s| s.success());
    if ok {
        println!("cargo:rustc-link-arg-bins={}", obj.display());
    } else {
        println!("cargo:warning=windres not found: the .exe gets no embedded icon or manifest");
    }
}
