//! The `glyphbind` command-line program.
//! Built with the `launcher` feature (the Windows packages), it is a small program that runs the
//! command line inside glyphbind-app.exe next to it (`glyphbind-app --cli …`), passing on the
//! console and the exit code, so the PDF engine is shipped once instead of twice.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

#[cfg(not(feature = "launcher"))]
fn main() {
    std::process::exit(glyphbind_cli::main_from(std::env::args_os().collect()));
}

#[cfg(feature = "launcher")]
fn main() {
    let app = std::env::current_exe().map(|p| p.with_file_name(if cfg!(windows) { "glyphbind-app.exe" } else { "glyphbind-app" }));
    let status = app.and_then(|app| std::process::Command::new(app).arg("--cli").args(std::env::args_os().skip(1)).status());
    match status {
        Ok(s) => std::process::exit(s.code().unwrap_or(1)),
        Err(e) => {
            eprintln!("error: could not start glyphbind-app next to this program ({e})");
            std::process::exit(1);
        }
    }
}
