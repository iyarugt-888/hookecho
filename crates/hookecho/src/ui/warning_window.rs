//! Warning window: a click on a warning/watch polygon opens a stack of alert cards; clicking a
//! card drills into the full NWS bulletin (WHAT TO EXPECT chips + raw text).

use crate::app::impact::{self, ImpactState};
use crate::theme::{self, stat_card};
use std::collections::HashMap;
use wxdata::overlay::AlertInfo;

/// One card in the stack: the alert plus its polygon stroke color.
pub struct WarnCard {
    pub info: AlertInfo,
    pub color: [u8; 4],
    /// The radars nearest the warning, nearest first; empty where none is in range.
    pub radars: Vec<NearbyRadar>,
}

/// How many nearby radars a bulletin offers.
const NEARBY_RADARS: usize = 4;

impl WarnCard {
    /// A card for `feature`'s alert, with the radars nearest the middle of its polygon.
    pub fn new(info: AlertInfo, color: [u8; 4], feature: &wxdata::overlay::GeoFeature) -> Self {
        let radars = feature
            .bbox()
            .map(|(w, s, e, n)| NearbyRadar::around((w + e) / 2.0, (s + n) / 2.0))
            .unwrap_or_default();
        Self {
            info,
            color,
            radars,
        }
    }
}

/// A radar near a warning, one click from becoming the active pane's site.
pub struct NearbyRadar {
    pub id: &'static str,
    pub name: String,
    /// Distance from the warning's middle to the radar.
    pub km: f64,
    /// Bearing from the warning to the radar, degrees clockwise from north.
    pub bearing: f64,
    /// NWS station status, filled in by the app while the bulletin is open; `None` until a
    /// report arrives, and for networks the NWS does not report.
    pub status: Option<wxdata::radar_status::Availability>,
    /// When it last swept its lowest tilt, filled in by the app for a live warning; `None` until
    /// known, and for radars that publish no real-time Level II.
    pub low_scan: Option<wxdata::low_scan::LowScan>,
    /// Whether that sweep is the newest among the warning's radars, by a minute or more.
    pub newest_low: bool,
}

impl NearbyRadar {
    pub fn around(lon: f64, lat: f64) -> Vec<Self> {
        crate::geo::nearest_sites(lon, lat, NEARBY_RADARS)
            .into_iter()
            .map(|(site, km, bearing)| Self {
                id: site.id,
                name: if site.state.is_empty() {
                    site.city.to_string()
                } else {
                    format!("{}, {}", site.city, site.state)
                },
                km,
                bearing,
                status: None,
                low_scan: None,
                newest_low: false,
            })
            .collect()
    }
}

/// Colours for the nearby-radar rows, so the floating window and the workstation dock can each
/// draw them in their own palette.
pub(crate) struct RadarInk {
    pub text: egui::Color32,
    pub dim: egui::Color32,
    pub hover: egui::Color32,
    pub accent: egui::Color32,
    pub recent: egui::Color32,
    pub delayed: egui::Color32,
    pub down: egui::Color32,
}

impl RadarInk {
    fn from_visuals(v: &egui::Visuals) -> Self {
        Self {
            text: v.strong_text_color(),
            dim: v.weak_text_color(),
            hover: v.widgets.hovered.weak_bg_fill,
            accent: v.selection.stroke.color,
            recent: egui::Color32::from_rgb(70, 190, 110),
            delayed: egui::Color32::from_rgb(230, 170, 50),
            down: egui::Color32::from_rgb(220, 70, 60),
        }
    }
}

/// Mark the radar whose low tilt is the freshest, when it is a minute or more ahead of the next:
/// the one to switch to for the newest look near the ground, however far it is.
pub(crate) fn mark_newest_low(radars: &mut [NearbyRadar]) {
    let mut times: Vec<(chrono::DateTime<chrono::Utc>, usize)> = radars
        .iter()
        .enumerate()
        .filter_map(|(i, r)| r.low_scan.map(|l| (l.time, i)))
        .collect();
    times.sort_by_key(|t| std::cmp::Reverse(t.0));
    let newest = match times.as_slice() {
        [a, b, ..] if a.0 - b.0 >= chrono::Duration::seconds(60) => Some(a.1),
        _ => None,
    };
    for (i, r) in radars.iter_mut().enumerate() {
        r.newest_low = Some(i) == newest;
    }
}

/// "0.5° 17:48Z · 3 min ago", with "newest ·" first when it is the freshest low look and
/// "scanning" while the sweep is still coming in.
fn low_scan_text(r: &NearbyRadar, tz: Option<wxdata::tz::Tz>) -> Option<String> {
    let l = r.low_scan?;
    let mins = (chrono::Utc::now() - l.time).num_minutes().max(0);
    let age = if mins == 0 {
        "just now".to_string()
    } else {
        format!("{mins} min ago")
    };
    Some(format!(
        "{}{:.1}\u{b0} {} \u{b7} {age}{}",
        if r.newest_low { "newest \u{b7} " } else { "" },
        l.elevation_deg,
        crate::timefmt::fmt_clock(l.time, tz, true),
        if l.complete { "" } else { " \u{b7} scanning" }
    ))
}

/// The nearby radars as clickable rows: a status dot, the id and place, how far and which way it
/// sits from the warning, and when it last swept its lowest tilt (the station status where that is
/// not known). Returns the id of a radar that was clicked.
pub(crate) fn nearby_radars(
    ui: &mut egui::Ui,
    radars: &[NearbyRadar],
    active: Option<&str>,
    metric: bool,
    tz: Option<wxdata::tz::Tz>,
    ink: &RadarInk,
) -> Option<&'static str> {
    use wxdata::radar_status::Availability;
    if radars.is_empty() {
        ui.label(egui::RichText::new("No radar in range of this warning").color(ink.dim));
        return None;
    }
    let mut picked = None;
    for r in radars {
        let viewing = active.is_some_and(|a| a.eq_ignore_ascii_case(r.id));
        let (dot, state) = match r.status {
            Some(Availability::Recent) => (ink.recent, "Sending data"),
            Some(Availability::Delayed) => (ink.delayed, "Data delayed"),
            Some(Availability::Stale) => (ink.down, "No recent data"),
            Some(Availability::NotOperating) => (ink.down, "Not operating"),
            Some(Availability::Unknown) | None => (ink.dim, "Status unknown"),
        };
        let low = low_scan_text(r, tz);
        let name = if viewing {
            format!("{} \u{b7} viewing", r.name)
        } else {
            r.name.clone()
        };
        let (bottom, colour) = match &low {
            Some(l) if r.newest_low => (l.clone(), ink.recent),
            Some(l) => (l.clone(), ink.dim),
            None => (state.to_string(), dot),
        };
        // Side by side where they fit; on a phone's narrower sheet the scan time takes a line of
        // its own under the name, rather than running over it.
        let small = egui::FontId::proportional(10.5);
        let w = ui.available_width();
        let text_w = |t: &str| {
            ui.painter()
                .layout_no_wrap(t.to_owned(), small.clone(), ink.dim)
                .size()
                .x
        };
        let stacked = 20.0 + text_w(&name) + 12.0 + text_w(&bottom) + 6.0 > w;
        let (rect, resp) = ui.allocate_exact_size(
            egui::vec2(w, if stacked { 48.0 } else { 34.0 }),
            egui::Sense::click(),
        );
        let mut hover = state.to_string();
        if let Some(l) = r.low_scan {
            hover.push_str(&format!(
                ". Lowest tilt ({:.1}\u{b0}) last swept starting {}{}{}.",
                l.elevation_deg,
                crate::timefmt::fmt_clock(l.time, tz, true),
                if l.supplemental {
                    ", a mid-volume SAILS sweep"
                } else {
                    ""
                },
                if l.complete { "" } else { ", still coming in" }
            ));
            if r.newest_low {
                hover.push_str(" The newest low-level look at this warning of the radars here.");
            }
        }
        let resp = resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(hover);
        let where_ = format!(
            "{} {}",
            crate::geo::fmt_distance(r.km, metric, 0),
            crate::geo::compass(r.bearing as f32)
        );
        resp.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::WidgetType::Button,
                true,
                format!(
                    "{} {}, {where_}, {state}{}",
                    r.id,
                    r.name,
                    low.as_deref()
                        .map(|l| format!(", lowest tilt {l}"))
                        .unwrap_or_default()
                ),
            )
        });
        let p = ui.painter();
        if resp.hovered() {
            p.rect_filled(rect, 4.0, ink.hover);
        }
        if viewing {
            p.rect_stroke(
                rect,
                4.0,
                egui::Stroke::new(1.0, ink.accent),
                egui::StrokeKind::Inside,
            );
        }
        let mid = rect.center().y;
        p.circle_filled(egui::pos2(rect.left() + 9.0, mid), 4.0, dot);
        let id_font = egui::FontId::monospace(12.5);
        p.text(
            egui::pos2(rect.left() + 20.0, rect.top() + 3.0),
            egui::Align2::LEFT_TOP,
            r.id,
            id_font,
            ink.text,
        );
        let name_y = if stacked {
            rect.top() + 31.0
        } else {
            rect.bottom() - 3.0
        };
        p.text(
            egui::pos2(rect.left() + 20.0, name_y),
            egui::Align2::LEFT_BOTTOM,
            name,
            small.clone(),
            ink.dim,
        );
        p.text(
            egui::pos2(rect.right() - 6.0, rect.top() + 3.0),
            egui::Align2::RIGHT_TOP,
            &where_,
            egui::FontId::monospace(11.5),
            ink.text,
        );
        let (at, align) = if stacked {
            (
                egui::pos2(rect.left() + 20.0, rect.bottom() - 3.0),
                egui::Align2::LEFT_BOTTOM,
            )
        } else {
            (
                egui::pos2(rect.right() - 6.0, rect.bottom() - 3.0),
                egui::Align2::RIGHT_BOTTOM,
            )
        };
        p.text(at, align, bottom, small, colour);
        if resp.clicked() && !viewing {
            picked = Some(r.id);
        }
    }
    picked
}

/// The open warning popup: deduped alert cards, plus which one is drilled into.
pub struct WarningPopup {
    pub cards: Vec<WarnCard>,
    pub selected: Option<usize>,
    /// The time the cards' countdowns are told against: the scrubbed frame's when these are
    /// archived warnings, else `None` for the clock.
    pub at: Option<chrono::DateTime<chrono::Utc>>,
    /// The active pane's radar, set by the app each frame, to mark it among the nearby radars.
    pub active_site: Option<String>,
    /// Whether distances read in kilometres (see `App::metric`), set by the app each frame.
    pub metric: bool,
    /// A nearby radar the user clicked, for the app to switch the active pane to.
    pub pick_site: Option<String>,
    /// The time zone clock times are written in, set by the app each frame.
    pub tz: Option<wxdata::tz::Tz>,
}

impl WarningPopup {
    pub fn new(cards: Vec<WarnCard>, at: Option<chrono::DateTime<chrono::Utc>>) -> Self {
        Self {
            cards,
            selected: Some(0),
            at,
            active_site: None,
            metric: false,
            pick_site: None,
            tz: None,
        }
    }
}

/// Show the warning window. Returns `false` when it should close.
pub(crate) fn show(
    ctx: &egui::Context,
    popup: &mut WarningPopup,
    popovers: &mut crate::ui::popover::Popovers,
    impacts: &HashMap<String, ImpactState>,
) -> bool {
    let mut open = true;
    popovers
        .card(ctx, "warning", egui::Window::new("Active Warnings"))
        .open(&mut open)
        .default_size([460.0, 560.0])
        .show(ctx, |ui| match popup.selected {
            Some(i) if i < popup.cards.len() => {
                let card = &popup.cards[i];
                detail_view(
                    ui,
                    card,
                    &mut popup.selected,
                    popup.at,
                    impacts.get(&card.info.id),
                    (
                        popup.active_site.as_deref(),
                        popup.metric,
                        popup.tz,
                        &mut popup.pick_site,
                    ),
                )
            }
            _ => stack_view(ui, &popup.cards, &mut popup.selected, popup.at, impacts),
        });
    open
}

fn stack_view(
    ui: &mut egui::Ui,
    cards: &[WarnCard],
    selected: &mut Option<usize>,
    at: Option<chrono::DateTime<chrono::Utc>>,
    impacts: &HashMap<String, ImpactState>,
) {
    egui::ScrollArea::vertical().show(ui, |ui| {
        for (i, card) in cards.iter().enumerate() {
            let a = &card.info;
            let resp = egui::Frame::new()
                .fill(ui.visuals().faint_bg_color)
                .stroke(egui::Stroke::new(1.0, color32(card.color)))
                .corner_radius(egui::CornerRadius::same(6))
                .inner_margin(egui::Margin::same(8))
                .show(ui, |ui| {
                    // Colored header strip + event name.
                    ui.horizontal(|ui| {
                        let (rect, _) =
                            ui.allocate_exact_size(egui::vec2(6.0, 16.0), egui::Sense::hover());
                        ui.painter().rect_filled(rect, 1.0, color32(card.color));
                        ui.strong(&a.event);
                    });
                    // Summary line: hail · wind · countdown.
                    let mut bits: Vec<String> = Vec::new();
                    if let Some(h) = a.max_hail_in {
                        bits.push(format!("{h:.2}\" hail"));
                    }
                    if let Some(w) = &a.max_wind {
                        bits.push(w.clone());
                    }
                    bits.push(countdown(a, at));
                    if let Some(ImpactState::Ready(i)) = impacts.get(&a.id) {
                        bits.push(format!("~{} people", impact::thousands(i.population)));
                    }
                    ui.label(bits.join("  ·  "));
                    if !a.area.is_empty() {
                        ui.add(
                            egui::Label::new(egui::RichText::new(&a.area).weak().small())
                                .truncate(),
                        );
                    }
                })
                .response;
            if resp.interact(egui::Sense::click()).clicked() {
                *selected = Some(i);
            }
            ui.add_space(4.0);
        }
    });
}

fn detail_view(
    ui: &mut egui::Ui,
    card: &WarnCard,
    selected: &mut Option<usize>,
    at: Option<chrono::DateTime<chrono::Utc>>,
    impact_state: Option<&ImpactState>,
    (active_site, metric, tz, pick_site): (
        Option<&str>,
        bool,
        Option<wxdata::tz::Tz>,
        &mut Option<String>,
    ),
) {
    let a = &card.info;
    ui.horizontal(|ui| {
        if ui.button("‹ Back").clicked() {
            *selected = None;
        }
        ui.label(countdown(a, at));
    });
    ui.separator();
    ui.heading(egui::RichText::new(&a.event).color(color32(card.color)));
    if !a.headline.is_empty() {
        ui.label(&a.headline);
    }

    theme::section(ui, "What to Expect", |ui| {
        ui.horizontal_wrapped(|ui| {
            if let Some(w) = &a.max_wind {
                stat_card(ui, "Max Wind", w);
            }
            if let Some(h) = a.max_hail_in {
                stat_card(ui, "Max Hail", &format!("{h:.2} in"));
            }
            if let Some(s) = &a.source {
                stat_card(ui, "Source", s);
            }
        });
    });

    theme::section(ui, "People in the Area", |ui| match impact_state {
        Some(ImpactState::Ready(i)) => {
            ui.label(impact::summary(i));
            if !i.places.is_empty() {
                ui.label(egui::RichText::new(format!("Towns: {}", impact::towns(i))).small())
                    .on_hover_text(
                        "Each town's whole population, whether all of it or part lies inside",
                    );
            }
            ui.label(
                egui::RichText::new("2020 Census blocks touching the area (Census TIGERweb)")
                    .weak()
                    .small(),
            );
        }
        Some(ImpactState::Pending) | None => {
            ui.weak("Counting…");
        }
        Some(ImpactState::Failed) => {
            ui.weak("Not available");
        }
    });

    if a.damage_threat.is_some() || a.tornado_detection.is_some() {
        theme::section(ui, "Expected Impacts", |ui| {
            if let Some(d) = &a.damage_threat {
                ui.label(format!("Damage threat: {d}"));
            }
            if let Some(t) = &a.tornado_detection {
                ui.label(format!("Tornado: {t}"));
            }
        });
    }

    theme::section(ui, "Nearest Radars", |ui| {
        let ink = RadarInk::from_visuals(ui.visuals());
        if let Some(id) = nearby_radars(ui, &card.radars, active_site, metric, tz, &ink) {
            *pick_site = Some(id.to_string());
        }
    });

    ui.add_space(4.0);
    egui::ScrollArea::vertical().show(ui, |ui| {
        let mut body = a.description.clone();
        if !a.instruction.is_empty() {
            body.push_str("\n\nPRECAUTIONARY/PREPAREDNESS ACTIONS...\n");
            body.push_str(&a.instruction);
        }
        ui.add(egui::Label::new(egui::RichText::new(body).monospace()).wrap());
    });
}

/// "Expires in N min" / "Expires in H h M min" / "EXPIRED" from the alert expiry, told against
/// `at` (an archive frame's time) or the clock.
pub(crate) fn countdown(a: &AlertInfo, at: Option<chrono::DateTime<chrono::Utc>>) -> String {
    let Some(exp) = a.expires else {
        return "No expiry".into();
    };
    let secs = (exp - at.unwrap_or_else(chrono::Utc::now)).num_seconds();
    if secs <= 0 {
        return "EXPIRED".into();
    }
    let mins = secs / 60;
    if mins >= 60 {
        format!("Expires in {}h {}m", mins / 60, mins % 60)
    } else {
        format!("Expires in {mins} min")
    }
}

fn color32(c: [u8; 4]) -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(c[0], c[1], c[2], 255)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(
        ctx: &egui::Context,
        events: Vec<egui::Event>,
        radars: &[NearbyRadar],
    ) -> (Option<&'static str>, String) {
        let mut picked = None;
        let out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(400.0, 300.0),
                )),
                events,
                ..Default::default()
            },
            |root| {
                let ctx = root.ctx().clone();
                egui::Area::new(egui::Id::new("radars"))
                    .fixed_pos(egui::Pos2::ZERO)
                    .show(&ctx, |ui| {
                        ui.set_width(380.0);
                        let ink = RadarInk::from_visuals(ui.visuals());
                        picked = nearby_radars(ui, radars, Some("KTLX"), false, None, &ink);
                    });
            },
        );
        let text = out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some(t.galley.job.text.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n");
        (picked, text)
    }

    #[test]
    fn a_warning_lists_its_nearest_radars_and_a_click_picks_one() {
        // A polygon over Moore, OK.
        let feature = wxdata::overlay::GeoFeature {
            rings: vec![vec![
                [-97.6, 35.3],
                [-97.4, 35.3],
                [-97.4, 35.4],
                [-97.6, 35.4],
                [-97.6, 35.3],
            ]],
            fill: [0; 4],
            stroke: [255, 0, 0, 255],
            kind: wxdata::overlay::FeatureKind::Warning,
            title: "Tornado Warning".into(),
            detail: String::new(),
            alert: None,
        };
        let card = WarnCard::new(AlertInfo::default(), feature.stroke, &feature);
        assert_eq!(card.radars.len(), NEARBY_RADARS);
        assert!(card.radars.iter().any(|r| r.id == "KTLX"));
        // Make the viewed radar the first row so the click below lands on another one.
        let mut radars = card.radars;
        radars.sort_by_key(|r| r.id != "KTLX");

        let ctx = egui::Context::default();
        // An Area's first frame is an invisible sizing pass.
        run(&ctx, Vec::new(), &radars);
        let (picked, text) = run(&ctx, Vec::new(), &radars);
        assert_eq!(picked, None);
        assert!(text.contains("KTLX"), "{text}");
        assert!(text.contains("viewing"), "{text}");
        assert!(text.contains("Status unknown"), "{text}");

        // Click the second row (rows are 34 px tall, stacked from the top with egui's spacing).
        let at = egui::pos2(
            100.0,
            34.0 + ctx.global_style().spacing.item_spacing.y + 17.0,
        );
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        run(&ctx, vec![egui::Event::PointerMoved(at)], &radars);
        run(&ctx, vec![press(true)], &radars);
        let (picked, _) = run(&ctx, vec![press(false)], &radars);
        assert_eq!(picked, Some(radars[1].id));
        assert_ne!(picked, Some("KTLX"));
    }

    #[test]
    fn each_radar_shows_its_newest_low_tilt_and_the_freshest_is_marked() {
        let mut radars = NearbyRadar::around(-97.5, 35.35);
        radars.sort_by_key(|r| r.id != "KTLX");
        let now = chrono::Utc::now();
        let low = |mins: i64, complete: bool| wxdata::low_scan::LowScan {
            time: now - chrono::Duration::minutes(mins),
            elevation_deg: 0.48,
            complete,
            supplemental: true,
        };
        // KTLX (nearest) last swept low 6 minutes ago; the second radar 1 minute ago, still
        // scanning; the third is unknown.
        radars[0].low_scan = Some(low(6, true));
        radars[1].low_scan = Some(low(1, false));
        mark_newest_low(&mut radars);
        assert!(!radars[0].newest_low && radars[1].newest_low);
        let ctx = egui::Context::default();
        run(&ctx, Vec::new(), &radars);
        let (_, text) = run(&ctx, Vec::new(), &radars);
        assert!(text.contains("0.5\u{b0}"), "{text}");
        assert!(text.contains("6 min ago"), "{text}");
        assert!(text.contains("newest \u{b7} 0.5\u{b0}"), "{text}");
        assert!(text.contains("scanning"), "{text}");
        assert!(text.contains("Status unknown"), "{text}");
        // Within a minute of each other, neither is singled out.
        radars[0].low_scan = Some(low(1, true));
        mark_newest_low(&mut radars);
        assert!(radars.iter().all(|r| !r.newest_low));
    }

    /// The rows at a phone's width, with made-up low tilts, rendered into
    /// `target/ui-review/nearby-radars-phone.png` and `-wide.png`: on the phone the scan time
    /// goes under the name rather than over it.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    #[ignore = "gpu: writes the nearby radars at a phone's width for review"]
    fn gpu_nearby_radars_at_a_phones_width() {
        let mut radars = NearbyRadar::around(-97.5, 35.35);
        let now = chrono::Utc::now();
        let low = |mins: i64, complete: bool| wxdata::low_scan::LowScan {
            time: now - chrono::Duration::minutes(mins),
            elevation_deg: 0.48,
            complete,
            supplemental: false,
        };
        radars[1].low_scan = Some(low(6, true));
        radars[2].low_scan = Some(low(9, true));
        radars[3].low_scan = Some(low(0, false));
        mark_newest_low(&mut radars);
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/ui-review");
        std::fs::create_dir_all(&root).unwrap();
        let gpu = crate::headless::ui::Snapshot::new().expect("GPU adapter");
        for (w, name) in [
            (340, "nearby-radars-phone.png"),
            (440, "nearby-radars-wide.png"),
        ] {
            gpu.save(&root.join(name), w, 260, |ui| {
                egui::Frame::window(ui.style()).show(ui, |ui| {
                    ui.set_width(w as f32 - 30.0);
                    let ink = RadarInk::from_visuals(ui.visuals());
                    let tz = wxdata::tz::site_tz("KTLX");
                    nearby_radars(ui, &radars, Some("KTLX"), false, tz, &ink);
                });
            })
            .unwrap();
        }
    }

    /// The rows with each radar's real newest low tilt, live from the chunk bucket, rendered into
    /// `target/ui-review/nearby-radars-low-scans.png`.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    #[ignore = "network + GPU: the live NEXRAD chunk bucket"]
    fn gpu_nearby_radars_live_low_scans() {
        let mut radars = NearbyRadar::around(-97.5, 35.35);
        let rt = tokio::runtime::Runtime::new().unwrap();
        for r in &mut radars {
            if wxdata::sites::is_nexrad(r.id) {
                r.low_scan = rt.block_on(wxdata::low_scan::latest(r.id)).ok();
            }
            eprintln!("{} {:?}", r.id, r.low_scan);
        }
        mark_newest_low(&mut radars);
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/ui-review");
        std::fs::create_dir_all(&root).unwrap();
        let gpu = crate::headless::ui::Snapshot::new().expect("GPU adapter");
        gpu.save(&root.join("nearby-radars-low-scans.png"), 420, 200, |ui| {
            egui::Frame::window(ui.style()).show(ui, |ui| {
                ui.set_width(390.0);
                let ink = RadarInk::from_visuals(ui.visuals());
                nearby_radars(ui, &radars, Some("KTLX"), false, None, &ink);
            });
        })
        .unwrap();
    }
}
