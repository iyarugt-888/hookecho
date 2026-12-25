//! The program output's own dated overlays. Warnings, discussions, storm reports and what is drawn
//! with them are kept for one time, the operator's active pane's. A program pane at another time
//! would be drawn with the wrong ones: this afternoon's warnings over an archived scan, or an old
//! outbreak's over live radar. While the two differ, the output gets a second set, built for its
//! own time and kept in a slot of its own on the GPU, and the operator's is put back after it.
//!
//! A set still being fetched is empty, never another time's. Storm cells are tracked for the
//! active pane only, so an archived program apart from it shows none.
use super::*;
use std::mem::swap;

/// How long to wait before asking again for a set that did not come.
const RETRY: std::time::Duration = std::time::Duration::from_secs(10);

/// Everything of `HookEchoApp` that belongs to one time's overlays.
struct Set {
    shown: [Option<i64>; 3],
    cells: Option<((usize, String, usize), Vec<Cell>)>,
    overlays: Vec<GeoFeature>,
    layer: Vec<Option<(u64, usize)>>,
    gen: u64,
    built_gen: u64,
    zoom_bucket: i32,
    imported_visible: u64,
    theme: crate::settings::Theme,
    globe: bool,
    ready: bool,
    pending: Option<OverlayUpload>,
}

/// What a set was built from: its time, the operator's own set (everything undated changes with
/// that), and which archived sets had arrived.
type Key = (Option<i64>, u64, [bool; 2]);

#[derive(Default)]
pub(crate) struct ProgramOverlays {
    set: Option<Box<Set>>,
    key: Option<Key>,
    /// Between `begin_program_overlays` and `end_program_overlays`: the app holds program's set
    /// and this holds the operator's.
    drawing: bool,
    asked: [Option<(i64, Instant)>; 3],
}

impl ProgramOverlays {
    pub(crate) fn drawing(&self) -> bool {
        self.drawing
    }

    /// Whether to fetch set `kind` for bucket `b`: once, and again after a while if it never came.
    fn ask(&mut self, kind: usize, b: i64) -> bool {
        let now = Instant::now();
        let asked = self.asked[kind];
        let again = asked.is_none_or(|(was, at)| was != b || now.duration_since(at) >= RETRY);
        if again {
            self.asked[kind] = Some((b, now));
        }
        again
    }
}

impl HookEchoApp {
    fn swap_overlay_set(&mut self) {
        let Some(s) = self.output.overlays.set.as_deref_mut() else {
            return;
        };
        swap(&mut self.arch_warn_shown, &mut s.shown[0]);
        swap(&mut self.arch_md_shown, &mut s.shown[1]);
        swap(&mut self.arch_lsr_shown, &mut s.shown[2]);
        swap(&mut self.archive_cells, &mut s.cells);
        swap(&mut self.overlays, &mut s.overlays);
        swap(&mut self.overlay_layer, &mut s.layer);
        swap(&mut self.overlay_gen, &mut s.gen);
        swap(&mut self.built_gen, &mut s.built_gen);
        swap(&mut self.built_zoom_bucket, &mut s.zoom_bucket);
        swap(&mut self.built_imported_visible, &mut s.imported_visible);
        swap(&mut self.built_theme, &mut s.theme);
        swap(&mut self.built_globe, &mut s.globe);
        swap(&mut self.overlay_ready, &mut s.ready);
        swap(&mut self.pending_overlay, &mut s.pending);
    }

    /// Before program's pane `idx` is drawn: put its own overlays in place if it is at another
    /// time than the operator's pane. True when it did, and [`Self::end_program_overlays`] is due.
    pub(super) fn begin_program_overlays(&mut self, ctx: &egui::Context, idx: usize) -> bool {
        use chrome::broadcast::warning_bucket;
        let bucket = warning_bucket(&self.views[idx]);
        if bucket == warning_bucket(&self.views[self.active]) {
            self.output.overlays = ProgramOverlays::default();
            return false;
        }
        // One request a kind is answered at a time, the newest (`RequestLane`), so the operator's
        // goes first and this waits for it.
        let free = [
            self.arch_warn_inflight.is_none(),
            self.arch_md_inflight.is_none(),
            self.arch_lsr_inflight.is_none(),
        ];
        let half_hour = bucket.map(|b| b * 300 / 1800);
        if let (Some(b), Some(h)) = (bucket, half_hour) {
            let o = &mut self.output.overlays;
            let mut due = Vec::new();
            if free[0] && !self.arch_warns.contains(&b) && o.ask(0, b) {
                due.push(OverlaySource::ArchiveWarnings(b));
            }
            if free[1] && self.filters.show_mds && !self.arch_mds.contains(&b) && o.ask(1, b) {
                due.push(OverlaySource::ArchiveMds(b));
            }
            let reports = self.show_storm_reports || self.filters.show_tornado_id;
            if free[2] && reports && !self.arch_lsr.contains(&h) && o.ask(2, h) {
                due.push(OverlaySource::StormReports(Some(h)));
            }
            for source in due {
                self.spawn_overlay(ctx, source);
            }
        }
        let have = |b: i64| [self.arch_warns.contains(&b), self.arch_mds.contains(&b)];
        let key = (bucket, self.overlay_gen, bucket.map_or([true; 2], have));
        self.output.overlays.set.get_or_insert_with(|| {
            Box::new(Set {
                shown: [None; 3],
                cells: None,
                overlays: Vec::new(),
                layer: Vec::new(),
                gen: 0,
                built_gen: u64::MAX,
                zoom_bucket: i32::MIN,
                imported_visible: 0,
                theme: self.settings.theme,
                globe: self.settings.globe,
                ready: false,
                pending: None,
            })
        });
        self.swap_overlay_set();
        self.output.overlays.drawing = true;
        self.arch_warn_shown = bucket;
        self.arch_md_shown = bucket.filter(|_| self.filters.show_mds);
        self.arch_lsr_shown = half_hour;
        if self.output.overlays.key != Some(key) {
            self.output.overlays.key = Some(key);
            self.rebuild_overlays();
        }
        // Its fills and lines are cut for the zoom it is seen at.
        let active = std::mem::replace(&mut self.active, idx);
        self.sync_overlay();
        self.active = active;
        true
    }

    /// Put the operator's overlays back.
    pub(super) fn end_program_overlays(&mut self) {
        self.swap_overlay_set();
        self.output.overlays.drawing = false;
    }
}
