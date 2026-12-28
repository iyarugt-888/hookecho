//! What a snapshot holds, before it is opened and while it is: a row for each layer with where it
//! comes from, what came instead, and what to do about it. And the strip over the map.

use super::exact_replay::{records, Choice};
use super::*;
use crate::briefing;
use crate::library::{self, Back, Fact};
use crate::ui::a11y::Named as _;
use egui_phosphor::regular as ph;

const WARN: egui::Color32 = egui::Color32::from_rgb(255, 197, 92);

/// Pressed in the strip or the table.
enum Do {
    Exit,
    Return,
    Table,
    Quiet,
    Choose(usize, Choice),
    All(Choice),
    Again(usize),
}

/// Pressed before a snapshot is opened.
pub(super) enum Before {
    Open(bool),
    Back,
}

fn wrap(ui: &mut egui::Ui, words: impl Into<egui::RichText>) {
    ui.add(egui::Label::new(words.into()).wrap());
}

/// A record in words, with the pane where there are several.
fn words(f: &Fact, panes: usize, tz: Option<wxdata::tz::Tz>) -> String {
    match f.gap {
        Some(_) => briefing::named(f, panes, false),
        None => briefing::line(f, panes, tz, false).words,
    }
}

/// What a returned snapshot says of a layer that is not as it was.
fn said(f: &Fact, b: &Back, left: bool, done: bool, tz: Option<wxdata::tz::Tz>) -> Option<String> {
    let was = briefing::line(f, 1, tz, false).words;
    match b {
        Back::Same => None,
        Back::Missing | Back::Other(_) if !done => Some(format!("Loading: {was}")),
        Back::Missing => Some(format!("Not available now: {was}")),
        Back::Other(now) => {
            let of = |f: &Fact| {
                let time = f.to.or(f.time).map(|t| briefing::stamp(t, tz, false));
                let run = f
                    .run
                    .map(|t| format!("run of {}, ", briefing::stamp(t, None, true)));
                run.unwrap_or_default() + &time.unwrap_or_default()
            };
            let (what, now, was) = (&f.what, of(now), of(f));
            let on = if left { "left off" } else { "not as saved" };
            Some(format!("{what}: {on}. The nearest is {now}, not {was}"))
        }
    }
}

impl HookEchoApp {
    /// What opening snapshot `id` will bring back, and from where.
    pub(super) fn before_open(&self, ui: &mut egui::Ui, id: &str) -> Option<Before> {
        let mut press = None;
        let ws = library::find(&self.settings.workspaces, id)?;
        let s = ws.card()?.snapshot?;
        let site = ws.panes.get(ws.active).and_then(|p| p.site.as_deref());
        let tz = self.settings.tz_for(site);
        ui.add(egui::Label::new(egui::RichText::new(&ws.name).strong().size(15.0)).wrap());
        let t = DateTime::from_timestamp(s.time, 0).unwrap_or_default();
        let live = if s.live {
            "live when saved"
        } else {
            "a recorded event"
        };
        wrap(
            ui,
            format!("{}, {live}", crate::archive_events::stamp(t, tz)),
        );
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            if ui.button("Open exactly").clicked() {
                press = Some(Before::Open(true));
            }
            if ui.button("Fill in the nearest").clicked() {
                press = Some(Before::Open(false));
            }
            if ui.button("Back").clicked() {
                press = Some(Before::Back);
            }
        });
        ui.weak(
            "Exactly leaves off what cannot be had as it was saved, and tells you what is nearest. \
             Your own screen comes back when you exit.",
        );
        let facts = records(&s, ws);
        if s.version < library::VERSION {
            ui.colored_label(
                WARN,
                "Saved by an older HookEcho. Some of its layers have no time of their own.",
            );
        }
        for f in &facts {
            ui.separator();
            wrap(ui, words(f, ws.panes.len(), tz));
            let (there, from) = self.where_from(f, &s);
            let from = egui::RichText::new(from).size(11.5);
            wrap(ui, if there { from.weak() } else { from.color(WARN) });
        }
        press
    }

    /// The open snapshot, layer by layer.
    pub(super) fn layers_tab(&mut self, ui: &mut egui::Ui) {
        let tz = self.active_tz();
        let panes = self.views.len();
        let Some(r) = self.library.returned.as_ref() else {
            ui.weak("No snapshot is open.");
            return;
        };
        let mut press = None;
        ui.add(egui::Label::new(egui::RichText::new(&r.name).strong().size(15.0)).wrap());
        ui.horizontal_wrapped(|ui| {
            if r.moved && ui.button("Back to its moment").clicked() {
                press = Some(Do::Return);
            }
            if !r.moved && ui.button("All exactly").clicked() {
                press = Some(Do::All(Choice::Exact));
            }
            if !r.moved && ui.button("Fill in the nearest").clicked() {
                press = Some(Do::All(Choice::Nearest));
            }
            if ui.button("Exit the snapshot").clicked() {
                press = Some(Do::Exit);
            }
        });
        if r.moved {
            ui.colored_label(
                WARN,
                "The clock was moved off this snapshot. Its layers follow the clock now.",
            );
        }
        for (i, (f, b)) in r.back.iter().enumerate() {
            ui.separator();
            ui.push_id(("layer", i), |ui| {
                wrap(ui, words(f, panes, tz));
                let choice = r.choices[i];
                let mut say = |color: Option<egui::Color32>, words: String| {
                    let words = egui::RichText::new(words).size(11.5);
                    wrap(
                        ui,
                        match color {
                            Some(c) => words.color(c),
                            None => words.weak(),
                        },
                    );
                };
                let missing = matches!(b, Back::Missing) && f.gap.is_none();
                match (f.gap.as_ref(), choice, b) {
                    (Some(gap), ..) => say(Some(WARN), format!("Not on the map. {gap}")),
                    (_, Choice::Off, _) => say(None, "Off, as you asked.".into()),
                    (_, _, Back::Same) => say(None, "As it was saved.".into()),
                    (_, _, Back::Other(now)) => {
                        let on = if choice == Choice::Nearest {
                            "On the map"
                        } else {
                            "Left off"
                        };
                        let now = briefing::line(now, 1, tz, false).words;
                        say(Some(WARN), format!("{on}. The nearest there is: {now}"));
                    }
                    (_, _, Back::Missing) if !r.done => say(None, "Loading\u{2026}".into()),
                    (_, _, Back::Missing) => {
                        let why = self.why_not(f).unwrap_or_else(|| "It did not come.".into());
                        say(Some(WARN), format!("Not on the map. {why}"));
                    }
                }
                for n in &r.notes[i] {
                    say(Some(WARN), n.clone());
                }
                if f.gap.is_some() {
                    return;
                }
                ui.horizontal_wrapped(|ui| {
                    let copied = f.kept.is_some();
                    for (to, word) in [
                        (Choice::Exact, if copied { "On" } else { "Exact" }),
                        (Choice::Nearest, "Nearest"),
                        (Choice::Off, "Off"),
                    ] {
                        if copied && to == Choice::Nearest {
                            continue; // a copy is only ever itself
                        }
                        let on = choice == to
                            || (copied && to == Choice::Exact && choice != Choice::Off);
                        let name = format!("{word}: {}", f.what);
                        let b = ui.selectable_label(on, word).named_toggle(&name, on);
                        if b.clicked() {
                            press = Some(Do::Choose(i, to));
                        }
                    }
                    if missing && r.done && !copied {
                        let b = ui
                            .button("Try again")
                            .named(&format!("Try again: {}", f.what));
                        if b.clicked() {
                            press = Some(Do::Again(i));
                        }
                    }
                });
            });
        }
        self.do_replay(press, ui.ctx().clone());
    }

    fn do_replay(&mut self, press: Option<Do>, ctx: egui::Context) {
        let Some(r) = self.library.returned.as_mut() else {
            return;
        };
        match press {
            None => {}
            Some(Do::Exit) => {
                self.library.open = false;
                self.leave_snapshot(&ctx);
            }
            Some(Do::Return) => {
                let id = r.id.clone();
                self.open_view(&id, &ctx);
            }
            Some(Do::Table) => self.open_layers(),
            Some(Do::Quiet) => r.quiet = !r.quiet,
            Some(Do::Choose(i, c)) => self.choose(i, c),
            Some(Do::All(c)) => (0..r.choices.len()).for_each(|i| self.choose(i, c)),
            Some(Do::Again(i)) => self.try_again(i),
        }
    }

    /// Over the map while a snapshot is open: what of it is back, and what is not.
    pub(crate) fn returned_strip(&mut self, ctx: &egui::Context) {
        // Not over what a full sheet leaves of the map.
        let small = self.chrome_rect.height() < 240.0;
        self.library.strip_h = 0.0;
        if self.mobile_chrome_hidden || self.obs_mode || self.library.drawn || small {
            return;
        }
        let tz = self.active_tz();
        let Some(r) = self.library.returned.as_ref() else {
            return;
        };
        let on = r.back.iter().enumerate();
        let on = on.filter(|(i, b)| b.0.gap.is_none() && r.choices[*i] != Choice::Off);
        let on: Vec<_> = on
            .map(|(i, b)| (b, r.choices[i] == Choice::Exact))
            .collect();
        let lines: Vec<String> = on
            .iter()
            .filter_map(|((f, b), left)| said(f, b, *left, r.done, tz))
            .collect();
        let same = on.len() - lines.len();
        let left = r.back.iter().filter(|b| b.0.gap.is_some()).count();
        let mut head = if r.moved {
            "The clock was moved off it".to_string()
        } else if r.back.is_empty() {
            "Opening".to_string()
        } else if lines.is_empty() && left == 0 {
            "Everything is as it was saved".to_string()
        } else {
            format!("{same} of {} layers as saved", on.len())
        };
        if left > 0 && !r.moved {
            head += &format!(", {left} not recorded or left off");
        }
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
        // More than a few would cover the map: the rest are in the table.
        let most = if phone { 2 } else { 4 };
        let mut press = None;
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
                        let side = if phone { 44.0 } else { 28.0 };
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.set_width((ui.available_width() - side - 10.0).max(80.0));
                                ui.spacing_mut().item_spacing.y = 1.0;
                                let name = format!("SNAPSHOT  {}", r.name);
                                let white = egui::Color32::WHITE;
                                let name = egui::RichText::new(name).strong().color(white);
                                ui.add(egui::Label::new(name).truncate());
                                let gray = egui::Color32::from_gray(225);
                                ui.label(egui::RichText::new(head).size(11.5).color(gray));
                                if r.quiet || r.moved {
                                    return;
                                }
                                for l in r.also.iter().chain(lines.iter().take(most)) {
                                    let words = egui::RichText::new(l).size(11.5).color(WARN);
                                    ui.add(egui::Label::new(words).wrap());
                                }
                                if lines.len() > most {
                                    let more = format!("And {} more.", lines.len() - most);
                                    let more = egui::RichText::new(more).size(11.5).color(WARN);
                                    ui.label(more);
                                }
                            });
                            let (icon, name) = match r.quiet {
                                true => (ph::CARET_DOWN, "Open the snapshot's note"),
                                false => (ph::X, "Close the snapshot's note"),
                            };
                            let x = egui::Button::new(icon).min_size(egui::vec2(side, side));
                            if ui.add(x).named(name).clicked() {
                                press = Some(Do::Quiet);
                            }
                        });
                        if r.quiet {
                            return;
                        }
                        ui.horizontal(|ui| {
                            ui.spacing_mut().interact_size.y = side;
                            if r.moved && ui.button("Back to its moment").clicked() {
                                press = Some(Do::Return);
                            }
                            if ui.button("Its layers").clicked() {
                                press = Some(Do::Table);
                            }
                            if ui.button("Exit").named("Exit the snapshot").clicked() {
                                press = Some(Do::Exit);
                            }
                        });
                    });
            });
        if phone {
            self.library.strip_h = area.response.rect.height() + 6.0;
        }
        self.mobile_occlusion.push(area.response.rect);
        self.do_replay(press, ctx.clone());
    }
}
