//! Receipt to pixels on an X server's screen: the app in a real window, its live loop fed by a
//! scripted primary, and a second X client that reads the screen back.
//!
//! Every frame carries a small strip of black and white cells: the frame's number and the
//! surface's generation. The strip is drawn in the same render pass as the maps, so where it can
//! be read, that frame's maps are on the screen too. The app's own trace says which frame first
//! drew each accepted revision. A revision counts as presented only when the observer reads a
//! strip from that frame or a later one of a run of frames that still show it; nothing the app
//! believes about submission, completion or its window can stand in for that.
//!
//! What this does not see is a monitor: the X server's screen is memory.
//!
//! ```text
//! xvfb-run -a -s "-screen 0 1280x800x24" bash -c 'openbox & sleep 1; <the test>'
//! ```
use super::live_failover_tests::{moore, progress, set_now, start_time};
use super::*;
use crate::radar_provider_manager::{test_seam, PRIMARY_LABEL};
use eframe::egui_wgpu::wgpu;
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Mutex as StdMutex;
use std::time::Duration;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{self, ConnectionExt as _};
use x11rb::wrapper::ConnectionExt as _;

const SITES: [&str; 2] = ["KTLX", "KINX"];
const VOLUMES: [&[&str]; 2] = [
    &[
        "KTLX20130520_194655_V06",
        "KTLX20130520_195111_V06",
        "KTLX20130520_195527_V06",
        "KTLX20130520_195941_V06",
        "KTLX20130520_200356_V06",
        "KTLX20130520_200811_V06",
        "KTLX20130520_201229_V06",
        "KTLX20130520_201643_V06",
        "KTLX20130520_202058_V06",
    ],
    &[
        "KINX20130520_200042_V06",
        "KINX20130520_200459_V06",
        "KINX20130520_200915_V06",
        "KINX20130520_201333_V06",
        "KINX20130520_201750_V06",
    ],
];

/// The strip: `CELLS` across in each of two rows, `CELL` pixels a side.
const CELL: usize = 6;
const CELLS: usize = 32;
const SYNC: u32 = 0b1011_0010;

/// Two rows of bits: sync (8) and frame (24), then generation (16) and a check (16).
fn strip(frame: u32, generation: u16) -> [u32; 2] {
    let head = (SYNC << 24) | (frame & 0xff_ffff);
    let check = head.wrapping_mul(0x9e37_79b1).rotate_left(7) ^ (u32::from(generation) * 40_503);
    [head, (u32::from(generation) << 16) | (check & 0xffff)]
}

fn read_strip(light: impl Fn(usize, usize) -> bool) -> Option<(u32, u16)> {
    let row = |r| (0..CELLS).fold(0u32, |v, c| (v << 1) | u32::from(light(c, r)));
    let rows = [row(0), row(1)];
    let (frame, generation) = (rows[0] & 0xff_ffff, (rows[1] >> 16) as u16);
    (strip(frame, generation) == rows).then_some((frame, generation))
}

#[test]
fn a_strip_reads_back_only_whole() {
    for (frame, generation) in [(0, 0), (1, 1), (0xff_fffe, 77), (123_456, 65_535)] {
        let rows = strip(frame, generation);
        let bit = |c: usize, r: usize| (rows[r] >> (31 - c)) & 1 == 1;
        assert_eq!(read_strip(bit), Some((frame, generation)));
        for flip in 0..64 {
            let torn = |c: usize, r: usize| bit(c, r) != (r * 32 + c == flip);
            assert_eq!(read_strip(torn), None, "bit {flip}");
        }
    }
    assert_eq!(read_strip(|_, _| false), None);
    assert_eq!(read_strip(|_, _| true), None);
}

/// What the screen showed: a strip first seen between two looks at the screen.
#[derive(Clone, Copy)]
struct Seen {
    at: Instant,
    /// The look before, which did not have it.
    not_before: Instant,
    frame: u32,
    generation: u16,
}

/// Look at the screen where the window is until `stop`, and note each strip that comes up.
fn watch(stop: &AtomicBool, seen: &StdMutex<Vec<Seen>>) {
    let (x, screen) = x11rb::connect(None).unwrap();
    let root = x.setup().roots[screen].root;
    let mut window = None;
    let (mut before, mut last) = (Instant::now(), None);
    while !stop.load(Ordering::Relaxed) {
        if window.is_none() {
            window = find_window(&x, root);
        }
        let look = window.and_then(|w| read_window(&x, root, w));
        let at = Instant::now();
        if let Some((frame, generation)) = look.filter(|l| last != Some(*l)) {
            last = Some((frame, generation));
            seen.lock().unwrap().push(Seen {
                at,
                not_before: before,
                frame,
                generation,
            });
        }
        before = at;
        std::thread::sleep(Duration::from_millis(1));
    }
}

const TITLE: &str = "HookEcho presentation proof";

fn find_window(x: &impl Connection, at: xproto::Window) -> Option<xproto::Window> {
    let name = |w| {
        let (atom, any) = (xproto::AtomEnum::WM_NAME, xproto::AtomEnum::ANY);
        x.get_property(false, w, atom, any, 0, 64)
            .ok()?
            .reply()
            .ok()
    };
    if name(at).is_some_and(|p| p.value == TITLE.as_bytes()) {
        return Some(at);
    }
    let tree = x.query_tree(at).ok()?.reply().ok()?;
    tree.children.iter().find_map(|w| find_window(x, *w))
}

/// The strip as the *screen* has it, whatever lies over the window.
fn read_window(x: &impl Connection, root: u32, window: u32) -> Option<(u32, u16)> {
    let at = x
        .translate_coordinates(window, root, 0, 0)
        .ok()?
        .reply()
        .ok()?;
    let (w, h) = (CELLS * CELL, 2 * CELL);
    let image = x
        .get_image(
            xproto::ImageFormat::Z_PIXMAP,
            root,
            at.dst_x,
            at.dst_y,
            w as u16,
            h as u16,
            !0,
        )
        .ok()?
        .reply()
        .ok()?;
    let stride = image.data.len() / h;
    let light = |c: usize, r: usize| {
        let (px, py) = (c * CELL + CELL / 2, r * CELL + CELL / 2);
        image.data[py * stride + px * 4 + 1] > 127
    };
    read_strip(light)
}

/// What a task bar sends for a click on the window's button. A minimized app draws no frames, so
/// it cannot be asked to do this itself.
fn activate_window() {
    let (x, screen) = x11rb::connect(None).unwrap();
    let root = x.setup().roots[screen].root;
    let window = find_window(&x, root).unwrap();
    let atom = x.intern_atom(false, b"_NET_ACTIVE_WINDOW").unwrap();
    let atom = atom.reply().unwrap().atom;
    let event = xproto::ClientMessageEvent::new(32, window, atom, [2, 0, 0, 0, 0]);
    let mask = xproto::EventMask::SUBSTRUCTURE_REDIRECT | xproto::EventMask::SUBSTRUCTURE_NOTIFY;
    x.send_event(false, root, mask, event).unwrap();
    x.sync().unwrap();
}

/// A window over the whole screen, or over the app but for its right edge, that no window manager
/// moves.
struct Cover {
    x: x11rb::rust_connection::RustConnection,
    window: u32,
}

impl Cover {
    fn new(all: bool) -> Self {
        let (x, screen) = x11rb::connect(None).unwrap();
        let root = &x.setup().roots[screen];
        let (left, w, h) = if all {
            (0, root.width_in_pixels, root.height_in_pixels)
        } else {
            let app = find_window(&x, root.root).unwrap();
            let at = x.translate_coordinates(app, root.root, 0, 0).unwrap();
            let size = x.get_geometry(app).unwrap().reply().unwrap();
            let left = at.reply().unwrap().dst_x;
            (left, size.width - 8, root.height_in_pixels)
        };
        let window = x.generate_id().unwrap();
        let aux = xproto::CreateWindowAux::new()
            .override_redirect(1)
            .background_pixel(root.black_pixel);
        let class = xproto::WindowClass::INPUT_OUTPUT;
        x.create_window(0, window, root.root, left, 0, w, h, 0, class, 0, &aux)
            .unwrap();
        x.map_window(window).unwrap();
        x.flush().unwrap();
        Self { x, window }
    }
}

impl Drop for Cover {
    fn drop(&mut self) {
        self.x.destroy_window(self.window).unwrap();
        self.x.flush().unwrap();
    }
}

#[derive(Default)]
struct Wire {
    /// (volume, sweep) in arrival order, by site.
    delivered: [Vec<(usize, usize)>; 2],
    stalled: [bool; 2],
    /// When each update was handed to the app, by its name.
    received: HashMap<String, (Instant, &'static str)>,
    phase: &'static str,
}

struct Primary {
    wire: Arc<StdMutex<Wire>>,
    scans: Arc<[Vec<Arc<Scan>>; 2]>,
}

fn last_radial(scan: &Scan, sweep: usize) -> DateTime<Utc> {
    let radials = scan.sweeps()[sweep].radials();
    let ms = radials.iter().map(|r| r.collection_timestamp()).max();
    DateTime::from_timestamp_millis(ms.unwrap()).unwrap()
}

fn chunk_name(site: usize, volume: usize, sweep: usize) -> String {
    let n = VOLUMES[site][volume];
    format!("{}-{}-{:03}-I", &n[4..12], &n[13..19], sweep + 2)
}

#[async_trait::async_trait]
impl crate::volume::Level2LiveProvider for Primary {
    fn label(&self) -> &'static str {
        PRIMARY_LABEL
    }
    fn capabilities(&self) -> wxdata::live_block::ProviderCapabilities {
        wxdata::live_block::ProviderCapabilities::unidata()
    }
    async fn subscribe(
        &self,
        site: String,
        base: Arc<Scan>,
        active: Box<dyn Fn() -> bool + Send + Sync>,
        mut on_update: Box<dyn FnMut(wxdata::live::Update) + Send>,
        mut on_progress: Box<dyn FnMut(wxdata::live::ScanProgress) + Send>,
    ) -> anyhow::Result<()> {
        let s = SITES.iter().position(|n| *n == site).unwrap();
        let mut merged = base;
        // From the next sweep on: what was sent before is in `base`.
        let mut at = self.wire.lock().unwrap().delivered[s].len().max(1) - 1;
        while active() {
            let next = {
                let w = self.wire.lock().unwrap();
                w.delivered[s].get(at).copied().filter(|_| !w.stalled[s])
            };
            let Some((volume, k)) = next else {
                wxdata::task::sleep(Duration::from_millis(5)).await;
                continue;
            };
            at += 1;
            let source = &self.scans[s][volume];
            let sweep = source.sweeps()[k].clone();
            let radials = sweep.radials().iter();
            let radials = radials.map(|r| (r.azimuth_number(), r.collection_timestamp()));
            let radials = radials.collect();
            let received_at = Instant::now();
            let partial = Scan::new(source.coverage_pattern().clone(), vec![sweep]);
            let (scan, changed) = wxdata::live::merge_scan(&merged, partial);
            if changed.is_empty() {
                continue;
            }
            merged = Arc::new(scan);
            let progress = progress(source, VOLUMES[s][volume], k);
            let name = chunk_name(s, volume, k);
            let mut w = self.wire.lock().unwrap();
            let phase = w.phase;
            w.received.insert(name.clone(), (received_at, phase));
            drop(w);
            on_progress(progress);
            on_update(wxdata::live::Update {
                name,
                time: last_radial(source, k) + chrono::Duration::seconds(4),
                received_at: Some(received_at),
                transfer: None,
                radial_coverage: Some(wxdata::live::RadialCoverage {
                    progress,
                    radials,
                    source_passes: None,
                    source_sequences: None,
                    source_attribution: None,
                    source_scope: None,
                }),
                scan: merged.clone(),
                changed,
                retries: 0,
                decode_time: None,
            });
        }
        Ok(())
    }
    async fn latest_complete_volume(
        &self,
        _site: &str,
        _current_name: Option<&str>,
    ) -> anyhow::Result<crate::volume::LatestVolume> {
        anyhow::bail!("the scripted primary serves the progressive path only")
    }
}

type Trace = crate::render::live_trace::RevisionTrace;

/// What the window's thread tells the others.
#[derive(Default)]
struct Told {
    frame: u32,
    generation: u16,
    accepted: [u64; 2],
    /// The newest state of every revision's trace, by pane.
    traces: [BTreeMap<u64, Trace>; 2],
    /// The frame whose drawing first uploaded a revision.
    drawn_in: [BTreeMap<u64, u32>; 2],
    /// The frame that first drew a pane's archive scan, or drew live again: what is drawn after
    /// it no longer shows the revisions before.
    left_live: Vec<(usize, u32)>,
}

type Order = Box<dyn FnOnce(&mut HookEchoApp, &egui::Context) + Send>;

struct Window {
    app: HookEchoApp,
    told: Arc<StdMutex<Told>>,
    orders: mpsc::Receiver<Order>,
    size: egui::Vec2,
}

impl eframe::App for Window {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        while let Ok(order) = self.orders.try_recv() {
            order(&mut self.app, &ctx);
        }
        let mut told = self.told.lock().unwrap();
        // Traces that moved since the last frame's `ui`: that frame drew them.
        let drew = told.frame;
        for pane in 0..2 {
            for t in self.app.views[pane].live_queue_timings.revision_traces() {
                let r = t.identity.accepted_revision;
                if t.receipt_to_queue_writes_us.is_some() {
                    told.drawn_in[pane].entry(r).or_insert(drew);
                }
                told.traces[pane].insert(r, t);
            }
        }
        // The swapchain is made again for every new size.
        let size = ctx.input(|i| i.viewport_rect().size());
        if size != self.size {
            told.generation += 1;
        }
        self.size = size;
        told.frame += 1;
        let rows = strip(told.frame, told.generation);
        drop(told);
        eframe::App::ui(&mut self.app, ui, frame);
        let mut told = self.told.lock().unwrap();
        for pane in 0..2 {
            told.accepted[pane] = self.app.views[pane].live_scan_revision;
        }
        drop(told);
        let layer = egui::LayerId::new(egui::Order::Debug, egui::Id::new("strip"));
        let (paint, px) = (ctx.layer_painter(layer), 1.0 / ctx.pixels_per_point());
        let paint = paint.with_clip_rect(egui::Rect::EVERYTHING);
        for (r, row) in rows.iter().enumerate() {
            for c in 0..CELLS {
                let cell = CELL as f32 * px;
                let at = egui::pos2(c as f32 * cell, r as f32 * cell);
                let on = (row >> (31 - c)) & 1 == 1;
                let ink = egui::Color32::from_gray(if on { 255 } else { 0 });
                let rect = egui::Rect::from_min_size(at, egui::Vec2::splat(cell));
                paint.rect_filled(rect, 0.0, ink);
            }
        }
    }
}

struct Driver {
    wire: Arc<StdMutex<Wire>>,
    told: Arc<StdMutex<Told>>,
    scans: Arc<[Vec<Arc<Scan>>; 2]>,
    orders: mpsc::Sender<Order>,
    ctx: egui::Context,
    next: [(usize, usize); 2],
    clock_skew: chrono::Duration,
}

impl Driver {
    fn order(&self, f: impl FnOnce(&mut HookEchoApp, &egui::Context) + Send + 'static) {
        self.orders.send(Box::new(f)).unwrap();
        self.ctx.request_repaint();
    }

    fn phase(&self, name: &'static str) {
        std::thread::sleep(Duration::from_millis(400));
        self.wire.lock().unwrap().phase = name;
        println!("{name}: {:?}", self.told.lock().unwrap().accepted);
    }

    fn until(&self, what: &str, done: impl Fn(&Told) -> bool) {
        let t = Instant::now();
        while !done(&self.told.lock().unwrap()) {
            assert!(t.elapsed().as_secs() < 30, "{what}: not within 30 s");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// `count` sweeps of `site` onto the wire, `every` apart, each waited for unless `blind`.
    /// `skip` leaves out every so many.
    fn send(&mut self, site: usize, count: usize, every: u64, blind: bool, skip: Option<usize>) {
        for i in 0..count {
            let (v, k) = self.next[site];
            let scan = &self.scans[site][v];
            let last = k + 1 == scan.sweeps().len();
            self.next[site] = if last { (v + 1, 0) } else { (v, k + 1) };
            if skip.is_some_and(|n| i % n == n - 1) {
                continue;
            }
            set_now(last_radial(scan, k) + chrono::Duration::seconds(6) + self.clock_skew);
            let before = self.told.lock().unwrap().accepted[site];
            self.wire.lock().unwrap().delivered[site].push((v, k));
            if !blind {
                self.until("the next sweep", |t| t.accepted[site] > before);
            }
            std::thread::sleep(Duration::from_millis(every));
        }
    }

    fn activate(&self, pane: usize) {
        self.order(move |app, _| app.active = pane);
        std::thread::sleep(Duration::from_millis(600));
    }

    fn run(mut self) {
        self.until("the first frames", |t| t.frame > 5);
        self.phase("steady, KTLX");
        self.send(0, 50, 60, false, None);
        self.phase("steady, KINX");
        self.activate(1);
        self.send(1, 50, 60, false, None);
        self.phase("stalled: KINX sends nothing");
        self.wire.lock().unwrap().stalled[1] = true;
        self.send(1, 3, 300, true, None);
        self.phase("other pane beside a stalled one, KTLX");
        self.activate(0);
        self.send(0, 10, 60, false, None);

        self.phase("minimized");
        self.order(|_, ctx| ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true)));
        std::thread::sleep(Duration::from_millis(700));
        self.send(0, 8, 120, true, None);
        self.phase("restored");
        activate_window();
        std::thread::sleep(Duration::from_millis(700));
        self.send(0, 6, 60, false, None);

        // Drawn, and nowhere to be seen: the control.
        self.phase("covered but for an edge");
        let cover = Cover::new(false);
        std::thread::sleep(Duration::from_millis(300));
        self.send(0, 8, 120, false, None);
        self.phase("uncovered");
        drop(cover);
        self.send(0, 4, 60, false, None);
        self.phase("covered whole");
        let cover = Cover::new(true);
        std::thread::sleep(Duration::from_millis(300));
        self.send(0, 8, 120, true, None);
        self.phase("uncovered again");
        drop(cover);
        std::thread::sleep(Duration::from_millis(500));
        self.send(0, 4, 60, false, None);

        self.phase("resized: a new swapchain each time");
        for i in 0..6u8 {
            let size = egui::vec2(900.0 + 20.0 * f32::from(i % 3), 640.0);
            self.order(move |_, ctx| {
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
            });
            self.send(0, 1, 60, false, None);
        }

        self.phase("clock an hour back");
        self.clock_skew = -chrono::Duration::hours(1);
        self.send(0, 4, 60, false, None);
        self.phase("clock put right");
        self.clock_skew = chrono::Duration::zero();
        self.send(0, 4, 60, false, None);
        self.phase("one sweep in three missing");
        self.send(0, 9, 60, false, Some(3));

        self.phase("archive scan opened");
        let (scan, name) = (self.scans[0][0].clone(), VOLUMES[0][0]);
        let told = Arc::clone(&self.told);
        self.order(move |app, _| {
            app.views[0].timeline.following = false;
            app.views[0].show_volume(scan, name.into(), start_time(name));
            let mut told = told.lock().unwrap();
            let next = told.frame + 1;
            told.left_live.push((0, next));
        });
        self.send(0, 5, 60, true, None);
        self.phase("back to live");
        self.order(|app, _| app.views[0].timeline.following = true);
        std::thread::sleep(Duration::from_millis(900));
        self.send(0, 5, 60, false, None);
        std::thread::sleep(Duration::from_millis(600));
        self.order(|_, ctx| ctx.send_viewport_cmd(egui::ViewportCommand::Close));
    }
}

#[test]
#[ignore = "an X server with a window manager, Vulkan and HOOKECHO_MOORE_DIR: alone, in its own process"]
fn app_frames_reach_an_x11_screen() {
    use winit::platform::x11::EventLoopBuilderExtX11;
    for key in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"] {
        assert_eq!(std::env::var(key).as_deref(), Ok("http://127.0.0.1:9"));
    }
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/parity-review/live-presentation");
    let storage = dir.join(format!("storage-{}", std::process::id()));
    std::fs::create_dir_all(&storage).unwrap();
    crate::paths::set_base(storage.canonicalize().unwrap());
    let config = crate::paths::config_dir().unwrap();
    std::fs::create_dir_all(&config).unwrap();
    let settings = Settings {
        default_site: SITES[0].into(),
        setup_done: true,
        scan_chime: false,
        overlays_on: Some(Vec::new()),
        whats_new_seen: crate::ui::help_hub::newest_release()
            .map(crate::ui::whats_new::key)
            .unwrap_or_default(),
        ..Settings::default()
    };
    let settings = serde_json::to_vec(&settings).unwrap();
    std::fs::write(config.join("settings.json"), settings).unwrap();

    let decode = |names: &[&str]| -> Vec<Arc<Scan>> {
        let one = |n: &&str| Arc::new(wxdata::level2::decode_volume(moore(n)).unwrap());
        names.iter().map(one).collect()
    };
    let scans = Arc::new(VOLUMES.map(decode));
    let wire = Arc::new(StdMutex::new(Wire::default()));
    let primary: Arc<dyn crate::volume::Level2LiveProvider + Send + Sync> = Arc::new(Primary {
        wire: Arc::clone(&wire),
        scans: Arc::clone(&scans),
    });
    *test_seam::FACTORY.lock().unwrap() = Some(Arc::new(move |_| Arc::clone(&primary)));
    set_now(start_time(VOLUMES[0][1]));

    let told = Arc::new(StdMutex::new(Told::default()));
    let seen = Arc::new(StdMutex::new(Vec::new()));
    let stop = Arc::new(AtomicBool::new(false));
    let watcher = std::thread::spawn({
        let (stop, seen) = (Arc::clone(&stop), Arc::clone(&seen));
        move || watch(&stop, &seen)
    });
    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([960.0, 640.0])
            .with_title(TITLE),
        renderer: eframe::Renderer::Wgpu,
        event_loop_builder: Some(Box::new(|b| {
            b.with_x11().with_any_thread(true);
        })),
        ..Default::default()
    };
    crate::cap_texture_limit_to_adapter(&mut options.wgpu_options);
    let gpu = Arc::new(StdMutex::new(String::new()));
    let driver = Arc::new(StdMutex::new(None));
    let make = {
        let (told, gpu) = (Arc::clone(&told), Arc::clone(&gpu));
        let (wire, scans, slot) = (Arc::clone(&wire), Arc::clone(&scans), Arc::clone(&driver));
        move |cc: &eframe::CreationContext<'_>| {
            let info: wgpu::AdapterInfo = cc.wgpu_render_state.as_ref().unwrap().adapter.get_info();
            *gpu.lock().unwrap() =
                format!("{} ({:?}, {:?})", info.name, info.backend, info.device_type);
            let mut app = HookEchoApp::new(cc);
            app.set_pane_count(2);
            app.link_times = true;
            for (i, site) in SITES.iter().enumerate() {
                let (first, name) = (scans[i][0].clone(), VOLUMES[i][0]);
                let v = &mut app.views[i];
                v.site = Some((*site).into());
                v.loaded_site = v.site.clone();
                crate::ui::site_dialog::center_on_site(&mut v.camera, site);
                v.live_scan.reset(v.site.clone());
                // Linked panes that follow live let go of a scan from any day but the real one.
                v.timeline.date = Utc::now().date_naive();
                v.show_volume(first, name.into(), start_time(name));
            }
            app.active = 0;
            let (orders, inbox) = mpsc::channel();
            let run = Driver {
                wire,
                told: Arc::clone(&told),
                scans,
                orders,
                ctx: cc.egui_ctx.clone(),
                next: [(1, 0); 2],
                clock_skew: chrono::Duration::zero(),
            };
            *slot.lock().unwrap() = Some(std::thread::spawn(move || {
                let ctx = run.ctx.clone();
                let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run.run()));
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                ran.map_err(|e| std::panic::resume_unwind(e)).unwrap()
            }));
            let window = Window {
                app,
                told,
                orders: inbox,
                size: egui::Vec2::ZERO,
            };
            Ok(Box::new(window) as Box<dyn eframe::App>)
        }
    };
    eframe::run_native(TITLE, options, Box::new(make)).unwrap();
    let ran = driver.lock().unwrap().take().unwrap().join();
    stop.store(true, Ordering::Relaxed);
    watcher.join().unwrap();
    *test_seam::FACTORY.lock().unwrap() = None;
    *test_seam::NOW.lock().unwrap() = None;

    let (told, seen, wire) = (
        told.lock().unwrap(),
        seen.lock().unwrap(),
        wire.lock().unwrap(),
    );
    let rows = judge(&told, &seen, &wire.received);
    let mut out = vec![serde_json::json!({"run": {
        "site": SITES.join("+"),
        "started_utc": Utc::now().to_rfc3339(),
        "gpu": *gpu.lock().unwrap(),
        "os": std::env::consts::OS,
        "build": if cfg!(debug_assertions) { "debug" } else { "release" },
        "loop": "eframe's own, in an X11 window under a window manager",
        "presentation": "a second X client reading the screen's pixels: X server memory, not a monitor",
        "client_clock": "monotonic for every measured stage",
        "frames_drawn": told.frame,
        "frames_seen": seen.len(),
        "surface_generations": told.generation,
    }})];
    out.extend(rows.iter().cloned());
    let out: Vec<String> = out.iter().map(ToString::to_string).collect();
    std::fs::write(dir.join("x11.jsonl"), out.join("\n") + "\n").unwrap();
    std::fs::remove_dir_all(&storage).unwrap();
    ran.unwrap();
    check(&told, &rows);
}

/// One row for each accepted revision, with the frame that showed it or why there is none.
fn judge(
    told: &Told,
    seen: &[Seen],
    received: &HashMap<String, (Instant, &'static str)>,
) -> Vec<serde_json::Value> {
    let mut rows = Vec::new();
    for pane in 0..2 {
        for (revision, trace) in &told.traces[pane] {
            let mut row = serde_json::to_value(trace).unwrap();
            let (from, phase) = received[&trace.identity.volume];
            row["phase"] = phase.into();
            let drawn = told.drawn_in[pane].get(revision).copied();
            row["drawn_in_frame"] = drawn.into();
            // The frames that show this revision end where the next one, or an archive scan,
            // takes the pane.
            let next = told.drawn_in[pane].range(revision + 1..).next();
            let left = told.left_live.iter().filter(|l| l.0 == pane).map(|l| l.1);
            let ends = left
                .chain(next.map(|n| *n.1))
                .filter(|f| drawn.is_some_and(|d| *f > d));
            let end = ends.min().unwrap_or(u32::MAX);
            let hit = drawn.and_then(|d| seen.iter().find(|s| s.frame >= d && s.frame < end));
            let reason = match (drawn, hit) {
                (None, _) => Some("never drawn: a newer one took the pane first"),
                (Some(_), None) => Some("drawn, but no frame showing it was on the screen"),
                _ => None,
            };
            row["presentation_unavailable_reason"] = reason.into();
            if let Some(s) = hit {
                let us = |t: Instant| t.saturating_duration_since(from).as_micros() as u64;
                row["receipt_to_visible_presentation_us"] = us(s.at).into();
                row["visible_not_before_us"] = us(s.not_before).into();
                row["seen_frame"] = s.frame.into();
                row["surface_generation"] = s.generation.into();
            }
            rows.push(row);
        }
    }
    rows
}

fn check(told: &Told, rows: &[serde_json::Value]) {
    let of = |phase: &str| -> Vec<&serde_json::Value> {
        rows.iter().filter(|r| r["phase"] == phase).collect()
    };
    let shown = |rows: &[&serde_json::Value]| {
        let on = |r: &&&serde_json::Value| r["seen_frame"].is_u64();
        rows.iter().filter(on).count()
    };
    for phase in [
        "steady, KTLX",
        "steady, KINX",
        "restored",
        "uncovered",
        "uncovered again",
        "resized: a new swapchain each time",
        "clock an hour back",
        "one sweep in three missing",
        "back to live",
    ] {
        let all = of(phase);
        println!("{phase}: {} of {} seen", shown(&all), all.len());
        assert!(shown(&all) > 0, "{phase}: nothing was seen");
    }
    // The control: work finished on the GPU, and nothing of it was on the screen. Only the last
    // may come up, with the window.
    let covered = of("covered but for an edge");
    let done = |r: &&&serde_json::Value| r["receipt_to_gpu_callback_us"].is_u64();
    let finished = covered.iter().filter(done).count();
    println!(
        "covered but for an edge: {finished} finished on the GPU, {} seen",
        shown(&covered)
    );
    assert!(finished > 4, "the control proves nothing");
    assert!(shown(&covered) <= 1);
    for phase in ["minimized", "covered whole"] {
        let away = of(phase);
        println!("{phase}: {} of {} seen", shown(&away), away.len());
        assert!(shown(&away) <= 1);
    }
    assert!(of("stalled: KINX sends nothing").is_empty());
    assert!(of("archive scan opened").is_empty());
    let generations: std::collections::BTreeSet<_> = rows
        .iter()
        .filter_map(|r| r["surface_generation"].as_u64())
        .collect();
    assert!(generations.len() >= 4, "{generations:?}");
    for r in rows.iter().filter(|r| r["seen_frame"].is_u64()) {
        assert!(r["seen_frame"].as_u64() >= r["drawn_in_frame"].as_u64());
        assert!(r["seen_frame"].as_u64() <= Some(told.frame.into()));
        let (to, from) = (
            &r["receipt_to_visible_presentation_us"],
            &r["receipt_to_queue_writes_us"],
        );
        assert!(
            to.as_u64() >= from.as_u64(),
            "seen before it was drawn: {r}"
        );
    }
}
