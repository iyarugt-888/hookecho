//! The runs of one model in the order they were made: pick one, step or swipe to the next that
//! is published, or keep one as the reference the others are compared with.

use crate::app::{note_drawn, PaletteAction, RunRow, RunState, RunStrip};
use crate::model_browser::{format_lead, Selection};
use crate::ui::a11y::Named as _;
use crate::ui::layer_options::UiActions;
use chrono::{DateTime, Utc};

type Zone = Option<wxdata::tz::Tz>;

/// "12Z Sat 26 Dec".
fn name(run: DateTime<Utc>) -> String {
    run.format("%HZ %a %-d %b").to_string()
}

/// Everything about a run, for a tooltip and a screen reader.
fn describe(row: &RunRow, strip: &RunStrip, tz: Zone) -> String {
    let mut s = format!(
        "{} run, begins {}, {}",
        name(row.run),
        crate::timefmt::fmt_date_clock(row.run, tz),
        row.state.long()
    );
    match (&row.lead, row.refused()) {
        (_, Some(why)) => s += &format!(". Cannot be shown: {why}"),
        (Ok(lead), None) => s += &format!(". Shown at {}", format_lead(*lead)),
        _ => {}
    }
    if strip.run == Some(row.run) {
        s += ". On the map";
    }
    if strip.reference == Some(row.run) {
        s += ". Reference";
    }
    s
}

pub(crate) fn show(
    ui: &mut egui::Ui,
    strip: &RunStrip,
    sel: Selection,
    compact: bool,
    tz: Zone,
    actions: &mut UiActions,
) {
    if strip.rows.is_empty() || !sel.model.has_lead() {
        return;
    }
    let tall = if compact { 48.0 } else { 26.0 };
    let pick = |run: DateTime<Utc>| Some(PaletteAction::SetModelRun(Some(run.timestamp())));

    // The run on the map between the steps to its neighbours. A swipe along it is a step too.
    let (earlier, later) = (strip.step(false), strip.step(true));
    let top = ui.cursor().min;
    ui.horizontal(|ui| {
        let step = |ui: &mut egui::Ui, to: Option<DateTime<Utc>>, arrow: &str, what: &str| {
            let hint = match to {
                Some(run) => format!("{what} run: {}", name(run)),
                None => format!("No {} run to show", what.to_lowercase()),
            };
            ui.add_enabled(
                to.is_some(),
                egui::Button::new(arrow).min_size(egui::vec2(tall, tall)),
            )
            .named(&hint)
            .clicked()
        };
        if step(ui, earlier, "‹", "Earlier") {
            actions.palette = earlier.and_then(pick);
        }
        let row = strip.run.and_then(|r| strip.row(r));
        let (title, under) = match row {
            Some(row) => (
                name(row.run),
                match &row.lead {
                    Ok(lead) => format!("{} · {}", format_lead(*lead), row.state.long()),
                    Err(why) => why.clone(),
                },
            ),
            None => ("Latest run".into(), "waiting for it".into()),
        };
        let width = (ui.available_width() - tall - ui.spacing().item_spacing.x).max(80.0);
        let (rect, swipe) =
            ui.allocate_exact_size(egui::vec2(width, tall.max(36.0)), egui::Sense::drag());
        let id = swipe.id.with("moved");
        if swipe.drag_started() {
            ui.data_mut(|d| d.insert_temp(id, 0.0f32));
        }
        let moved = ui.data(|d| d.get_temp::<f32>(id)).unwrap_or(0.0) + swipe.drag_delta().x;
        if swipe.dragged() {
            ui.data_mut(|d| d.insert_temp(id, moved));
        }
        if swipe.drag_stopped() {
            ui.data_mut(|d| d.remove::<f32>(id));
            // Dragged to the right, the run before comes in from the left.
            let to = match moved {
                m if m > 40.0 => earlier,
                m if m < -40.0 => later,
                _ => None,
            };
            if let Some(run) = to {
                actions.palette = pick(run);
            }
        }
        let color = ui.visuals().text_color();
        let faint = ui.visuals().weak_text_color();
        let shift = if swipe.dragged() {
            moved.clamp(-24.0, 24.0)
        } else {
            0.0
        };
        let painter = ui.painter_at(rect);
        let line = |text: String, size: f32, color, y: f32| {
            let mut job = egui::text::LayoutJob::simple_singleline(
                text,
                egui::FontId::proportional(size),
                color,
            );
            job.wrap.max_width = width;
            job.wrap.max_rows = 1;
            let g = painter.layout_job(job);
            let x = rect.center().x - g.size().x / 2.0 + shift;
            painter.galley(egui::pos2(x, y - g.size().y / 2.0), g, color);
        };
        line(
            title.clone(),
            15.0,
            color,
            rect.top() + rect.height() * 0.30,
        );
        line(
            under.clone(),
            11.5,
            faint,
            rect.top() + rect.height() * 0.74,
        );
        swipe.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Label, true, format!("{title}, {under}"))
        });
        if step(ui, later, "›", "Later") {
            actions.palette = later.and_then(pick);
        }
    });

    let retry = runs(ui, strip, tall, compact, tz, actions);
    let taken = egui::Rect::from_min_max(top, egui::pos2(ui.max_rect().right(), ui.cursor().top()));
    crate::ui::forecast_window::pass_on_vertical(ui, taken);
    again(ui, retry, tall, actions);
}

/// The runs by themselves, "Latest" before them, for the low sheet of a phone.
pub(crate) fn buttons(
    ui: &mut egui::Ui,
    strip: &RunStrip,
    latest: bool,
    tz: Zone,
    actions: &mut UiActions,
) {
    let tall = 48.0;
    let mut retry = false;
    ui.horizontal(|ui| {
        let text = egui::RichText::new("Latest").size(12.0);
        let b = egui::Button::selectable(latest, text).min_size(egui::vec2(56.0, tall));
        let r = ui.add(b).named_toggle("The newest run that is out", latest);
        if r.clicked() {
            actions.palette = Some(PaletteAction::SetModelRun(None));
        }
        retry = runs(ui, strip, tall, true, tz, actions);
    });
    if let Some(row) = strip.run.and_then(|r| strip.row(r)) {
        ui.weak(format!("{}: {}", name(row.run), row.state.long()));
    }
    again(ui, retry, tall, actions);
}

/// Every run in order, side by side. Whether one gave no answer.
fn runs(
    ui: &mut egui::Ui,
    strip: &RunStrip,
    tall: f32,
    compact: bool,
    tz: Zone,
    actions: &mut UiActions,
) -> bool {
    let pick = |run: DateTime<Utc>| Some(PaletteAction::SetModelRun(Some(run.timestamp())));
    // The strip. It opens at the run on the map and stays where it is put.
    let mut drawn = Vec::new();
    let mut retry = false;
    egui::ScrollArea::horizontal()
        .id_salt("model_run_strip")
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                for row in &strip.rows {
                    let on = strip.run == Some(row.run);
                    let refused = row.refused();
                    let mark = if strip.reference == Some(row.run) {
                        " REF"
                    } else {
                        ""
                    };
                    let text = format!("{}{mark}\n{}", row.run.format("%HZ %a"), row.state.short());
                    let r = ui
                        .add_enabled(
                            refused.is_none(),
                            egui::Button::selectable(on, egui::RichText::new(text).size(12.0))
                                .min_size(egui::vec2(if compact { 74.0 } else { 66.0 }, tall)),
                        )
                        .on_disabled_hover_text(describe(row, strip, tz));
                    if ui.is_rect_visible(r.rect) {
                        drawn.push(row.run.timestamp());
                    }
                    retry |= matches!(row.state, RunState::Failed(_));
                    let id = r.id.with("opened");
                    if on && ui.data(|d| d.get_temp::<i64>(id)) != Some(row.run.timestamp()) {
                        r.scroll_to_me(Some(egui::Align::Center));
                        ui.data_mut(|d| d.insert_temp(id, row.run.timestamp()));
                    }
                    if r.named_toggle(&describe(row, strip, tz), on).clicked() {
                        actions.palette = pick(row.run);
                    }
                }
            });
        });
    // The run on the map is always looked up, wherever the strip is scrolled to.
    drawn.extend(strip.run.map(|r| r.timestamp()));
    note_drawn(ui.ctx(), drawn);
    retry
}

fn again(ui: &mut egui::Ui, retry: bool, tall: f32, actions: &mut UiActions) {
    if retry
        && ui
            .add(egui::Button::new("Check again").min_size(egui::vec2(tall, tall)))
            .on_hover_text("Ask again about the runs that gave no answer")
            .clicked()
    {
        actions.palette = Some(PaletteAction::RetryRuns);
    }
}

/// Whether another run is shown at the same clock time. With two compared it always is.
pub(crate) fn hold(ui: &mut egui::Ui, strip: &RunStrip, tall: f32, actions: &mut UiActions) {
    if strip.rows.is_empty() || strip.reference.is_some() {
        return;
    }
    ui.spacing_mut().interact_size.y = tall;
    let mut keep = strip.keep_valid;
    if ui
        .checkbox(&mut keep, "Hold the valid time")
        .on_hover_text("On: another run is shown at the same clock time. Off: at the same lead.")
        .changed()
    {
        actions.palette = Some(PaletteAction::KeepValidTime(keep));
    }
}
