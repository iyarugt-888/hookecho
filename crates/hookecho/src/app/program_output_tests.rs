//! The output window and the loop exporter through the whole app, off screen: the program window
//! is drawn by a renderer of the test's own at its real size, and what is checked is the words
//! painted on it, its pixels, and the files an export wrote, read back with ffprobe and ffmpeg.
//!
//! None of this is evidence about OBS, a compositor or a real second monitor.
//!
//! ```text
//! HTTP_PROXY=http://127.0.0.1:9 HTTPS_PROXY=http://127.0.0.1:9 ALL_PROXY=http://127.0.0.1:9 \
//!   HOOKECHO_MOORE_DIR=<dir> cargo test --release -p hookecho --lib <one test> -- --ignored
//! ```
use super::*;
use crate::app::output_window::{OutputSize, ProgramSource};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// One pass of the program window.
#[derive(Clone, Default)]
struct Shot {
    texts: Vec<String>,
    size: [u32; 2],
    rgba: Vec<u8>,
}

impl Shot {
    fn has(&self, what: &str) -> bool {
        self.texts.iter().any(|t| t.contains(what))
    }

    fn save(&self, name: &str) {
        let [w, h] = self.size;
        let path = out_dir().join(name);
        image::save_buffer(&path, &self.rgba, w, h, image::ColorType::Rgba8).unwrap();
        println!("{}", path.display());
    }
}

/// The monitor the program window is on, and the largest window it allows.
#[derive(Clone, Copy)]
struct Display {
    size: [f32; 2],
}

struct Program {
    last: Rc<RefCell<Shot>>,
    pixels: Rc<Cell<bool>>,
    display: Rc<Cell<Display>>,
    /// The size the window was last made.
    window: Rc<Cell<Option<[f32; 2]>>>,
    /// Where the window was last put. It says it is a title bar's height lower.
    place: Rc<Cell<[f32; 2]>>,
}

fn words(shape: &egui::Shape, out: &mut Vec<String>) {
    match shape {
        egui::Shape::Vec(v) => v.iter().for_each(|s| words(s, out)),
        egui::Shape::Text(t) => out.push(t.galley.text().to_string()),
        _ => {}
    }
}

fn draw(
    state: &eframe::egui_wgpu::RenderState,
    ctx: &egui::Context,
    output: egui::FullOutput,
    size: [u32; 2],
    pixels: bool,
) -> Vec<u8> {
    use eframe::egui_wgpu::ScreenDescriptor;
    let (device, queue) = (&state.device, &state.queue);
    let mut renderer = state.renderer.write();
    for (id, delta) in &output.textures_delta.set {
        renderer.update_texture(device, queue, *id, delta);
    }
    let jobs = ctx.tessellate(output.shapes, 1.0);
    let side = size[0].max(size[1]);
    let screen = ScreenDescriptor {
        size_in_pixels: [side, side],
        pixels_per_point: 1.0,
    };
    let target = crate::headless::new_target(device, state.target_format, side);
    let view = target.create_view(&Default::default());
    let mut encoder = device.create_command_encoder(&Default::default());
    let callbacks = renderer.update_buffers(device, queue, &mut encoder, &jobs, &screen);
    {
        let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("program"),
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
    for id in &output.textures_delta.free {
        renderer.free_texture(id);
    }
    if !pixels {
        return Vec::new();
    }
    let rgba = crate::headless::read_target(device, queue, &target, side);
    let row = (size[0] * 4) as usize;
    let rows = rgba.chunks((side * 4) as usize).take(size[1] as usize);
    rows.flat_map(|r| r[..row].to_vec()).collect()
}

impl Program {
    /// Draw the output window of `rig` from now on.
    fn attach(rig: &Rig) -> Self {
        let me = Self {
            last: Rc::default(),
            pixels: Rc::default(),
            display: Rc::new(Cell::new(Display {
                size: [1920.0, 1080.0],
            })),
            window: Rc::default(),
            place: Rc::new(Cell::new([300.0, 100.0])),
        };
        let (last, pixels, display) = (me.last.clone(), me.pixels.clone(), me.display.clone());
        let (state, t0) = (rig.state.clone(), rig.t0);
        let (window, place) = (me.window.clone(), me.place.clone());
        let asked = Cell::new(None);
        rig.ctx.set_embed_viewports(false);
        egui::Context::set_immediate_viewport_renderer(move |ctx, vp| {
            // As eframe does: a window is moved when what it is built with changes.
            let at = vp.builder.position.map(|p| [p.x, p.y]);
            if let Some(spot) = at.filter(|_| asked.replace(at) != at) {
                place.set(spot);
            }
            let monitor = display.get().size;
            let fit = |s: [f32; 2]| [s[0].min(monitor[0]), s[1].min(monitor[1])];
            let first = vp.builder.inner_size.map_or([800.0, 600.0], |s| [s.x, s.y]);
            let size = fit(window.get().unwrap_or(first));
            window.set(Some(size));
            let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(size[0], size[1]));
            let info = egui::ViewportInfo {
                native_pixels_per_point: Some(1.0),
                monitor_size: Some(egui::vec2(monitor[0], monitor[1])),
                inner_rect: Some(rect),
                outer_rect: Some(rect.translate(egui::vec2(place.get()[0], place.get()[1] + 20.0))),
                ..Default::default()
            };
            let input = egui::RawInput {
                viewport_id: vp.ids.this,
                viewports: std::iter::once((vp.ids.this, info)).collect(),
                screen_rect: Some(rect),
                time: Some(t0.elapsed().as_secs_f64()),
                ..Default::default()
            };
            let mut show = vp.viewport_ui_cb;
            let output = ctx.run_ui(input, |ui| show(ui));
            let mut shot = Shot {
                size: [size[0] as u32, size[1] as u32],
                ..Default::default()
            };
            for s in &output.shapes {
                words(&s.shape, &mut shot.texts);
            }
            shot.rgba = draw(&state, ctx, output, shot.size, pixels.get());
            last.replace(shot);
        });
        me
    }

    /// One pass, then do what it asked of the window, as an event loop would. Returns how many
    /// times a size was asked for.
    fn pass(&self, rig: &mut Rig) -> usize {
        rig.pass();
        let sizes = rig.commands.iter().filter_map(|c| match c {
            egui::ViewportCommand::InnerSize(s) => Some([s.x, s.y]),
            _ => None,
        });
        let sizes: Vec<_> = sizes.collect();
        if let Some(size) = sizes.last() {
            self.window.set(Some(*size));
        }
        for c in &rig.commands {
            if let egui::ViewportCommand::OuterPosition(at) = c {
                self.place.set([at.x, at.y]);
            }
        }
        sizes.len()
    }

    /// Paint one more pass and return the program as it was drawn, with its pixels.
    fn shot(&self, rig: &mut Rig) -> Shot {
        // Twice: labels and textures placed by the first pass are on the second.
        rig.pass();
        self.pixels.set(true);
        rig.pass();
        self.pixels.set(false);
        self.last.borrow().clone()
    }
}

/// KTLX in pane 0 and KINX in pane 1, each on its own time.
fn two_radars() -> Rig {
    let mut rig = Rig::new(true);
    rig.app.link_times = false;
    rig.app.settings.broadcast.safe_margin_pct = 5.0;
    rig.app.views[0].timeline.playhead = 1;
    rig.app.views[1].timeline.playhead = 4;
    rig.until("both radars", 60, |r| {
        let shown = |i: usize| r.app.views[i].volume.as_ref().map(|v| v.name.clone());
        shown(0).as_deref() == Some(KTLX[1]) && shown(1).as_deref() == Some(KINX[4])
    });
    rig
}

/// Program is pinned to pane 2 while the operator works in pane 1: everything written on the
/// output is about pane 2, its camera is its own, and none of the operator's controls are on it.
#[test]
#[ignore = "GPU + HOOKECHO_MOORE_DIR + dead proxy: run in its own process"]
fn gpu_program_is_about_its_own_pane() {
    let mut rig = two_radars();
    let program = Program::attach(&rig);
    let o = &mut rig.app.output;
    (o.open, o.hold, o.source) = (true, true, ProgramSource::Pane(1));
    let first = program.shot(&mut rig);
    first.save("program-pinned.png");
    println!("{:?}", first.texts);
    assert_eq!(first.size, [1920, 1080]);
    let caption = |s: &Shot| {
        let mut all = s.texts.iter().filter(|t| t.ends_with("HookEcho"));
        all.next_back().cloned().unwrap_or_default()
    };
    assert!(caption(&first).starts_with("KINX"), "{}", caption(&first));
    let time = rig.app.views[1].displayed_radar_time().unwrap();
    let (clock, _) = crate::broadcast::clock_lines("KINX", time);
    assert!(first.has(&clock), "no {clock} in {:?}", first.texts);
    assert!(
        !first.texts.iter().any(|t| t == "VEL"),
        "the operator's product buttons are on the output"
    );

    // Program is at 20:21, the operator at 19:51, each with a warning of its own time.
    let warn = |lon: f64, name: &str| {
        let ring = [(0.0, 0.0), (0.6, 0.0), (0.6, 0.5), (0.0, 0.5), (0.0, 0.0)];
        GeoFeature {
            rings: vec![ring.iter().map(|(x, y)| [lon + x, 35.2 + y]).collect()],
            fill: [255, 0, 255, 160],
            stroke: [255, 0, 255, 255],
            kind: wxdata::overlay::FeatureKind::Warning,
            title: "Tornado Warning".into(),
            detail: String::new(),
            alert: Some(wxdata::overlay::AlertInfo {
                id: name.into(),
                event: "Tornado Warning".into(),
                ..Default::default()
            }),
        }
    };
    let bucket = |r: &Rig, i: usize| chrome::broadcast::warning_bucket(&r.app.views[i]).unwrap();
    let (operator, on_air) = (bucket(&rig, 0), bucket(&rig, 1));
    assert_ne!(operator, on_air);
    let program_cam = rig.app.output.held.unwrap();
    let at = |lon: f64| {
        let w = crate::render::mercator::lonlat_to_world(lon + 0.3, 35.45);
        program_cam.world_to_screen(w, (1920.0, 1080.0))
    };
    let (operators, programs) = (warn(-97.9, "KTLX warning"), warn(-96.9, "KINX warning"));
    rig.app.filters.show_alerts = true;
    // Both sets are asked for, and with no network come back empty; then ours go in.
    rig.until("the archived warnings' answers", 30, |r| {
        r.app.arch_warns.contains(&operator) && r.app.arch_warns.contains(&on_air)
    });
    rig.app.arch_warns.put(operator, vec![operators]);
    rig.app.arch_warns.put(on_air, vec![programs]);
    rig.app.rebuild_overlays();
    let warned = program.shot(&mut rig);
    warned.save("program-warnings.png");
    let changed = |(x, y): (f32, f32)| {
        let i = (y as usize * 1920 + x as usize) * 4;
        let d = |k: usize| warned.rgba[i + k].abs_diff(first.rgba[i + k]) as u32;
        d(0) + d(1) + d(2) > 12
    };
    assert!(changed(at(-96.9)), "program's own warning is not on it");
    assert!(!changed(at(-97.9)), "the operator's warning is on program");
    let shown = |r: &Rig| {
        r.app
            .overlays
            .iter()
            .filter_map(|f| f.alert.clone())
            .count()
    };
    assert_eq!(shown(&rig), 1, "the operator's set was put back");
    let first = warned;

    // The operator pans both panes: program does not move, and theirs stay where they put them.
    let mut placed = Vec::new();
    for v in &mut rig.app.views {
        v.camera.center.0 += 0.004;
        v.camera.zoom += 1.0;
        placed.push(v.camera.center);
    }
    let second = program.shot(&mut rig);
    let moved = first.rgba.iter().zip(&second.rgba).filter(|(a, b)| a != b);
    assert_eq!(moved.count(), 0, "program moved with the operator's map");
    // A jump is flown to, so the panes get where they were put a little later.
    rig.until("the operator's cameras to land", 10, |r| {
        let centers = r.app.views.iter().map(|v| v.camera.center);
        centers.eq(placed.iter().copied())
    });
    // Released, it is the pane's own view again.
    rig.app.output.hold = false;
    let free = program.shot(&mut rig);
    assert_ne!(free.rgba, first.rgba);

    // Its pane closes: no program, said, and not another pane's picture. It opens again.
    rig.app.set_pane_count(1);
    let gone = program.shot(&mut rig);
    assert!(
        gone.has("No program: pane 2 is not open"),
        "{:?}",
        gone.texts
    );
    assert!(!gone.has("KTLX"), "{:?}", gone.texts);
    rig.app.set_pane_count(2);
    assert!(!program.shot(&mut rig).has("No program"));

    // It stays where it is, although it is never told quite where it was put, and the next start
    // opens it there.
    let mut moved = 0;
    for _ in 0..10 {
        let was = program.place.get();
        program.pass(&mut rig);
        moved += (program.place.get() != was) as u32;
    }
    assert!(moved <= 1, "the window moved itself {moved} times");
    assert_eq!(rig.app.output.position, Some([300, 120]));

    // The display goes: the window lands on a smaller one. It is said, and when the display is
    // back the window is asked to be its own size again.
    program.display.set(Display {
        size: [1280.0, 720.0],
    });
    let mut asked = 0;
    for _ in 0..10 {
        asked += program.pass(&mut rig);
    }
    assert_eq!(program.last.borrow().size, [1280, 720]);
    assert!((1..10).contains(&asked), "{asked}: never, or for ever");
    let said = output_window::wrong_size(OutputSize::Hd1080, false, rig.app.output.drawn);
    assert!(said.unwrap().contains("1280"));
    program.display.set(Display {
        size: [1920.0, 1080.0],
    });
    for _ in 0..4 {
        program.pass(&mut rig);
    }
    assert_eq!(program.last.borrow().size, [1920, 1080], "not put back");
}

/// Taking an archive scene: in every picture of the output, the title, the clock and the scan
/// belong together, whether the scan is here, cannot be had, or comes with another radar.
#[test]
#[ignore = "GPU + HOOKECHO_MOORE_DIR + dead proxy: run in its own process"]
fn gpu_take_never_mixes_two_scenes() {
    let mut rig = Rig::new(true);
    rig.app.link_times = false;
    let program = Program::attach(&rig);
    let o = &mut rig.app.output;
    (o.open, o.source) = (true, ProgramSource::Pane(0));
    let scene = |rig: &mut Rig, i: usize, strap: &str| {
        rig.app.views[0].timeline.playhead = i;
        rig.until("the scan of a scene", 60, |r| {
            r.app.views[0]
                .volume
                .as_ref()
                .is_some_and(|v| v.name == KTLX[i])
        });
        rig.app.output.strap = strap.into();
        rig.app.capture_scene(strap.into())
    };
    let late = scene(&mut rig, 4, "Late scene");
    let gone = scene(&mut rig, 5, "Gone scene");
    scene(&mut rig, 0, "Early scene");
    // What each scene's picture says, title and scan.
    let whole = |s: &Shot, rig: &Rig| {
        let shown = rig.app.views[0].volume.as_ref().map(|v| v.name.clone());
        let title = ["Early scene", "Late scene", "Gone scene", "Other radar"]
            .iter()
            .find(|t| s.has(t))
            .copied();
        (title.map(str::to_string), shown)
    };
    let is = |t: &str, n: &str| (Some(t.to_string()), Some(n.to_string()));
    rig.pass();
    assert_eq!(
        whole(&program.last.borrow(), &rig),
        is("Early scene", KTLX[0])
    );

    // Its scan is here: the next picture is the whole scene.
    rig.app.take_scene(&late);
    let mut seen = Vec::new();
    let run = |rig: &mut Rig, seen: &mut Vec<(Option<String>, Option<String>)>, n: usize| {
        for _ in 0..n {
            rig.paced_pass();
            let now = whole(&program.last.borrow(), rig);
            if seen.last() != Some(&now) {
                seen.push(now);
            }
        }
    };
    run(&mut rig, &mut seen, 20);
    println!("late: {seen:?}");
    assert_eq!(seen.last(), Some(&is("Late scene", KTLX[4])));
    let ok = [is("Early scene", KTLX[0]), is("Late scene", KTLX[4])];
    assert!(seen.iter().all(|s| ok.contains(s)), "{seen:?}");

    // Its scan cannot be had: program keeps what it shows, and the operator is told.
    rig.app.scan_cache.pop(KTLX[5]);
    for v in &mut rig.app.views {
        v.forget_recent();
    }
    rig.app.take_scene(&gone);
    seen.clear();
    run(&mut rig, &mut seen, 40);
    println!("gone: {seen:?}");
    assert_eq!(seen, [is("Late scene", KTLX[4])]);

    // Another radar's scene, whose day this pane has never listed: the same.
    let mut other = late.clone();
    (other.site, other.strap) = (Some("KINX".into()), "Other radar".into());
    rig.app.take_scene(&other);
    seen.clear();
    run(&mut rig, &mut seen, 40);
    println!("other radar: {seen:?}");
    assert_eq!(seen, [is("Late scene", KTLX[4])]);
}

fn main_window(rig: &Rig) -> egui::ColorImage {
    let side = SIZE.0.max(SIZE.1);
    let (device, queue) = (&rig.state.device, &rig.state.queue);
    let rgba = crate::headless::read_target(device, queue, &rig.target, side);
    let rows = rgba.chunks((side * 4) as usize).take(SIZE.1 as usize);
    let rgba: Vec<u8> = rows
        .flat_map(|r| r[..(SIZE.0 * 4) as usize].to_vec())
        .collect();
    egui::ColorImage::from_rgba_unmultiplied([SIZE.0 as usize, SIZE.1 as usize], &rgba)
}

/// Run the export under way to its end, answering its screenshots with the window's pixels.
/// `meddle` acts after each picture. Returns the pictures.
fn export(rig: &mut Rig, mut meddle: impl FnMut(&mut Rig, usize)) -> Vec<egui::ColorImage> {
    let mut taken = Vec::new();
    let t = Instant::now();
    while rig.app.loop_export.is_some() {
        rig.pass();
        if matches!(rig.app.screenshot_pending, Some(ShotDest::Loop)) {
            rig.app.screenshot_pending = None;
            let image = main_window(rig);
            rig.app.record_loop_frame(&image);
            taken.push(image);
            meddle(rig, taken.len());
        }
        assert!(t.elapsed().as_secs() < 120, "the export never ended");
    }
    taken
}

fn probe(path: &std::path::Path, entries: &str) -> String {
    let out = std::process::Command::new("ffprobe")
        .args(["-v", "error", "-count_frames", "-select_streams", "v:0"])
        .args(["-show_entries", entries, "-of", "csv=p=0"])
        .arg(path)
        .output()
        .expect("ffprobe");
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

/// Picture `n` of a video, decoded, as RGB.
fn decoded(path: &std::path::Path, n: u64) -> Vec<u8> {
    let out = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-vf", &format!("select=eq(n\\,{n})"), "-frames:v", "1"])
        .args(["-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .output()
        .expect("ffmpeg");
    out.stdout
}

fn difference(a: &egui::ColorImage, rgb: &[u8]) -> f64 {
    assert_eq!(rgb.len(), a.pixels.len() * 3, "another size");
    let sum: u64 = a
        .pixels
        .iter()
        .zip(rgb.chunks(3))
        .map(|(p, c)| {
            let d = |x: u8, y: u8| u64::from(x.abs_diff(y));
            d(p.r(), c[0]) + d(p.g(), c[1]) + d(p.b(), c[2])
        })
        .sum();
    sum as f64 / rgb.len() as f64
}

/// Three 2024 volumes that return to the lowest tilt partway through (SAILS), exported as MP4 and
/// GIF: one picture a volume, in order, each timed as its own sweep, and the pictures decoded from
/// the file are the ones that were on screen.
#[test]
#[ignore = "GPU + HOOKECHO_MOORE_DIR + ffmpeg + dead proxy: run in its own process"]
fn gpu_export_is_the_scans_it_names() {
    use crate::loopexport::LoopFormat;
    let mut rig = Rig::new(true);
    rig.app.link_times = false;
    let moore = std::path::PathBuf::from(std::env::var("HOOKECHO_MOORE_DIR").unwrap());
    let mut sails: Vec<String> = std::fs::read_dir(&moore)
        .unwrap()
        .map(|f| f.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.starts_with("KTLX2024"))
        .collect();
    sails.sort();
    assert!(
        sails.len() >= 3,
        "three KTLX volumes of 2024 beside the Moore ones"
    );
    let rt = tokio::runtime::Runtime::new().unwrap();
    for name in &sails {
        let bytes = std::fs::read(moore.join(name)).unwrap();
        let scan = rt.block_on(wxdata::level2::scan_from_volume_bytes(name, bytes));
        rig.app
            .scan_cache
            .put(name.clone(), Arc::new(scan.unwrap()));
    }
    let names: Vec<&str> = sails.iter().map(String::as_str).collect();
    rig.set_site(0, "KTLX", &names);
    let day = Identifier::new(sails[0].clone())
        .date_time()
        .unwrap()
        .date_naive();
    let tl = &mut rig.app.views[0].timeline;
    (tl.date, tl.frames_key) = (day, Some(("KTLX".into(), day)));
    rig.until("the first volume", 60, |r| {
        r.app.views[0]
            .volume
            .as_ref()
            .is_some_and(|v| v.name == sails[0])
            && r.app.views[0].timeline.visits > 1
    });
    println!(
        "{} visits to the tilt shown",
        rig.app.views[0].timeline.visits
    );

    for (format, file) in [
        (LoopFormat::Mp4, "export.mp4"),
        (LoopFormat::Gif, "export.gif"),
    ] {
        let path = out_dir().join(file);
        rig.app.settings.loop_real_timing = true;
        rig.app.start_loop_export_to(format, path.clone());
        // The operator goes to work in the other pane: the loop stays on its own.
        let taken = export(&mut rig, |r, _| r.app.active = 1);
        rig.app.active = 0;
        let meta: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path.with_extension("json")).unwrap()).unwrap();
        println!(
            "{file}: {}",
            serde_json::to_string(&meta["logical_frames"]).unwrap()
        );
        assert_eq!(meta["status"], "complete", "{meta}");
        assert_eq!(meta["problems"], serde_json::json!([]), "{meta}");
        assert_eq!(meta["site"], "KTLX");
        let frames = meta["logical_frames"].as_array().unwrap();
        let shown: Vec<&str> = frames
            .iter()
            .map(|f| f["shown"].as_str().unwrap())
            .collect();
        assert_eq!(shown, names, "each volume once, to the newest");
        let mut first = Vec::new();
        for f in frames {
            // Later than the volume's start: the newest return to the lowest tilt.
            let start = Identifier::new(f["shown"].as_str().unwrap().into());
            let valid: DateTime<Utc> = f["valid_time_utc"].as_str().unwrap().parse().unwrap();
            assert!(
                valid > start.date_time().unwrap() + chrono::Duration::seconds(60),
                "{f}"
            );
            first.push(f["first_encoded"].as_u64().unwrap());
        }
        let wanted = meta["encoded_frames"].as_u64().unwrap();
        let probed = probe(&path, "stream=width,height,nb_read_frames");
        println!("{file}: ffprobe {probed}");
        assert_eq!(probed, format!("{},{},{wanted}", SIZE.0, SIZE.1));
        for (i, n) in first.iter().enumerate() {
            let rgb = decoded(&path, *n);
            let diffs: Vec<f64> = taken.iter().map(|t| difference(t, &rgb)).collect();
            println!("{file} picture {n}: {diffs:.3?}");
            let best = (0..diffs.len()).min_by(|a, b| diffs[*a].total_cmp(&diffs[*b]));
            assert_eq!(best, Some(i), "picture {n} is not scan {i}");
        }
    }

    // The product changes after the second picture: the loop ends there, and says so.
    let path = out_dir().join("stopped.gif");
    rig.app.start_loop_export_to(LoopFormat::Gif, path.clone());
    let taken = export(&mut rig, |r, n| {
        if n == 2 {
            r.app.views[0].moment = Moment::Velocity;
        }
    });
    assert_eq!(taken.len(), 2);
    let meta: serde_json::Value =
        serde_json::from_slice(&std::fs::read(path.with_extension("json")).unwrap()).unwrap();
    let status = meta["status"].as_str().unwrap();
    assert!(
        status.starts_with("stopped after 2 of 3") && status.contains("product"),
        "{status}"
    );
    assert_eq!(meta["product"], "REF");
    assert_eq!(probe(&path, "stream=nb_read_frames"), "2");
}
