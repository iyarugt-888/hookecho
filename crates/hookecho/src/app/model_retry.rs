//! A forecast hour that could not be read: said once under "Recent service errors", with a way to
//! ask for that same hour of that same run again.
use super::*;
use crate::model_browser::format_lead;
use crate::model_pane::ModelControls;

/// What failed, and the controls it was asked for with.
#[derive(Debug, Clone)]
pub(crate) struct ModelRetry {
    request: ModelRequest,
    controls: ModelControls,
}

impl ModelRetry {
    /// "HRRR 12Z F+6h".
    pub fn name(&self) -> String {
        let c = &self.controls;
        let run = c
            .model_run
            .map_or("latest".into(), |r| r.format("%HZ").to_string());
        format!(
            "{} {run} {}",
            c.model_sel.model.label(),
            format_lead(c.lead_min())
        )
    }
}

impl HookEchoApp {
    /// The pane that shows `request`, or compares with it.
    fn pane_asking(&self, request: ModelRequest) -> Option<usize> {
        (0..self.views.len()).find(|&i| {
            self.views[i].fields_on.contains(&request.layer())
                && (self.selected_model_request_for(i, request.layer()) == Some(request)
                    || self.compared_sides(i).contains(&request))
        })
    }

    pub(super) fn model_failed(&mut self, request: ModelRequest, err: &str) {
        // What was only read ahead is asked for again when it is turned to.
        let Some(idx) = self.pane_asking(request) else {
            return;
        };
        let mut controls = self.views[idx].models.clone();
        if let Some(run) = request.run() {
            controls.model_run = Some(run);
        }
        if let Some(lead) = request.lead_min() {
            controls.set_lead(lead, Utc::now());
        }
        let retry = ModelRetry { request, controls };
        let text = format!(
            "{} {} unavailable — {}",
            retry.name(),
            request.product_name(),
            super::run_compare::brief(err)
        );
        // Asked for by itself every few minutes: told once until it is asked for by hand.
        if self
            .feed_errors_told
            .get(&text)
            .is_some_and(|t| t.elapsed().as_secs() < 1800)
        {
            return;
        }
        self.feed_errors_told.insert(text.clone(), Instant::now());
        self.push_toast(Toast {
            text,
            kind: ToastKind::Error,
            at: Instant::now(),
            retry: Some(Box::new(retry)),
        });
    }

    /// Ask for a failed hour again: where it is on the map, or by turning the active pane to it.
    /// The run others are compared with stays as it is.
    pub(crate) fn retry_model(&mut self, r: ModelRetry) {
        self.service_failures
            .retain(|t| t.retry.as_ref().is_none_or(|x| x.request != r.request));
        let name = format!("{} ", r.name());
        self.feed_errors_told.retain(|k, _| !k.starts_with(&name));
        if let Some(idx) = self.pane_asking(r.request) {
            self.active = idx;
        } else {
            let v = &mut self.views[self.active];
            let old = v.models.model_sel.layer();
            v.fields_on.remove(&old);
            v.models = r.controls;
            v.fields_on.insert(v.models.model_sel.layer());
            v.fields_on.insert(r.request.layer());
            self.drop_hold();
            self.activate_model_timeline();
        }
        if let Some(slot) = self.model_fields.get_mut(&r.request) {
            slot.state.last_fetch = None;
        }
    }

    /// Failures whose hour has come since are no longer failures.
    pub(super) fn drop_answered(&mut self) {
        let fields = &self.model_fields;
        self.service_failures.retain(|t| {
            t.retry.as_ref().is_none_or(|r| {
                fields
                    .get(&r.request)
                    .is_none_or(|slot| !slot.state.model_ready(r.request))
            })
        });
    }
}
