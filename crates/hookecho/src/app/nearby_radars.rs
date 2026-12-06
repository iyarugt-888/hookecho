//! The nearest radars to an open warning: NWS station status for them, when each last swept its
//! lowest tilt (so a radar with newer low-level data shows, even a further one), and switching the
//! active pane to one when it is clicked in the bulletin.

use super::*;

/// How old the NWS station report may get while a bulletin is open before it is fetched again.
const REFRESH: std::time::Duration = std::time::Duration::from_secs(120);

/// How often each nearby radar's newest low-tilt sweep is looked up while a live bulletin is
/// open: about the gap between SAILS low sweeps.
const LOW_REFRESH: std::time::Duration = std::time::Duration::from_secs(60);

type LowArrival = (&'static str, Result<wxdata::low_scan::LowScan, String>);

/// NWS radar-station status and each nearby radar's newest low-tilt sweep, fetched only while a
/// warning bulletin is open.
#[derive(Default)]
pub(crate) struct NearbyRadarStatus {
    report: Option<wxdata::radar_status::Report>,
    rx: Option<std::sync::mpsc::Receiver<Result<wxdata::radar_status::Report, String>>>,
    last_request: Option<wxdata::clock::Instant>,
    /// Per radar: its newest low sweep (once known), and when it was last asked for.
    low: std::collections::HashMap<
        &'static str,
        (Option<wxdata::low_scan::LowScan>, wxdata::clock::Instant),
    >,
    low_pending: std::collections::HashSet<&'static str>,
    low_tx: Option<std::sync::mpsc::Sender<LowArrival>>,
    low_rx: Option<std::sync::mpsc::Receiver<LowArrival>>,
}

impl HookEchoApp {
    /// Once per frame before the bulletin draws: keep the station report fresh while one is open,
    /// stamp each nearby radar with its status, and tell the bulletin which radar is showing.
    pub(crate) fn annotate_nearby_radars(&mut self, ctx: &egui::Context) {
        if self.warning_popup.is_none() {
            return;
        }
        let book = &mut self.nearby_radar_status;
        if let Some(rx) = &book.rx {
            match rx.try_recv() {
                Ok(Ok(report)) => {
                    book.report = Some(report);
                    book.rx = None;
                }
                Ok(Err(e)) => {
                    log::warn!("radar station status: {e}");
                    book.rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => book.rx = None,
            }
        }
        let due = book.rx.is_none() && book.last_request.is_none_or(|at| at.elapsed() >= REFRESH);
        if due {
            book.last_request = Some(wxdata::clock::Instant::now());
            let (tx, rx) = std::sync::mpsc::channel();
            book.rx = Some(rx);
            let http = self.http.clone();
            let ctx = ctx.clone();
            self.spawner.spawn(async move {
                let res = wxdata::radar_status::fetch(&http)
                    .await
                    .map_err(|e| e.to_string());
                let _ = tx.send(res);
                ctx.request_repaint();
            });
        }
        self.request_low_scans(ctx);
        let active_site = self.views[self.active].site.clone();
        let metric = self.metric();
        let tz = self.active_tz();
        let now = chrono::Utc::now();
        let book = &self.nearby_radar_status;
        if let Some(popup) = self.warning_popup.as_mut() {
            popup.active_site = active_site;
            popup.metric = metric;
            popup.tz = tz;
            let live = popup.at.is_none();
            for card in &mut popup.cards {
                for radar in &mut card.radars {
                    radar.status = book.report.as_ref().map(|r| r.availability(radar.id, now));
                    radar.low_scan = if live {
                        book.low.get(radar.id).and_then(|(l, _)| *l)
                    } else {
                        None
                    };
                }
                crate::ui::warning_window::mark_newest_low(&mut card.radars);
            }
        }
    }

    /// While a live warning's bulletin is open: look up when each of its nearby WSR-88Ds last swept
    /// its lowest tilt, again each [`LOW_REFRESH`]. An archived warning's radars are not asked:
    /// their newest scans say nothing about the scrubbed time.
    fn request_low_scans(&mut self, ctx: &egui::Context) {
        let book = &mut self.nearby_radar_status;
        if let Some(rx) = &book.low_rx {
            while let Ok((id, got)) = rx.try_recv() {
                book.low_pending.remove(id);
                let at = wxdata::clock::Instant::now();
                match got {
                    Ok(low) => {
                        book.low.insert(id, (Some(low), at));
                    }
                    Err(e) => {
                        log::debug!("{id} low-tilt scan: {e}");
                        let kept = book.low.get(id).and_then(|(l, _)| *l);
                        book.low.insert(id, (kept, at));
                    }
                }
            }
        }
        let Some(popup) = self.warning_popup.as_ref().filter(|p| p.at.is_none()) else {
            return;
        };
        let due: Vec<&'static str> = popup
            .cards
            .iter()
            .flat_map(|c| c.radars.iter().map(|r| r.id))
            .filter(|id| wxdata::sites::is_nexrad(id))
            .filter(|id| !book.low_pending.contains(id))
            .filter(|id| {
                book.low
                    .get(id)
                    .is_none_or(|(_, at)| at.elapsed() >= LOW_REFRESH)
            })
            .collect();
        if due.is_empty() {
            return;
        }
        if book.low_tx.is_none() {
            let (tx, rx) = std::sync::mpsc::channel();
            book.low_tx = Some(tx);
            book.low_rx = Some(rx);
        }
        for id in due {
            if !book.low_pending.insert(id) {
                continue;
            }
            let tx = book.low_tx.clone().expect("set above");
            let ctx = ctx.clone();
            self.spawner.spawn(async move {
                let got = wxdata::low_scan::latest(id)
                    .await
                    .map_err(|e| e.to_string());
                let _ = tx.send((id, got));
                ctx.request_repaint();
            });
        }
        ctx.request_repaint_after(LOW_REFRESH);
    }

    /// After the bulletin draws: a nearby radar that was clicked becomes the active pane's site.
    /// The bulletin stays open, so the warning can be read against the new radar's scan.
    pub(crate) fn apply_nearby_radar_pick(&mut self) {
        let Some(id) = self.warning_popup.as_mut().and_then(|p| p.pick_site.take()) else {
            return;
        };
        if wxdata::sites::site_by_id(&id).is_none() {
            return;
        }
        let active = self.active;
        if self.views[active].site.as_deref() != Some(id.as_str()) {
            self.views[active].site = Some(id);
            self.cell_popup = None;
            self.detail = None;
            spatial_groups::sync_sites(&mut self.views, active);
        }
    }
}
