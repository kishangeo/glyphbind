//! Glyphbind on Android: NativeActivity calls `android_main`, which starts the same app as the
//! desktop program. Settings and temporary files go to the app's private storage; documents are
//! opened and saved through the system's document screens, or come from another app ("Open
//! with" or "Share"): see glyphbind-app/src/android.rs and java/…/MainActivity.java.
//! On other systems this crate is empty.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

/// Copies the files of an asset folder that are not in `to` yet, or have another size there.
#[cfg(target_os = "android")]
fn unpack(assets: &ndk::asset::AssetManager, from: &str, to: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    let folder = std::ffi::CString::new(from)?;
    for name in assets.open_dir(&folder).into_iter().flatten() {
        let name = name.to_string_lossy().into_owned();
        let path = std::ffi::CString::new(format!("{from}/{name}"))?;
        let Some(mut asset) = assets.open(&path) else { continue };
        let dest = to.join(&name);
        if std::fs::metadata(&dest).is_ok_and(|m| m.len() == asset.length() as u64) {
            continue;
        }
        let part = to.join(format!("{name}.part"));
        std::io::copy(&mut asset, &mut std::fs::File::create(&part)?)?;
        std::fs::rename(part, dest)?;
    }
    Ok(())
}

#[cfg(target_os = "android")]
#[no_mangle]
fn android_main(app: winit::platform::android::activity::AndroidApp) {
    // Glyphbind keeps settings under $HOME/.config and temporary files in the temp folder:
    // point both at the app's private storage.
    if let Some(dir) = app.internal_data_path() {
        std::env::set_var("HOME", &dir);
        let tmp = dir.join("tmp");
        let _ = std::fs::create_dir_all(&tmp);
        std::env::set_var("TMPDIR", tmp);
        // A crash leaves its reason for the next start, which shows it.
        let note = dir.join("last-crash.txt");
        std::env::set_var("GLYPHBIND_CRASH_NOTE", &note);
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if std::thread::current().name().is_none_or(|n| n == "android_main") {
                let _ = std::fs::write(&note, format!("{info}"));
            }
            before(info);
        }));
    }
    // Tesseract reads its languages from files: they are unpacked on the first start.
    if let Some(dir) = app.internal_data_path().map(|d| d.join("tessdata")) {
        std::env::set_var("GLYPHBIND_TESSDATA", &dir);
        let assets = app.asset_manager();
        std::thread::spawn(move || {
            if let Err(e) = unpack(&assets, "tessdata", &dir).and_then(|_| unpack(&assets, "tessdata/configs", &dir.join("configs"))) {
                eprintln!("Tesseract's languages could not be unpacked: {e}");
            }
        });
    }
    // The status bar at the top and the navigation bar or taskbar at the bottom: the window's
    // content rectangle says what they leave free.
    let bars = app.clone();
    glyphbind_app::set_system_bars(Box::new(move || {
        let window = bars.native_window()?;
        let r = bars.content_rect();
        let (w, h) = (window.width(), window.height());
        if r.bottom <= r.top || r.right <= r.left || w <= 0 || h <= 0 {
            return None;
        }
        Some([r.left, r.top, w - r.right, h - r.bottom].map(|v| v.max(0) as f32))
    }));
    let options = eframe::NativeOptions { android_app: Some(app), ..Default::default() };
    // Standard error goes to Android's log (logcat): a start that fails says why.
    if let Err(e) = glyphbind_app::run_with(options, Vec::new()) {
        eprintln!("Glyphbind could not start: {e}");
        if let Some(note) = std::env::var_os("GLYPHBIND_CRASH_NOTE") {
            let _ = std::fs::write(note, format!("could not start: {e}"));
        }
    }
}
