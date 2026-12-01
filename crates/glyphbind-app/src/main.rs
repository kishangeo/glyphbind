//! Glyphbind desktop program: starts the app (see lib.rs).
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
// Release builds are GUI programs: no console window behind the app.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> eframe::Result<()> {
    glyphbind_app::desktop_main()
}
