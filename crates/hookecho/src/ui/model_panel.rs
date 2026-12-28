//! The model browser's controls: pick a model, then a product it publishes, then scrub its lead.
//!
//! One panel serves every surface that offers it (layer options today), so a model behaves the
//! same wherever it is chosen. It only reads what it is handed and reports intent as
//! [`PaletteAction`]s; the app owns the state and applies them.

use crate::app::{CompareInput, CompareState, FieldState, PaletteAction, RunView};
use crate::model_browser::{format_lead, BModel, Product, Selection};
use crate::render::FieldLayer as FL;
use crate::ui::a11y::Named as _;
use crate::ui::layer_options::UiActions;
use chrono::{DateTime, Utc};
use std::collections::{HashMap, HashSet};
use wxdata::field::DataStamp;

/// What the panel needs to draw itself.
pub struct Input {
    pub sel: Selection,
    /// The current lead in minutes.
    pub lead_min: u16,
    /// Stamp of the layer the selection draws, once it has arrived.
    pub stamp: Option<DataStamp>,
    /// The run chosen, or `None` for the newest that has posted.
    pub run: Option<DateTime<Utc>>,
    /// The runs on offer for this model, newest first.
    pub runs: Vec<DateTime<Utc>>,
    /// How far this model (this run) can be scrubbed, and in what steps.
    pub range: crate::model_browser::LeadRange,
    /// This run beside another (`app::run_compare`).
    pub(crate) compare: crate::app::CompareInput,
    /// The model's runs in order, and how much of each is published.
    pub(crate) strip: crate::app::RunStrip,
    pub beside: Beside,
    /// The two times of the scan beside it.
    pub(crate) beside_words: Option<String>,
}

/// "3 min ago", "2 h ago" — coarse on purpose; a forecast's age is not a to-the-second matter.
pub fn ago(from: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let secs = (now - from).num_seconds();
    if secs < 90 {
        "just now".into()
    } else if secs < 90 * 60 {
        format!("{} min ago", (secs + 30) / 60)
    } else {
        format!("{:.1} h ago", secs as f64 / 3600.0)
    }
}

/// The one-line provenance under the slider: which run, what it is valid for, how fresh.
pub fn status_line(
    stamp: &DataStamp,
    lead_min: u16,
    tz: Option<wxdata::tz::Tz>,
    now: DateTime<Utc>,
) -> String {
    let valid = crate::timefmt::fmt_date_clock(stamp.valid_time, tz);
    let run = stamp
        .run_time
        .map(|r| format!("{} run", r.format("%d %HZ")))
        .unwrap_or_else(|| "run unknown".into());
    let analysis = if lead_min == 0 { " · analysis" } else { "" };
    format!(
        "{run} · valid {valid}{analysis} · fetched {}",
        ago(stamp.received_time, now)
    )
}

/// The run on the map beside another at the same valid time: turn between the two, or see the one
/// minus the other. What cannot be compared says why, with the way back beside it.
fn compare_ui(
    ui: &mut egui::Ui,
    sel: Selection,
    input: &CompareInput,
    strip: &crate::app::RunStrip,
    compact: bool,
    tz: Option<wxdata::tz::Tz>,
    actions: &mut UiActions,
) {
    if !sel.model.has_lead() {
        return;
    }
    let tall = if compact { 48.0 } else { 22.0 };
    let button = |ui: &mut egui::Ui, text: String| {
        ui.add(egui::Button::new(text).min_size(egui::vec2(tall, tall)))
    };
    if let Some(why) = input.why_not {
        ui.weak(format!("Compare runs: {why}"));
        return;
    }
    // What the listings say a run does not have.
    let lacking = |run| strip.row(run).and_then(|row| row.refused());
    let menu = |ui: &mut egui::Ui, text: String, actions: &mut UiActions| {
        ui.spacing_mut().interact_size.y = tall;
        egui::ComboBox::from_id_salt("model_run_compare")
            .selected_text(text)
            .width((ui.available_width() - 8.0).clamp(100.0, 200.0))
            .show_ui(ui, |ui| {
                for (run, lead) in &input.choices {
                    let name = run.format("%HZ %a %d %b");
                    let why = lead.as_ref().err().cloned().or_else(|| lacking(*run));
                    let text = match (lead, &why) {
                        (Ok(lead), None) => format!("{name} · {}", format_lead(*lead)),
                        (_, why) => format!("{name} · {}", why.as_deref().unwrap_or_default()),
                    };
                    let on = input.on.as_ref().is_some_and(|(c, ..)| c.other == *run);
                    if ui
                        .add_enabled(why.is_none(), egui::Button::selectable(on, text))
                        .clicked()
                    {
                        actions.palette = Some(PaletteAction::CompareRun(Some(run.timestamp())));
                    }
                }
            })
            .response
            .named("Run to compare with");
    };
    let Some((c, pair, state)) = &input.on else {
        if let Some(reference) = strip.reference {
            ui.label(format!(
                "Reference: {}. Pick another run above to compare with it.",
                reference.format("%HZ %a %-d %b")
            ));
            if button(ui, "Unpin".into())
                .named("Unpin the reference run")
                .clicked()
            {
                actions.palette = Some(PaletteAction::CompareRun(None));
            }
            return;
        }
        ui.horizontal(|ui| {
            let near = input
                .choices
                .iter()
                .find(|(run, lead)| lead.is_ok() && lacking(*run).is_none());
            match near {
                Some((run, _)) => {
                    if button(ui, format!("Compare with {}", run.format("%HZ")))
                        .on_hover_text("The nearest other run, at this same valid time")
                        .clicked()
                    {
                        actions.palette = Some(PaletteAction::CompareRun(Some(run.timestamp())));
                    }
                }
                None => {
                    ui.weak("No other run reaches this time.");
                }
            }
            menu(ui, "Other run".into(), actions);
        });
        if let Some(run) = strip.run {
            if button(ui, format!("Pin {} as reference", run.format("%HZ")))
                .on_hover_text("Then pick any other run to see the two beside each other")
                .clicked()
            {
                actions.palette = Some(PaletteAction::PinRun(run.timestamp()));
            }
        }
        return;
    };
    let (a, b) = pair.names();
    ui.horizontal_wrapped(|ui| {
        if button(ui, "A / B".into())
            .named(&format!("Flip between the {a} and the {b} run"))
            .clicked()
        {
            actions.palette = Some(PaletteAction::FlipRun);
        }
        for (view, text, name) in [
            (RunView::Selected, a.clone(), format!("Show the {a} run")),
            (RunView::Other, b.clone(), format!("Show the {b} run")),
            (
                RunView::Difference,
                "Difference".into(),
                format!("Show {a} minus {b}"),
            ),
        ] {
            if ui
                .add(
                    egui::Button::selectable(c.view == view, text).min_size(egui::vec2(tall, tall)),
                )
                .named(&name)
                .clicked()
            {
                actions.palette = Some(PaletteAction::ShowRun(view));
            }
        }
        if button(ui, "End comparison".into())
            .named(&format!("Stop comparing, back to the {a} run"))
            .clicked()
        {
            actions.palette = Some(PaletteAction::CompareRun(None));
        }
    });
    ui.horizontal(|ui| {
        ui.weak(format!("{a} beside"));
        menu(ui, b.clone(), actions);
    });
    let lead = |run| match pair.lead_of(run) {
        Ok(lead) => format_lead(lead),
        Err(why) => why,
    };
    ui.weak(format!(
        "Both valid {} · {a} {} · {b} {}",
        crate::timefmt::fmt_date_clock(pair.valid(), tz),
        lead(pair.run),
        lead(pair.other),
    ));
    match (state, c.view) {
        (CompareState::Unavailable(why), view) => {
            let what = match view {
                RunView::Difference => "No comparison",
                _ => "Nothing to show",
            };
            ui.colored_label(
                egui::Color32::from_rgb(255, 150, 110),
                format!("{what}. {why}"),
            );
            if view != RunView::Selected && button(ui, format!("Back to {a}")).clicked() {
                actions.palette = Some(PaletteAction::ShowRun(RunView::Selected));
            }
        }
        (CompareState::Loading, _) => {
            ui.weak("Loading…");
        }
        (CompareState::Ready, RunView::Difference) => {
            let (unit, range) = input.scale;
            ui.weak(format!(
                "Red: higher in {a}. Blue: higher in {b}. Full colour at {range:.0} {unit}."
            ));
        }
        (CompareState::Ready, _) => {}
    }
}

/// What the radar saw at the time this forecast is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Beside {
    /// Not a time the radar can have seen, or no radar.
    #[default]
    None,
    /// The panes are already in use for something else.
    Busy,
    Offer(DateTime<Utc>),
    /// The pane is open, at this forecast's time (`None`) or still at another.
    Open(Option<DateTime<Utc>>),
}

pub(crate) fn beside_ui(
    ui: &mut egui::Ui,
    beside: Beside,
    words: Option<&str>,
    compact: bool,
    tz: Option<wxdata::tz::Tz>,
    actions: &mut UiActions,
) {
    let clock = |t| crate::timefmt::fmt_clock(t, tz, false);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().interact_size.y = if compact { 48.0 } else { 22.0 };
        let mut offer = |ui: &mut egui::Ui, text: String, at: DateTime<Utc>| {
            if ui
                .button(text)
                .on_hover_text("What the radar saw at the time this forecast is for")
                .clicked()
            {
                actions.palette = Some(PaletteAction::ScanBeside(Some(at.timestamp())));
            }
        };
        match beside {
            Beside::None => {}
            Beside::Busy => {
                ui.weak("Show one pane to put the radar of this hour beside the forecast.");
            }
            Beside::Offer(at) => offer(ui, format!("Radar at {} beside it", clock(at)), at),
            Beside::Open(to) => {
                if let Some(at) = to {
                    offer(ui, format!("Radar to {}", clock(at)), at);
                }
                if ui.button("Close the radar beside it").clicked() {
                    actions.palette = Some(PaletteAction::ScanBeside(None));
                }
            }
        }
    });
    if let Some(words) = words {
        ui.add(egui::Label::new(egui::RichText::new(words).small().weak()).wrap());
    }
}

#[allow(clippy::too_many_arguments)] // one flat call per frame, like layer_options::show
pub(crate) fn show(
    ui: &mut egui::Ui,
    input: &Input,
    compact: bool,
    on: &HashSet<FL>,
    tz: Option<wxdata::tz::Tz>,
    env_cape_ml: &mut bool,
    env_srh_km: &mut u8,
    fields: &mut HashMap<FL, FieldState>,
    actions: &mut UiActions,
) -> bool {
    let Input {
        sel,
        lead_min,
        stamp,
        run,
        runs,
        range,
        compare,
        strip,
        beside,
        beside_words,
    } = input;
    let range = *range;
    let mut changed = false;
    let showing = on.contains(&sel.layer());

    if compact {
        // Leave the run picker visible even when a model has dozens of fields.
        ui.horizontal(|ui| {
            ui.spacing_mut().interact_size.y = 48.0;
            let width = (ui.available_width() - ui.spacing().item_spacing.x) * 0.5;
            egui::ComboBox::from_id_salt("phone_model")
                .width(width)
                .truncate()
                .selected_text(sel.model.label())
                .show_ui(ui, |ui| {
                    for family in crate::model_browser::Family::ALL {
                        ui.weak(family.label());
                        for m in BModel::ALL.into_iter().filter(|m| m.family() == family) {
                            let why = m.unreadable_here();
                            if ui
                                .add_enabled(
                                    why.is_none(),
                                    egui::Button::selectable(sel.model == m, m.label()),
                                )
                                .on_hover_text(m.blurb())
                                .on_disabled_hover_text(why.unwrap_or_default())
                                .clicked()
                            {
                                actions.palette = Some(PaletteAction::SetModel(m));
                                ui.close();
                            }
                        }
                    }
                });
            egui::ComboBox::from_id_salt("phone_model_product")
                .width(width)
                .truncate()
                .selected_text(sel.product.label())
                .show_ui(ui, |ui| {
                    for p in sel.model.products() {
                        let label = if on.contains(&p.layer()) {
                            format!("● {}", p.label())
                        } else {
                            p.label().to_string()
                        };
                        if ui
                            .selectable_label(sel.product == *p, label)
                            .on_hover_text(p.blurb())
                            .clicked()
                        {
                            actions.palette = Some(PaletteAction::SetModelProduct(*p));
                            ui.close();
                        }
                    }
                });
        });
    } else {
        // Models, regional first: those are the ones worth reading a storm from.
        for family in crate::model_browser::Family::ALL {
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(family.label()).small().weak());
                for m in BModel::ALL.into_iter().filter(|m| m.family() == family) {
                    let why = m.unreadable_here();
                    if ui
                        .add_enabled(
                            why.is_none(),
                            egui::Button::selectable(sel.model == m, m.label()),
                        )
                        .on_hover_text(m.blurb())
                        .on_disabled_hover_text(why.unwrap_or_default())
                        .clicked()
                    {
                        actions.palette = Some(PaletteAction::SetModel(m));
                    }
                }
            });
        }
        ui.add_space(2.0);

        // Products this model publishes. A dot marks the ones already on the map.
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new("Show").small().weak());
            for p in sel.model.products() {
                let drawn = on.contains(&p.layer());
                let text = if drawn {
                    format!("● {}", p.label())
                } else {
                    p.label().to_string()
                };
                if ui
                    .selectable_label(sel.product == *p, text)
                    .on_hover_text(p.blurb())
                    .clicked()
                {
                    actions.palette = Some(PaletteAction::SetModelProduct(*p));
                }
            }
        });
    }

    crate::ui::run_strip::show(ui, strip, *sel, compact, tz, actions);
    compare_ui(ui, *sel, compare, strip, compact, tz, actions);
    beside_ui(ui, *beside, beside_words.as_deref(), compact, tz, actions);

    // Which cycle of the model to read. "Latest" walks back to the newest one that has posted;
    // naming a run pins it, so two people looking at "the 12Z HRRR" see the same thing.
    ui.horizontal(|ui| {
        if compact {
            ui.spacing_mut().interact_size.y = 48.0;
        }
        ui.label(if sel.model.has_lead() { "Run" } else { "Hour" });
        let current = match run {
            Some(r) => sel.model.run_label(*r),
            None => "Latest".to_string(),
        };
        egui::ComboBox::from_id_salt("model_run")
            .selected_text(current)
            // Fits a phone: the label takes what is left after the word "Run" and its gap.
            .width((ui.available_width() - 8.0).clamp(120.0, 260.0))
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(run.is_none(), "Latest available")
                    .on_hover_text("The newest run that has finished posting")
                    .clicked()
                {
                    actions.palette = Some(PaletteAction::SetModelRun(None));
                }
                for r in runs {
                    if ui
                        .selectable_label(*run == Some(*r), sel.model.run_label(*r))
                        .clicked()
                    {
                        actions.palette = Some(PaletteAction::SetModelRun(Some(r.timestamp())));
                    }
                }
                // Any past run, by date: the model's cycle at or before it.
                ui.separator();
                let id = egui::Id::new("model_run_date");
                let mut text: String = ui.data(|d| d.get_temp(id)).unwrap_or_default();
                ui.horizontal(|ui| {
                    ui.label("Archive run");
                    let edit = ui.add(
                        egui::TextEdit::singleline(&mut text)
                            .hint_text("2024-05-06 21Z")
                            .desired_width(110.0),
                    );
                    let parsed = parse_run_date(&text)
                        .and_then(|t| sel.model.run_at_or_before(t, chrono::Utc::now()));
                    let go = ui.add_enabled(parsed.is_some(), egui::Button::new("Go"));
                    let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if let Some(r) = parsed.filter(|_| go.clicked() || enter) {
                        actions.palette = Some(PaletteAction::SetModelRun(Some(r.timestamp())));
                    }
                });
                ui.data_mut(|d| d.insert_temp(id, text));
            })
            .response
            .on_hover_text(
                "Recent runs, or any past run by date (from the NOAA and ECMWF archives)",
            );
    });

    crate::ui::run_strip::hold(ui, strip, if compact { 48.0 } else { 22.0 }, actions);

    if sel.model.has_lead() {
        // Lead: the model's own range and step, shown as a time from the run.
        ui.horizontal(|ui| {
            ui.label("Lead");
            if ui
                .small_button("‹")
                .on_hover_text("One step earlier")
                .clicked()
            {
                actions.palette = Some(PaletteAction::StepModelLead(-1));
            }
            let mut lead = *lead_min;
            let response = crate::theme::slider(
                ui,
                egui::Slider::new(&mut lead, range.min..=range.max)
                    .step_by(f64::from(range.step))
                    .show_value(true)
                    .custom_formatter(|v, _| format_lead(v as u16))
                    .custom_parser(|s| {
                        let s = s.trim().trim_start_matches(['F', 'f', '+']);
                        s.trim_end_matches(['h', 'H'])
                            .parse::<f64>()
                            .ok()
                            .map(|h| h * 60.0)
                    }),
            );
            if response.changed() {
                actions.palette = Some(PaletteAction::SetModelLead(lead));
            }
            if ui
                .small_button("›")
                .on_hover_text("One step later")
                .clicked()
            {
                actions.palette = Some(PaletteAction::StepModelLead(1));
            }
        });

        // Jumps for getting well out without dragging: only the ones this run can reach.
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new("Jump").small().weak());
            for (label, add) in [
                ("+3h", 3u16),
                ("+6h", 6),
                ("+12h", 12),
                ("+24h", 24),
                ("+48h", 48),
                ("+5d", 120),
            ] {
                let target = lead_min.saturating_add(add * 60);
                if target > range.max && *lead_min >= range.max {
                    continue;
                }
                if ui.small_button(label).clicked() {
                    actions.palette = Some(PaletteAction::SetModelLead(target.min(range.max)));
                }
            }
            if ui
                .small_button("Start")
                .on_hover_text("Back to the first lead")
                .clicked()
            {
                actions.palette = Some(PaletteAction::SetModelLead(range.min));
            }
        });
    } else {
        // An analysis is valid at its own hour, so it has nothing to scrub: the Run menu above
        // is the time control.
        ui.weak("Analysis: valid at its own hour, so there is no lead. Pick the hour above.");
    }

    // One click to see how this model differs from its natural counterpart.
    if let Some((_, other)) = crate::model_browser::compare_field(*sel) {
        if ui
            .button(format!("Swipe {} / {}", sel.model.label(), other.label()))
            .on_hover_text(
                "Split the map between the two models at this lead, with a draggable divider",
            )
            .clicked()
        {
            actions.palette = Some(PaletteAction::CompareSelected);
        }
    }

    // Provenance, or why there is none yet.
    if showing
        && compare
            .on
            .as_ref()
            .is_some_and(|(c, ..)| c.view == RunView::Difference)
    {
        // The comparison above says what is on the map; it is no one run's field.
    } else if showing {
        match stamp {
            Some(stamp) => {
                ui.weak(status_line(stamp, *lead_min, tz, Utc::now()));
            }
            None => {
                ui.weak("Loading forecast…");
            }
        }
        if sel.product == Product::Reflectivity {
            // The radar look is deliberate, so the label has to be too.
            ui.colored_label(
                egui::Color32::from_rgb(255, 170, 60),
                format!("{} forecast — not observed", sel.model.label()),
            );
        }
    } else {
        ui.weak("Not on the map — pick a product above to show it.");
    }

    // Options that belong to a product, right where the product is chosen.
    if on.contains(&FL::Cape) {
        ui.horizontal(|ui| {
            ui.label("CAPE parcel");
            let mut c = ui.selectable_value(env_cape_ml, false, "Surface").changed();
            c |= ui
                .selectable_value(env_cape_ml, true, "Mixed-layer")
                .changed();
            if c {
                if let Some(s) = fields.get_mut(&FL::Cape) {
                    s.last_fetch = None;
                }
                changed = true;
            }
        });
    }
    if on.contains(&FL::Srh) {
        ui.horizontal(|ui| {
            ui.label("Helicity depth");
            let mut c = ui.selectable_value(env_srh_km, 1u8, "0–1 km").changed();
            c |= ui.selectable_value(env_srh_km, 3u8, "0–3 km").changed();
            if c {
                if let Some(s) = fields.get_mut(&FL::Srh) {
                    s.last_fetch = None;
                }
                changed = true;
            }
        });
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn stamp(run_h: u32, valid_h: u32, received: DateTime<Utc>) -> DataStamp {
        DataStamp {
            source_id: "HRRR".into(),
            product_id: "REFC".into(),
            issue_time: None,
            run_time: Utc.with_ymd_and_hms(2026, 9, 20, run_h, 0, 0).single(),
            valid_time: Utc.with_ymd_and_hms(2026, 9, 20, valid_h, 0, 0).unwrap(),
            received_time: received,
            source_latency: None,
            is_forecast: true,
            is_derived: false,
            quality: wxdata::field::QualitySummary::Unknown,
            grid: None,
        }
    }

    #[test]
    fn age_is_coarse_and_never_negative_sounding() {
        let now = Utc.with_ymd_and_hms(2026, 9, 20, 12, 0, 0).unwrap();
        assert_eq!(ago(now, now), "just now");
        // A clock a little ahead of the server is "just now", not "-3 min ago".
        assert_eq!(ago(now + chrono::Duration::seconds(30), now), "just now");
        assert_eq!(ago(now - chrono::Duration::minutes(5), now), "5 min ago");
        assert_eq!(ago(now - chrono::Duration::minutes(150), now), "2.5 h ago");
    }

    #[test]
    fn the_status_line_names_the_run_the_valid_time_and_the_fetch_age() {
        let now = Utc.with_ymd_and_hms(2026, 9, 20, 15, 30, 0).unwrap();
        let s = stamp(12, 15, now - chrono::Duration::minutes(4));
        let text = status_line(&s, 180, None, now);
        assert!(text.contains("20 12Z run"), "{text}");
        assert!(text.contains("fetched 4 min ago"), "{text}");
        assert!(!text.contains("analysis"), "{text}");
        // Lead zero is an analysis, and says so.
        assert!(status_line(&s, 0, None, now).contains("analysis"));
    }
}

/// A typed run date, UTC: "2024-05-06 21Z", "2024-05-06 21", "2024-05-06T21" or "2024-05-06"
/// (00Z).
fn parse_run_date(s: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    let s = s.trim().trim_end_matches(['Z', 'z']).replace('T', " ");
    let mut parts = s.split_whitespace();
    let date = chrono::NaiveDate::parse_from_str(parts.next()?, "%Y-%m-%d").ok()?;
    let hour: u32 = match parts.next() {
        Some(h) => h
            .trim_end_matches(['Z', 'z'])
            .parse()
            .ok()
            .filter(|h| *h < 24)?,
        None => 0,
    };
    Some(date.and_hms_opt(hour, 0, 0)?.and_utc())
}

#[cfg(test)]
mod run_date_tests {
    use super::parse_run_date;

    #[test]
    fn run_dates_read_the_usual_ways() {
        let want = chrono::NaiveDate::from_ymd_opt(2024, 5, 6)
            .unwrap()
            .and_hms_opt(21, 0, 0)
            .unwrap()
            .and_utc();
        for s in [
            "2024-05-06 21Z",
            "2024-05-06 21",
            "2024-05-06T21",
            " 2024-05-06 21z ",
        ] {
            assert_eq!(parse_run_date(s), Some(want), "{s}");
        }
        assert_eq!(
            parse_run_date("2024-05-06")
                .unwrap()
                .format("%H")
                .to_string(),
            "00"
        );
        assert_eq!(parse_run_date("2024-05-06 25"), None);
        assert_eq!(parse_run_date("yesterday"), None);
    }
}
