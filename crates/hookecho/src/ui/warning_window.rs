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
const NEARBY_RADARS: usize = 3;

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

/// The nearby radars as clickable rows: a status dot, the id and place, and how far and which way
/// it sits from the warning. Returns the id of a radar that was clicked.
pub(crate) fn nearby_radars(
    ui: &mut egui::Ui,
    radars: &[NearbyRadar],
    active: Option<&str>,
    metric: bool,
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
        let (rect, resp) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 34.0), egui::Sense::click());
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        let where_ = format!(
            "{} {}",
            crate::geo::fmt_distance(r.km, metric, 0),
            crate::geo::compass(r.bearing as f32)
        );
        resp.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::WidgetType::Button,
                true,
                format!("{} {}, {where_}, {state}", r.id, r.name),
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
        p.text(
            egui::pos2(rect.left() + 20.0, rect.bottom() - 3.0),
            egui::Align2::LEFT_BOTTOM,
            if viewing {
                format!("{} \u{b7} viewing", r.name)
            } else {
                r.name.clone()
            },
            egui::FontId::proportional(10.5),
            ink.dim,
        );
        p.text(
            egui::pos2(rect.right() - 6.0, rect.top() + 3.0),
            egui::Align2::RIGHT_TOP,
            &where_,
            egui::FontId::monospace(11.5),
            ink.text,
        );
        p.text(
            egui::pos2(rect.right() - 6.0, rect.bottom() - 3.0),
            egui::Align2::RIGHT_BOTTOM,
            state,
            egui::FontId::proportional(10.5),
            dot,
        );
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
    (active_site, metric, pick_site): (Option<&str>, bool, &mut Option<String>),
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
        if let Some(id) = nearby_radars(ui, &card.radars, active_site, metric, &ink) {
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
                        picked = nearby_radars(ui, radars, Some("KTLX"), false, &ink);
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
        let at = egui::pos2(100.0, 34.0 + ctx.global_style().spacing.item_spacing.y + 17.0);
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
}
