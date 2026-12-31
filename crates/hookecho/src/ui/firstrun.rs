//! First run: one card, one decision — which radar you open to — and a way to skip making it.
//!
//! This replaces a four-card setup wizard that asked for a site, a basemap, a theme, keys, alert
//! sounds and saved locations before showing a single pixel of weather. Everything on those other
//! cards is a preference with a good default and a home in Settings; none of it is worth standing
//! between someone and the radar. Teaching the chrome is the tour's job ([`crate::ui::tour`]).
//!
//! The fast path is not this card at all: if a position source answers, the nearest site is picked
//! and the card closes itself. The list is what's left for everyone whose machine has no idea
//! where it is — which, on a desktop without gpsd, is most of them.

use crate::settings::Settings;

/// What the card hands back once the user is done with it.
pub struct Finish {
    /// The chosen home site, to load and fly to.
    pub site: String,
    pub take_tour: bool,
    /// The shipped arrangement to open, by its name in `workspace::starters`. None leaves the panes
    /// as they are. It is only ever opened: the saved workspaces are not touched.
    pub arrange: Option<&'static str>,
    /// The site was picked from a position fix rather than chosen. The caller says so in a toast,
    /// because a radar the user never selected should explain itself.
    pub located: bool,
}

/// The panes to begin with.
#[derive(Clone, Copy, PartialEq, Default)]
enum Begin {
    /// What is open now: for someone who has been here before.
    Keep,
    #[default]
    Explore,
    Chase,
    Analyze,
}

impl Begin {
    fn words(self) -> (&'static str, &'static str) {
        match self {
            Begin::Keep => ("Keep mine", "Your panes stay as they are"),
            Begin::Explore => ("Explore", "One map: rain and warnings around you"),
            Begin::Chase => ("Chase", "Rain beside rotation, moving together"),
            Begin::Analyze => ("Analyze", "One storm at four heights"),
        }
    }

    /// The workspace that opens it.
    fn starter(self) -> Option<&'static str> {
        match self {
            Begin::Keep => None,
            Begin::Explore => Some("Explore"),
            Begin::Chase => Some("Chase"),
            Begin::Analyze => Some("Analysis"),
        }
    }
}

/// How long to look for a position before saying that there is none. The search goes on after it.
const PATIENCE_S: f64 = 12.0;

#[derive(Default)]
pub struct FirstRun {
    pub open: bool,
    /// Not drawn yet: the frame that sets the choices up and takes the keyboard.
    fresh: bool,
    /// Bring the chosen radar into view. The frame after `fresh`: the list has no size before it.
    reveal: bool,
    /// The radar picked here, saved only when the card is finished.
    site: Option<String>,
    begin: Begin,
    /// When a position was asked for, by the interface's clock.
    asked: f64,
    filter: String,
    /// Live position source, once asked for. Dropped when the card closes: this is a one-shot
    /// lookup, not chase mode, and chase mode starts its own.
    rx: Option<crate::gps::Reports>,
    /// A source was asked for and said no (no gpsd, no permission). Stops the button from looking
    /// like it does nothing.
    refused: bool,
}

impl FirstRun {
    pub fn start(&mut self) {
        self.open = true;
        self.fresh = true;
        self.site = None;
        self.filter.clear();
        self.rx = None;
        self.refused = false;
    }

    /// Ask the platform where we are. The same sources chase mode uses — Android polls the system
    /// LocationManager over JNI, desktop streams from a local gpsd, the web watches the browser's
    /// own Geolocation.
    fn locate(&mut self, now: f64) {
        self.asked = now;
        self.rx = if cfg!(target_os = "android") {
            crate::platform::start_location()
        } else {
            crate::gps::spawn()
        };
        self.refused = self.rx.is_none();
    }

    /// The nearest site to the first fix that arrives, if one has.
    fn fix_site(&mut self) -> Option<String> {
        use crate::gps::Report;
        use std::sync::mpsc::TryRecvError;
        match self.rx.as_ref()?.try_recv() {
            Ok(Report::Fix(f)) => crate::geo::nearest_site_id(f.lon, f.lat),
            Err(TryRecvError::Empty) => None,
            // The answer was no, or the source went away: nothing will come.
            Ok(Report::Denied | Report::Lost) | Err(TryRecvError::Disconnected) => {
                self.rx = None;
                self.refused = true;
                None
            }
        }
    }
}

/// Show the card. `Some` once there's a site to open — the caller marks `setup_done`, saves, flies
/// there, and starts the tour if it was asked for.
pub fn show(ctx: &egui::Context, fr: &mut FirstRun, settings: &mut Settings) -> Option<Finish> {
    if !fr.open {
        return None;
    }
    // A fix ends the card wherever the user is in it: they asked for the nearest radar, and this
    // is the whole of the ten-second start.
    if let Some(site) = fr.fix_site() {
        settings.default_site = site.clone();
        fr.open = false;
        fr.rx = None;
        return Some(Finish {
            site,
            take_tour: false,
            arrange: None,
            located: true,
        });
    }
    let phone = crate::platform::phone_layout();
    let reveal = std::mem::take(&mut fr.reveal);
    let fresh = std::mem::take(&mut fr.fresh);
    if fresh {
        fr.reveal = true;
        ctx.request_repaint();
        fr.begin = if settings.setup_done {
            Begin::Keep
        } else {
            Begin::Explore
        };
    }
    let picked = fr
        .site
        .clone()
        .unwrap_or_else(|| settings.default_site.clone());

    let mut finished = None;
    let mut open = true;
    crate::ui::phone_surface(ctx, egui::Window::new("Welcome to HookEcho"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.set_width(420.0_f32.min(ctx.content_rect().width() - 40.0));
            ui.label("Which radar should this open to? Everything else has a sensible default and lives in Settings.");
            ui.add_space(8.0);

            ui.horizontal(|ui| {
                if fr.rx.is_some() {
                    // getLastKnownLocation is null until the first fix lands, and gpsd can take a
                    // few seconds to see a satellite. Say so rather than look stuck.
                    ui.spinner();
                    if ctx.input(|i| i.time) - fr.asked < PATIENCE_S {
                        ui.weak("Finding the nearest radar\u{2026}");
                    } else {
                        ui.weak("No position yet. Pick a radar below; this keeps looking.");
                    }
                    ctx.request_repaint_after(std::time::Duration::from_millis(250));
                } else if ui
                    .button(format!(
                        "{} Use my location",
                        egui_phosphor::regular::CROSSHAIR
                    ))
                    .on_hover_text(if cfg!(any(target_os = "android", target_arch = "wasm32")) {
                        "Asks for the location permission, picks the nearest radar, and gets out of the way"
                    } else {
                        "Reads a local gpsd on :2947 and picks the nearest radar"
                    })
                    .clicked()
                {
                    fr.locate(ctx.input(|i| i.time));
                }
            });
            if fr.refused {
                ui.small(if cfg!(any(target_os = "android", target_arch = "wasm32")) {
                    "No position yet \u{2014} pick a radar below instead."
                } else {
                    "No gpsd on this machine \u{2014} pick a radar below instead."
                });
            }

            ui.add_space(8.0);
            let field = ui.add(
                egui::TextEdit::singleline(&mut fr.filter)
                    .hint_text("Search by ID, city, or state\u{2026}")
                    .desired_width(f32::INFINITY),
            );
            // Ready to type, except where that would raise a keyboard over the card.
            if fresh && !phone {
                field.request_focus();
            }
            let entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let mut first = None;
            let needle = fr.filter.to_ascii_uppercase();
            egui::ScrollArea::vertical()
                .max_height((ctx.content_rect().height() - 330.0).clamp(80.0, 220.0))
                .show(ui, |ui| {
                    for s in wxdata::sites::sites() {
                        if !needle.is_empty()
                            && !s.id.to_ascii_uppercase().contains(&needle)
                            && !s.city.to_ascii_uppercase().contains(&needle)
                            && !s.state.to_ascii_uppercase().contains(&needle)
                        {
                            continue;
                        }
                        let label = format!("{}  \u{2014}  {}, {}", s.id, s.city, s.state);
                        first.get_or_insert(s.id);
                        let on = picked == s.id;
                        let row = ui.selectable_label(on, label);
                        if on && reveal {
                            row.scroll_to_me(Some(egui::Align::Center));
                        }
                        if row.clicked() {
                            fr.site = Some(s.id.to_string());
                        }
                    }
                });

            // Enter takes the best match, then waits on the button: a second Enter goes.
            let entered = entered && !needle.is_empty();
            if let Some(id) = first.filter(|_| entered) {
                fr.site = Some(id.to_string());
            }

            // A phone shows one pane at a time, so there is nothing to arrange.
            if !phone {
                ui.add_space(8.0);
                ui.label("Start with");
                ui.horizontal_wrapped(|ui| {
                    let mut all = vec![Begin::Explore, Begin::Chase, Begin::Analyze];
                    if settings.setup_done {
                        all.insert(0, Begin::Keep);
                    }
                    for b in all {
                        ui.selectable_value(&mut fr.begin, b, b.words().0);
                    }
                });
                ui.weak(fr.begin.words().1);
            }

            ui.add_space(8.0);
            ui.separator();
            let place = wxdata::sites::site_by_id(&picked)
                .map(|s| format!("Opens to {}, {}, {}", s.id, s.city, s.state));
            ui.label(place.unwrap_or_else(|| format!("Opens to {picked}")));
            ui.horizontal(|ui| {
                let go = ui.button("Show me the radar");
                if entered && first.is_some() {
                    go.request_focus();
                }
                if go.clicked() {
                    finished = Some(false);
                }
                if ui
                    .button("\u{2026}with the 60-second tour")
                    .on_hover_text("Four stops on the live map: the timeline, the products, where everything lives, and how to read a storm")
                    .clicked()
                {
                    finished = Some(true);
                }
            });
            if !phone {
                ui.weak("Ctrl+K searches everything. ? shows the keyboard shortcuts.");
            }
        });

    let finished = finished.map(|take_tour| {
        if let Some(site) = fr.site.take() {
            settings.default_site = site;
        }
        // A new window is already one map on the default layers.
        let as_is = phone || (!settings.setup_done && fr.begin == Begin::Explore);
        Finish {
            site: settings.default_site.clone(),
            take_tour,
            arrange: fr.begin.starter().filter(|_| !as_is),
            located: false,
        }
    });
    if finished.is_some() || !open {
        fr.open = false;
        fr.rx = None;
    }
    finished
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fix_picks_the_nearest_site_and_closes() {
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(crate::gps::Report::Fix(crate::gps::Fix {
            lon: -97.5, // Oklahoma City, right by KTLX
            lat: 35.47,
            at: 0,
        }))
        .unwrap();
        let mut fr = FirstRun {
            open: true,
            rx: Some(rx),
            ..Default::default()
        };
        let ctx = egui::Context::default();
        let mut settings = Settings::default();
        // No frame needed: the fix short-circuits `show` before anything is drawn.
        let out = show(&ctx, &mut fr, &mut settings).expect("a fix finishes the card");
        assert_eq!(out.site, "KTLX");
        assert!(out.located && !out.take_tour);
        assert!(!fr.open);
        assert_eq!(settings.default_site, "KTLX");
    }

    #[test]
    fn a_refused_position_stops_looking_and_leaves_the_list() {
        use crate::gps::Report;
        // The last is a source that went away without a word.
        for said in [Some(Report::Denied), Some(Report::Lost), None] {
            let (tx, rx) = std::sync::mpsc::channel();
            if let Some(r) = said {
                tx.send(r).unwrap();
            }
            drop(tx);
            let mut fr = FirstRun {
                open: true,
                rx: Some(rx),
                ..Default::default()
            };
            let mut settings = Settings::default();
            let ctx = egui::Context::default();
            ctx.begin_pass(Default::default());
            assert!(show(&ctx, &mut fr, &mut settings).is_none());
            let _ = ctx.end_pass();
            assert!(fr.open && fr.refused && fr.rx.is_none(), "{said:?}");
        }
    }

    #[test]
    fn every_choice_names_a_shipped_workspace() {
        let names: Vec<String> = crate::workspace::starters()
            .into_iter()
            .map(|w| w.name)
            .collect();
        for b in [Begin::Explore, Begin::Chase, Begin::Analyze] {
            assert!(names.iter().any(|n| Some(n.as_str()) == b.starter()));
        }
        assert_eq!(Begin::Keep.starter(), None);
    }

    #[test]
    fn no_fix_leaves_the_card_up() {
        let mut fr = FirstRun {
            open: true,
            ..Default::default()
        };
        let mut settings = Settings::default();
        let ctx = egui::Context::default();
        ctx.begin_pass(Default::default());
        assert!(show(&ctx, &mut fr, &mut settings).is_none());
        let _ = ctx.end_pass();
        assert!(fr.open, "nothing was chosen, so the card stays");
    }
}
