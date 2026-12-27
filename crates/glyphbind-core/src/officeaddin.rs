//! The Glyphbind tab in Word, Excel and PowerPoint (packaging/office) and the "Glyphbind PDF"
//! printer: adding them to Windows and taking them away. The tab is for the current user only and
//! needs no administrator rights; a printer is for the whole computer, so Windows asks for them.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::path::{Path, PathBuf};

use crate::error::{GlyphbindError, Result};

const CLSID: &str = "{5D0C3B0E-6E0B-4F0B-9C55-3F1E7A2B8D64}";
const PROG_ID: &str = "Glyphbind.OfficeAddin";
const ASSEMBLY: &str = "GlyphbindOffice, Version=1.0.0.0, Culture=neutral, PublicKeyToken=null";
/// The printer's name in every print dialog.
pub const PRINTER: &str = "Glyphbind PDF";

fn bad(m: impl Into<String>) -> GlyphbindError {
    GlyphbindError::InvalidArgument(m.into())
}

/// The add-in beside this program, where the installer and the zip put it. None elsewhere (the
/// Store's copy may not register programs for other apps).
pub fn addin_dll() -> Option<PathBuf> {
    let dll = std::env::current_exe().ok()?.parent()?.join("office").join("GlyphbindOffice.dll");
    (cfg!(windows) && dll.is_file() && !dll.to_string_lossy().to_lowercase().contains("\\windowsapps\\")).then_some(dll)
}

/// The LibreOffice extension beside this program.
pub fn libreoffice_extension() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    // (Linux packages: /usr/bin/glyphbind-app and /usr/share/glyphbind; macOS: Contents/MacOS and Contents/Resources.)
    ["office", "../share/glyphbind", "../Resources"].iter().map(|d| dir.join(d).join("Glyphbind.oxt")).find(|p| p.is_file())
}

/// The registry keys of the add-in, 32-bit Office's view of COM classes included.
fn keys() -> Vec<String> {
    let mut k = vec![format!("HKCU\\Software\\Classes\\{PROG_ID}"), format!("HKCU\\Software\\Classes\\CLSID\\{CLSID}"), format!("HKCU\\Software\\Classes\\WOW6432Node\\CLSID\\{CLSID}")];
    k.extend(["Word", "Excel", "PowerPoint"].map(|a| format!("HKCU\\Software\\Microsoft\\Office\\{a}\\Addins\\{PROG_ID}")));
    k
}

/// `reg add` arguments: (key, value name or "" for the default, type, data).
fn values(dll: &Path) -> Vec<(String, &'static str, &'static str, String)> {
    let k = keys();
    // As RegAsm writes it: .NET's loader takes the path literally, and finds nothing at "%20".
    let code_base = format!("file:///{}", dll.display().to_string().replace('\\', "/"));
    let mut v = vec![(k[0].clone(), "", "REG_SZ", "Glyphbind for Office".to_string()), (format!("{}\\CLSID", k[0]), "", "REG_SZ", CLSID.to_string())];
    for class in &k[1..3] {
        v.push((class.clone(), "", "REG_SZ", PROG_ID.into()));
        v.push((format!("{class}\\ProgId"), "", "REG_SZ", PROG_ID.into()));
        let server = format!("{class}\\InprocServer32");
        for (name, data) in [("", "mscoree.dll"), ("ThreadingModel", "Both"), ("Class", "Glyphbind.Connect"), ("Assembly", ASSEMBLY), ("RuntimeVersion", "v4.0.30319"), ("CodeBase", &code_base)] {
            v.push((server.clone(), name, "REG_SZ", data.to_string()));
        }
    }
    for app in &k[3..] {
        v.push((app.clone(), "FriendlyName", "REG_SZ", "Glyphbind PDF".into()));
        v.push((app.clone(), "Description", "REG_SZ", "Create PDFs with Glyphbind".into()));
        v.push((app.clone(), "LoadBehavior", "REG_DWORD", "3".into()));
    }
    v
}

fn hidden(program: &str) -> std::process::Command {
    #[allow(unused_mut)]
    let mut c = std::process::Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // no console window
    }
    c
}

/// Adds the Glyphbind tab to Word, Excel and PowerPoint, from their next start.
pub fn add_to_office(dll: &Path) -> Result<()> {
    if !dll.is_file() {
        return Err(bad("The Office add-in is not in Glyphbind's folder (office\\GlyphbindOffice.dll)"));
    }
    for (key, name, kind, data) in values(dll) {
        let mut c = hidden("reg");
        c.args(["add", &key]);
        if name.is_empty() {
            c.arg("/ve");
        } else {
            c.args(["/v", name]);
        }
        let out = c.args(["/t", kind, "/d", &data, "/f"]).output()?;
        if !out.status.success() {
            return Err(bad(String::from_utf8_lossy(&out.stderr).trim().to_string()));
        }
    }
    Ok(())
}

/// Takes the tab away again (what was never added is no error).
pub fn remove_from_office() -> Result<()> {
    let own = "HKCU\\Software\\Glyphbind\\Office".to_string(); // the tab's preferences
    for key in keys().into_iter().chain([own]) {
        hidden("reg").args(["delete", &key, "/f"]).output()?;
    }
    Ok(())
}

/// Whether the tab is added for this user.
pub fn in_office() -> bool {
    cfg!(windows) && hidden("reg").args(["query", &keys()[3]]).output().is_ok_and(|o| o.status.success())
}

/// The PowerShell that adds or removes the printer. It uses the PDF driver that is part of
/// Windows, which asks where to save; no driver of our own is installed.
fn printer_script(add: bool) -> String {
    if add {
        format!("$ErrorActionPreference='Stop'; if (-not (Get-PrinterDriver -Name 'Microsoft Print To PDF' -ErrorAction SilentlyContinue)) {{ Add-PrinterDriver -Name 'Microsoft Print To PDF' }}; if (-not (Get-Printer -Name '{PRINTER}' -ErrorAction SilentlyContinue)) {{ Add-Printer -Name '{PRINTER}' -DriverName 'Microsoft Print To PDF' -PortName 'PORTPROMPT:' }}")
    } else {
        format!("$ErrorActionPreference='Stop'; if (Get-Printer -Name '{PRINTER}' -ErrorAction SilentlyContinue) {{ Remove-Printer -Name '{PRINTER}' }}")
    }
}

/// Whether the "Glyphbind PDF" printer is there.
pub fn has_printer() -> bool {
    cfg!(windows) && hidden("powershell").args(["-NoProfile", "-NonInteractive", "-Command", &format!("if (-not (Get-Printer -Name '{PRINTER}' -ErrorAction SilentlyContinue)) {{ exit 1 }}")]).output().is_ok_and(|o| o.status.success())
}

/// Adds or removes the "Glyphbind PDF" printer. Windows asks for an administrator's consent.
pub fn set_printer(add: bool) -> Result<()> {
    if !cfg!(windows) {
        return Err(bad("The Glyphbind PDF printer is for Windows; macOS and Linux print to PDF by themselves"));
    }
    if has_printer() == add {
        return Ok(());
    }
    // PowerShell's -EncodedCommand (UTF-16, base64) has no quotes to get lost on the way.
    let outer = "$c = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($env:GB_SCRIPT)); try { $p = Start-Process powershell -Verb RunAs -WindowStyle Hidden -Wait -PassThru -ArgumentList '-NoProfile','-NonInteractive','-EncodedCommand',$c; exit $p.ExitCode } catch { exit 5 }";
    let done = hidden("powershell").args(["-NoProfile", "-NonInteractive", "-Command", outer]).env("GB_SCRIPT", printer_script(add)).output()?;
    match done.status.code() {
        _ if has_printer() == add => Ok(()),
        Some(5) => Err(bad("Windows needs an administrator's consent for a printer, and it was not given")),
        _ => Err(bad("Windows did not change the printer")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn office_finds_the_addin_in_both_views_of_the_registry() {
        let v = values(Path::new("C:\\Users\\A B\\Glyph#bind\\office\\GlyphbindOffice.dll"));
        let code: Vec<&str> = v.iter().filter(|x| x.1 == "CodeBase").map(|x| x.3.as_str()).collect();
        assert_eq!(code, ["file:///C:/Users/A B/Glyph#bind/office/GlyphbindOffice.dll"; 2]);
        assert_eq!(v.iter().filter(|x| x.1 == "LoadBehavior" && x.3 == "3").count(), 3);
        // Everything added lies under a key that removing deletes, and only in the user's own part.
        assert!(v.iter().all(|x| x.0.starts_with("HKCU\\") && keys().iter().any(|k| x.0.starts_with(k.as_str()))));
        // The class and assembly names are those of the add-in's source.
        let cs = include_str!("../../../packaging/office/GlyphbindOffice.cs");
        assert!(cs.contains(CLSID.trim_matches(|c| c == '{' || c == '}')) && cs.contains(PROG_ID) && cs.contains("AssemblyVersion(\"1.0.0.0\")"));
    }
}
