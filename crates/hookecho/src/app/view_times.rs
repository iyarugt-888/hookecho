//! What a pane says when the views that go with it are not on its scan: a section or a 3D volume
//! of another scan, a 3D view with nothing to draw yet, or a selected scan that is not up.
//!
//! Painted last, over the map, so it holds for the pass it is painted in: the workstation's 3D
//! window is drawn before the panes take their scans, and fluid playback moves the map after it.
//! That window may cover the map, so what is true of it is said over it too.
use super::*;

/// How long strict playback may wait for its next set before the map says so. Shorter waits are
/// the ordinary step from one set to the next.
const SAY_HELD: std::time::Duration = std::time::Duration::from_secs(1);

const WARN: egui::Color32 = egui::Color32::from_rgb(255, 197, 92);

/// The scan and revision a view was made from.
type Of<'a> = (&'a str, u64);

fn clock(name: &str) -> String {
    Identifier::new(name.to_string())
        .date_time()
        .map_or_else(|| name.to_string(), |t| t.format("%H:%M:%SZ").to_string())
}

/// `view` against the map it is read beside, `None` when both are one scan and revision.
fn other_scan(what: &str, view: Of, map: Of) -> Option<String> {
    if view == map {
        None
    } else if view.0 == map.0 {
        Some(format!("{what} is from another update of this scan"))
    } else {
        Some(format!(
            "{what} is {}, map is {}",
            clock(view.0),
            clock(map.0)
        ))
    }
}

impl HookEchoApp {
    /// The section against its pane's map, which it can stay behind while its line is dragged.
    pub(super) fn section_mismatch(&self) -> Option<String> {
        let s = self.xsection_source.as_ref()?;
        let shown = self.section.open && !self.section.kept.history && self.xsection.is_some();
        let v = self.views.get(s.pane).filter(|_| shown)?.volume.as_ref()?;
        other_scan("Section", (&s.volume, s.revision), (&v.name, v.revision()))
    }

    /// Every way in which what is on screen with pane `idx` is not one scan, in words.
    pub(super) fn time_mismatches(&self, idx: usize) -> Vec<String> {
        let mut out = Vec::new();
        let v = &self.views[idx];
        let Some(vol) = v.volume.as_ref() else {
            return out;
        };
        let map = (vol.name.as_str(), vol.revision());
        let selected = v.timeline.current().map(|id| id.name());
        let selected = selected.filter(|n| self.on_timeline(idx) && *n != map.0);
        if let Some(said) = self.strict_hold(idx, selected.is_some(), SAY_HELD) {
            out.push(said);
        } else if let Some(name) = selected.filter(|_| !self.strict_owns(idx)) {
            let why = if v.error.is_some() {
                "could not be loaded"
            } else {
                "is not loaded yet"
            };
            out.push(format!("{} {why}, map is {}", clock(name), clock(map.0)));
        }
        if self.xsection_source.as_ref().is_some_and(|s| s.pane == idx) {
            out.extend(self.section_mismatch());
        }
        if self.show_3d && self.volume3d_supported && idx == self.active {
            // A grid that came after the window was drawn is up in the next pass; until then the
            // window says so itself.
            match &self.vol3d.painted {
                Some((name, revision)) => {
                    out.extend(other_scan("3D volume", (name, *revision), map))
                }
                None if self.vol3d.current => {}
                None if self.vol3d.error.is_some() => {
                    out.push("No 3D volume for this scan".into());
                }
                None => out.push("3D volume is being prepared".into()),
            }
        }
        if let Some(key) = v
            .map_3d
            .enabled
            .then(|| self.current_iso_key(idx))
            .flatten()
        {
            let up = self.iso_mesh[idx].as_ref().is_some_and(|(k, _)| *k == key);
            if !up && !self.loop3d_jobs.came_up_empty(&JobKey::Iso(idx, key)) {
                out.push("3D surface is being prepared".into());
            }
        }
        out
    }

    /// Say it on every pane it is true of.
    pub(super) fn paint_time_mismatches(&self, ui: &egui::Ui, rects: &[egui::Rect], solo: bool) {
        let active = self.active.min(rects.len().saturating_sub(1));
        for (idx, rect) in rects.iter().enumerate() {
            if (solo && idx != active) || idx >= self.views.len() || self.imagery_only(idx) {
                continue;
            }
            let said = self.time_mismatches(idx);
            if said.is_empty() {
                continue;
            }
            let painter = ui.painter_at(*rect);
            let galley = painter.layout(
                format!("\u{26a0} {}", said.join("\n")),
                egui::FontId::proportional(11.0),
                WARN,
                (rect.width() - 90.0).max(120.0),
            );
            // Over the linked time badge; on a phone, over the sheet that covers the map's foot.
            let at = if crate::platform::phone_layout() {
                rect.left_top() + egui::vec2(10.0, if idx == 0 { 76.0 } else { 8.0 })
            } else {
                rect.left_bottom() + egui::vec2(8.0, -galley.size().y - 56.0)
            };
            let back = egui::Rect::from_min_size(at, galley.size()).expand2(egui::vec2(5.0, 3.0));
            painter.rect_filled(back, 3.0, egui::Color32::from_black_alpha(210));
            painter.galley(at, galley, WARN);
        }
        let (Some(view), Some((name, revision))) = (self.vol3d.view_rect, &self.vol3d.painted)
        else {
            return;
        };
        let map = self.views.get(self.active).and_then(|v| v.volume.as_ref());
        let said = map.and_then(|v| other_scan("3D", (name, *revision), (&v.name, v.revision())));
        if let Some(said) = said {
            let layer = egui::LayerId::new(egui::Order::Foreground, "volume3d_other_scan".into());
            let painter = ui.ctx().layer_painter(layer).with_clip_rect(view);
            let font = egui::FontId::proportional(12.0);
            let galley =
                painter.layout(format!("\u{26a0} {said}"), font, WARN, view.width() - 16.0);
            let back = egui::Rect::from_min_size(
                view.min,
                egui::vec2(view.width(), galley.size().y + 8.0),
            );
            painter.rect_filled(back, 0.0, egui::Color32::from_black_alpha(210));
            painter.galley(view.min + egui::vec2(8.0, 4.0), galley, WARN);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_same_scan_and_revision_goes_without_a_word() {
        let map = ("KTLX20130520_200811_V06", 7);
        assert_eq!(other_scan("Section", map, map), None);
        assert_eq!(
            other_scan("Section", ("KTLX20130520_200356_V06", 7), map).unwrap(),
            "Section is 20:03:56Z, map is 20:08:11Z"
        );
        assert_eq!(
            other_scan("3D volume", (map.0, 6), map).unwrap(),
            "3D volume is from another update of this scan"
        );
    }

    /// Scientific linked analysis starts in step; fluid playback is what has to be chosen.
    #[test]
    fn linked_views_start_synchronized() {
        assert!(crate::ui::volume3d_window::Volume3dState::default().strict);
    }
}
