//! Glyphbind: the app itself, shared by the desktop program (main.rs) and the Android app
//! (crates/glyphbind-android). Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

mod actions;
#[cfg(feature = "demo")]
mod demo;
mod dialog;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(mobile)]
pub mod mobile;
#[cfg(any(test, target_os = "ios"))]
#[path = "mobile/keys.rs"]
mod usb_keys;
mod manual;
mod openwith;
mod print;
mod recovery;
mod render_worker;
mod settings;
mod state;
mod texsync;
mod theme;
mod ui;
mod update;
#[cfg(test)]
mod ui_tests;

use state::{GlyphbindApp, Pending};

/// Startup timing: with GLYPHBIND_STARTUP_LOG set, prints milliseconds since start at each step
/// (to stderr) for the first frames.
pub(crate) fn startup_mark(what: &str) {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let start = *START.get_or_init(std::time::Instant::now);
    // (Always on Android, where it goes to the system log: the emulator check waits for "frame 0 end".)
    if *ON.get_or_init(|| cfg!(mobile) || std::env::var_os("GLYPHBIND_STARTUP_LOG").is_some()) {
        eprintln!("{:7.1} ms  {what}", start.elapsed().as_secs_f64() * 1000.0);
    }
}

impl eframe::App for GlyphbindApp {
    /// Phones: what the keyboard typed, and what the system covers.
    #[cfg(mobile)]
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        #[cfg(feature = "demo")]
        demo::play(ctx, raw);
        raw.events.extend(mobile::typed());
        raw.focused &= !mobile::away();
        raw.safe_area_insets = Some(egui::SafeAreaInsets(system_bar_gaps(ctx)));
    }

    /// The steps of a film (see demo.rs).
    #[cfg(all(feature = "demo", not(mobile)))]
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        demo::play(ctx, raw);
        if demo::touch() {
            raw.safe_area_insets = Some(egui::SafeAreaInsets(demo::insets(ctx)));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        static FRAMES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = FRAMES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if n < 3 {
            startup_mark(&format!("frame {n} start"));
        }
        // The first window (1360 x 860) can be larger than a laptop screen, or be placed partly
        // off it, with its Close button out of reach.
        if n < 5 {
            let ctx = ui.ctx().clone();
            let (monitor, outer) = ctx.input(|i| (i.viewport().monitor_size, i.viewport().outer_rect));
            match monitor.zip(outer).and_then(|(m, o)| fit_window(m, o)) {
                Some(WindowFit::Maximise) => ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true)),
                Some(WindowFit::MoveTo(p)) => ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(p)),
                None => {}
            }
        }
        let t = std::time::Instant::now();
        self.frame(ui);
        if n < 3 {
            startup_mark(&format!("frame {n} end"));
        }
        slow_frame(t.elapsed(), &self.status_message);
    }
}

#[derive(Debug, PartialEq)]
enum WindowFit {
    Maximise,
    MoveTo(egui::Pos2),
}

/// What a new window needs to lie on its screen: nothing if it fits. 48 is room for the taskbar.
/// Only the screen's size is known, not where it lies, so a window that starts outside
/// 0..size is on another monitor and is never moved.
fn fit_window(monitor: egui::Vec2, outer: egui::Rect) -> Option<WindowFit> {
    let free = egui::vec2(monitor.x, monitor.y - 48.0);
    if outer.width() > free.x || outer.height() > free.y {
        return Some(WindowFit::Maximise);
    }
    let here = (0.0..monitor.x).contains(&outer.left()) && (0.0..monitor.y).contains(&outer.top());
    if here && (outer.right() > free.x || outer.bottom() > free.y) {
        return Some(WindowFit::MoveTo(egui::pos2(outer.left().min(free.x - outer.width()), outer.top().min(free.y - outer.height()))));
    }
    None
}

/// Where the new window goes, chosen before it is made: moving it once it shows can be seen. In the middle of the main screen, maximised if that is too small.
/// (Started from another screen: Windows places it there, and `fit_window` looks after it.)
#[cfg(windows)]
fn place_window(window: egui::ViewportBuilder) -> egui::ViewportBuilder {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetCursorPos, MONITORINFOF_PRIMARY};
    let (mut at, mut dpi) = (POINT { x: 0, y: 0 }, (0u32, 0u32));
    // SAFETY: plain calls that fill the structures given to them.
    let info = unsafe {
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        GetCursorPos(&mut at);
        let monitor = MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST);
        if GetMonitorInfoW(monitor, &mut info) == 0 || info.dwFlags & MONITORINFOF_PRIMARY == 0 || GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi.0, &mut dpi.1) != 0 {
            return window;
        }
        info
    };
    let points = |v: i32| v as f32 * 96.0 / dpi.0.max(96) as f32;
    let free = egui::Rect::from_min_max(egui::pos2(points(info.rcWork.left), points(info.rcWork.top)), egui::pos2(points(info.rcWork.right), points(info.rcWork.bottom)));
    match middle_of(free, window.inner_size.unwrap_or_default()) {
        Some(p) => window.with_position(p),
        None => window.with_maximized(true),
    }
}

/// The place of a window with this inner size in the middle of `free`; None when it does not fit.
#[cfg_attr(not(windows), allow(dead_code))]
fn middle_of(free: egui::Rect, inner: egui::Vec2) -> Option<egui::Pos2> {
    // (The frame and the title bar are 16 x 39.)
    let room = free.size() - inner - egui::vec2(16.0, 39.0);
    (room.x >= 0.0 && room.y >= 0.0).then(|| free.min + (room / 2.0).floor())
}

#[test]
fn a_new_window_opens_in_the_middle_of_its_screen() {
    let free = |w, h| egui::Rect::from_min_size(egui::pos2(0.0, 48.0), egui::vec2(w, h));
    assert_eq!(middle_of(free(1920.0, 1032.0), egui::vec2(1360.0, 860.0)), Some(egui::pos2(272.0, 114.0)));
    assert_eq!(middle_of(free(1536.0, 816.0), egui::vec2(1360.0, 860.0)), None);
}

#[test]
fn a_new_window_is_kept_on_its_screen() {
    let at = |x: f32, y: f32, w: f32, h: f32| egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h));
    let m = egui::vec2(1920.0, 1080.0);
    assert_eq!(fit_window(m, at(78.0, 78.0, 1376.0, 899.0)), None);
    assert_eq!(fit_window(m, at(234.0, 234.0, 1376.0, 899.0)), Some(WindowFit::MoveTo(egui::pos2(234.0, 133.0))));
    assert_eq!(fit_window(egui::vec2(1280.0, 720.0), at(20.0, 20.0, 1376.0, 899.0)), Some(WindowFit::Maximise));
    // On a monitor to the right, or to the left: left where it is.
    assert_eq!(fit_window(m, at(2600.0, 234.0, 1376.0, 899.0)), None);
    assert_eq!(fit_window(m, at(-1500.0, 234.0, 1376.0, 899.0)), None);
}

/// With GLYPHBIND_FRAME_LOG=file set, appends every frame slower than 50 ms (time and the
/// status line, which names the last action) to that file, for "the app feels slow" reports.
fn slow_frame(took: std::time::Duration, status: &str) {
    static LOG: std::sync::OnceLock<Option<std::path::PathBuf>> = std::sync::OnceLock::new();
    let Some(path) = LOG.get_or_init(|| std::env::var_os("GLYPHBIND_FRAME_LOG").map(Into::into)) else { return };
    if took.as_millis() >= 50 {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(f, "{:6} ms  {status}", took.as_millis());
        }
    }
}

impl GlyphbindApp {
    /// One frame of the whole interface (also driven headless by the interface tests).
    pub fn frame(&mut self, root: &mut egui::Ui) {
        let ctx = &root.ctx().clone();
        if self.applied_dark != Some(self.dark) {
            theme::apply(ctx, self.dark);
            self.applied_dark = Some(self.dark);
        }
        let scale = self.settings.ui_scale.unwrap_or(1.0).clamp(0.8, 2.0);
        if (ctx.zoom_factor() - scale).abs() > 0.001 {
            ctx.set_zoom_factor(scale);
        }
        self.poll_snapshot();
        self.poll_jobs();
        self.scale_bar_hover = None;
        #[cfg(feature = "demo")]
        demo::apply(self, ctx);
        texsync::poll(self);
        if std::mem::take(&mut self.raise_window) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        // Autosave: copy unsaved edits for crash recovery every couple of minutes; on a phone also
        // at once when another app comes to the front (Android may close this one).
        let wait = if ui::touch() && !ctx.input(|i| i.focused) { std::time::Duration::ZERO } else { recovery::INTERVAL };
        if self.is_dirty() && self.edits != self.autosaved_edits && self.last_autosave.elapsed() >= wait {
            let doc = self.take_copy();
            if let (Some(doc), Some(s)) = (doc, &self.session) {
                recovery::write(doc, s);
            }
            self.autosaved_edits = self.edits;
            self.last_autosave = std::time::Instant::now();
        }
        if self.is_dirty() {
            ctx.request_repaint_after(recovery::INTERVAL);
        }
        // Forget the speech process once it has finished reading.
        if self.speech.as_mut().is_some_and(|c| c.done()) {
            self.speech = None;
        }

        // Closing the window with unsaved changes asks first.
        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_quit {
            if !self.is_dirty() {
                if let Some(i) = self.dirty_background_tab() {
                    self.switch_tab(i);
                }
            }
            if self.is_dirty() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.pending = Some(Pending::Quit);
            }
        }

        // Drop a PDF anywhere on the window to open it.
        let dropped: Vec<_> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if let Some(path) = dropped.into_iter().find(|p| p.extension().is_some_and(|e| ["pdf", "xps", "oxps"].iter().any(|x| e.eq_ignore_ascii_case(x)))) {
            actions::request(self, ctx, Pending::OpenPath(path));
        }

        let title = format!("{}{} — Glyphbind", if self.is_dirty() { "● " } else { "" }, if self.session.is_some() { self.file_name() } else { "Welcome".into() });
        if ctx.data(|d| d.get_temp::<String>(egui::Id::unique("title"))) != Some(title.clone()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            ctx.data_mut(|d| d.insert_temp(egui::Id::unique("title"), title));
        }

        // Full-screen mode takes the whole window and the keyboard.
        if self.presenting.is_some() {
            ui::present::show(ctx, root, self);
            return;
        }
        // The palette takes the keyboard while it is open.
        ui::commands::palette_window(ctx, self);
        manual::search_window(ctx, self);
        if self.palette.is_none() {
            ui::shortcuts(ctx, self);
        }
        // Phones draw the app under the status bar, the navigation bar / taskbar, the camera's
        // hole and the on-screen keyboard: keep the app between them. (Windows and menus keep out
        // of there by themselves.)
        let gaps = ctx.input(|i| i.safe_area_insets()).0;
        let fill = egui::Frame::NONE.fill(ctx.global_style().visuals.panel_fill);
        for (panel, size) in [
            (egui::Panel::top("system_status_bar"), gaps.top),
            (egui::Panel::bottom("system_navigation_bar"), gaps.bottom),
            (egui::Panel::left("system_left"), gaps.left),
            (egui::Panel::right("system_right"), gaps.right),
        ] {
            // (On a phone also with no gap: a panel that comes with the keyboard would give the
            // fields after it other ids, and the field typed in would lose the focus.)
            if size > 0.0 || ui::touch() {
                panel.exact_size(size).resizable(false).frame(fill).show_separator_line(false).show(root, |_| {});
            }
        }
        ui::topbar::show(ctx, root, self);
        ui::rail::bottom_bar(ctx, root, self);
        ui::statusbar(ctx, root, self);
        ui::rail::show(ctx, root, self);
        if self.session.is_some() {
            ui::sidebar::show(ctx, root, self);
            ui::tools::show(ctx, root, self);
            ui::more::split_view(ctx, root, self);
            ui::more::preview_window(ctx, self);
        }
        ui::workspace::show(ctx, root, self);
        ui::dialogs::show(ctx, self);
        update::dialog(ctx, self);
        ui::commands::customize_window(ctx, self);
        ui::topbar::recent_window(ctx, self);
        ui::grains::window(ctx, self);
        ui::compare::window(ctx, self);
        ui::tables::window(ctx, self);
        ui::more::latex_window(ctx, self);
        // The Back button or gesture closes what is open; with nothing open it leaves the app.
        if ctx.input(|i| i.key_pressed(egui::Key::BrowserBack)) && ui::touch() && !ui::back(ctx, self) {
            #[cfg(mobile)]
            mobile::leave();
        }
        #[cfg(target_os = "linux")]
        if dialog::missing() {
            self.status_message = "⚠ No file window could be shown: install zenity or xdg-desktop-portal with your package manager.".into();
        }
        #[cfg(mobile)]
        mobile::tick(ctx, self);
        #[cfg(all(feature = "demo", not(mobile)))]
        if demo::touch() {
            demo::keyboard(ctx);
        }
    }
}

/// Phones: the app's own folder `dir` holds the settings (glyphbind keeps them under
/// $HOME/.config), documents and temporary files, and a crash on the app's `thread` leaves its
/// reason there for the next start, which shows it.
pub fn use_storage(dir: &std::path::Path, thread: &'static str) {
    let tmp = dir.join("tmp");
    let _ = std::fs::create_dir_all(&tmp);
    std::env::set_var("HOME", dir);
    std::env::set_var("TMPDIR", tmp);
    let note = dir.join("last-crash.txt");
    std::env::set_var("GLYPHBIND_CRASH_NOTE", &note);
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if std::thread::current().name().is_none_or(|n| n == thread) {
            let _ = std::fs::write(&note, format!("{info}"));
        }
        before(info);
    }));
}

/// Where the system's own bars cover the window, in pixels from the left, top, right and bottom
/// (phones): set by the Android and iOS programs.
pub type SystemBarsFn = dyn Fn() -> Option<[f32; 4]> + Send + Sync;
static SYSTEM_BARS: std::sync::OnceLock<Box<SystemBarsFn>> = std::sync::OnceLock::new();

/// Tells the app how to find the system bars' size (called once, at the start).
pub fn set_system_bars(f: Box<SystemBarsFn>) {
    let _ = SYSTEM_BARS.set(f);
}

/// The gaps to leave at the edges, in points.
#[cfg(mobile)]
fn system_bar_gaps(ctx: &egui::Context) -> egui::epaint::MarginF32 {
    let ppp = ctx.pixels_per_point();
    let [left, top, right, bottom] = match SYSTEM_BARS.get().and_then(|f| f()) {
        // At the bottom also the on-screen keyboard, about half the screen.
        Some([l, t, r, b]) => [(l / ppp).clamp(0.0, 120.0), (t / ppp).clamp(0.0, 120.0), (r / ppp).clamp(0.0, 120.0), (b / ppp).clamp(0.0, 600.0)],
        // Before the content rectangle is known: about a status bar's height.
        None => [0.0, 30.0, 0.0, 0.0],
    };
    egui::epaint::MarginF32 { left, right, top, bottom }
}

/// The desktop program: hands a forward search or a glyphbind:// link to a window that is already
/// open, else opens a window with the files on the command line.
pub fn desktop_main() -> eframe::Result<()> {
    startup_mark("main");
    // An app started from the Finder sees only the system's own programs: add where Homebrew and
    // MacPorts put Tesseract, Hunspell and the rest.
    #[cfg(target_os = "macos")]
    macos::listen_for_files();
    #[cfg(target_os = "macos")]
    if let Some(path) = std::env::var_os("PATH") {
        let more = ["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin"].map(std::path::PathBuf::from);
        if let Ok(all) = std::env::join_paths(std::env::split_paths(&path).chain(more)) {
            std::env::set_var("PATH", all);
        }
    }
    // One window: the first launch takes the lock at once; while another window holds it,
    // this launch hands its request to that window and stops.
    if !texsync::claim() {
        let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
        if let (Some((tex, line)), Some(pdf)) = (texsync::parse_forward(&args), args.iter().find(|a| a.to_string_lossy().to_lowercase().ends_with(".pdf"))) {
            if texsync::hand_over(std::path::Path::new(pdf), &tex, line) {
                return Ok(());
            }
        }
        // A glyphbind:// link: an open window takes it if there is one.
        if let Some((pdf, page)) = args.iter().find_map(|a| glyphbind_core::review::parse_deep_link(&a.to_string_lossy())) {
            if texsync::hand_over(&pdf, std::path::Path::new(texsync::PAGE_REQUEST), page.unwrap_or(1)) {
                return Ok(());
            }
        }
        // Files opened while Glyphbind is already open (a double-click in Explorer, Open with,
        // several at once) become tabs there, and a file already open just shows its tab.
        // If the window does not answer, this launch opens a window of its own.
        if !args.iter().any(|a| a.to_string_lossy().starts_with("--")) {
            let files: Vec<std::path::PathBuf> = args.iter().map(|a| std::path::absolute(a).unwrap_or_else(|_| a.into())).collect();
            if texsync::hand_over_files(&files) {
                return Ok(());
            }
        }
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1360.0, 860.0])
            .with_min_inner_size([360.0, 480.0])
            .with_drag_and_drop(true)
            .with_title("Glyphbind")
            .with_icon(std::sync::Arc::new(theme::window_icon())),
        #[cfg(windows)]
        window_builder: Some(Box::new(place_window)),
        ..Default::default()
    };
    startup_mark("window options ready");
    run_with(options, std::env::args_os().skip(1).collect())
}

/// Starts the app with these window options; `args` are files to open (and `--forward FILE:LINE`).
pub fn run_with(options: eframe::NativeOptions, args: Vec<std::ffi::OsString>) -> eframe::Result<()> {
    eframe::run_native(
        "Glyphbind",
        options,
        Box::new(|cc| {
            startup_mark("window and OpenGL ready");
            let mut app = GlyphbindApp::new(cc);
            texsync::attach(cc.egui_ctx.clone());
            startup_mark("app state ready");
            // `glyphbind-app file.pdf` (also how "Open with" passes the file).
            // Every file given opens in its own tab (Explorer passes several when many are opened).
            let forward = texsync::parse_forward(&args);
            let skip = args.iter().position(|a| a == "--forward");
            for (i, path) in args.iter().enumerate() {
                if skip.is_some_and(|s| i >= s && i <= s + 2) && (Some(i) == skip || forward.is_some()) {
                    continue;
                }
                match glyphbind_core::review::parse_deep_link(&path.to_string_lossy()) {
                    Some((pdf, page)) => {
                        app.open_path(pdf);
                        if let Some(p) = page.filter(|p| app.session.is_some() && *p <= app.page_count()) {
                            app.select_page(p);
                        }
                    }
                    None => app.open_path(path.into()),
                }
            }
            if let Some((tex, line)) = forward {
                texsync::forward_search(&mut app, &tex, line);
            }
            startup_mark("files opened");
            Ok(Box::new(app))
        }),
    )
}

