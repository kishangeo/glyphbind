//! Glyphbind desktop program: starts the app (see lib.rs), or with `--cli` first runs the command
//! line (the `glyphbind` launcher on Windows calls it that way).
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
// Release builds are GUI programs: no console window behind the app.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> eframe::Result<()> {
    #[cfg(not(target_os = "android"))]
    {
        let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
        if args.get(1).is_some_and(|a| a == "--cli") {
            let rest = std::iter::once("glyphbind".into()).chain(args.into_iter().skip(2)).collect();
            std::process::exit(glyphbind_cli::main_from(rest));
        }
    }
    glyphbind_app::desktop_main()
}
