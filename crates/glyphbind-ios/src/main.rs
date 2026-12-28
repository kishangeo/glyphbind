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
    log::set_logger(&Errors).map(|()| log::set_max_level(log::LevelFilter::Error)).ok();
    // Files on the command line: how the tests in the simulator open a paper.
    if let Err(e) = glyphbind_app::run_with(options(), std::env::args_os().skip(1).collect()) {
        eprintln!("Glyphbind could not start: {e}");
    }
}

/// Errors of the drawing library go to the system's log: it ends the app without a word otherwise.
#[cfg(target_os = "ios")]
struct Errors;

#[cfg(target_os = "ios")]
impl log::Log for Errors {
    fn enabled(&self, m: &log::Metadata) -> bool {
        m.level() == log::Level::Error
    }
    fn log(&self, r: &log::Record) {
        if self.enabled(r.metadata()) {
            eprintln!("{}: {}", r.target(), r.args());
        }
    }
    fn flush(&self) {}
}

/// Asks the graphics chip for what it has: the library's own wish list is more than older iPhones
/// and the simulator offer, and then no window opens at all.
#[cfg(target_os = "ios")]
fn options() -> eframe::NativeOptions {
    use eframe::{egui_wgpu, wgpu};
    let mut setup = egui_wgpu::WgpuSetupCreateNew::without_display_handle();
    setup.device_descriptor = std::sync::Arc::new(|adapter| wgpu::DeviceDescriptor {
        required_limits: adapter.limits(),
        memory_hints: wgpu::MemoryHints::MemoryUsage,
        ..Default::default()
    });
    let mut options = eframe::NativeOptions::default();
    options.wgpu_options.wgpu_setup = egui_wgpu::WgpuSetup::CreateNew(setup);
    options
}

#[cfg(not(target_os = "ios"))]
fn main() {}
