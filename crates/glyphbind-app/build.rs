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

/// The Objective-C half of the iOS app (ios/Glue.m), compiled with Xcode's own compiler.
fn uikit(dir: &Path) {
    let source = dir.join("ios/Glue.m");
    println!("cargo:rerun-if-changed={}", source.display());
    println!("cargo:rerun-if-env-changed=IPHONEOS_DEPLOYMENT_TARGET");
    if !cfg!(target_os = "macos") {
        println!("cargo:warning=The iOS app can only be linked on a Mac; type checks work everywhere");
        return;
    }
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let (object, library) = (out.join("glue.o"), out.join("libglyphbindglue.a"));
    let target = std::env::var("TARGET").unwrap();
    let simulator = target.ends_with("-sim") || target.starts_with("x86_64");
    let arch = if target.starts_with("x86_64") { "x86_64" } else { "arm64" };
    let min = std::env::var("IPHONEOS_DEPLOYMENT_TARGET").unwrap_or_else(|_| "16.0".into());
    let sdk = if simulator { "iphonesimulator" } else { "iphoneos" };
    let run = |c: &mut std::process::Command| assert!(c.status().is_ok_and(|s| s.success()), "{c:?} failed");
    run(std::process::Command::new("xcrun")
        .args(["--sdk", sdk, "clang", "-c", "-O2", "-fobjc-arc", "-Wall", "-Werror=objc-method-access", "-target"])
        .arg(format!("{arch}-apple-ios{min}{}", if simulator { "-simulator" } else { "" }))
        .arg(&source)
        .arg("-o")
        .arg(&object));
    let _ = std::fs::remove_file(&library);
    run(std::process::Command::new("xcrun").args(["ar", "rcs"]).arg(&library).arg(&object));
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=glyphbindglue");
    for framework in ["UIKit", "Foundation", "AVFAudio", "UniformTypeIdentifiers", "VisionKit"] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
}

fn main() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let ico = dir.join("../../assets/logo/glyphbind.ico");
    let manifest = dir.join("glyphbind.manifest");
    println!("cargo:rerun-if-changed={}", ico.display());
    println!("cargo:rerun-if-changed={}", manifest.display());
    // `mobile`: Android and iOS, where files come and go through the system (src/mobile.rs).
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    println!("cargo::rustc-check-cfg=cfg(mobile)");
    if os == "android" || os == "ios" {
        println!("cargo::rustc-cfg=mobile");
    }
    if os == "ios" {
        uikit(dir);
    }
    if os != "windows" {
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
