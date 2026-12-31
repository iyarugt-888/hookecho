//! ROADMAP_NEW N1's "Data Source Health panel": every active source's fetch health in one place,
//! rather than hunting row by row through the Layers panel's own per-entry hover popups.
//!
//! Adds no new health tracking of its own — `HookEchoApp::palette_entries` already computes a
//! `SourceHealth` for every entry that has one (see `app::registry`'s `palette_health`); this
//! window just lists the ones that are currently active, using the exact `active_layer` filter
//! the Layers panel itself uses to decide which rows earn a warning icon, so the two can never
//! disagree about what counts as "active".
//!
//! ROADMAP_NEW N1's "rolling success/failure count" is the one item that DOES have tracking now:
//! `SourceHealth.recent_outcomes` — successes out of the last `RequestBook::OUTCOME_WINDOW`
//! finished requests, `None` for a source (radar) that doesn't track a request-outcome history at
//! all. Endpoint family is explicit typed metadata on each `SourceHealth`, so rows sharing one
//! upstream failure domain remain recognizable even when their layer-specific names differ.
//! `latest_valid_time` is equally explicit: the newest authoritative data time retained by the
//! request book, never the local request-completion clock; untimed feeds remain visibly unknown.
//! Radar's configured provider alternatives are structured metadata too; sources with no runtime
//! fallback leave the list empty. Cache residency is explicit too: successful delivery marks a
//! value resident, renderer eviction clears it, and a failed refresh with a resident prior value
//! becomes `Cached` rather than the terminal `Failed` state.

use crate::app::{HealthState, PaletteEntry, SourceHealth};
use crate::ui::freshness::Freshness;
use crate::ui::layers_panel::{active_layer, age_line, compact_age, health_look, valid_time_line};
use egui::RichText;

/// Worse first. `HealthState`'s own declaration order isn't a severity ranking (`Fetching`
/// happens to sort before `Fresh` there), so this is its own explicit scale rather than reusing
/// the enum's discriminant.
fn severity_rank(state: HealthState) -> u8 {
    match state {
        HealthState::Failed => 0,
        HealthState::Cached => 1,
        HealthState::Stale => 2,
        HealthState::Delayed => 3,
        HealthState::Waiting => 4,
        HealthState::Fetching => 5,
        HealthState::Fresh => 6,
    }
}

/// Every active, health-tracked source from this frame's registry, worst-first — the pure half of
/// [`show`], kept separate so the ordering is testable without an `egui::Context`. Also the source
/// ROADMAP_NEW N4's diagnostics bundle reads, so the two features can never disagree about what
/// counts as an active source.
/// When the source is next asked again (ROADMAP_2 §9.2): in flight now, due, or in how long.
pub(crate) fn retry_line(h: &SourceHealth) -> String {
    if h.fetching {
        return "In flight".into();
    }
    if h.selection_only {
        return "On selection change".into();
    }
    match h.next_retry() {
        Some(d) if d.is_zero() => "Due now".into(),
        Some(d) => format!("in {}", compact_age(d)),
        None => "\u{2014}".into(),
    }
}

/// The provider serving the source, when it reports one (radar's active Level II provider).
pub(crate) fn provider(h: &SourceHealth) -> Option<&str> {
    h.details
        .iter()
        .find(|(k, _)| *k == "Active provider")
        .map(|(_, v)| v.as_str())
}

pub(crate) fn active_health_rows(entries: &[PaletteEntry]) -> Vec<&SourceHealth> {
    let mut rows: Vec<&SourceHealth> = entries
        .iter()
        .filter(|e| active_layer(e))
        .filter_map(|e| e.health.as_ref())
        .collect();
    rows.sort_by_key(|h| severity_rank(h.state()));
    rows
}

/// Show the window. `entries` is the current frame's full action registry
/// (`HookEchoApp::palette_entries`); only active, health-tracked rows are listed.
pub(crate) fn show(
    ctx: &egui::Context,
    entries: &[PaletteEntry],
    view: wxdata::regions::Bounds,
    open: &mut bool,
    drawer: &mut crate::ui::drawer::Drawer,
) {
    let mut keep = *open;
    let Some(window) = drawer.page_sized(
        ctx,
        "Data source health",
        &mut keep,
        false,
        780.0,
        egui::Window::new("Data source health"),
    ) else {
        *open = keep;
        return;
    };
    window.show(ctx, |ui| {
        let tab = ui.id().with("coverage_tab");
        let mut coverage = ui.data(|d| d.get_temp(tab).unwrap_or(false));
        ui.horizontal(|ui| {
            ui.selectable_value(&mut coverage, false, "Status");
            ui.selectable_value(&mut coverage, true, "Coverage by region");
        });
        ui.data_mut(|d| d.insert_temp(tab, coverage));
        ui.separator();
        if coverage {
            coverage_table(ui, view);
            return;
        }
        let rows = active_health_rows(entries);
        if rows.is_empty() {
            ui.weak("No active source is being tracked right now — enable a layer to see it here.");
            *open = keep;
            return;
        }
        ui.weak("Every active layer's fetch health, worst first. Hover a row in the Layers panel for the same detail one source at a time.");
        ui.separator();
        egui::ScrollArea::vertical().show(ui, |ui| {
            egui::Grid::new("source_health_grid")
                .num_columns(8)
                .spacing([12.0, 6.0])
                .striped(true)
                .show(ui, |ui| {
                    ui.weak("Status");
                    ui.weak("Source / family");
                    ui.weak("Latest valid data");
                    ui.weak("Fetch health");
                    ui.weak("Retry")
                        .on_hover_text("When this source is next asked again; hover a row for its rule");
                    ui.weak("Cache");
                    ui.weak("Recent")
                        .on_hover_text("Successes out of the last 20 finished requests");
                    ui.weak("Last error");
                    ui.end_row();
                    for h in rows {
                        let state = h.state();
                        let (label, color) = health_look(state);
                        ui.colored_label(color, label);
                        ui.vertical(|ui| {
                            ui.label(&h.source);
                            ui.weak(h.endpoint_family.label());
                            if let Some(p) = provider(h) {
                                ui.weak(format!("Provider: {p}"));
                            }
                            if !h.fallback_providers.is_empty() {
                                ui.weak(format!(
                                    "Alternates: {}",
                                    h.fallback_providers.join(" → ")
                                ));
                            }
                        });
                        ui.label(valid_time_line(h.latest_valid_time)).on_hover_text(
                            "Newest authoritative valid/observation time seen for this source; \
                             not the local fetch-completion time",
                        );
                        ui.vertical(|ui| {
                            ui.label(age_line(h.last_success));
                            ui.weak(h.cadence_label());
                        });
                        ui.label(retry_line(h)).on_hover_text(h.recovery());
                        ui.label(h.cache_state.label());
                        match h.recent_outcomes {
                            Some((successes, failures)) => {
                                ui.label(format!("{successes}/{}", successes + failures));
                            }
                            None => {
                                ui.weak("—");
                            }
                        }
                        match &h.error {
                            Some(e) => {
                                ui.label(RichText::new(e).color(Freshness::Unavailable.color()))
                                    .on_hover_text(e);
                            }
                            None => {
                                ui.weak("—");
                            }
                        }
                        ui.end_row();
                    }
                });
        });
    });
    *open = keep;
}

/// What each layer is in each region, the view's own regions marked.
fn coverage_table(ui: &mut egui::Ui, view: wxdata::regions::Bounds) {
    use wxdata::regions::{regions_in, warning_note, Region, LAYERS};
    let here = regions_in(view);
    let names: Vec<_> = here.iter().map(|(r, _)| r.label()).collect();
    ui.label(format!("This view: {}.", names.join(", ")));
    if let Some(note) = warning_note(view, &[], wxdata::meteoalarm::has_key(), false) {
        ui.label(note);
    }
    ui.weak("Borders are approximate. A layer can also be empty because its source is down: see Status.");
    ui.add_space(6.0);
    egui::ScrollArea::both().show(ui, |ui| {
        egui::Grid::new("coverage_grid")
            .num_columns(6)
            .spacing([12.0, 8.0])
            .striped(true)
            .show(ui, |ui| {
                ui.strong("Layer");
                for r in Region::ALL {
                    let shown = here.iter().any(|(h, _)| *h == r);
                    let text = RichText::new(r.label()).strong();
                    ui.label(if shown { text.underline() } else { text });
                }
                ui.strong("Units, time and credit");
                ui.end_row();
                let cell = |ui: &mut egui::Ui, width: f32, text: RichText| {
                    ui.scope(|ui| {
                        ui.set_max_width(width);
                        ui.add(egui::Label::new(text).wrap());
                    });
                };
                for l in LAYERS {
                    ui.strong(l.name);
                    for c in l.cells {
                        let text = match c {
                            Some(c) => RichText::new(c),
                            None => RichText::new("None").weak(),
                        };
                        cell(ui, 130.0, text);
                    }
                    let foot = format!("{}\nTime: {}\n{}", l.units, l.time, l.credit);
                    cell(ui, 190.0, RichText::new(foot).small());
                    ui.end_row();
                }
            });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_coverage_page_says_where_nothing_warns() {
        let ctx = egui::Context::default();
        let texts = |view| {
            let out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1400.0, 2400.0),
                    )),
                    ..Default::default()
                },
                |ui| coverage_table(ui, view),
            );
            let mut all = String::new();
            for s in &out.shapes {
                if let egui::Shape::Text(t) = &s.shape {
                    all += t.galley.text();
                    all.push('\n');
                }
            }
            all
        };
        let tokyo = (138.0, 35.0, 141.0, 37.0);
        texts(tokyo); // the grid lays out on its second pass
        let t = texts(tokyo);
        assert!(t.contains("This view: Elsewhere."), "{t}");
        assert!(t.contains("no warning feed here"), "{t}");
        assert!(t.contains("not an all clear"), "{t}");
        for l in wxdata::regions::LAYERS {
            assert!(t.contains(l.name) && t.contains(l.credit), "{}", l.name);
        }
        let oklahoma = texts((-98.0, 35.0, -97.0, 36.0));
        assert!(oklahoma.contains("This view: United States."));
        assert!(!oklahoma.contains("not an all clear"));
    }
    use crate::app::PaletteAction;
    use crate::render::FieldLayer;

    #[test]
    fn the_retry_column_says_when_it_is_asked_again() {
        let health = |state, attempt: Option<u64>| {
            let mut h = entry("MRMS", state, true).health.unwrap();
            h.last_attempt = attempt.map(std::time::Duration::from_secs);
            h
        };
        assert_eq!(
            retry_line(&health(HealthState::Fetching, Some(0))),
            "In flight"
        );
        assert_eq!(retry_line(&health(HealthState::Fresh, Some(30))), "in 1m");
        assert_eq!(
            retry_line(&health(HealthState::Stale, Some(500))),
            "Due now"
        );
        assert_eq!(retry_line(&health(HealthState::Waiting, None)), "\u{2014}");
        let mut radar = health(HealthState::Fresh, None);
        assert_eq!(provider(&radar), None);
        radar.details.push(("Active provider", "AWS".into()));
        assert_eq!(provider(&radar), Some("AWS"));
    }

    fn entry(source: &str, state: HealthState, active: bool) -> PaletteEntry {
        let (last_success, last_failure, fetching, cache_state) = match state {
            HealthState::Fresh => (
                Some(std::time::Duration::from_secs(1)),
                None,
                false,
                crate::app::CacheState::Memory,
            ),
            HealthState::Fetching => (None, None, true, crate::app::CacheState::Empty),
            // Between the 120 s cadence this fixture's `SourceHealth` uses below and its
            // `DELAYED_CADENCE_MULTIPLIER` (2x) — past due, not yet stale.
            HealthState::Delayed => (
                Some(std::time::Duration::from_secs(180)),
                None,
                false,
                crate::app::CacheState::Memory,
            ),
            HealthState::Stale => (
                Some(std::time::Duration::from_secs(9_999)),
                None,
                false,
                crate::app::CacheState::Memory,
            ),
            HealthState::Cached => (
                Some(std::time::Duration::from_secs(10)),
                Some(std::time::Duration::ZERO),
                false,
                crate::app::CacheState::Memory,
            ),
            HealthState::Failed => (
                None,
                Some(std::time::Duration::ZERO),
                false,
                crate::app::CacheState::Empty,
            ),
            HealthState::Waiting => (None, None, false, crate::app::CacheState::Empty),
        };
        PaletteEntry {
            label: source.to_string(),
            category: "National",
            action: PaletteAction::ToggleField(FieldLayer::Mrms),
            on: Some(active),
            desc: "",
            common: false,
            key: None,
            health: Some(SourceHealth {
                source: source.to_string(),
                endpoint_family: crate::source_health::EndpointFamily::NoaaMrms,
                latest_valid_time: None,
                fallback_providers: Vec::new(),
                cache_state,
                fetching,
                last_attempt: None,
                last_success,
                last_failure,
                error: matches!(state, HealthState::Failed | HealthState::Cached)
                    .then(|| "boom".to_string()),
                cadence: std::time::Duration::from_secs(120),
                selection_only: false,
                recent_outcomes: None,
                details: Vec::new(),
                severity: Default::default(),
            }),
        }
    }

    #[test]
    fn severity_rank_puts_failed_first_and_fresh_last() {
        let all = [
            HealthState::Fetching,
            HealthState::Fresh,
            HealthState::Delayed,
            HealthState::Stale,
            HealthState::Cached,
            HealthState::Failed,
            HealthState::Waiting,
        ];
        let mut ranks: Vec<u8> = all.iter().map(|&s| severity_rank(s)).collect();
        ranks.sort_unstable();
        ranks.dedup();
        assert_eq!(ranks.len(), all.len(), "every state gets its own rank");
        assert_eq!(
            severity_rank(HealthState::Failed),
            0,
            "Failed must sort first"
        );
        assert!(severity_rank(HealthState::Cached) > severity_rank(HealthState::Failed));
        assert!(severity_rank(HealthState::Cached) < severity_rank(HealthState::Stale));
        assert!(severity_rank(HealthState::Fresh) > severity_rank(HealthState::Stale));
        assert!(severity_rank(HealthState::Fresh) > severity_rank(HealthState::Waiting));
        // Delayed sits strictly between "on schedule" and "genuinely stopped updating".
        assert!(severity_rank(HealthState::Fresh) > severity_rank(HealthState::Delayed));
        assert!(severity_rank(HealthState::Delayed) > severity_rank(HealthState::Stale));
    }

    #[test]
    fn inactive_and_healthless_entries_are_excluded() {
        let entries = vec![
            entry("Fresh source", HealthState::Fresh, true),
            entry("Inactive source", HealthState::Failed, false),
            PaletteEntry {
                health: None,
                ..entry("No health tracked", HealthState::Fresh, true)
            },
        ];
        let rows = active_health_rows(&entries);
        assert_eq!(
            rows.len(),
            1,
            "{:?}",
            rows.iter().map(|h| &h.source).collect::<Vec<_>>()
        );
        assert_eq!(rows[0].source, "Fresh source");
    }

    #[test]
    fn rows_come_back_worst_first() {
        let entries = vec![
            entry("Healthy", HealthState::Fresh, true),
            entry("Broken", HealthState::Failed, true),
            entry("Aging", HealthState::Stale, true),
        ];
        let rows = active_health_rows(&entries);
        let order: Vec<&str> = rows.iter().map(|h| h.source.as_str()).collect();
        assert_eq!(order, ["Broken", "Aging", "Healthy"]);
    }
}
