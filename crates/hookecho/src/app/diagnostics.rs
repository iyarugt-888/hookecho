//! The local diagnostics bundle: what Settings › Export diagnostics writes.

use super::request_book::LiveDeliveries;
use super::*;

impl HookEchoApp {
    /// Every active source's health as the diagnostics bundle and the local API report it.
    pub(crate) fn diagnostics_source_health(&mut self) -> Vec<DiagnosticsSourceHealth> {
        let entries = self.source_entries();
        ui::source_health_window::active_health_rows(&entries)
            .into_iter()
            .map(DiagnosticsSourceHealth::from)
            .collect()
    }

    /// ROADMAP_NEW N4's local diagnostics bundle: app version, platform, renderer, every active
    /// source's current health, recent warnings/errors, on-disk cache size, and the process-life
    /// performance counters, as one exportable JSON. Deliberately absent: no location history, no
    /// API keys, no filesystem paths of the user's own — the same discipline `crash.rs`'s own
    /// panic report already commits to.
    pub(crate) fn export_diagnostics_bundle(&mut self) {
        let source_health = self.diagnostics_source_health();
        let live_revision_traces: Vec<_> = self
            .views
            .iter()
            .flat_map(|v| v.live_revision_traces())
            .collect();
        let bundle = DiagnosticsBundle {
            generated_at: chrono::Utc::now().to_rfc3339(),
            version: ui::about_window::VERSION,
            platform: std::env::consts::OS,
            renderer: self.gpu_info.clone(),
            cache_bytes: crate::paths::cache_dir_bytes(),
            performance_counters: wxdata::stats::snapshot().into_iter().collect(),
            source_health,
            live_latency_summary: crate::render::live_latency::summarise(&live_revision_traces),
            live_revision_traces,
            live_deliveries: self
                .views
                .iter()
                .enumerate()
                .map(|(pane, v)| LiveDeliveries {
                    pane,
                    site: v.site.clone(),
                    provider: v.live_scan.provider.clone(),
                    tally: v.live_tally.clone(),
                })
                .collect(),
            recent_warnings: crate::devlog::recent_warnings(200),
        };
        let json = match serde_json::to_string_pretty(&bundle) {
            Ok(json) => json,
            Err(e) => {
                log::warn!("diagnostics export failed: {e}");
                self.toast(ToastKind::Error, format!("Diagnostics export failed: {e}"));
                return;
            }
        };
        match crate::dialog::save_bytes("hookecho-diagnostics.json", "json", json.as_bytes()) {
            crate::dialog::Saved::Where(w) => {
                self.toast(ToastKind::Success, format!("Diagnostics saved to {w}"))
            }
            crate::dialog::Saved::Failed(e) => {
                log::warn!("diagnostics export failed: {e}");
                self.toast(ToastKind::Error, format!("Diagnostics export failed: {e}"));
            }
            crate::dialog::Saved::Cancelled => {}
        }
    }
}
