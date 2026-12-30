//! Help → Check for updates: asks GitHub for the newest release (at start too, when the user
//! turned that on), and installs it: the Windows installer or the Android APK is downloaded and
//! started; on macOS and Linux the release page opens. The Microsoft Store updates its own
//! copies, so there the check is not offered.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::path::PathBuf;

use egui::{Align2, Context, RichText, Window};
use glyphbind_core::update::Release;

use crate::state::{GlyphbindApp, JobResult};

/// False for Microsoft Store copies (the Store updates them), and on iPhone and iPad.
pub fn offered() -> bool {
    cfg!(target_os = "android") || !crate::openwith::packaged()
}

/// Looks for a newer version; `manual` = the user asked (so "up to date" is reported too).
pub fn check(app: &mut GlyphbindApp, ctx: &Context, manual: bool) {
    if !offered() || (!manual && glyphbind_core::net::is_offline()) {
        return;
    }
    app.spawn_job(ctx, "Checking for updates", move || JobResult::Update(glyphbind_core::update::latest().map_err(|e| e.to_string()), manual));
}

/// The result of `check`.
pub fn checked(app: &mut GlyphbindApp, r: Result<Release, String>, manual: bool) {
    match r {
        Ok(r) if glyphbind_core::update::newer(&r.version, env!("CARGO_PKG_VERSION")) => {
            app.status_message = format!("Glyphbind {} is available.", r.version);
            app.update = Some(r);
        }
        Ok(_) if manual => app.status_message = format!("Glyphbind {} is the newest version.", env!("CARGO_PKG_VERSION")),
        Err(e) if manual => app.status_message = format!("⚠ {e}"),
        _ => {}
    }
}

/// Downloads the installer and starts it (or opens the release page where Glyphbind cannot
/// install itself).
fn install(app: &mut GlyphbindApp, ctx: &Context, r: &Release) {
    let (Some(url), Some(name)) = (r.download.clone(), glyphbind_core::update::installer_name()) else {
        let _ = crate::actions::open_external(&r.page);
        return;
    };
    let dir = std::env::temp_dir().join("glyphbind-update");
    let dest = dir.join(format!("{}-{name}", r.version));
    app.spawn_job(ctx, "Downloading the update", move || {
        JobResult::UpdateReady(std::fs::create_dir_all(&dir).map_err(|e| e.to_string()).and_then(|_| glyphbind_core::update::download(&url, &dest).map_err(|e| e.to_string())).map(|_| dest))
    });
}

/// Deletes the downloaded installers of this version and older ones: each is some 100 MB.
/// (One still running stays until the next start.)
pub fn tidy() {
    tidy_in(&std::env::temp_dir().join("glyphbind-update"));
}

fn tidy_in(dir: &std::path::Path) {
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        // "<version>-<installer's name>", as `install` names them.
        let done = f.file_name().to_str().and_then(|n| n.split_once('-')).is_some_and(|(v, _)| v.starts_with(|c: char| c.is_ascii_digit()) && !glyphbind_core::update::newer(v, env!("CARGO_PKG_VERSION")));
        if done {
            let _ = std::fs::remove_file(f.path());
        }
    }
}

#[cfg(test)]
#[test]
fn old_installers_are_deleted() {
    let dir = std::env::temp_dir().join(format!("glyphbind-tidy-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let now = format!("{}-setup.exe", env!("CARGO_PKG_VERSION"));
    for n in ["0.1.0-setup.exe", &now, "999.0.0-setup.exe", "notes.txt"] {
        std::fs::write(dir.join(n), "x").unwrap();
    }
    tidy_in(&dir);
    let mut left: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect();
    left.sort();
    assert_eq!(left, ["999.0.0-setup.exe", "notes.txt"]);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The download finished: starts the installer.
pub fn ready(app: &mut GlyphbindApp, r: Result<PathBuf, String>) {
    app.status_message = match r.and_then(run) {
        Ok(()) => "Follow the installer to finish the update.".into(),
        Err(e) => format!("⚠ Update: {e}"),
    };
}

#[cfg(windows)]
fn run(path: PathBuf) -> Result<(), String> {
    // The installer closes Glyphbind itself (asking about unsaved work) and starts it again.
    std::process::Command::new(&path).arg("/SP-").spawn().map(|_| ()).map_err(|e| format!("Could not start the installer: {e}"))
}

#[cfg(target_os = "android")]
fn run(path: PathBuf) -> Result<(), String> {
    crate::mobile::install_apk(&path)
}

#[cfg(not(any(windows, target_os = "android")))]
fn run(_: PathBuf) -> Result<(), String> {
    Err("Install the update from the release page".into())
}

/// The "update available" window.
pub fn dialog(ctx: &Context, app: &mut GlyphbindApp) {
    let Some(r) = app.update.clone() else { return };
    let mut open = true;
    Window::new("Update available").open(&mut open).collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
        ui.label(RichText::new(format!("Glyphbind {} is available", r.version)).strong());
        ui.label(format!("You have version {}.", env!("CARGO_PKG_VERSION")));
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let what = if r.download.is_some() { "Download and install" } else { "Open the download page" };
            if ui.button(what).clicked() {
                install(app, ctx, &r);
                app.update = None;
            }
            if ui.button("What's new").clicked() {
                let _ = crate::actions::open_external(&r.page);
            }
            if ui.button("Later").clicked() {
                app.update = None;
            }
        });
    });
    if !open {
        app.update = None;
    }
}
