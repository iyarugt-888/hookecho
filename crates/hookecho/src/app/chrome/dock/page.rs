//! The tool pages as a workstation window. Every tool that opens as a page of the drawer
//! (`ui/drawer.rs`: Warning verification, Model verification, Location markers, the tornado
//! surveys, user-defined products, the event library and the rest) shows in this one window
//! instead of sliding over the map: docked to a side or the bottom, tabbed with the windows
//! there, floated, or on a phone a tab of the bottom sheet, like every other window.
//!
//! The pages still draw themselves; this window only gives them a place. Before the docks are
//! laid out the drawer is told to show nothing ([`drawer::Slot::Hidden`]); when this window
//! draws, it hands the drawer its body ([`drawer::Slot::At`]). A page whose window is behind
//! another tab, or folded, stays open and simply is not drawn.

use super::*;
use crate::ui::drawer;
use egui_phosphor::regular as ph;
use std::sync::Mutex;

pub(super) const PAGE_W: f32 = 440.0;

/// The page's title, for its tab: the tabs name windows with `'static` titles, and there are
/// only a few dozen pages, so each title is kept once.
static TAB_TITLE: Mutex<Option<&'static str>> = Mutex::new(None);
static TITLES: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

/// The tab title the Page window shows: the page on top, or "Tool" before there is one.
pub(super) fn tab_title() -> &'static str {
    TAB_TITLE.lock().ok().and_then(|t| *t).unwrap_or("Tool")
}

fn set_tab_title(title: &str) {
    let Ok(mut titles) = TITLES.lock() else {
        return;
    };
    let kept = match titles.iter().find(|t| **t == title) {
        Some(t) => *t,
        None => {
            let t: &'static str = Box::leak(title.to_owned().into_boxed_str());
            titles.push(t);
            t
        }
    };
    if let Ok(mut t) = TAB_TITLE.lock() {
        *t = Some(kept);
    }
}

impl HookEchoApp {
    /// Before the docks are laid out: follow the drawer's stack. A page that has just come to
    /// the top opens the Page window in front of its dock; with none, the window has nothing to
    /// show. Pages are hidden until the window draws them.
    pub(crate) fn dock_page_frame(&mut self, ctx: &egui::Context) {
        let top = self.drawer.top().map(str::to_owned);
        if top != self.dock.page_top {
            if let Some(t) = &top {
                set_tab_title(t);
                self.dock.page.open = true;
                self.dock.page.collapsed = false;
                self.dock.page_top = top;
                self.dock.bring_forward(DockWin::Page);
            } else {
                self.dock.page_top = None;
            }
        }
        // Closed from its own header: the page on top closes with it, and one beneath it, if
        // any, brings the window back next frame.
        if !self.dock.page.open && self.dock.page_top.is_some() {
            self.drawer.close_top();
            self.dock.page.open = true;
            self.dock.page_top = None;
        }
        drawer::set_slot(ctx, drawer::Slot::Hidden);
    }

    pub(super) fn dock_page(&mut self, host: Host<'_>, ctx: &egui::Context) {
        let Some(title) = self.dock.page_top.clone() else {
            return;
        };
        let t = self.ws_tokens();
        let map_rect = self.chrome_rect;
        let place = self.dock.page.place;
        let floating = place == Place::Float;
        let collapsed = floating && self.dock.page.collapsed;
        let mut header = ws::HeaderAction::None;
        let mut body = None;
        tool_window(
            host,
            ToolWindow {
                id: "dock_page",
                place,
                width: PAGE_W,
                float_at: map_rect.left_top() + egui::vec2(24.0, 12.0),
            },
            map_rect,
            &t,
            |ui| {
                header = ws::window_header(
                    ui,
                    &t,
                    ph::WRENCH,
                    &title,
                    Some(place),
                    floating.then_some(collapsed),
                );
                if collapsed {
                    return;
                }
                // The page draws itself over this space, after the docks: claim it whole.
                let h = if floating {
                    (map_rect.height() - 80.0).clamp(240.0, 720.0)
                } else {
                    ui.available_height()
                };
                let (rect, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), h.max(120.0)),
                    egui::Sense::hover(),
                );
                body = Some(rect.intersect(ui.clip_rect()));
            },
        );
        if let Some(rect) = body.filter(|r| r.width() > 40.0 && r.height() > 40.0) {
            drawer::set_slot(ctx, drawer::Slot::At(rect));
        }
        self.dock.apply_header(DockWin::Page, header);
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
pub(super) mod tests {
    use super::*;

    /// The whole app on a real device with its own storage, the render state to capture it
    /// through, and the folder review images go in.
    pub(in crate::app::chrome::dock) fn gpu_app() -> (
        HookEchoApp,
        eframe::egui_wgpu::RenderState,
        std::path::PathBuf,
    ) {
        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap();
        let out = repo.join("target/ui-review");
        let storage = repo.join(format!("target/tool-page/{}", std::process::id()));
        std::fs::create_dir_all(&storage).unwrap();
        std::fs::create_dir_all(&out).unwrap();
        crate::paths::set_base(storage.clone());
        let config = crate::paths::config_dir().unwrap();
        std::fs::create_dir_all(&config).unwrap();
        let settings = crate::settings::Settings {
            default_site: "KTLX".into(),
            setup_done: true,
            scan_chime: false,
            overlays_on: Some(Vec::new()),
            whats_new_seen: crate::ui::help_hub::newest_release()
                .map(crate::ui::whats_new::key)
                .unwrap_or_default(),
            ..Default::default()
        };
        std::fs::write(
            config.join("settings.json"),
            serde_json::to_vec(&settings).unwrap(),
        )
        .unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (device, queue, adapter) = crate::headless::init_gpu(&rt).unwrap();
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let renderer = eframe::egui_wgpu::Renderer::new(
            &device,
            format,
            eframe::egui_wgpu::RendererOptions::PREDICTABLE,
        );
        let state = eframe::egui_wgpu::RenderState {
            available_adapters: vec![adapter.clone()],
            adapter,
            device,
            queue,
            target_format: format,
            renderer: std::sync::Arc::new(egui::mutex::RwLock::new(renderer)),
            surface_config: eframe::egui_wgpu::SurfaceConfig::LOW_LATENCY,
        };
        let mut cc = eframe::CreationContext::_new_kittest(egui::Context::default());
        cc.wgpu_render_state = Some(state.clone());
        (HookEchoApp::new(&cc), state, out)
    }

    /// The whole app with a tool page open (Warning verification, then Location markers over
    /// it), drawn as it is on a desktop or, with `HOOKECHO_PHONE=1`, a phone: the page is a
    /// window of the workstation, not a sheet over the map and its bars. Renders to
    /// `target/ui-review/tool-page-{desktop,phone}*.png`.
    #[test]
    #[ignore = "GPU + isolated app storage: run in its own process, with and without HOOKECHO_PHONE"]
    fn gpu_tool_pages_open_in_the_workstation() {
        let phone = crate::platform::phone_layout();
        let (mut app, state, out) = gpu_app();
        let mut frame = eframe::Frame::_new_kittest();
        let (size, name) = if phone {
            ((412, 900), "tool-page-phone")
        } else {
            ((1500, 900), "tool-page-desktop")
        };
        let shoot = |label: &str, app: &mut HookEchoApp, frame: &mut eframe::Frame| {
            crate::headless::ui::save_with_state(
                &state,
                &out.join(format!("{name}{label}.png")),
                size,
                6,
                |ui| eframe::App::ui(app, ui, frame),
            )
            .unwrap();
        };
        app.verify_window.open = true;
        shoot("", &mut app, &mut frame);
        assert!(app.verify_window.open, "the page stays open");
        assert_eq!(app.dock.page_top.as_deref(), Some("Warning Verification"));
        assert!(app.dock.page.open);
        // A second page goes on top, in the same window; closing that window brings the first
        // back.
        app.marker_window.open = true;
        shoot("-markers", &mut app, &mut frame);
        assert_eq!(app.dock.page_top.as_deref(), Some("Location Markers"));
        app.dock.page.open = false;
        shoot("-closed-markers", &mut app, &mut frame);
        assert!(
            !app.marker_window.open,
            "closing the window closes its page"
        );
        assert!(app.verify_window.open, "the page beneath it stays");
        assert_eq!(app.dock.page_top.as_deref(), Some("Warning Verification"));
    }
}
