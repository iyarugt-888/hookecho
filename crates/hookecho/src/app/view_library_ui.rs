//! The Saved views page: the list, the briefing put together from its snapshots, the look of that
//! before it leaves the device, and the strip that says what of a reopened snapshot came back.

use super::*;
use crate::briefing::{self, Pick, Scene};
use crate::library::{self, pictures, Back};
use crate::ui::a11y::Named as _;
use egui_phosphor::regular as ph;
use std::collections::HashMap;

pub(super) const PAGE: &str = "Saved views";
const WARN: egui::Color32 = egui::Color32::from_rgb(255, 197, 92);

#[derive(Default, Clone, Copy, PartialEq)]
enum Tab {
    #[default]
    Views,
    Briefing,
    Preview,
}

/// The export under way.
struct Job {
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    rx: std::sync::mpsc::Receiver<Result<std::path::PathBuf, String>>,
}

#[derive(Default)]
pub(crate) struct Page {
    tab: Tab,
    /// The name typed for the next one saved.
    name: String,
    bookmarks: bool,
    /// The view whose name, note and place in the list are being changed.
    editing: Option<String>,
    note: String,
    /// Start at the top of the page, not where it was left.
    top: bool,
    deleted: Option<(usize, crate::workspace::Workspace)>,
    pictures: HashMap<String, Option<egui::TextureHandle>>,
    job: Option<Job>,
    /// Where the next export goes, in place of a dialog.
    #[cfg(test)]
    pub to: Option<std::path::PathBuf>,
}

impl Page {
    pub(super) fn forget_picture(&mut self, id: &str) {
        self.pictures.remove(id);
    }

    fn picture(&mut self, ctx: &egui::Context, id: &str) -> Option<egui::TextureHandle> {
        if let Some(t) = self.pictures.get(id) {
            return t.clone();
        }
        let read = pictures::get(id).and_then(|jpeg| image::load_from_memory(&jpeg).ok());
        let texture = read.map(|i| {
            let i = i.to_rgba8();
            let size = [i.width() as usize, i.height() as usize];
            let image = egui::ColorImage::from_rgba_unmultiplied(size, i.as_raw());
            ctx.load_texture(format!("view-{id}"), image, Default::default())
        });
        self.pictures.insert(id.into(), texture.clone());
        texture
    }
}

/// Asked for on the page, done once it is drawn.
enum Ask {
    Save(bool),
    Open(String),
    Picture(String),
    Copy(usize),
    Move(usize, usize),
    Delete(usize),
    Undo,
    Export,
    Stop,
    Text,
}

/// What a returned snapshot says of a layer that is not as it was.
fn said(f: &library::Fact, b: &Back, done: bool, tz: Option<wxdata::tz::Tz>) -> Option<String> {
    let was = briefing::line(f, 1, tz, false).words;
    match b {
        Back::Same => None,
        Back::Missing | Back::Other(_) if !done => Some(format!("Loading: {was}")),
        Back::Missing => Some(format!("Not available now: {was}")),
        Back::Other(now) => {
            let now = briefing::line(now, 1, tz, false).words;
            Some(format!("Not as saved. It was {was}. Shown now: {now}"))
        }
    }
}

impl HookEchoApp {
    pub(super) fn drive_briefing(&mut self) {
        let Some(job) = &self.library.page.job else {
            return;
        };
        let got = match job.rx.try_recv() {
            Ok(got) => got,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(_) => Err("it ended early".into()),
        };
        self.library.page.job = None;
        match got {
            Ok(to) => {
                #[cfg(target_os = "android")]
                if let Err(e) = crate::platform::share_file(&to) {
                    return self.toast(ToastKind::Error, format!("Not shared: {e}"));
                }
                self.toast(ToastKind::Success, format!("Saved {}", to.display()));
            }
            Err(e) if e == briefing::CALLED_OFF => {
                self.toast(ToastKind::Info, "Stopped. No file was written.");
            }
            Err(e) => self.toast(ToastKind::Error, format!("Not saved: {e}")),
        }
    }

    pub(crate) fn library_window(&mut self, ctx: &egui::Context) {
        let mut open = self.library.open;
        let opened = open && !self.library.was_open;
        self.library.was_open = open;
        if !open {
            return;
        }
        if opened {
            self.library.page.top = true;
            // What is on screen is what gets saved, and that is not this page.
            self.drawer.end_frame(ctx); // without a page that closed just now
            self.library.chrome = Some(self.capture_chrome());
            if self.phone_station() {
                self.dock.sheet = chrome::Sheet::Full;
            }
        }
        let window = egui::Window::new(PAGE);
        let window = self.drawer.page(ctx, PAGE, &mut open, false, window);
        self.library.open = open;
        let Some(window) = window else { return };
        let mut ask = None;
        window.show(ctx, |ui| {
            if crate::platform::phone_layout() {
                ui.spacing_mut().interact_size.y = 44.0;
                ui.spacing_mut().button_padding.y = 8.0;
            }
            let page = &mut self.library.page;
            let tabs = ui.horizontal(|ui| {
                for (tab, name) in [
                    (Tab::Views, "Views"),
                    (Tab::Briefing, "Briefing"),
                    (Tab::Preview, "Preview"),
                ] {
                    let on = page.tab == tab;
                    if ui
                        .selectable_label(on, name)
                        .named_toggle(name, on)
                        .clicked()
                    {
                        page.tab = tab;
                    }
                }
            });
            if std::mem::take(&mut page.top) {
                let at = tabs.response.rect;
                let now = egui::style::ScrollAnimation::none();
                ui.scroll_to_rect_animation(at, Some(egui::Align::TOP), now);
            }
            ui.separator();
            match page.tab {
                Tab::Views => self.views_tab(ui, &mut ask),
                Tab::Briefing => self.briefing_tab(ui, &mut ask),
                Tab::Preview => self.preview_tab(ui, &mut ask),
            }
        });
        if let Some(ask) = ask {
            self.library_ask(ask, ctx);
        }
    }

    fn library_ask(&mut self, ask: Ask, ctx: &egui::Context) {
        let list = &mut self.settings.workspaces;
        let page = &mut self.library.page;
        match ask {
            Ask::Save(snapshot) => {
                let (name, bookmarks) = (std::mem::take(&mut page.name), page.bookmarks);
                self.save_view(snapshot, &name, bookmarks, ctx);
                return;
            }
            Ask::Open(id) => {
                self.open_view(&id, ctx);
                return;
            }
            Ask::Picture(id) => return self.take_picture(&id, ctx),
            Ask::Copy(i) => {
                if let Some((new, Some(from))) = library::duplicate(list, i) {
                    if let Some(jpeg) = pictures::get(&from) {
                        let _ = pictures::put(&new, &jpeg);
                    }
                }
            }
            Ask::Move(a, b) => {
                if a < list.len() && b < list.len() {
                    list.swap(a, b);
                }
            }
            Ask::Delete(i) => {
                page.editing = None;
                if i < list.len() {
                    page.deleted = Some((i, list.remove(i)));
                }
            }
            Ask::Undo => {
                if let Some((i, ws)) = page.deleted.take() {
                    list.insert(i.min(list.len()), ws);
                }
            }
            Ask::Export => return self.export_briefing(ctx),
            Ask::Stop => {
                if let Some(j) = &page.job {
                    j.stop.store(true, std::sync::atomic::Ordering::Relaxed);
                }
                return;
            }
            Ask::Text => {
                let words = self.briefing_text();
                if !crate::platform::share_text("Weather briefing", &words) {
                    ctx.copy_text(words);
                    self.toast(ToastKind::Success, "Copied the briefing's words");
                }
                return;
            }
        }
        self.settings.save();
    }

    fn views_tab(&mut self, ui: &mut egui::Ui, ask: &mut Option<Ask>) {
        let tz = self.active_tz();
        let page = &mut self.library.page;
        ui.horizontal(|ui| {
            ui.label("Name");
            let r = ui.add(
                egui::TextEdit::singleline(&mut page.name)
                    .hint_text("Named for you")
                    .char_limit(80)
                    .desired_width(ui.available_width().min(280.0)),
            );
            r.named("Name of the view to save");
        });
        ui.horizontal_wrapped(|ui| {
            if ui.button("Save a snapshot").clicked() {
                *ask = Some(Ask::Save(true));
            }
            if ui.button("Save the layout").clicked() {
                *ask = Some(Ask::Save(false));
            }
        });
        ui.weak(
            "A snapshot opens again on these scans and model runs. A layout opens on live weather. \
             Your places, areas and position stay out of the picture.",
        );
        let n = self.settings.bookmarks.len();
        if n > 0 {
            let words = format!("Keep my {n} bookmarks in a snapshot");
            ui.checkbox(&mut page.bookmarks, words);
        }
        ui.add_space(6.0);
        let list = &mut self.settings.workspaces;
        let first = self.settings.startup_view.as_ref();
        let first = first.and_then(|id| library::find(list, id));
        let first = first.map_or("Where I left off", |w| &w.name).to_string();
        let mut chosen = None;
        ui.horizontal(|ui| {
            ui.label("Start with");
            let r = egui::ComboBox::from_id_salt("startup-view")
                .selected_text(first.clone())
                .width(ui.available_width().min(260.0))
                .truncate()
                .show_ui(ui, |ui| {
                    if ui.selectable_label(false, "Where I left off").clicked() {
                        chosen = Some(None);
                    }
                    for w in list.iter() {
                        if ui.selectable_label(w.name == first, &w.name).clicked() {
                            chosen = Some(w.id().map(str::to_string));
                        }
                    }
                });
            r.response.named(&format!("Start with: {first}"));
        });
        if let Some(chosen) = chosen {
            self.settings.startup_view = chosen;
            self.settings.save();
        }
        let list = &mut self.settings.workspaces;
        if let Some((_, ws)) = &page.deleted {
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("Deleted \u{201c}{}\u{201d}.", ws.name));
                if ui.button("Undo").named("Undo the delete").clicked() {
                    *ask = Some(Ask::Undo);
                }
            });
        }
        ui.separator();
        if list.is_empty() {
            ui.weak("Nothing saved yet.");
        }
        let count = list.len();
        let mut renamed = false;
        for (i, w) in list.iter_mut().enumerate() {
            let Some(id) = w.id().map(str::to_string) else {
                ui.label(format!("{} was saved by a newer HookEcho.", w.name));
                continue;
            };
            let card = w.card();
            let snapshot = card.as_ref().and_then(|c| c.snapshot.as_ref());
            let kind = match snapshot {
                Some(s) => {
                    let t = DateTime::from_timestamp(s.time, 0).unwrap_or_default();
                    format!("Snapshot of {}", crate::archive_events::stamp(t, tz))
                }
                None if w.is_snapshot() => "Snapshot by a newer HookEcho".into(),
                None => "Live layout".into(),
            };
            ui.push_id(&id, |ui| {
                ui.horizontal(|ui| {
                    if let Some(t) = page.picture(ui.ctx(), &id) {
                        let fit = egui::vec2(96.0, 72.0);
                        ui.add(
                            egui::Image::new(&t)
                                .fit_to_exact_size(fit)
                                .alt_text(&w.name),
                        );
                    }
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.add(egui::Label::new(egui::RichText::new(&w.name).strong()).wrap());
                        let panes = match w.panes.len() {
                            1 => String::new(),
                            n => format!(", {n} panes"),
                        };
                        ui.add(egui::Label::new(kind + &panes).wrap());
                        if let Some(c) = snapshot.and_then(|s| s.case.as_ref()) {
                            let words = format!("From the saved case \u{201c}{}\u{201d}", c.name);
                            ui.add(egui::Label::new(words).wrap());
                        }
                        let note = card.as_ref().map_or("", |c| c.note.trim());
                        if !note.is_empty() {
                            let note = egui::RichText::new(note).weak();
                            ui.add(egui::Label::new(note).wrap());
                        }
                        ui.horizontal(|ui| {
                            let open = ui.button("Open").named(&format!("Open {}", w.name));
                            if open.clicked() {
                                *ask = Some(Ask::Open(id.clone()));
                            }
                            let on = page.editing.as_ref() == Some(&id);
                            let edit = ui.selectable_label(on, "Change");
                            let edit = edit.named_toggle(&format!("Change {}", w.name), on);
                            if edit.clicked() {
                                page.editing = (!on).then(|| id.clone());
                                page.note = card.as_ref().map_or(String::new(), |c| c.note.clone());
                            }
                        });
                    });
                });
                if page.editing.as_ref() != Some(&id) {
                    return;
                }
                let name = egui::TextEdit::singleline(&mut w.name).char_limit(80);
                let r = ui.add(name.desired_width(f32::INFINITY));
                renamed |= r.lost_focus();
                r.named("Name");
                let note = egui::TextEdit::multiline(&mut page.note);
                let note = note.hint_text("Note").desired_rows(2).char_limit(1000);
                let r = ui.add(note.desired_width(f32::INFINITY));
                if r.changed() {
                    if let Some(mut c) = w.card() {
                        c.note = page.note.clone();
                        w.set_card(&c);
                    }
                }
                renamed |= r.lost_focus();
                r.named("Note");
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Duplicate").clicked() {
                        *ask = Some(Ask::Copy(i));
                    }
                    if ui
                        .add_enabled(i > 0, egui::Button::new("Move up"))
                        .clicked()
                    {
                        *ask = Some(Ask::Move(i, i - 1));
                    }
                    let down = egui::Button::new("Move down");
                    if ui.add_enabled(i + 1 < count, down).clicked() {
                        *ask = Some(Ask::Move(i, i + 1));
                    }
                    if ui.button("Delete").clicked() {
                        *ask = Some(Ask::Delete(i));
                    }
                    if !w.is_snapshot() {
                        let shot = ui.button("New picture");
                        let shot = shot.on_hover_text("Use the map as it is now as its picture");
                        if shot.clicked() {
                            *ask = Some(Ask::Picture(id.clone()));
                        }
                    }
                });
            });
            ui.separator();
        }
        if renamed {
            self.settings.save();
        }
    }

    /// The draft's scenes as they would be written.
    fn briefing_scenes(&self) -> Vec<Scene> {
        let d = &self.settings.briefing;
        let of = |p: &Pick| {
            let w = library::find(&self.settings.workspaces, &p.view)?;
            let s = w.card()?.snapshot?;
            let site = w.panes.get(w.active).and_then(|p| p.site.as_deref());
            let tz = self.settings.tz_for(site);
            Some(briefing::scene(p, &w.name, &s, tz, d.hide_where))
        };
        d.scenes.iter().filter_map(of).collect()
    }

    fn briefing_text(&self) -> String {
        let now = Utc::now().timestamp();
        briefing::text(&self.settings.briefing, &self.briefing_scenes(), now).join("\n\n")
    }

    fn briefing_tab(&mut self, ui: &mut egui::Ui, ask: &mut Option<Ask>) {
        let list = &self.settings.workspaces;
        let d = &mut self.settings.briefing;
        let was = d.clone();
        let wide = f32::INFINITY;
        ui.label("Title");
        ui.add(
            egui::TextEdit::singleline(&mut d.title)
                .char_limit(120)
                .desired_width(wide),
        )
        .named("Title of the briefing");
        ui.label("Opening note");
        ui.add(
            egui::TextEdit::multiline(&mut d.note)
                .desired_rows(2)
                .desired_width(wide),
        )
        .named("Opening note");
        ui.checkbox(&mut d.hide_where, "Leave out where it is");
        if d.hide_where {
            ui.weak(
                "No radar names, local times, saved names or map pictures. Titles and notes go as \
                 you typed them.",
            );
        }
        ui.separator();
        let count = d.scenes.len();
        let (mut swap, mut remove) = (None, None);
        for (i, p) in d.scenes.iter_mut().enumerate() {
            ui.push_id(("scene", i), |ui| {
                let view = library::find(list, &p.view);
                let known = view.is_some_and(|w| w.card().is_some_and(|c| c.snapshot.is_some()));
                let name = view.map_or("A view that was deleted", |w| &w.name);
                let head = egui::RichText::new(format!("{}. {name}", i + 1)).strong();
                ui.add(egui::Label::new(head).wrap());
                if known {
                    let hint = if d.hide_where { "Scene" } else { name };
                    let heading = egui::TextEdit::singleline(&mut p.heading).hint_text(hint);
                    ui.add(heading.char_limit(120).desired_width(wide))
                        .named(&format!("Heading of scene {}", i + 1));
                    let note = egui::TextEdit::multiline(&mut p.note).hint_text("Note");
                    ui.add(note.desired_rows(2).desired_width(wide))
                        .named(&format!("Note of scene {}", i + 1));
                    if d.hide_where {
                        ui.checkbox(&mut p.picture_anyway, "Send its map picture anyway");
                    }
                } else {
                    ui.colored_label(WARN, "It will not be in the briefing.");
                }
                ui.horizontal_wrapped(|ui| {
                    let up = egui::Button::new("Earlier");
                    if ui.add_enabled(i > 0, up).clicked() {
                        swap = Some((i, i - 1));
                    }
                    let down = egui::Button::new("Later");
                    if ui.add_enabled(i + 1 < count, down).clicked() {
                        swap = Some((i, i + 1));
                    }
                    if ui
                        .button("Remove")
                        .named(&format!("Remove scene {}", i + 1))
                        .clicked()
                    {
                        remove = Some(i);
                    }
                });
            });
            ui.separator();
        }
        if let Some((a, b)) = swap {
            d.scenes.swap(a, b);
        }
        if let Some(i) = remove {
            d.scenes.remove(i);
        }
        ui.strong("Add a snapshot");
        let mut any = false;
        for w in list.iter().filter(|w| w.is_snapshot()) {
            let Some(id) = w.id() else { continue };
            any = true;
            let add = ui.button(&w.name).named(&format!("Add {}", w.name));
            if add.clicked() {
                d.scenes.push(Pick {
                    view: id.into(),
                    note: w.card().map_or(String::new(), |c| c.note),
                    ..Default::default()
                });
            }
        }
        if !any {
            ui.weak("Save a snapshot under Views first. A live layout has no times of its own.");
        }
        let changed = *d != was;
        if changed {
            self.settings.save();
        }
        self.export_row(ui, ask);
    }

    fn export_row(&mut self, ui: &mut egui::Ui, ask: &mut Option<Ask>) {
        ui.separator();
        let some = !self.briefing_scenes().is_empty();
        ui.horizontal_wrapped(|ui| {
            if self.library.page.job.is_some() {
                ui.spinner();
                ui.label("Writing\u{2026}");
                if ui.button("Cancel").clicked() {
                    *ask = Some(Ask::Stop);
                }
                return;
            }
            let phone = cfg!(target_os = "android");
            let words = if phone {
                "Share\u{2026}"
            } else {
                "Save as HTML\u{2026}"
            };
            let go = ui.add_enabled(some, egui::Button::new(words));
            if go.on_disabled_hover_text("Add a snapshot first").clicked() {
                *ask = Some(Ask::Export);
            }
            if ui
                .add_enabled(some, egui::Button::new("Only the words"))
                .clicked()
            {
                *ask = Some(Ask::Text);
            }
        });
    }

    fn preview_tab(&mut self, ui: &mut egui::Ui, ask: &mut Option<Ask>) {
        let scenes = self.briefing_scenes();
        if scenes.is_empty() {
            ui.weak("Nothing in the briefing yet.");
            return;
        }
        let d = self.settings.briefing.clone();
        ui.weak("This is all that leaves the device.");
        ui.heading(briefing::title(&d));
        if !d.note.trim().is_empty() {
            ui.label(d.note.trim());
        }
        for (i, s) in scenes.iter().enumerate() {
            ui.separator();
            ui.push_id(("preview", i), |ui| self.preview_scene(ui, i, s));
        }
        ui.separator();
        ui.weak(briefing::NOT_OFFICIAL);
        ui.weak(briefing::credits(&scenes));
        self.export_row(ui, ask);
    }

    fn preview_scene(&mut self, ui: &mut egui::Ui, i: usize, s: &Scene) {
        ui.spacing_mut().interact_size.y = 16.0; // words, not buttons
        let head = egui::RichText::new(format!("{}. {}", i + 1, s.heading)).strong();
        ui.add(egui::Label::new(head.size(15.0)).wrap());
        ui.label(&s.when);
        let picture = s.picture.as_ref();
        match picture.and_then(|id| self.library.page.picture(ui.ctx(), id)) {
            Some(t) => {
                let fit = egui::vec2(ui.available_width(), 320.0);
                ui.add(egui::Image::new(&t).max_size(fit).alt_text(&s.heading));
            }
            None => {
                ui.weak(s.no_picture.unwrap_or(briefing::PICTURE_GONE));
            }
        }
        for l in &s.lines {
            ui.horizontal_wrapped(|ui| {
                let sort = egui::RichText::new(l.sort).size(10.5).strong();
                ui.label(if l.model { sort.color(WARN) } else { sort });
                ui.label(&l.words);
                if let Some(late) = &l.late {
                    ui.colored_label(WARN, late);
                }
            });
            if l.legend.is_empty() {
                continue;
            }
            ui.horizontal_wrapped(|ui| {
                for ([r, g, b], says) in &l.legend {
                    let (at, _) =
                        ui.allocate_exact_size(egui::vec2(12.0, 10.0), egui::Sense::hover());
                    let color = egui::Color32::from_rgb(*r, *g, *b);
                    ui.painter().rect_filled(at, 1.0, color);
                    ui.weak(says);
                }
                ui.weak(&l.units);
            });
        }
        if !s.note.is_empty() {
            ui.label(&s.note);
        }
    }

    /// Where the file goes. On Android it goes on to the share sheet, out of a folder that may
    /// share.
    #[cfg(not(target_arch = "wasm32"))]
    fn briefing_file(&mut self) -> Option<std::path::PathBuf> {
        #[cfg(test)]
        if let Some(to) = self.library.page.to.clone() {
            return Some(to);
        }
        let name = briefing::file_name(&self.settings.briefing);
        #[cfg(target_os = "android")]
        {
            let dir = crate::paths::cache_dir()?.join("case-exports");
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).ok()?;
            Some(dir.join(name))
        }
        #[cfg(not(target_os = "android"))]
        crate::dialog::save_path(&name, "html")
    }

    fn export_briefing(&mut self, ctx: &egui::Context) {
        let (d, scenes) = (self.settings.briefing.clone(), self.briefing_scenes());
        let now = Utc::now().timestamp();
        #[cfg(target_arch = "wasm32")]
        {
            let _ = ctx;
            let stop = std::sync::atomic::AtomicBool::new(false);
            let page = briefing::html(&d, &scenes, now, &pictures::get, &stop);
            let name = briefing::file_name(&d);
            let saved = page.map(|p| crate::dialog::save_bytes(&name, "html", p.as_bytes()));
            match saved {
                Ok(crate::dialog::Saved::Where(w)) => {
                    self.toast(ToastKind::Success, format!("Saved to {w}"))
                }
                Ok(crate::dialog::Saved::Cancelled) => {}
                Ok(crate::dialog::Saved::Failed(e)) | Err(e) => {
                    self.toast(ToastKind::Error, format!("Not saved: {e}"))
                }
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let Some(to) = self.briefing_file() else {
                return;
            };
            let (tx, rx) = std::sync::mpsc::channel();
            let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let (halt, ctx) = (stop.clone(), ctx.clone());
            self.spawner.spawn_blocking(move || {
                let page = briefing::html(&d, &scenes, now, &pictures::get, &halt);
                let done = page.and_then(|p| briefing::write(&to, p.as_bytes(), &halt));
                let _ = tx.send(done.map(|()| to));
                ctx.request_repaint();
            });
            self.library.page.job = Some(Job { stop, rx });
        }
    }

    /// Over the map after a snapshot is opened: what of it is back, and what is not.
    pub(crate) fn returned_strip(&mut self, ctx: &egui::Context) {
        // Not over what a full sheet leaves of the map.
        let small = self.chrome_rect.height() < 240.0;
        if self.mobile_chrome_hidden || self.obs_mode || self.library.open || small {
            return;
        }
        let tz = self.active_tz();
        let Some(r) = self.library.returned.as_ref() else {
            return;
        };
        let lines: Vec<String> = r
            .back
            .iter()
            .filter_map(|(f, b)| said(f, b, r.done, tz))
            .collect();
        let same = r.back.len() - lines.len();
        let head = if r.back.is_empty() {
            "Opening".to_string()
        } else if lines.is_empty() {
            "Everything is as it was saved".to_string()
        } else {
            format!("{same} of {} layers as saved", r.back.len())
        };
        let phone = crate::platform::phone_layout();
        // A desktop's panes have their product rows along the top.
        let (side, off) = if phone {
            let top = if self.phone_station() {
                chrome::PHONE_PILL_CLEAR
            } else {
                crate::ui::style::LANE_TOP_BANNER
            };
            (egui::Align2::CENTER_TOP, top + self.archive.bar_h)
        } else {
            (egui::Align2::CENTER_BOTTOM, -40.0)
        };
        let room = self.chrome_rect.width() - 20.0;
        let mut close = false;
        let area = egui::Area::new(egui::Id::new("returned_view"))
            .constrain_to(self.chrome_rect)
            .anchor(side, egui::vec2(0.0, off))
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(egui::Color32::from_rgb(20, 30, 44))
                    .stroke(egui::Stroke::new(1.0, egui::Color32::from_gray(110)))
                    .corner_radius(8.0)
                    .inner_margin(egui::Margin::symmetric(10, 4))
                    .show(ui, |ui| {
                        ui.set_width(room.min(620.0) - 22.0);
                        ui.horizontal(|ui| {
                            let side = if phone { 44.0 } else { 28.0 };
                            ui.vertical(|ui| {
                                ui.set_width((ui.available_width() - side - 10.0).max(80.0));
                                ui.spacing_mut().item_spacing.y = 1.0;
                                let name = format!("SNAPSHOT  {}", r.name);
                                let white = egui::Color32::WHITE;
                                let name = egui::RichText::new(name).strong().color(white);
                                ui.add(egui::Label::new(name).truncate());
                                let gray = egui::Color32::from_gray(225);
                                ui.label(egui::RichText::new(head).size(11.5).color(gray));
                                for l in r.also.iter().chain(&lines) {
                                    let words = egui::RichText::new(l).size(11.5).color(WARN);
                                    ui.add(egui::Label::new(words).wrap());
                                }
                            });
                            let x = egui::Button::new(ph::X).min_size(egui::vec2(side, side));
                            close = ui.add(x).named("Close the snapshot's note").clicked();
                        });
                    });
            });
        self.mobile_occlusion.push(area.response.rect);
        if close {
            self.library.returned = None;
        }
    }
}
