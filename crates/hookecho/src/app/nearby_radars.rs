//! The nearest radars to an open warning: NWS station status for them, and switching the active
//! pane to one when it is clicked in the bulletin.

use super::*;

/// How old the NWS station report may get while a bulletin is open before it is fetched again.
const REFRESH: std::time::Duration = std::time::Duration::from_secs(120);

/// NWS radar-station status, fetched only while a warning bulletin is open.
#[derive(Default)]
pub(crate) struct NearbyRadarStatus {
    report: Option<wxdata::radar_status::Report>,
    rx: Option<std::sync::mpsc::Receiver<Result<wxdata::radar_status::Report, String>>>,
    last_request: Option<wxdata::clock::Instant>,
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
        let active_site = self.views[self.active].site.clone();
        let metric = self.metric();
        let now = chrono::Utc::now();
        let report = self.nearby_radar_status.report.as_ref();
        if let Some(popup) = self.warning_popup.as_mut() {
            popup.active_site = active_site;
            popup.metric = metric;
            for radar in popup.cards.iter_mut().flat_map(|c| c.radars.iter_mut()) {
                radar.status = report.map(|r| r.availability(radar.id, now));
            }
        }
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
