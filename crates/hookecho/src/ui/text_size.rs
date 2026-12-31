//! The text size chosen in Android's own settings, followed by the whole app.
//!
//! egui has one zoom and no separate size for text, so a larger text size makes everything larger,
//! as the app's own "UI scale" does. Of the two the larger is used and never both multiplied:
//! somebody who set the app to 130% because it did not follow the phone is not given 169%.

/// As large as the app's own scale goes.
const MOST: f32 = 1.6;
/// The narrowest the screen may get, in points: what the phone's bars and sheets are laid out for.
const NARROWEST: f32 = 240.0;

/// The zoom to draw at: the app's `own` scale, or the `system`'s text size where that is larger
/// and a screen `short` points across its shorter side (at no zoom) has the room.
pub fn zoom(own: f32, system: f32, short: f32) -> f32 {
    if !(system.is_finite() && short.is_finite()) || system <= 1.0 {
        return own;
    }
    own.max(system.min(MOST).min(short / NARROWEST))
}

fn slot() -> egui::Id {
    egui::Id::new("system_text_size")
}

/// The system's text size, 1.0 where it has none to give. Asked for again every two seconds: it
/// is changed behind the app, which is not told.
pub fn system(ctx: &egui::Context) -> f32 {
    #[cfg(target_os = "android")]
    {
        let asked = egui::Id::new("system_text_size_asked");
        let now = (ctx.input(|i| i.time) / 2.0) as i64;
        if ctx.data(|d| d.get_temp::<i64>(asked)) != Some(now) {
            let size = crate::platform::system_font_scale().unwrap_or(1.0);
            set_system(ctx, size);
            ctx.data_mut(|d| d.insert_temp(asked, now));
        }
    }
    ctx.data(|d| d.get_temp(slot())).unwrap_or(1.0)
}

/// What [`system`] answers from now on.
#[cfg(any(target_os = "android", test))]
pub fn set_system(ctx: &egui::Context, size: f32) {
    ctx.data_mut(|d| d.insert_temp(slot(), size));
}

/// Draw at the size `own` and the system ask for. Returns the app's own scale, changed if egui's
/// keyboard zoom was used since the last frame. `applied` is the own scale last handled.
pub fn follow(ctx: &egui::Context, own: f32, applied: f32) -> f32 {
    let drawn = egui::Id::new("ui_zoom_drawn");
    let last: Option<f32> = ctx.data(|d| d.get_temp(drawn));
    let now = ctx.zoom_factor();
    let keys = (own - applied).abs() <= 1e-3 && last.is_some_and(|z| (z - now).abs() > 1e-3);
    let own = if keys { now } else { own };
    let screen = ctx.viewport_rect().size() * now;
    let want = zoom(own, system(ctx), screen.min_elem());
    if (want - now).abs() > 1e-3 {
        ctx.set_zoom_factor(want);
    }
    ctx.data_mut(|d| d.insert_temp(drawn, want));
    own
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_larger_of_the_two_sizes_and_never_their_product() {
        // Nothing asked of the system: the app's own scale, whatever it is.
        for own in [0.5, 0.85, 1.0, 1.6] {
            assert_eq!(zoom(own, 1.0, 390.0), own);
            assert_eq!(zoom(own, 0.85, 390.0), own, "small text shrinks no button");
        }
        assert_eq!(zoom(1.0, 1.3, 390.0), 1.3);
        assert_eq!(zoom(1.3, 1.3, 390.0), 1.3, "not 1.69");
        assert_eq!(zoom(1.5, 1.3, 390.0), 1.5);
        // Android goes to twice the size: as far as there is room, and never below the app's own.
        assert_eq!(zoom(1.0, 2.0, 412.0), 1.6);
        assert!((zoom(1.0, 2.0, 320.0) - 320.0 / 240.0).abs() < 1e-6);
        assert_eq!(zoom(1.5, 2.0, 320.0), 1.5);
        assert_eq!(zoom(1.0, f32::NAN, 390.0), 1.0);
    }

    #[test]
    fn the_size_is_followed_both_ways_and_the_keys_still_change_the_apps_own() {
        let ctx = egui::Context::default();
        let (mut own, mut applied) = (1.0, -1.0);
        let frame = |own: &mut f32, applied: &mut f32| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(390.0, 844.0) / ctx.zoom_factor(),
                )),
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                *own = follow(ui.ctx(), *own, *applied);
                *applied = *own;
            });
        };
        let mut rest = |own: &mut f32| {
            for _ in 0..4 {
                frame(own, &mut applied);
            }
            ctx.zoom_factor()
        };
        assert_eq!(rest(&mut own), 1.0);
        set_system(&ctx, 1.3);
        assert_eq!(rest(&mut own), 1.3);
        assert_eq!(own, 1.0, "the phone's size is not saved as the app's own");
        own = 1.5;
        assert_eq!(rest(&mut own), 1.5);
        own = 1.0;
        set_system(&ctx, 1.0);
        assert_eq!(rest(&mut own), 1.0);
        // Ctrl+= goes to egui, and is kept.
        ctx.set_zoom_factor(1.1);
        assert_eq!(rest(&mut own), 1.1);
        assert_eq!(own, 1.1);
    }
}
