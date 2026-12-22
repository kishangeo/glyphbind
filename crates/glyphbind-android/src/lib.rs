//! Glyphbind on Android: NativeActivity calls `android_main`, which starts the same app as the
//! desktop program. Settings and temporary files go to the app's private storage; documents are
//! opened and saved through the system's document screens, or come from another app ("Open
//! with" or "Share"): see glyphbind-app/src/android.rs and java/…/MainActivity.java.
//! On other systems this crate is empty.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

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
    // The status bar at the top and the navigation bar or taskbar at the bottom: the window's
    // content rectangle says what they leave free.
    let bars = app.clone();
    glyphbind_app::set_system_bars(Box::new(move || {
        let window = bars.native_window()?;
        let r = bars.content_rect();
        let h = window.height();
        if r.bottom <= r.top || h <= 0 {
            return None;
        }
        Some((r.top.max(0) as f32, (h - r.bottom).max(0) as f32))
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
