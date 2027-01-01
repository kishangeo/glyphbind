//! Background page rasterization, so the UI thread never waits on the renderer.
//!
//! - [`ThumbWorker`]: many small renders (sidebar), newest request first, all kept.
//! - [`PageWorker`]: one large render (main view), only the latest request matters.
//! - [`SnapshotWorker`]: serializes + parses the edited document for the renderer,
//!   only the latest edit matters.
//! - [`WordWorker`]: the word count of the status bar.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use egui::{ColorImage, Context, TextureHandle, TextureOptions};
use glyphbind_core::render::{RenderSnapshot, RenderedPage};
use glyphbind_core::text::{count_pages, Counts};
use lopdf::Document;

/// Builds [`RenderSnapshot`]s off the UI thread after each edit.
pub struct SnapshotWorker {
    jobs: Sender<(u64, Document)>,
    done: Receiver<(u64, Result<RenderSnapshot, String>, Document)>,
    generation: u64,
    pending: bool,
}

impl SnapshotWorker {
    pub fn new(ctx: Context) -> Self {
        let (jobs, job_rx) = channel::<(u64, Document)>();
        let (done_tx, done) = channel();
        thread::Builder::new()
            .name("snapshot".into())
            .spawn(move || {
                while let Ok(mut job) = job_rx.recv() {
                    // A burst of edits only needs the last one snapshotted.
                    if let Some(newer) = job_rx.try_iter().last() {
                        job = newer;
                    }
                    let (generation, mut doc) = job;
                    let mut bytes = Vec::new();
                    let result = match doc.save_to(&mut bytes) {
                        Ok(()) => RenderSnapshot::from_bytes(bytes).map_err(|e| e.to_string()),
                        Err(e) => Err(e.to_string()),
                    };
                    // The copy goes back too: the next edit uses it for undo instead of copying again.
                    if done_tx.send((generation, result, doc)).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                }
            })
            .expect("failed to spawn snapshot thread");
        Self { jobs, done, generation: 0, pending: false }
    }

    /// Queues a snapshot of `doc` (a copy of the edited document), superseding any
    /// snapshot still in flight.
    pub fn request(&mut self, doc: Document) {
        self.generation += 1;
        self.pending = self.jobs.send((self.generation, doc)).is_ok();
    }

    /// Forgets any in-flight snapshot (document closed).
    pub fn cancel(&mut self) {
        self.generation += 1;
        self.pending = false;
    }

    pub fn is_pending(&self) -> bool {
        self.pending
    }

    /// Returns the snapshot for the latest request once it is ready, with the document copy it
    /// was made from (still equal to the open document). Call once per frame.
    pub fn poll(&mut self) -> Option<(Result<RenderSnapshot, String>, Document)> {
        let mut latest = None;
        while let Ok((generation, result, doc)) = self.done.try_recv() {
            if generation == self.generation {
                latest = Some((result, doc));
                self.pending = false;
            }
        }
        latest
    }
}

/// Counts the words of the open document beside the app, again after each edit.
pub struct WordWorker {
    ctx: Context,
    /// The pages counted before (see [`count_pages`]); a count that was stopped leaves them here.
    known: Arc<Mutex<HashMap<u64, Counts>>>,
    running: Option<(Arc<AtomicBool>, Receiver<Counted>)>,
}

/// The document and edit counted, the words of its pages, and the copy they were counted in.
type Counted = ((u64, u64), Option<Vec<Counts>>, Document);

impl WordWorker {
    pub fn new(ctx: Context) -> Self {
        Self { ctx, known: Default::default(), running: None }
    }

    pub fn start(&mut self, key: (u64, u64), doc: Document) {
        self.cancel();
        let (tx, rx) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        self.running = Some((stop.clone(), rx));
        let (known, ctx) = (self.known.clone(), self.ctx.clone());
        thread::spawn(move || {
            let pages = count_pages(&doc, &mut known.lock().unwrap_or_else(|e| e.into_inner()), || !stop.load(Ordering::Relaxed));
            if tx.send((key, pages, doc)).is_ok() {
                ctx.request_repaint();
            }
        });
    }

    pub fn cancel(&mut self) {
        if let Some((stop, _)) = self.running.take() {
            stop.store(true, Ordering::Relaxed);
        }
    }

    pub fn poll(&mut self) -> Option<Counted> {
        let done = self.running.as_ref()?.1.try_recv().ok()?;
        self.running = None;
        Some(done)
    }
}

struct Job {
    generation: u64,
    snapshot: Arc<RenderSnapshot>,
    page: u32,
    px_per_pt: f32,
}

struct Done {
    generation: u64,
    page: u32,
    image: Result<RenderedPage, String>,
}

/// Spawns a render thread. It repaints `ctx` after each result and exits when the
/// returned `Sender` is dropped. With `latest_only`, queued jobs other than the most
/// recent are discarded; otherwise they run newest-first.
fn spawn(name: &str, ctx: Context, latest_only: bool) -> (Sender<Job>, Receiver<Done>) {
    let (jobs, job_rx) = channel::<Job>();
    let (done_tx, done) = channel::<Done>();
    thread::Builder::new()
        .name(name.into())
        .spawn(move || run(job_rx, done_tx, ctx, latest_only))
        .expect("failed to spawn render thread");
    (jobs, done)
}

/// Like [`spawn`] with several render threads sharing one queue (newest job first;
/// jobs for an older version of the document are dropped). Used for thumbnails and
/// the continuous view, where many pages are wanted at once.
fn spawn_pool(name: &str, ctx: Context, workers: usize, wanted: Arc<std::sync::Mutex<(u32, u32)>>) -> (Sender<Job>, Receiver<Done>) {
    let (jobs, job_rx) = channel::<Job>();
    let (done_tx, done) = channel::<Done>();
    // (queue, closed)
    let shared = Arc::new((std::sync::Mutex::new((Vec::<Job>::new(), false)), std::sync::Condvar::new()));
    {
        let shared = shared.clone();
        thread::Builder::new()
            .name(format!("{name}-queue"))
            .spawn(move || {
                for job in job_rx {
                    let (m, c) = &*shared;
                    let mut q = m.lock().unwrap();
                    q.0.push(job);
                    let newest = q.0.iter().map(|j| j.generation).max().unwrap_or(0);
                    q.0.retain(|j| j.generation == newest);
                    c.notify_one();
                }
                let (m, c) = &*shared;
                m.lock().unwrap().1 = true; // app closed
                c.notify_all();
            })
            .expect("failed to spawn render queue");
    }
    for i in 0..workers.max(1) {
        let (shared, done_tx, ctx, wanted) = (shared.clone(), done_tx.clone(), ctx.clone(), wanted.clone());
        thread::Builder::new()
            .name(format!("{name}-{i}"))
            .spawn(move || {
                let next = |patience: Option<Duration>| loop {
                    let (m, c) = &*shared;
                    let mut q = m.lock().unwrap();
                    let job = loop {
                        if let Some(j) = q.0.pop() {
                            break j;
                        }
                        if q.1 {
                            return Next::Closed;
                        }
                        q = match patience {
                            None => c.wait(q).unwrap(),
                            Some(t) => {
                                let (q, time) = c.wait_timeout(q, t).unwrap();
                                if time.timed_out() && q.0.is_empty() {
                                    return Next::Idle;
                                }
                                q
                            }
                        };
                    };
                    drop(q);
                    let (first, last) = *wanted.lock().unwrap();
                    // (Else: scrolled past before its turn came.)
                    if (first..=last).contains(&job.page) {
                        return Next::Job(job);
                    }
                };
                draw(next, &done_tx, &ctx)
            })
            .expect("failed to spawn render thread");
    }
    (jobs, done)
}

/// Render threads for thumbnails: most of the processor, at most 4.
fn pool_size() -> usize {
    thread::available_parallelism().map_or(2, |n| n.get().saturating_sub(1)).clamp(1, 4)
}

/// What a render thread does next.
enum Next {
    Job(Job),
    /// Nothing came within the time.
    Idle,
    /// The app is closing.
    Closed,
}

/// Draws the jobs `next` gives. Pages of one document share their fonts and letter shapes; both
/// are let go when nothing came for a while (a closed document leaves the memory).
fn draw(mut next: impl FnMut(Option<Duration>) -> Next, done: &Sender<Done>, ctx: &Context) {
    let mut waiting = None;
    loop {
        let mut job = match waiting.take() {
            Some(job) => job,
            None => match next(None) {
                Next::Job(job) => job,
                Next::Idle => continue,
                Next::Closed => return,
            },
        };
        let snapshot = job.snapshot.clone();
        let mut painter = snapshot.painter();
        loop {
            let image = painter.page(job.page, job.px_per_pt).map_err(|e| e.to_string());
            if done.send(Done { generation: job.generation, page: job.page, image }).is_err() {
                return;
            }
            ctx.request_repaint();
            job = match next(Some(Duration::from_secs(3))) {
                Next::Job(j) if Arc::ptr_eq(&j.snapshot, &snapshot) => j,
                Next::Job(j) => {
                    waiting = Some(j);
                    break;
                }
                Next::Idle => break,
                Next::Closed => return,
            };
        }
    }
}

fn run(jobs: Receiver<Job>, done: Sender<Done>, ctx: Context, latest_only: bool) {
    let mut queue: Vec<Job> = Vec::new();
    let next = |patience: Option<Duration>| loop {
        // Block for work, then drain whatever else has arrived.
        if queue.is_empty() {
            let got = match patience {
                None => jobs.recv().map_err(|_| Next::Closed),
                Some(t) => jobs.recv_timeout(t).map_err(|e| if e == RecvTimeoutError::Timeout { Next::Idle } else { Next::Closed }),
            };
            match got {
                Ok(job) => queue.push(job),
                Err(other) => return other,
            }
        }
        queue.extend(jobs.try_iter());

        // Jobs for an older version of the document are useless.
        let newest = queue.iter().map(|j| j.generation).max().unwrap_or(0);
        queue.retain(|j| j.generation == newest);
        if latest_only && queue.len() > 1 {
            queue.drain(..queue.len() - 1);
        }
        if let Some(job) = queue.pop() {
            return Next::Job(job);
        }
    };
    draw(next, &done, &ctx)
}

/// Night reading: pages are shown with inverted colours (light text on dark paper).
pub static NIGHT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Night reading leaves pictures (photos, plots, micrographs) in their own colours.
pub static KEEP_PICTURES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Where each page's pictures are, as fractions of the page from its top-left
/// (x0, y0, x1, y1); filled by the page view before it asks for a render.
pub static PICTURE_AREAS: std::sync::LazyLock<std::sync::Mutex<HashMap<u32, Vec<[f32; 4]>>>> = std::sync::LazyLock::new(Default::default);

/// How bright each page looks as shown (after night reading or a colour scheme), as a small
/// grayscale map (width, height, values): the pointer and the selection are drawn in a
/// colour that stands out against what is under them.
pub static SHOWN_LUMA: std::sync::LazyLock<std::sync::Mutex<HashMap<u32, (usize, usize, Vec<u8>)>>> = std::sync::LazyLock::new(Default::default);

/// Mean brightness (0–255) of the shown page around (fx, fy) (fractions from the top-left),
/// over a square of `r` (fraction of the page width); None before the page is drawn.
pub fn brightness_at(page: u32, fx: f32, fy: f32, r: f32) -> Option<f32> {
    let map = SHOWN_LUMA.lock().ok()?;
    let (w, h, v) = map.get(&page)?;
    let (w, h) = (*w as f32, *h as f32);
    let rad = (r * w).max(1.0);
    let (x0, x1) = (((fx * w - rad).max(0.0)) as usize, ((fx * w + rad).min(w - 1.0).max(0.0)) as usize);
    let (y0, y1) = (((fy * h - rad).max(0.0)) as usize, ((fy * h + rad).min(h - 1.0).max(0.0)) as usize);
    let (mut sum, mut n) = (0u64, 0u64);
    for y in y0..=y1 {
        for x in x0..=x1 {
            sum += v[y * w as usize + x] as u64;
            n += 1;
        }
    }
    (n > 0).then(|| sum as f32 / n as f32)
}

/// Mean brightness of a rectangle of the shown page (fractions from the top-left).
pub fn brightness_in(page: u32, r: [f32; 4]) -> Option<f32> {
    let map = SHOWN_LUMA.lock().ok()?;
    let (w, h, v) = map.get(&page)?;
    let px = |f: f32, n: usize| ((f.clamp(0.0, 1.0) * n as f32) as usize).min(n - 1);
    let (x0, x1, y0, y1) = (px(r[0], *w), px(r[2], *w), px(r[1], *h), px(r[3], *h));
    let (mut sum, mut n) = (0u64, 0u64);
    for y in y0.min(y1)..=y1.max(y0) {
        for x in x0.min(x1)..=x1.max(x0) {
            sum += v[y * w + x] as u64;
            n += 1;
        }
    }
    (n > 0).then(|| sum as f32 / n as f32)
}

/// A 1/4-size-or-smaller grayscale copy of a shown page.
fn remember_luma(page: u32, image: &ColorImage) {
    let [w, h] = image.resolution();
    if w == 0 || h == 0 {
        return;
    }
    let step = (w / 200).max(1);
    let (sw, sh) = (w.div_ceil(step), h.div_ceil(step));
    let mut v = Vec::with_capacity(sw * sh);
    for y in (0..h).step_by(step) {
        for x in (0..w).step_by(step) {
            let c = image.pixels()[y * w + x];
            // Transparent page areas show the white paper behind.
            let a = c.a() as u32;
            let l = (c.r() as u32 * 299 + c.g() as u32 * 587 + c.b() as u32 * 114) / 1000 + (255 - a);
            v.push(l.min(255) as u8);
        }
    }
    if let Ok(mut m) = SHOWN_LUMA.lock() {
        m.insert(page, (sw, sh, v));
    }
}

/// Page colour scheme besides night reading (Acrobat's "Replace document colours"):
/// index into `SCHEMES`; 0 = the document's own colours.
pub static SCHEME: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// (name, text colour, paper colour).
pub const SCHEMES: [(&str, [u8; 3], [u8; 3]); 5] = [
    ("Document colours", [0, 0, 0], [255, 255, 255]),
    ("Sepia", [70, 45, 20], [244, 236, 216]),
    ("Yellow on black", [255, 235, 60], [0, 0, 0]),
    ("Green on black", [90, 255, 120], [0, 0, 0]),
    ("White on blue", [255, 255, 255], [16, 32, 80]),
];

/// `follow`: page views follow night reading and the colour scheme; thumbnails do not.
fn to_texture(ctx: &Context, name: String, img: &RenderedPage, follow: bool, page: u32) -> TextureHandle {
    let image = shown_image(img, follow, page);
    if follow {
        remember_luma(page, &image);
    }
    ctx.load_texture(name, image, TextureOptions::LINEAR)
}

/// The page as shown: night reading or a colour scheme, with pictures put back.
fn shown_image(img: &RenderedPage, follow: bool, page: u32) -> ColorImage {
    let invert = follow && NIGHT.load(std::sync::atomic::Ordering::Relaxed);
    let scheme = if follow { SCHEME.load(std::sync::atomic::Ordering::Relaxed) as usize } else { 0 };
    let mut image = recolour(img, invert, scheme);
    if (invert || scheme > 0) && KEEP_PICTURES.load(std::sync::atomic::Ordering::Relaxed) {
        // Put the pictures back as they are.
        let areas = PICTURE_AREAS.lock().ok().and_then(|m| m.get(&page).cloned()).unwrap_or_default();
        let (w, h) = (img.width as usize, img.height as usize);
        for a in areas {
            let (x0, x1) = (((a[0] * w as f32) as usize).min(w), ((a[2] * w as f32).ceil() as usize).min(w));
            let (y0, y1) = (((a[1] * h as f32) as usize).min(h), ((a[3] * h as f32).ceil() as usize).min(h));
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = (y * w + x) * 4;
                    image.pixels_mut()[y * w + x] = egui::Color32::from_rgba_premultiplied(img.rgba[i], img.rgba[i + 1], img.rgba[i + 2], img.rgba[i + 3]);
                }
            }
        }
    }
    image
}

/// The page image as shown: inverted for night reading, or in a colour scheme.
fn recolour(img: &RenderedPage, invert: bool, scheme: usize) -> ColorImage {
    let image = if !invert && scheme > 0 && scheme < SCHEMES.len() {
        // Dark becomes the text colour, light the paper colour (images too, in two tones).
        let (_, fg, bg) = SCHEMES[scheme];
        let px: Vec<u8> = img.rgba.as_chunks::<4>().0.iter().flat_map(|p| {
            let a = p[3] as u32;
            if a == 0 {
                return [0, 0, 0, 0];
            }
            let l = (p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114) / 1000 * 255 / a.max(1);
            let mix = |f: u8, b: u8| ((b as u32 * l + f as u32 * (255 - l.min(255))) / 255 * a / 255) as u8;
            [mix(fg[0], bg[0]), mix(fg[1], bg[1]), mix(fg[2], bg[2]), p[3]]
        }).collect();
        ColorImage::from_rgba_premultiplied([img.width as usize, img.height as usize], &px)
    } else if invert {
        // Premultiplied RGBA: the inverse of c is a − c. A slight lift keeps black from
        // being harsh: paper becomes #1c1c1c-ish, text near-white.
        let px: Vec<u8> = img.rgba.as_chunks::<4>().0.iter().flat_map(|p| {
            let inv = |c: u8| ((p[3] - c.min(p[3])) as u16 * 230 / 255 + p[3] as u16 * 25 / 255) as u8;
            [inv(p[0]), inv(p[1]), inv(p[2]), p[3]]
        }).collect();
        ColorImage::from_rgba_premultiplied([img.width as usize, img.height as usize], &px)
    } else {
        ColorImage::from_rgba_premultiplied([img.width as usize, img.height as usize], &img.rgba)
    };
    image
}

/// Sidebar thumbnails, rendered lazily as they scroll into view.
pub struct ThumbWorker {
    jobs: Sender<Job>,
    done: Receiver<Done>,
    /// Bumped on every document change; results from older generations are discarded.
    generation: u64,
    /// Pages being rendered, with the scale asked for.
    pending: HashMap<u32, f32>,
    failed: HashSet<u32>,
    /// Each page's bitmap and the scale it was rendered at (the sidebar and the Organize grid
    /// share them, at different sizes).
    textures: HashMap<u32, (TextureHandle, f32)>,
    /// Pages worth rendering and keeping (first, last); see `keep`.
    wanted: Arc<std::sync::Mutex<(u32, u32)>>,
    /// Page strips follow night reading; sidebar thumbnails keep their real colours.
    follows_night: bool,
}

impl ThumbWorker {
    pub fn new(ctx: Context) -> Self {
        Self::with_night(ctx, false)
    }

    pub fn with_night(ctx: Context, follows_night: bool) -> Self {
        let wanted = Arc::new(std::sync::Mutex::new((1, u32::MAX)));
        let (jobs, done) = spawn_pool("thumbnails", ctx, pool_size(), wanted.clone());
        Self {
            jobs,
            done,
            generation: 0,
            pending: HashMap::new(),
            failed: HashSet::new(),
            textures: HashMap::new(),
            wanted,
            follows_night,
        }
    }

    /// Drops every thumbnail; call when the document changes.
    pub fn reset(&mut self) {
        self.generation += 1;
        self.pending.clear();
        self.failed.clear();
        self.textures.clear();
    }

    /// The pages have to be rendered again (an edit, another zoom): each old bitmap stays on
    /// screen until its replacement lands, so nothing flashes white.
    pub fn refresh(&mut self) {
        self.generation += 1;
        self.pending.clear();
        self.failed.clear();
        self.textures.values_mut().for_each(|t| t.1 = 0.0);
    }

    /// Forgets the bitmaps of pages outside `first..=last` and skips their waiting renders:
    /// a long document read at full size filled the graphics memory, page by page.
    pub fn keep(&mut self, first: u32, last: u32) {
        *self.wanted.lock().unwrap() = (first, last);
        self.textures.retain(|p, _| (first..=last).contains(p));
        self.pending.retain(|p, _| (first..=last).contains(p));
    }

    #[cfg(test)]
    pub fn kept(&self) -> usize {
        self.textures.len()
    }

    /// Moves finished renders into textures. Call once per frame before `get`.
    pub fn poll(&mut self, ctx: &Context) {
        // Full-size pages finishing together go to the graphics card over several frames:
        // all in one frame held it up, which showed as a jerk while scrolling.
        let mut pixels = 0;
        while pixels < 1_500_000 {
            let Ok(done) = self.done.try_recv() else { return };
            if done.generation != self.generation || !self.pending.contains_key(&done.page) {
                continue; // of a document that has since been edited, or a page scrolled past
            }
            pixels += done.image.as_ref().map_or(0, |i| i.width as usize * i.height as usize);
            let px = self.pending.remove(&done.page).unwrap_or(0.0);
            match done.image {
                Ok(img) => {
                    let name = format!("thumb_{}_{}", self.generation, done.page);
                    self.textures.insert(done.page, (to_texture(ctx, name, &img, self.follows_night, done.page), px));
                }
                Err(_) => {
                    self.failed.insert(done.page);
                }
            }
        }
        ctx.request_repaint(); // the rest in the next frame
    }

    /// Returns the thumbnail if ready; otherwise queues it (once) and returns `None`. A bitmap
    /// more than 10% too small is rendered again larger (the old one is returned meanwhile);
    /// a larger one is kept and drawn scaled down, so two sizes on screen never re-render each other.
    pub fn get(
        &mut self,
        snapshot: &Arc<RenderSnapshot>,
        page: u32,
        px_per_pt: f32,
    ) -> Option<&TextureHandle> {
        let too_small = self.textures.get(&page).is_none_or(|(_, px)| px_per_pt > px * 1.1);
        if too_small && !self.failed.contains(&page) && !self.pending.contains_key(&page) {
            self.pending.insert(page, px_per_pt);
            let job = Job { generation: self.generation, snapshot: Arc::clone(snapshot), page, px_per_pt };
            if self.jobs.send(job).is_err() {
                self.pending.remove(&page); // worker died; leave the placeholder
            }
        }
        self.textures.get(&page).map(|(t, _)| t)
    }
}

/// The bitmap shown in the main view and the page / pixel scale it was rasterized at.
pub struct PageTexture {
    pub page: u32,
    pub px_per_pt: f32,
    pub texture: TextureHandle,
    /// Document generation it was rendered from; an older one is shown only until its replacement lands.
    generation: u64,
}

/// True when a bitmap of (`page`, `px_per_pt`) cannot stand in for the wanted one:
/// another page, or >10% upscale (blurry) / <60% (wasteful). The slack means a
/// window resize doesn't trigger a re-render every frame.
fn unsuitable(page: u32, px_per_pt: f32, want_page: u32, want_px: f32) -> bool {
    page != want_page || want_px > px_per_pt * 1.1 || want_px < px_per_pt * 0.6
}

/// The main page view. Keeps showing the last bitmap while a new one renders.
pub struct PageWorker {
    jobs: Sender<Job>,
    done: Receiver<Done>,
    generation: u64,
    requested: Option<(u32, f32)>,
    pub current: Option<PageTexture>,
    /// The page whose last render failed, and why. Not retried until it changes.
    pub error: Option<(u32, String)>,
}

impl PageWorker {
    pub fn new(ctx: Context) -> Self {
        let (jobs, done) = spawn("page-view", ctx, true);
        Self { jobs, done, generation: 0, requested: None, current: None, error: None }
    }

    /// Call when the document changes. The old bitmap stays on screen (with a
    /// spinner) until its replacement arrives, so edits don't flash blank.
    pub fn reset(&mut self) {
        self.generation += 1;
        self.requested = None;
        self.error = None;
    }

    /// Clears everything, e.g. when the document is closed or replaced.
    pub fn clear(&mut self) {
        self.reset();
        self.current = None;
    }

    /// True while the visible bitmap is not (yet) the one asked for.
    pub fn is_pending(&self) -> bool {
        self.requested.is_some()
    }

    /// Takes finished renders, then asks for (`page`, `px_per_pt`) if neither the
    /// current bitmap nor the in-flight request is close enough. Call once per frame.
    pub fn update(&mut self, ctx: &Context, snapshot: &Arc<RenderSnapshot>, page: u32, px_per_pt: f32) {
        while let Ok(done) = self.done.try_recv() {
            if done.generation != self.generation {
                continue;
            }
            let answers_request = self.requested.is_some_and(|(p, _)| p == done.page);
            match done.image {
                Ok(img) => {
                    let texture = to_texture(ctx, "page_view".into(), &img, true, done.page);
                    self.current = Some(PageTexture { page: done.page, px_per_pt: img.scale, texture, generation: done.generation });
                    self.error = None;
                }
                Err(e) if answers_request => self.error = Some((done.page, e)),
                Err(_) => {}
            }
            if answers_request {
                self.requested = None;
            }
        }

        let have = self
            .current
            .as_ref()
            .is_some_and(|t| t.generation == self.generation && !unsuitable(t.page, t.px_per_pt, page, px_per_pt));
        let asked = self
            .requested
            .is_some_and(|(p, px)| !unsuitable(p, px, page, px_per_pt));
        let failed_here = self.error.as_ref().is_some_and(|(p, _)| *p == page);
        if !have && !asked && !failed_here {
            let job = Job { generation: self.generation, snapshot: Arc::clone(snapshot), page, px_per_pt };
            if self.jobs.send(job).is_ok() {
                self.requested = Some((page, px_per_pt));
            }
        }
    }
}

#[cfg(test)]
mod picture_tests {
    use super::*;

    #[test]
    fn night_reading_keeps_pictures() {
        // 4 × 2 px: left half white paper, right half a red "photo".
        let mut rgba = Vec::new();
        for _y in 0..2 {
            for x in 0..4 {
                rgba.extend(if x < 2 { [255, 255, 255, 255] } else { [200, 20, 20, 255] });
            }
        }
        let img = RenderedPage { width: 4, height: 2, rgba, scale: 1.0 };
        NIGHT.store(true, std::sync::atomic::Ordering::Relaxed);
        PICTURE_AREAS.lock().unwrap().insert(9_999, vec![[0.5, 0.0, 1.0, 1.0]]);
        let shown = shown_image(&img, true, 9_999);
        NIGHT.store(false, std::sync::atomic::Ordering::Relaxed);
        assert!(shown.pixels()[0].r() < 60, "paper went dark");
        assert_eq!((shown.pixels()[3].r(), shown.pixels()[3].g()), (200, 20), "the picture kept its colour");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colour_schemes_map_ink_and_paper() {
        let img = RenderedPage { width: 2, height: 1, rgba: vec![0, 0, 0, 255, 255, 255, 255, 255], scale: 1.0 };
        let sepia = recolour(&img, false, 1);
        let (_, fg, bg) = SCHEMES[1];
        assert_eq!(&sepia.pixels()[0].to_array()[..3], &fg);
        assert_eq!(&sepia.pixels()[1].to_array()[..3], &bg);
        let night = recolour(&img, true, 1);
        assert!(night.pixels()[0].r() > 200, "night reading wins over a scheme");
        assert_eq!(recolour(&img, false, 0).pixels()[1].r(), 255);
    }
    use lopdf::{dictionary, Document, Object, Stream};
    use std::time::{Duration, Instant};

    fn doc(pages: usize) -> Document {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let mut kids = Vec::new();
        for _ in 0..pages {
            let c = doc.add_object(Stream::new(dictionary! {}, b"0 0 0 rg 0 0 50 50 re f".to_vec()));
            kids.push(Object::Reference(doc.add_object(dictionary! {
                "Type" => "Page", "Parent" => pages_id, "Contents" => c,
                "MediaBox" => vec![0.into(), 0.into(), 100.into(), 200.into()],
            })));
        }
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! { "Type" => "Pages", "Count" => pages as i64, "Kids" => kids }),
        );
        let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        doc.trailer.set("Root", catalog);
        doc
    }

    fn snap(pages: usize) -> Arc<RenderSnapshot> {
        Arc::new(RenderSnapshot::from_document(&doc(pages)).unwrap())
    }

    fn eventually(mut step: impl FnMut() -> bool) {
        let start = Instant::now();
        while !step() {
            assert!(start.elapsed() < Duration::from_secs(10), "worker timed out");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn snapshot_builds_off_thread_and_only_latest_edit_counts() {
        let ctx = Context::default();
        let mut w = SnapshotWorker::new(ctx);

        // A burst of edits: only the last request's result is ever returned.
        for pages in 1..=4 {
            w.request(doc(pages));
        }
        assert!(w.is_pending());
        let mut got = None;
        eventually(|| { got = w.poll(); got.is_some() });
        let (snap, back) = got.unwrap();
        assert_eq!(snap.unwrap().page_count(), 4);
        assert_eq!(back.objects, doc(4).objects, "the copy comes back unchanged (it becomes the next undo step)");
        assert!(!w.is_pending());
        assert!(w.poll().is_none(), "older results are dropped, not delivered later");

        // A cancelled request never delivers.
        w.request(doc(2));
        w.cancel();
        thread::sleep(Duration::from_millis(200));
        assert!(w.poll().is_none() && !w.is_pending());
    }

    #[test]
    fn thumbs_render_off_thread_and_discard_stale_results() {
        let ctx = Context::default();
        let mut w = ThumbWorker::new(ctx.clone());
        let s = snap(3);

        // First request only queues; the texture arrives later via poll().
        assert!(w.get(&s, 1, 0.5).is_none());
        for p in 2..=3 {
            w.get(&s, p, 0.5);
        }
        eventually(|| { w.poll(&ctx); w.pending.is_empty() });
        for p in 1..=3 {
            assert_eq!(w.get(&s, p, 0.5).expect("thumbnail ready").resolution(), [50, 100]);
        }

        // A smaller size (the Organize grid after the sidebar) reuses the bitmap; a larger
        // one renders again, showing the old bitmap meanwhile, and that one is kept.
        assert!(w.get(&s, 1, 0.3).is_some() && w.pending.is_empty());
        assert_eq!(w.get(&s, 1, 1.0).expect("old bitmap meanwhile").resolution(), [50, 100]);
        eventually(|| { w.poll(&ctx); w.pending.is_empty() });
        assert_eq!(w.get(&s, 1, 1.0).unwrap().resolution(), [100, 200]);
        assert_eq!(w.get(&s, 1, 0.5).unwrap().resolution(), [100, 200]);
        assert!(w.pending.is_empty());

        // Pages scrolled past are forgotten, and rendered again when they come back.
        w.keep(2, 3);
        assert!(!w.textures.contains_key(&1) && w.textures.contains_key(&2));
        w.keep(1, u32::MAX);
        assert!(w.get(&s, 1, 0.5).is_none());
        eventually(|| { w.poll(&ctx); w.textures.contains_key(&1) });

        // An out-of-range page fails once and is not re-queued every frame.
        w.get(&s, 9, 0.5);
        eventually(|| { w.poll(&ctx); w.failed.contains(&9) });
        assert!(w.get(&s, 9, 0.5).is_none());
        assert!(w.pending.is_empty());

        // After a document change, old textures are gone and new ones render.
        w.get(&s, 1, 0.5);
        w.reset();
        assert!(w.textures.is_empty());
        let s2 = snap(1);
        w.get(&s2, 1, 1.0);
        eventually(|| { w.poll(&ctx); w.pending.is_empty() });
        assert_eq!(w.get(&s2, 1, 1.0).unwrap().resolution(), [100, 200]);
    }

    #[test]
    fn page_view_renders_async_and_keeps_old_bitmap_during_edits() {
        let ctx = Context::default();
        let mut w = PageWorker::new(ctx.clone());
        let s = snap(2);

        w.update(&ctx, &s, 1, 1.0);
        assert!(w.current.is_none() && w.is_pending(), "first call only queues");
        eventually(|| { w.update(&ctx, &s, 1, 1.0); w.current.is_some() });
        assert!(!w.is_pending());
        assert_eq!(w.current.as_ref().unwrap().texture.resolution(), [100, 200]);

        // A small zoom change reuses the bitmap; a big one re-renders.
        w.update(&ctx, &s, 1, 1.05);
        assert!(!w.is_pending());
        eventually(|| { w.update(&ctx, &s, 1, 2.0); w.current.as_ref().unwrap().px_per_pt == 2.0 });

        // A document edit keeps the old bitmap visible until the new one lands.
        w.reset();
        let s2 = snap(2);
        w.update(&ctx, &s2, 2, 2.0);
        assert!(w.current.is_some() && w.is_pending());
        eventually(|| { w.update(&ctx, &s2, 2, 2.0); w.current.as_ref().unwrap().page == 2 });

        // An edit on the page being viewed, at the same zoom, still re-renders it
        // (the old bitmap would otherwise hide new highlights and other markups).
        w.reset();
        w.update(&ctx, &s2, 2, 2.0);
        assert!(w.is_pending(), "same page and zoom must re-render after an edit");
        let old = w.current.as_ref().unwrap().generation;
        eventually(|| { w.update(&ctx, &s2, 2, 2.0); w.current.as_ref().unwrap().generation != old });
        assert!(!w.is_pending());

        // A failed render reports once instead of retrying every frame.
        eventually(|| { w.update(&ctx, &s2, 9, 1.0); w.error.is_some() });
        assert!(!w.is_pending(), "failed page is not re-requested");
        w.update(&ctx, &s2, 9, 1.0);
        assert!(!w.is_pending(), "still not re-requested on later frames");
        assert_eq!(w.current.as_ref().unwrap().page, 2, "last good bitmap kept");
    }
}
