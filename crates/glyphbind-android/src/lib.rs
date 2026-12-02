//! Glyphbind on Android: NativeActivity calls `android_main`, which starts the same app as the
//! desktop program. Settings and temporary files go to the app's private storage; documents are
//! opened and saved through the system's document screens, or come from another app ("Open
//! with" or "Share"): see glyphbind-app/src/android.rs and java/…/MainActivity.java.
//! On other systems this crate is empty.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

#[cfg(target_os = "android")]
#[no_mangle]
fn android_main(app: winit::platform::android::activity::AndroidApp) {
    use winit::platform::android::EventLoopBuilderExtAndroid;

    // Glyphbind keeps settings under $HOME/.config and temporary files in the temp folder:
    // point both at the app's private storage.
    if let Some(dir) = app.internal_data_path() {
        std::env::set_var("HOME", &dir);
        let tmp = dir.join("tmp");
        let _ = std::fs::create_dir_all(&tmp);
        std::env::set_var("TMPDIR", tmp);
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
    let options = eframe::NativeOptions {
        event_loop_builder: Some(Box::new(move |builder| {
            builder.with_android_app(app);
        })),
        ..Default::default()
    };
    let _ = glyphbind_app::run_with(options, Vec::new());
}
