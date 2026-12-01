//! Registers Glyphbind in Windows' "Open with" menu for PDF files (current user only,
//! under HKCU\Software\Classes; no administrator rights needed). Windows does not let
//! programs make themselves the default: the user picks "Always use" once.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
#![cfg_attr(not(windows), allow(dead_code))]

use std::path::Path;

const PROG_ID: &str = "Glyphbind.PDF";

/// The `reg` commands that register `exe` (each is the argument list for reg.exe).
fn register_commands(exe: &Path) -> Vec<Vec<String>> {
    let exe = exe.display().to_string();
    let base = format!("HKCU\\Software\\Classes\\{PROG_ID}");
    let add = |key: &str, name: Option<&str>, data: &str| {
        let mut v = vec!["add".to_string(), key.to_string()];
        match name {
            Some(n) => v.extend(["/v".into(), n.to_string()]),
            None => v.push("/ve".into()),
        }
        v.extend(["/t".into(), "REG_SZ".into(), "/d".into(), data.to_string(), "/f".into()]);
        v
    };
    vec![
        add(&base, None, "PDF document"),
        add(&base, Some("FriendlyTypeName"), "PDF document"),
        add(&format!("{base}\\DefaultIcon"), None, &format!("{exe},0")),
        add(&format!("{base}\\shell\\open\\command"), None, &format!("\"{exe}\" \"%1\"")),
        add("HKCU\\Software\\Classes\\.pdf\\OpenWithProgids", Some(PROG_ID), ""),
        add("HKCU\\Software\\Classes\\Applications\\glyphbind-app.exe", Some("FriendlyAppName"), "Glyphbind"),
        add("HKCU\\Software\\Classes\\Applications\\glyphbind-app.exe\\SupportedTypes", Some(".pdf"), ""),
        add("HKCU\\Software\\Classes\\Applications\\glyphbind-app.exe\\shell\\open\\command", None, &format!("\"{exe}\" \"%1\"")),
        // glyphbind:// links (from Markdown notes).
        add("HKCU\\Software\\Classes\\glyphbind", None, "URL:Glyphbind link"),
        add("HKCU\\Software\\Classes\\glyphbind", Some("URL Protocol"), ""),
        add("HKCU\\Software\\Classes\\glyphbind\\shell\\open\\command", None, &format!("\"{exe}\" \"%1\"")),
    ]
}

fn unregister_commands() -> Vec<Vec<String>> {
    vec![
        vec!["delete".into(), format!("HKCU\\Software\\Classes\\{PROG_ID}"), "/f".into()],
        vec!["delete".into(), "HKCU\\Software\\Classes\\.pdf\\OpenWithProgids".into(), "/v".into(), PROG_ID.into(), "/f".into()],
        vec!["delete".into(), "HKCU\\Software\\Classes\\Applications\\glyphbind-app.exe".into(), "/f".into()],
        vec!["delete".into(), "HKCU\\Software\\Classes\\glyphbind".into(), "/f".into()],
    ]
}

fn run(commands: Vec<Vec<String>>, ignore_missing: bool) -> Result<(), String> {
    for args in commands {
        let mut cmd = std::process::Command::new("reg");
        cmd.args(&args);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // no console window
        }
        let out = cmd.output().map_err(|e| e.to_string())?;
        if !out.status.success() && !ignore_missing {
            return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
        }
    }
    Ok(())
}

/// Installed from the Microsoft Store / an MSIX package: the package's manifest already
/// declares PDF files (and its registry writes would be private to the package).
pub fn packaged() -> bool {
    // (On Android there is nothing to register either.)
    cfg!(target_os = "android") || std::env::current_exe().is_ok_and(|p| p.to_string_lossy().to_lowercase().contains("\\windowsapps\\"))
}

#[cfg_attr(windows, allow(dead_code))] // Linux only (and its test)
/// The Linux desktop entry for `exe` (also used by the AppImage / Flatpak / .deb).
pub fn desktop_entry(exe: &Path) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName=Glyphbind\nGenericName=PDF Editor\nComment=Read, edit and sign PDF files\nExec=\"{}\" %F\nIcon=glyphbind\nTerminal=false\nCategories=Office;Viewer;Graphics;\nMimeType=application/pdf;x-scheme-handler/glyphbind;\nStartupWMClass=glyphbind\n",
        exe.display()
    )
}

#[cfg(all(unix, not(target_os = "macos")))]
fn desktop_file() -> Result<std::path::PathBuf, String> {
    let base = std::env::var_os("XDG_DATA_HOME").map(std::path::PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".local/share"))).ok_or("No home folder")?;
    Ok(base.join("applications").join("glyphbind.desktop"))
}

/// Adds Glyphbind (this executable) to "Open with" for .pdf files: on Windows in the
/// registry; on Linux a desktop entry, made the default PDF program for this user.
pub fn register() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    #[cfg(windows)]
    {
        if packaged() {
            return Ok(());
        }
        run(register_commands(&exe), false)
    }
    #[cfg(target_os = "macos")]
    {
        let _ = exe;
        Err("On a Mac: right-click a PDF in Finder → Get Info → Open with → Glyphbind → Change All".into())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let f = desktop_file()?;
        std::fs::create_dir_all(f.parent().ok_or("No folder")?).map_err(|e| e.to_string())?;
        std::fs::write(&f, desktop_entry(&exe)).map_err(|e| e.to_string())?;
        let _ = std::process::Command::new("update-desktop-database").arg(f.parent().unwrap_or(&f)).status();
        let _ = std::process::Command::new("xdg-mime").args(["default", "glyphbind.desktop", "x-scheme-handler/glyphbind"]).status();
        match std::process::Command::new("xdg-mime").args(["default", "glyphbind.desktop", "application/pdf"]).status() {
            Ok(s) if s.success() => Ok(()),
            _ => Err("Added to the applications menu, but xdg-mime could not make it the default".into()),
        }
    }
}

/// Removes what [`register`] added.
pub fn unregister() -> Result<(), String> {
    #[cfg(windows)]
    {
        run(unregister_commands(), true)
    }
    #[cfg(target_os = "macos")]
    {
        Ok(())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let f = desktop_file()?;
        let _ = std::fs::remove_file(&f);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_desktop_entry_opens_pdfs() {
        let e = desktop_entry(Path::new("/opt/Glyphbind/glyphbind-app"));
        assert!(e.contains("Exec=\"/opt/Glyphbind/glyphbind-app\" %F") && e.contains("MimeType=application/pdf;"));
    }

    #[test]
    fn registry_commands_are_per_user_and_quote_the_path() {
        let cmds = register_commands(Path::new(r"C:\Program Files\Glyphbind\glyphbind-app.exe"));
        assert!(cmds.iter().all(|c| c[1].starts_with("HKCU\\Software\\Classes\\")), "only the current user's classes");
        let open = cmds.iter().find(|c| c[1].ends_with("Glyphbind.PDF\\shell\\open\\command")).unwrap();
        assert_eq!(open[open.len() - 2], r#""C:\Program Files\Glyphbind\glyphbind-app.exe" "%1""#);
        assert!(cmds.iter().any(|c| c[1] == "HKCU\\Software\\Classes\\.pdf\\OpenWithProgids" && c.contains(&"Glyphbind.PDF".to_string())));
        assert!(unregister_commands().iter().all(|c| c[0] == "delete" && c[1].starts_with("HKCU\\Software\\Classes\\")));
    }
}
