//! The colour scales a pane shows over its map: the moment legend (a floating scale at the right
//! edge, or a strip on a phone) and the HRRR field key. Moved out of `render_pane` unchanged
//! (ROADMAP_2 §7); each method takes the locals its block read, under the same names.

use super::*;

const FORECAST_STRIP: &str = "forecast_strip";

const TOOL_HINT: &str = "tool_hint";

fn noted(ctx: &egui::Context, what: &str) -> Option<f32> {
    let (pass, bottom): (u64, f32) = ctx.data(|d| d.get_temp(egui::Id::new(what)))?;
    (pass + 1 >= ctx.cumulative_pass_nr()).then_some(bottom)
}

/// Where the strip naming a forecast ends, if one is on the active pane.
pub(crate) fn forecast_strip_bottom(ctx: &egui::Context) -> Option<f32> {
    noted(ctx, FORECAST_STRIP)
}

/// Where a service notice may begin: under that strip and under an armed tool's words.
pub(crate) fn words_bottom(ctx: &egui::Context) -> Option<f32> {
    let words = noted(ctx, TOOL_HINT);
    words
        .into_iter()
        .chain(forecast_strip_bottom(ctx))
        .reduce(f32::max)
}

pub(crate) fn note_tool_hint(ctx: &egui::Context, bottom: f32) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| d.insert_temp(egui::Id::new(TOOL_HINT), (pass, bottom)));
}

impl HookEchoApp {
    /// The legend on a phone: a strip along the pane's bottom edge.
    pub(crate) fn paint_phone_legend(
        &self,
        ui: &mut egui::Ui,
        painter: &egui::Painter,
        prect: egui::Rect,
        idx: usize,
    ) {
        let view = &self.views[idx];
        if crate::platform::phone_layout() && view.show_legend && view.show_radar && view.volume.is_some() {
            use crate::ui::phone_design::Legend;
            let (df, dl) = display_units(view.moment, &self.settings);
            let table = self.palettes.table(view.moment);
            // Clear of the pill, mode bar and rail above, and the timeline below. Station's bars
            // and sheet are docked around the map, so its scale only keeps off the edges.
            let (top, clear_bottom) = if self.phone_station() {
                // Full screen, the way back (the eye) sits in the top-right corner.
                (
                    if self.mobile_chrome_hidden {
                        76.0
                    } else {
                        10.0
                    },
                    10.0,
                )
            } else {
                (
                    chrome::phone_top(ui.ctx()) + 56.0 + chrome::MODE_BAR_H + 8.0,
                    132.0 + self.phone_nav_h(),
                )
            };
            match self.settings.phone_design.spec().legend {
                Legend::StripOnly => {}
                Legend::Vertical => ui::legend::draw_vertical(
                    painter,
                    egui::Rect::from_min_max(
                        egui::pos2(prect.left(), prect.top() + top),
                        egui::pos2(prect.right(), prect.bottom() - clear_bottom),
                    ),
                    view.moment,
                    table,
                    view.active_threshold(),
                    df,
                    dl,
                ),
                Legend::Box => ui::legend::draw_box(
                    painter,
                    prect,
                    prect.bottom() - clear_bottom + 12.0,
                    &format!("{} ({dl})", crate::products::name(view.moment, false)),
                    table,
                    view.moment,
                    df,
                ),
            }
        }
    }

    /// The edge pane `idx`'s floating scale stands at, and whether it is drawn there. Streaming
    /// mode and the output window dress the picture: there the scale can be taken off it
    /// (`Broadcast::legend`) or stand at the left edge (`Broadcast::legend_side`).
    pub(crate) fn pane_scale(&self, idx: usize) -> (crate::broadcast::LegendSide, bool) {
        let dressed = self.obs_mode || self.output.painting.is_some();
        let side = if dressed {
            self.settings.broadcast.legend_side
        } else {
            crate::broadcast::LegendSide::Right
        };
        let view = &self.views[idx];
        // The WSV3 layout docks this same scale under the ribbon, so drawing it on the map too
        // would be the third copy.
        let wsv3_colorbar = self.settings.layout.is_ribbon() && !crate::platform::phone_layout();
        let drawn = view.show_legend && view.show_radar
            && !(dressed && !self.settings.broadcast.legend)
            && !crate::platform::phone_layout()
            && view.volume.is_some()
            && !wsv3_colorbar;
        (side, drawn)
    }

    /// How far in from the pane's left edge things in its top-left corner start, to stand clear
    /// of a scale drawn at that edge.
    pub(crate) fn left_scale_clear(&self, idx: usize) -> f32 {
        match self.pane_scale(idx) {
            (crate::broadcast::LegendSide::Left, true) => ui::legend::VERTICAL_CLEAR,
            _ => 0.0,
        }
    }

    /// The moment's scale, floating over the pane's right edge (or its left, when dressed so).
    pub(crate) fn paint_legend(&self, painter: &egui::Painter, prect: egui::Rect, idx: usize) {
        let dressed = self.obs_mode || self.output.painting.is_some();
        let legend_allowed = !(dressed && !self.settings.broadcast.legend);
        let (side, scale_drawn) = self.pane_scale(idx);
        let scale_rect = ui::legend::vertical_rect(prect, side);
        let view = &self.views[idx];
        if view.show_legend && view.show_radar && legend_allowed && !crate::platform::phone_layout() {
            // The moment's scale floats over this pane's edge (no panel, no card) so the map
            // keeps the pixels; the field/wind ramps still need their cards.
            // A rain-rate pane carries its own mm/h scale in its controls, and a dual-PRF pane
            // shows velocity whatever moment the tilt is on: the tilt's scale would mislead.
            if scale_drawn && view.rain.is_none() && view.dprf.is_none() {
                if let Some((table, _, units)) = self.product_legend(idx) {
                    ui::legend::draw_vertical(
                        painter,
                        scale_rect,
                        view.moment,
                        &table,
                        None,
                        1.0,
                        &units,
                    );
                } else {
                    let (df, dl) = display_units(view.moment, &self.settings);
                    ui::legend::draw_vertical(
                        painter,
                        scale_rect,
                        view.moment,
                        self.palettes.table(view.moment),
                        view.active_threshold(),
                        df,
                        dl,
                    );
                }
            }
            // The field cards stack down the pane's top-left corner, which in the full-overlay
            // chrome is where the search pill floats — the first card was drawn half under it.
            // Every pane ducks by the same amount rather than only the top row: in a 2x2 grid the
            // lower cards then sit a little further from their pane's edge, which nobody notices,
            // and the alternative is a rect comparison that has to know about window insets.
            // A scale at the left edge has the cards step to the right of it.
            let cards = prect.with_min_x(prect.left() + self.left_scale_clear(idx));
            let mut y = 48.0;
            // Whichever gridded layer the user actually sees on top — the last enabled one in
            // paint order — gets its scale keyed underneath. Without this, MESH/QPE/VIL and the
            // categorical classifications were unlabeled color.
            if let Some(top) = crate::render::FieldLayer::paint_order(&self.settings.field_order)
                .iter()
                .rev()
                .find(|l| {
                    view.fields_on.contains(l)
                        && crate::fielddiff::layer_ready(**l, self.diff_valid, self.compare_valid)
                })
            {
                use crate::render::FieldLayer as FL;
                if *top == FL::ModelDiff {
                    y += ui::legend::draw_diff(painter, cards, self.diff_field, self.diff_mode, y);
                } else if *top == FL::Ensemble {
                    y += ui::legend::draw_ensemble(
                        painter,
                        cards,
                        &self.ensemble,
                        y,
                        self.settings.temp_unit,
                    );
                } else if matches!(*top, FL::CompareA | FL::CompareB) {
                    let (label_a, label_b) = self.diff_field.pair();
                    let model = if view.swipe_compare {
                        format!("{label_a} A | B {label_b}")
                    } else if view.overlay_compare {
                        format!("{label_a} + 50% {label_b}")
                    } else if *top == FL::CompareA {
                        label_a.into()
                    } else {
                        label_b.into()
                    };
                    y += ui::legend::draw_compare_label(painter, cards, y, &model);
                    y += ui::legend::draw_field(
                        painter,
                        cards,
                        self.diff_field.source_layer(),
                        y,
                        self.settings.temp_unit,
                    );
                } else if *top == FL::UserColumn {
                    y += self.paint_column_key(painter, cards, idx, y);
                } else if *top == FL::ModelField {
                    y += self.paint_model_field_key(painter, cards, idx, y);
                } else if *top == FL::UserColumnTrail {
                    y += self.paint_column_trail_key(painter, cards, idx, y);
                } else if !matches!(
                    self.compared_request(idx, *top),
                    Some(ModelRequest::RunPair(_))
                ) {
                    // A difference has its own scale, in its strip (`paint_run_compare`).
                    y += ui::legend::draw_field(painter, cards, *top, y, self.settings.temp_unit);
                }
            }
            // Wind particles carry their own scale — it isn't a FieldLayer, so it needs its own
            // call rather than a slot in DRAW_ORDER.
            if self.show_wind && self.wind.is_some() {
                ui::legend::draw_ramp(
                    painter,
                    cards,
                    &crate::render::field_ramps::WIND,
                    y,
                    self.settings.temp_unit,
                );
            }
        }
    }

    /// Where the strip naming a forecast sits on a pane: how wide its text may be, its middle and
    /// its top.
    ///
    /// On a phone the sentence is wider than the screen ("...valid Sep 20, 6:" ran off the right
    /// edge), so it wraps, and it sits in the lane under the search pill and clear of the control
    /// column instead of over the status bar. Desktop keeps the one-line strip along the top.
    pub(super) fn forecast_strip(&self, ui: &egui::Ui, prect: egui::Rect) -> (f32, f32, f32) {
        if !crate::platform::phone_layout() {
            return (f32::INFINITY, prect.center().x, prect.top() + 4.0);
        }
        let (gutter_l, gutter_r) = self.phone_gutters();
        let left = prect.left() + crate::ui::m3::SP_3 + gutter_l;
        let right = prect.right() - crate::ui::m3::SP_3 - gutter_r;
        let top = if self.phone_station() && !self.mobile_chrome_hidden {
            // Under the line that says how old the newest scan is.
            self.phone_notice_top(ui.ctx()).max(prect.top() + 10.0) + 28.0
        } else {
            prect.top()
                + chrome::phone_top(ui.ctx())
                + 56.0
                + chrome::MODE_BAR_H
                + 8.0
                + (self.library.strip_h - chrome::MODE_BAR_H).max(0.0)
        };
        ((right - left - 20.0).max(120.0), (left + right) / 2.0, top)
    }

    /// Where what Station's map says of itself begins: under the pill, a replay's or a snapshot's
    /// bar, and a new warning. Nothing that says "old" or "not observed" is under any of them.
    pub(crate) fn phone_notice_top(&self, ctx: &egui::Context) -> f32 {
        let bars = self.archive.bar_h + self.library.strip_h;
        let banner = ctx
            .memory(|m| m.area_rect(egui::Id::new("warning_banners")))
            .filter(|_| !self.warning_banners.is_empty())
            .map_or(0.0, |r| r.bottom() + 6.0);
        (self.chrome_rect.top() + chrome::PHONE_PILL_CLEAR + bars).max(banner)
    }

    /// How far down the strip naming a forecast reaches on the active pane, for notices to stay
    /// clear of it.
    pub(super) fn note_forecast_strip(&self, ctx: &egui::Context, idx: usize, bottom: f32) {
        if idx == self.active {
            let pass = ctx.cumulative_pass_nr();
            ctx.data_mut(|d| d.insert_temp(egui::Id::new(FORECAST_STRIP), (pass, bottom)));
        }
    }

    /// The key for an HRRR field shown on the active pane.
    pub(crate) fn paint_hrrr_key(
        &self,
        ui: &mut egui::Ui,
        painter: &egui::Painter,
        prect: egui::Rect,
        idx: usize,
    ) {
        let pinned = self.pinned_model(idx, crate::render::FieldLayer::Hrrr);
        let paired = self.compared_request(idx, crate::render::FieldLayer::Hrrr);
        // A snapshot can hold the layer to a run that is neither of the two compared.
        let another = pinned.is_some() && pinned != paired;
        if !another && self.paint_run_compare(ui, painter, prect, idx) {
            return;
        }
        let view = &self.views[idx];
        if view.fields_on.contains(&crate::render::FieldLayer::Hrrr) {
            let valid = self
                .field_state_for(idx, crate::render::FieldLayer::Hrrr)
                .filter(|_| self.model_field_ready_for(idx, crate::render::FieldLayer::Hrrr))
                .and_then(|state| state.stamp.as_ref().map(|stamp| stamp.valid_time))
                .map(|v| crate::timefmt::fmt_date_clock(v, self.active_tz()))
                .unwrap_or_else(|| "loading…".to_string());
            let lead_min = if let Some(lead) = pinned.and_then(|r| r.lead_min()) {
                lead
            } else if self.views[idx].models.hrrr_subhourly {
                self.views[idx].models.hrrr_fcst_min
            } else {
                u16::from(self.views[idx].models.hrrr_fcst_hour) * 60
            };
            let lead = crate::model_browser::format_lead(lead_min);
            let lead = lead.trim_start_matches('F');
            let model = if view.models.hrrr_subhourly {
                "HRRR 15-MIN".into()
            } else {
                view.models.refl_model.label().to_uppercase()
            };
            let text = format!("⚠ FORECAST {lead} — {model} MODEL, NOT OBSERVED — valid {valid}");
            let font = egui::FontId::proportional(13.0);
            let pad = egui::vec2(10.0, 4.0);
            let (wrap, center_x, y) = self.forecast_strip(ui, prect);
            let galley = painter.layout(text, font, egui::Color32::BLACK, wrap);
            // Desktop: centred 16 pt down, exactly where the one-line strip always sat.
            let top = if crate::platform::phone_layout() {
                y
            } else {
                prect.top() + 16.0 - (galley.size().y / 2.0 + pad.y)
            };
            let rect = egui::Rect::from_min_size(
                egui::pos2(center_x - (galley.size().x + pad.x * 2.0) / 2.0, top),
                galley.size() + pad * 2.0,
            );
            painter.rect_filled(rect, 4.0, egui::Color32::from_rgb(255, 170, 60));
            painter.galley(rect.min + pad, galley, egui::Color32::BLACK);
            self.note_forecast_strip(ui.ctx(), idx, rect.bottom());
        }
    }
}
