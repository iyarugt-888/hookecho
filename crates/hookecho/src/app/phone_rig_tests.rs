//! The whole app as a phone draws it: any screen size, system bars and text size, fingers on the
//! glass, the accessibility tree a screen reader walks, and a server on this machine in place of
//! every feed. Its clock is its own (a thirtieth of a second a frame), so what is on screen does
//! not depend on how fast the machine is.
//!
//! The tests that use it run one to a process, on any Vulkan adapter:
//!
//! ```text
//! HOOKECHO_PHONE=1 HTTP_PROXY=http://127.0.0.1:9 HTTPS_PROXY=http://127.0.0.1:9 \
//!   ALL_PROXY=http://127.0.0.1:9 NO_PROXY=127.0.0.1 \
//!   cargo test -p hookecho --lib <one test> -- --ignored --nocapture
//! ```
use super::*;
use egui::accesskit::{Node, NodeId, Role};
use std::io::{BufRead, BufReader, Write};
use std::sync::Mutex;
use std::time::Duration;

#[path = "phone_a11y_tests.rs"]
mod a11y;
#[path = "phone_archive_tests.rs"]
mod archive;
#[path = "phone_buffer_tests.rs"]
mod buffer;
#[path = "exact_replay_tests.rs"]
mod exact;
#[path = "forecast_phone_tests.rs"]
mod forecast;
#[path = "phone_cost_tests.rs"]
mod cost;
#[path = "phone_layout_tests.rs"]
mod layout;
#[path = "phone_reach_tests.rs"]
mod reach;
#[path = "guidance_phone_tests.rs"]
mod guidance;
#[path = "observe_tests.rs"]
mod observing;
#[path = "offline_maps_tests.rs"]
mod offline_maps;
#[path = "offline_cases_tests.rs"]
mod offline;
#[path = "run_compare_tests.rs"]
mod runs;
#[path = "section_tests.rs"]
mod section;
#[path = "storm_impact_tests.rs"]
mod impact;
#[path = "storm_inspector_tests.rs"]
mod storms;
#[path = "phone_tray_tests.rs"]
mod tray;
#[path = "view_library_tests.rs"]
mod views;
#[path = "volume_inspect_tests.rs"]
mod volume_cut;
#[path = "replay_automation_tests.rs"]
mod replay_automation;
#[path = "workspace_desk_tests.rs"]
mod workspace_desk;

/// What the server answers to paths that contain `at`; the newest matching rule wins.
#[derive(Clone)]
pub(super) struct Rule {
    pub at: String,
    pub status: u16,
    pub body: Vec<u8>,
    pub delay: Duration,
    /// Keep the caller waiting until [`Feeds::release`].
    pub held: bool,
}

#[derive(Default)]
struct Served {
    rules: Vec<Rule>,
    /// Every request in order: `host/path?query`.
    log: Vec<String>,
    /// A proxy to the real hosts for paths no rule names, and the bytes that came back.
    upstream: Option<String>,
    bytes: u64,
    /// Bytes a second over the one link all answers share, and what has crossed it.
    rate: Option<u64>,
    sent: u64,
}

/// One slow link: whoever holds it sends.
static LINK: Mutex<()> = Mutex::new(());

/// Every feed the app reads, answered here. Paths no rule names get a 404.
#[derive(Clone, Default)]
pub(super) struct Feeds(Arc<Mutex<Served>>);

impl Feeds {
    pub fn start() -> Self {
        let me = Feeds::default();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        wxdata::net::redirect_feeds(Some(format!("http://{}", listener.local_addr().unwrap())));
        let served = me.0.clone();
        std::thread::spawn(move || {
            for conn in listener.incoming().flatten() {
                let served = served.clone();
                std::thread::spawn(move || answer(conn, &served));
            }
        });
        me
    }

    pub fn on(&self, at: &str, status: u16, body: impl Into<Vec<u8>>) {
        self.rule(at, status, body, Duration::ZERO, false);
    }

    pub fn rule(
        &self,
        at: &str,
        status: u16,
        body: impl Into<Vec<u8>>,
        delay: Duration,
        held: bool,
    ) {
        let body = body.into();
        self.0.lock().unwrap().rules.push(Rule {
            at: at.into(),
            status,
            body,
            delay,
            held,
        });
    }

    /// Let go of every caller a rule for `at` holds.
    pub fn release(&self, at: &str) {
        for r in &mut self.0.lock().unwrap().rules {
            if r.at == at {
                r.held = false;
            }
        }
    }

    /// Fetch what no rule names from its real host, with `curl` through `proxy`.
    pub fn relay(&self, proxy: String) {
        self.0.lock().unwrap().upstream = Some(proxy);
    }

    /// Answer over one link this fast (bytes a second) from now on.
    pub fn throttle(&self, rate: Option<u64>) {
        self.0.lock().unwrap().rate = rate;
    }

    /// Bytes of answers that got through since the last call.
    pub fn sent(&self) -> u64 {
        std::mem::take(&mut self.0.lock().unwrap().sent)
    }

    /// Bytes relayed since the last call.
    pub fn bytes(&self) -> u64 {
        std::mem::take(&mut self.0.lock().unwrap().bytes)
    }

    /// Requests since the last call.
    pub fn take(&self) -> Vec<String> {
        std::mem::take(&mut self.0.lock().unwrap().log)
    }
}

fn answer(conn: std::net::TcpStream, served: &Mutex<Served>) {
    let mut reader = BufReader::new(conn.try_clone().unwrap());
    let mut line = String::new();
    if reader.read_line(&mut line).unwrap_or(0) == 0 {
        return;
    }
    let path = line.split(' ').nth(1).unwrap_or("/")[1..].to_string();
    let mut range = None;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).unwrap_or(0) <= 2 {
            break;
        }
        if header.to_ascii_lowercase().starts_with("range:") {
            range = Some(header.trim().to_string());
        }
    }
    served.lock().unwrap().log.push(path.clone());
    let find = || {
        let s = served.lock().unwrap();
        s.rules.iter().rposition(|r| path.contains(&r.at))
    };
    let (status, body) = match find() {
        None => {
            let upstream = served.lock().unwrap().upstream.clone();
            match upstream {
                Some(proxy) => {
                    let got = real(&path, range, &proxy);
                    served.lock().unwrap().bytes += got.1.len() as u64;
                    got
                }
                None => (404, Vec::new()),
            }
        }
        Some(i) => {
            let rule = served.lock().unwrap().rules[i].clone();
            std::thread::sleep(rule.delay);
            while served.lock().unwrap().rules[i].held {
                std::thread::sleep(Duration::from_millis(5));
            }
            (rule.status, rule.body)
        }
    };
    let mut conn = conn;
    let _ = write!(
        conn,
        "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    for piece in body.chunks(16 * 1024) {
        let rate = served.lock().unwrap().rate;
        if let Some(rate) = rate {
            let _link = LINK.lock().unwrap();
            std::thread::sleep(Duration::from_secs_f64(piece.len() as f64 / rate as f64));
        }
        if conn.write_all(piece).is_err() {
            return;
        }
        served.lock().unwrap().sent += piece.len() as u64;
    }
}

fn real(path: &str, range: Option<String>, proxy: &str) -> (u16, Vec<u8>) {
    let mut curl = std::process::Command::new("curl");
    curl.args([
        "-s",
        "-g",
        "-m",
        "40",
        "-A",
        "test-client",
        "-x",
        proxy,
        "-w",
        "%{http_code}",
    ]);
    if let Some(r) = range {
        curl.args(["-H", &r]);
    }
    let out = curl.arg(format!("https://{path}")).output().unwrap();
    let mut body = out.stdout;
    let code = body.split_off(body.len().saturating_sub(3));
    (
        std::str::from_utf8(&code)
            .unwrap_or("")
            .parse()
            .unwrap_or(502),
        body,
    )
}

/// One named thing on screen.
#[derive(Debug, Clone)]
pub(super) struct Item {
    pub id: NodeId,
    pub role: Role,
    pub name: String,
    pub rect: egui::Rect,
    pub node: Node,
}

impl Item {
    /// Whether a screen reader can press it.
    pub fn clickable(&self) -> bool {
        self.node.supports_action(egui::accesskit::Action::Click)
    }
}

pub(super) struct Phone {
    pub rig: Rig,
    pub size: egui::Vec2,
    /// Left, top, right and bottom system bars or cutouts, in points.
    pub insets: [f32; 4],
    pub scale: f32,
    /// Hand every frame's textures to the GPU, for a test that shows a field on the map: the app
    /// gives each one once, to the frame that asks.
    pub draws: bool,
    pub now: f64,
    /// The last frame's accessibility tree, in the order a reader walks it.
    pub items: Vec<Item>,
    /// Text that ran past the left or right edge of what clips it: (text, clip, text's rect).
    pub cut: Vec<(String, egui::Rect, egui::Rect)>,
    /// Every piece of text the last frame painted.
    pub texts: Vec<String>,
    /// What the frame asked a screen reader to say by itself.
    pub focus: Option<NodeId>,
    out: Option<egui::FullOutput>,
    picture: Option<Arc<egui::ColorImage>>,
}

fn gather(shape: &egui::Shape, clip: egui::Rect, p: &mut Phone) {
    match shape {
        egui::Shape::Vec(v) => v.iter().for_each(|s| gather(s, clip, p)),
        egui::Shape::Text(t) if !t.galley.text().trim().is_empty() => {
            let rect = t.galley.rect.translate(t.pos.to_vec2());
            if !clip.intersects(rect) {
                return;
            }
            p.texts.push(t.galley.text().to_string());
            if rect.left() < clip.left() - 1.0 || rect.right() > clip.right() + 1.0 {
                p.cut.push((t.galley.text().to_string(), clip, rect));
            }
        }
        _ => {}
    }
}

impl Phone {
    /// A phone `w` by `h` points on Station, at rest over a map with no radar.
    pub fn new(w: f32, h: f32) -> Self {
        assert!(
            std::env::var_os("HOOKECHO_PHONE").is_some(),
            "HOOKECHO_PHONE=1"
        );
        Self::sized(w, h, 2.0)
    }

    /// The same hands on a desktop window. First thing in a test: the layout is read once.
    pub fn desk(w: f32, h: f32) -> Self {
        std::env::remove_var("HOOKECHO_PHONE");
        assert!(!crate::platform::phone_layout());
        Self::sized(w, h, 1.0)
    }

    fn sized(w: f32, h: f32, scale: f32) -> Self {
        for key in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"] {
            assert_eq!(
                std::env::var(key).as_deref(),
                Ok("http://127.0.0.1:9"),
                "nothing may reach the network"
            );
        }
        // Not where the phone before this one in the same process was left; in the rig's own
        // folder, as `Rig::bare` has it, never the computer's.
        crate::paths::set_base(out_dir().join(format!("storage-{}", std::process::id())));
        if let Some(dir) = crate::paths::data_dir() {
            let _ = std::fs::remove_file(dir.join("last_place.json"));
        }
        let rig = Rig::bare(false);
        rig.ctx.enable_accesskit();
        // As the app does with the context it is given; the rig draws in its own.
        rig.ctx.add_plugin(crate::ui::reader::Reader::default());
        let mut me = Phone {
            rig,
            size: egui::vec2(w, h),
            insets: [0.0; 4],
            scale,
            draws: false,
            now: 0.0,
            items: Vec::new(),
            cut: Vec::new(),
            texts: Vec::new(),
            focus: None,
            out: None,
            picture: None,
        };
        me.rest(60);
        me
    }

    pub fn turn(&mut self, w: f32, h: f32) {
        self.size = egui::vec2(w, h);
        self.rest(20);
    }

    pub fn frame(&mut self, mut events: Vec<egui::Event>) {
        if let Some(image) = self.picture.take() {
            events.push(egui::Event::Screenshot {
                viewport_id: egui::ViewportId::ROOT,
                user_data: Default::default(),
                image,
            });
        }
        self.now += 1.0 / 30.0;
        let [l, t, r, b] = self.insets;
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.size)),
            safe_area_insets: Some(egui::SafeAreaInsets(egui::epaint::MarginF32 {
                left: l,
                right: r,
                top: t,
                bottom: b,
            })),
            time: Some(self.now),
            predicted_dt: 1.0 / 30.0,
            focused: true,
            events,
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(self.scale);
        let (app, frame) = (&mut self.rig.app, &mut self.rig.frame);
        let mut out = self
            .rig
            .ctx
            .run_ui(input, |ui| eframe::App::ui(app, ui, frame));
        // Font and image textures cannot wait: the next frame builds on them.
        {
            let (device, queue) = (&self.rig.state.device, &self.rig.state.queue);
            let mut renderer = self.rig.state.renderer.write();
            for (id, delta) in &out.textures_delta.set {
                renderer.update_texture(device, queue, *id, delta);
            }
        }
        self.cut.clear();
        self.texts.clear();
        for s in std::mem::take(&mut out.shapes) {
            gather(&s.shape, s.clip_rect, self);
            out.shapes.push(s);
        }
        if let Some(update) = &out.platform_output.accesskit_update {
            self.focus = Some(update.focus);
            let nodes: std::collections::HashMap<NodeId, &Node> =
                update.nodes.iter().map(|(id, n)| (*id, n)).collect();
            self.items.clear();
            if let Some(tree) = &update.tree {
                walk(tree.root, &nodes, &mut self.items);
            }
        }
        if self.draws {
            let side = (self.size.max_elem() * self.scale) as u32;
            let jobs = self.rig.ctx.tessellate(out.shapes.clone(), self.scale);
            let (device, queue) = (&self.rig.state.device, &self.rig.state.queue);
            let mut encoder = device.create_command_encoder(&Default::default());
            let screen = eframe::egui_wgpu::ScreenDescriptor {
                size_in_pixels: [side, side],
                pixels_per_point: self.scale,
            };
            let mut renderer = self.rig.state.renderer.write();
            let more = renderer.update_buffers(device, queue, &mut encoder, &jobs, &screen);
            queue.submit(more.into_iter().chain([encoder.finish()]));
        }
        // A picture of the window that the app asked for comes with the next frame.
        let root = out.viewport_output.get(&egui::ViewportId::ROOT);
        let asked = |c: &egui::ViewportCommand| matches!(c, egui::ViewportCommand::Screenshot(_));
        if root.is_some_and(|v| v.commands.iter().any(asked)) {
            let rgba = self.pixels(out.shapes.clone());
            let size = [rgba.width() as usize, rgba.height() as usize];
            let image = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
            self.picture = Some(Arc::new(image));
        }
        self.out = Some(out);
    }

    pub fn rest(&mut self, frames: usize) {
        for _ in 0..frames {
            self.frame(Vec::new());
        }
    }

    /// Frames until `done`, waiting for what the network threads bring, at most ten seconds.
    pub fn until(&mut self, what: &str, done: impl FnMut(&Self) -> bool) {
        self.until_long(what, 10, done);
    }

    pub fn until_long(&mut self, what: &str, secs: u64, mut done: impl FnMut(&Self) -> bool) {
        let t = wxdata::clock::Instant::now();
        loop {
            self.frame(Vec::new());
            if done(self) {
                return;
            }
            assert!(
                t.elapsed().as_secs() < secs,
                "{what}: never, on {:#?}",
                self.texts
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The first thing named `name`, or whose name has it when none is exactly that.
    pub fn find(&self, name: &str) -> Option<&Item> {
        let shown = |i: &&Item| i.rect.width() > 0.0 && self.screen().intersects(i.rect);
        let mut all = self.items.iter().filter(shown);
        all.clone()
            .find(|i| i.name == name)
            .or_else(|| all.find(|i| i.name.contains(name)))
    }

    pub fn screen(&self) -> egui::Rect {
        egui::Rect::from_min_size(egui::Pos2::ZERO, self.size)
    }

    pub fn says(&self, text: &str) -> bool {
        self.texts.iter().any(|t| t.contains(text))
    }

    /// Whether a screen reader finds `text` anywhere, scrolled into view or not.
    pub fn hears(&self, text: &str) -> bool {
        self.items.iter().any(|i| i.name.contains(text))
    }

    pub fn touch(&mut self, phase: egui::TouchPhase, at: egui::Pos2) {
        let finger = egui::Event::Touch {
            device_id: egui::TouchDeviceId(1),
            id: egui::TouchId(1),
            phase,
            pos: at,
            force: None,
        };
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        // As egui-winit tells a finger: a touch, and the pointer it moves.
        let events = match phase {
            egui::TouchPhase::Start => vec![finger, egui::Event::PointerMoved(at), button(true)],
            egui::TouchPhase::Move => vec![finger, egui::Event::PointerMoved(at)],
            _ => vec![finger, button(false), egui::Event::PointerGone],
        };
        self.frame(events);
    }

    pub fn tap_at(&mut self, at: egui::Pos2) {
        self.touch(egui::TouchPhase::Start, at);
        self.frame(Vec::new());
        self.touch(egui::TouchPhase::End, at);
        self.rest(12);
    }

    pub fn tap(&mut self, name: &str) {
        let at = match self.find(name) {
            Some(i) => i.rect.intersect(self.screen()).center(),
            None => panic!("no {name:?} among {:#?}", self.names()),
        };
        self.tap_at(at);
    }

    /// Press a row of the open menu, drawing the menu up first as far as the row needs.
    pub fn tap_row(&mut self, name: &str) {
        let low = self.size.y * 0.5;
        for _ in 0..12 {
            match self.items.iter().find(|i| i.name.contains(name)) {
                Some(i) if i.rect.center().y > low => {
                    self.scroll(egui::pos2(i.rect.left() + 40.0, low), -160.0);
                }
                Some(_) => return self.tap(name),
                None => break,
            }
        }
        panic!("{name:?} is not to be reached among {:#?}", self.names());
    }

    /// A finger drawn from `from` to `to` over `frames`.
    pub fn drag(&mut self, from: egui::Pos2, to: egui::Pos2, frames: usize) {
        self.touch(egui::TouchPhase::Start, from);
        for i in 1..=frames {
            self.touch(
                egui::TouchPhase::Move,
                from.lerp(to, i as f32 / frames as f32),
            );
        }
        self.rest(4); // held still at the end: no fling
        self.touch(egui::TouchPhase::End, to);
        self.rest(12);
    }

    /// Draw the page under `at` by `dy` points: up (negative) shows what is below.
    pub fn scroll(&mut self, at: egui::Pos2, dy: f32) {
        self.drag(at, at + egui::vec2(0.0, dy), 12);
    }

    /// Press a thing as a screen reader or a switch does: by its node, never by a place.
    pub fn activate(&mut self, name: &str) {
        self.act(name, egui::accesskit::Action::Click);
    }

    pub fn act(&mut self, name: &str, action: egui::accesskit::Action) {
        // Off the screen as well: a reader walks there and the page follows.
        let named = |i: &&Item| i.name == name && i.clickable();
        let id = match self.find(name).or(self.items.iter().find(named)) {
            Some(i) => i.id,
            None => panic!("no {name:?} among {:#?}", self.names()),
        };
        self.frame(vec![egui::Event::AccessKitActionRequest(
            egui::accesskit::ActionRequest {
                action,
                target_tree: egui::accesskit::TreeId::ROOT,
                target_node: id,
                data: None,
            },
        )]);
        self.rest(12);
    }

    pub fn key(&mut self, key: egui::Key) {
        self.key_with(key, Default::default());
    }

    pub fn key_with(&mut self, key: egui::Key, modifiers: egui::Modifiers) {
        for pressed in [true, false] {
            self.frame(vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            }]);
        }
        self.rest(12);
    }

    /// Android's Back.
    pub fn back(&mut self) {
        self.key(egui::Key::BrowserBack);
    }

    pub fn names(&self) -> Vec<String> {
        self.items
            .iter()
            .filter(|i| self.screen().intersects(i.rect))
            .map(|i| i.name.clone())
            .collect()
    }

    /// The last frame, in `target/phone-review/{name}.png`.
    pub fn shot(&mut self, name: &str) {
        self.rest(2);
        let out = self.out.take().unwrap();
        let rgba = self.pixels(out.shapes);
        let dir = out_dir().join("../phone-review");
        std::fs::create_dir_all(&dir).unwrap();
        rgba.save(dir.join(format!("{name}.png"))).unwrap();
        self.rest(1);
    }

    /// The window as the GPU draws it.
    fn pixels(&mut self, shapes: Vec<egui::epaint::ClippedShape>) -> image::RgbaImage {
        use eframe::egui_wgpu::ScreenDescriptor;
        let px = [
            (self.size.x * self.scale) as u32,
            (self.size.y * self.scale) as u32,
        ];
        let side = px[0].max(px[1]);
        let state = &self.rig.state;
        let (device, queue) = (&state.device, &state.queue);
        let mut renderer = state.renderer.write();
        let jobs = self.rig.ctx.tessellate(shapes, self.scale);
        let screen = ScreenDescriptor {
            size_in_pixels: [side, side],
            pixels_per_point: self.scale,
        };
        let target = crate::headless::new_target(device, state.target_format, side);
        let view = target.create_view(&Default::default());
        let mut encoder = device.create_command_encoder(&Default::default());
        let callbacks = renderer.update_buffers(device, queue, &mut encoder, &jobs, &screen);
        {
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("phone"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            renderer.render(&mut pass.forget_lifetime(), &jobs, &screen);
        }
        queue.submit(callbacks.into_iter().chain([encoder.finish()]));
        drop(renderer);
        let rgba = crate::headless::read_target(device, queue, &target, side);
        let rows = rgba.chunks((side * 4) as usize).take(px[1] as usize);
        let rgba: Vec<u8> = rows
            .flat_map(|r| r[..(px[0] * 4) as usize].to_vec())
            .collect();
        image::RgbaImage::from_raw(px[0], px[1], rgba).unwrap()
    }
}

fn walk(id: NodeId, nodes: &std::collections::HashMap<NodeId, &Node>, out: &mut Vec<Item>) {
    let Some(node) = nodes.get(&id) else { return };
    // A reader is not shown it, nor what is in it.
    if node.is_hidden() {
        return;
    }
    let name = node.label().or(node.value()).unwrap_or_default();
    if !name.is_empty() || node.supports_action(egui::accesskit::Action::Click) {
        let r = node.bounds().unwrap_or_default();
        out.push(Item {
            id,
            role: node.role(),
            name: name.to_string(),
            rect: egui::Rect::from_min_max(
                egui::pos2(r.x0 as f32, r.y0 as f32),
                egui::pos2(r.x1 as f32, r.y1 as f32),
            ),
            node: (*node).clone(),
        });
    }
    for child in node.children() {
        walk(*child, nodes, out);
    }
}
