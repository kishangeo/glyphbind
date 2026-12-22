//! Built-in printing on Windows: the system print dialog, then every page rendered at
//! the printer's resolution and sent to it through GDI. No other PDF program is needed.
//! On macOS and Linux the document goes to the system's print service (CUPS, `lp`).
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

#[cfg(windows)]
use glyphbind_core::render::RenderSnapshot;

/// Highest resolution pages are rendered at; finer printers scale the bitmap up.
/// 300 dpi keeps an A4 page under 40 MB of pixels.
#[cfg_attr(not(windows), allow(dead_code))]
const MAX_DPI: f32 = 300.0;

#[cfg(windows)]
mod win {
    use super::*;
    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::Graphics::Gdi::*;
    use windows_sys::Win32::Storage::Xps::{AbortDoc, EndDoc, EndPage, StartDocW, StartPage, DOCINFOW};
    use windows_sys::Win32::UI::Controls::Dialogs::*;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Prints `pages` of `snapshot` to the printer behind `hdc`. With `output`, the
    /// printer driver writes to that file (e.g. "Microsoft Print to PDF").
    /// Returns the number of pages printed.
    pub fn print_to_dc(hdc: HDC, snapshot: &RenderSnapshot, pages: &[u32], title: &str, output: Option<&std::path::Path>) -> Result<usize, String> {
        let name = wide(title);
        let out = output.map(|p| wide(&p.to_string_lossy()));
        let info = DOCINFOW {
            cbSize: std::mem::size_of::<DOCINFOW>() as i32,
            lpszDocName: name.as_ptr(),
            lpszOutput: out.as_ref().map_or(std::ptr::null(), |o| o.as_ptr()),
            lpszDatatype: std::ptr::null(),
            fwType: 0,
        };
        // SAFETY: hdc is a printer DC owned by the caller; all pointers outlive the calls.
        unsafe {
            if StartDocW(hdc, &info) <= 0 {
                return Err("The printer did not accept the document".into());
            }
            let (dpi_x, dpi_y) = (GetDeviceCaps(hdc, LOGPIXELSX as i32).max(1) as f32, GetDeviceCaps(hdc, LOGPIXELSY as i32).max(1) as f32);
            let (area_w, area_h) = (GetDeviceCaps(hdc, HORZRES as i32) as f32, GetDeviceCaps(hdc, VERTRES as i32) as f32);
            let mut printed = 0;
            for &page in pages {
                let img = match snapshot.render_page(page, dpi_x.min(MAX_DPI) / 72.0) {
                    Ok(i) => i,
                    Err(e) => {
                        AbortDoc(hdc);
                        return Err(format!("Page {page}: {e}"));
                    }
                };
                // Size on paper at 100 %, shrunk to the printable area if larger, centred.
                let pts = (img.width as f32 / img.scale, img.height as f32 / img.scale);
                let (mut w, mut h) = (pts.0 / 72.0 * dpi_x, pts.1 / 72.0 * dpi_y);
                let fit = (area_w / w).min(area_h / h).min(1.0);
                w *= fit;
                h *= fit;
                let mut bgra = img.rgba;
                for px in bgra.as_chunks_mut::<4>().0 {
                    px.swap(0, 2);
                }
                let mut bmi: BITMAPINFO = std::mem::zeroed();
                bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
                bmi.bmiHeader.biWidth = img.width as i32;
                bmi.bmiHeader.biHeight = -(img.height as i32); // top-down rows
                bmi.bmiHeader.biPlanes = 1;
                bmi.bmiHeader.biBitCount = 32;
                bmi.bmiHeader.biCompression = BI_RGB;
                if StartPage(hdc) <= 0 {
                    AbortDoc(hdc);
                    return Err("The printer stopped accepting pages".into());
                }
                SetStretchBltMode(hdc, HALFTONE);
                let drawn = StretchDIBits(
                    hdc,
                    ((area_w - w) / 2.0) as i32,
                    ((area_h - h) / 2.0) as i32,
                    w as i32,
                    h as i32,
                    0,
                    0,
                    img.width as i32,
                    img.height as i32,
                    bgra.as_ptr().cast(),
                    &bmi,
                    DIB_RGB_COLORS,
                    SRCCOPY,
                );
                EndPage(hdc);
                if drawn == 0 {
                    AbortDoc(hdc);
                    return Err(format!("Page {page} could not be sent to the printer"));
                }
                printed += 1;
            }
            EndDoc(hdc);
            Ok(printed)
        }
    }

    /// Shows the print dialog (printer, pages, copies) and prints what was chosen.
    pub fn print_with_dialog(snapshot: &RenderSnapshot, page_count: u32, current: u32, title: &str) -> Result<String, String> {
        // SAFETY: PRINTDLGW is plain data; the dialog fills in the DC and handles we free below.
        unsafe {
            let mut pd: PRINTDLGW = std::mem::zeroed();
            pd.lStructSize = std::mem::size_of::<PRINTDLGW>() as u32;
            pd.Flags = PD_RETURNDC | PD_NOSELECTION | PD_USEDEVMODECOPIESANDCOLLATE;
            let last = page_count.clamp(1, u16::MAX as u32) as u16;
            (pd.nMinPage, pd.nMaxPage, pd.nFromPage, pd.nToPage, pd.nCopies) = (1, last, 1, last, 1);
            if PrintDlgW(&mut pd) == 0 {
                let code = CommDlgExtendedError();
                return if code == 0 { Ok("Printing cancelled".into()) } else { Err(format!("The print dialog failed (code {code:#x})")) };
            }
            for h in [pd.hDevMode, pd.hDevNames] {
                if !h.is_null() {
                    GlobalFree(h);
                }
            }
            if pd.hDC.is_null() {
                return Err("No printer was chosen".into());
            }
            let pages: Vec<u32> = if pd.Flags & PD_PAGENUMS != 0 {
                (pd.nFromPage.max(1) as u32..=pd.nToPage.min(last) as u32).collect()
            } else if pd.Flags & PD_CURRENTPAGE != 0 {
                vec![current]
            } else {
                (1..=page_count).collect()
            };
            let result = print_to_dc(pd.hDC, snapshot, &pages, title, None);
            DeleteDC(pd.hDC);
            result.map(|n| format!("Printed {n} page(s)"))
        }
    }
}

/// Shows the print dialog and prints the chosen pages of `doc` (Windows); on macOS and
/// Linux sends the document to the default printer through CUPS.
pub fn print(doc: &lopdf::Document, current: u32, title: &str) -> Result<String, String> {
    #[cfg(windows)]
    {
        let snapshot = RenderSnapshot::from_document(doc).map_err(|e| e.to_string())?;
        win::print_with_dialog(&snapshot, doc.get_pages().len() as u32, current, title)
    }
    // Android: the system's print screen.
    #[cfg(target_os = "android")]
    {
        let _ = current;
        let path = std::env::temp_dir().join("glyphbind-print.pdf");
        doc.clone().save(&path).map_err(|e| e.to_string())?;
        return if crate::android::print_file(&path, title) { Ok("Choose a printer in the print screen.".into()) } else { Err("The print service is not available".into()) };
    }
    #[cfg(not(any(windows, target_os = "android")))]
    {
        let _ = current;
        let path = std::env::temp_dir().join(format!("glyphbind-print-{}.pdf", std::process::id()));
        doc.clone().save(&path).map_err(|e| e.to_string())?;
        let out = std::process::Command::new("lp").args(lp_args(title, &path)).output().map_err(|e| if cfg!(target_os = "linux") { "Printing needs CUPS: install cups-client with your package manager".to_string() } else { format!("The print service (lp) is not available: {e}") })?;
        if out.status.success() {
            Ok(format!("Sent {} page(s) to the default printer", doc.get_pages().len()))
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
        }
    }
}

/// `lp` arguments: a job title and the file (the default printer, all pages).
#[cfg_attr(any(windows, target_os = "android"), allow(dead_code))]
fn lp_args(title: &str, path: &std::path::Path) -> Vec<String> {
    vec!["-t".into(), title.replace(['\n', '\r'], " "), "--".into(), path.to_string_lossy().into_owned()]
}

#[cfg(test)]
mod lp_tests {
    #[test]
    fn lp_gets_a_title_and_the_file() {
        let a = super::lp_args("Paper\nv2", std::path::Path::new("/tmp/-x.pdf"));
        assert_eq!(a, ["-t", "Paper v2", "--", "/tmp/-x.pdf"]);
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use windows_sys::Win32::Graphics::Gdi::{CreateDCW, DeleteDC};

    /// Prints a two-page document to "Microsoft Print to PDF" (into a file, no dialog)
    /// and checks the printed pages carry the content.
    #[test]
    fn prints_pages_through_gdi() {
        let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
        let (driver, device) = (wide("WINSPOOL"), wide("Microsoft Print to PDF"));
        // SAFETY: plain GDI call with valid NUL-terminated strings.
        let hdc = unsafe { CreateDCW(driver.as_ptr(), device.as_ptr(), std::ptr::null(), std::ptr::null()) };
        if hdc.is_null() {
            return; // printer not installed on this machine
        }
        let mut doc = glyphbind_core::pages::blank_document(300.0, 200.0);
        glyphbind_core::pages::insert_blank_page(&mut doc, 1, 300.0, 200.0).unwrap();
        for p in 1..=2 {
            let style = glyphbind_core::stamp::TextStyle { size: 40.0, ..Default::default() };
            glyphbind_core::stamp::add_text_at(&mut doc, p, 0.1, 0.4, "PRINTED", &style).unwrap();
        }
        let snapshot = RenderSnapshot::from_document(&doc).unwrap();
        let out = std::env::temp_dir().join(format!("glyphbind-print-test-{}.pdf", std::process::id()));
        let _ = std::fs::remove_file(&out);
        let printed = win::print_to_dc(hdc, &snapshot, &[1, 2], "Glyphbind print test", Some(&out));
        // SAFETY: the DC was created above and is no longer used.
        unsafe { DeleteDC(hdc) };
        assert_eq!(printed, Ok(2));
        // The spooler writes the file asynchronously.
        let start = std::time::Instant::now();
        let bytes = loop {
            if let Ok(b) = std::fs::read(&out) {
                if lopdf::Document::load_mem(&b).is_ok() {
                    break b;
                }
            }
            assert!(start.elapsed().as_secs() < 30, "printer produced no file");
            std::thread::sleep(std::time::Duration::from_millis(200));
        };
        let _ = std::fs::remove_file(&out);
        let printed = lopdf::Document::load_mem(&bytes).unwrap();
        assert_eq!(printed.get_pages().len(), 2);
        let img = RenderSnapshot::from_document(&printed).unwrap().render_page(1, 1.0).unwrap();
        let dark = img.rgba.chunks(4).filter(|p| p[0] < 100).count();
        assert!(dark > 500, "printed page is blank ({dark} dark pixels)");
    }
}
