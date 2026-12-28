//! Glyphbind on iPhone and iPad: starts the same app as the desktop program. Settings and
//! temporary files go to the app's private storage; documents are opened and saved through the
//! system's document screens, or come from another app: see glyphbind-app/src/mobile.rs and
//! glyphbind-app/ios/Glue.m. On other systems this program does nothing.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

#[cfg(target_os = "ios")]
fn main() {
    // The home folder itself cannot be written on a device; Library/Application Support can.
    if let Some(home) = std::env::var_os("HOME").map(std::path::PathBuf::from) {
        glyphbind_app::use_storage(&home.join("Library/Application Support/Glyphbind"), "main");
    }
    glyphbind_app::mobile::start();
    glyphbind_app::set_system_bars(Box::new(glyphbind_app::mobile::covered));
    // Files on the command line: how the tests in the simulator open a paper.
    if let Err(e) = glyphbind_app::run_with(eframe::NativeOptions::default(), std::env::args_os().skip(1).collect()) {
        eprintln!("Glyphbind could not start: {e}");
    }
}

#[cfg(not(target_os = "ios"))]
fn main() {}
