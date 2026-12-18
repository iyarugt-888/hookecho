//! Settings › Watch › Software updates (experimental), Android only: the phone's half of the watch
//! self-update. `WatchUpdateSync.kt` owns the state (`paths::watch_update_status`): the phone's
//! installed build, the sync switch, the last announcement and each paired watch's own report
//! (its installed build, the build it is installing, the PackageInstaller status). This reads that
//! file and sends the actions back over JNI (`platform::watch_update_action`).
#![cfg_attr(not(target_os = "android"), allow(dead_code))]

use serde_json::Value;

/// One paired watch, as it last reported.
#[derive(Debug, Clone, PartialEq, Default)]
pub(super) struct WatchRow {
    pub id: String,
    pub name: String,
    pub connected: bool,
    pub state: String,
    pub installed: String,
    pub available: String,
    pub last_attempt_ms: i64,
    pub last_status: String,
    pub last_error: String,
    pub unattended: bool,
    pub authorized: bool,
    pub device: String,
    pub reported_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub(super) struct Status {
    pub auto: bool,
    pub phone: String,
    pub last_announce: String,
    pub watches: Vec<WatchRow>,
}

/// The label for a watch-side phase (`Phase` in UpdatePolicy.kt).
pub(super) fn phase_label(phase: &str) -> &'static str {
    match phase {
        "UpToDate" => "Up to date",
        "Available" => "Update available",
        "DevBuild" => "Local build",
        "Deferred" => "Deferred",
        "WaitingAuth" => "Waiting for authorization",
        "Downloading" => "Downloading",
        "Verifying" => "Verifying APK",
        "Installing" => "Installing",
        "WaitingConfirm" => "Waiting for system confirmation",
        "Updated" => "Successfully updated",
        "Rejected" => "Installation rejected",
        "Failed" => "Failed",
        _ => "Idle",
    }
}

/// "#812 · abc1234 · 0.9.0", or "local build 0.9.0" for a build without a CI run number.
pub(super) fn build_label(v: &Value) -> String {
    let build = v["build"].as_i64().unwrap_or(0);
    let version = v["version"].as_str().unwrap_or("");
    if build <= 0 {
        return format!("local build {version}").trim().to_string();
    }
    let sha: String = v["sha"].as_str().unwrap_or("").chars().take(7).collect();
    format!("#{build} · {sha} · {version}")
}

/// "12 min ago", "never".
pub(super) fn ago(ms: i64, now_ms: i64) -> String {
    if ms <= 0 {
        return "never".into();
    }
    let m = ((now_ms - ms) / 60_000).max(0);
    match m {
        0 => "just now".into(),
        1..=89 => format!("{m} min ago"),
        90..=2879 => format!("{} h ago", m / 60),
        _ => format!("{} d ago", m / 1440),
    }
}

/// The status file, read leniently: anything missing reads as nothing yet.
pub(super) fn parse(v: &Value) -> Status {
    let connected: Vec<&str> = v["connected"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let mut watches: Vec<WatchRow> = v["watches"]
        .as_object()
        .map(|m| {
            m.iter()
                .map(|(id, w)| {
                    let s = &w["status"];
                    let phase = phase_label(s["phase"].as_str().unwrap_or(""));
                    let message = s["message"].as_str().unwrap_or("");
                    let target = s["target"]["build"].as_i64().unwrap_or(0);
                    let available = s["available"].as_i64().unwrap_or(0).max(target);
                    let code = s["last_status"].as_i64();
                    WatchRow {
                        id: id.clone(),
                        name: w["name"]
                            .as_str()
                            .or_else(|| s["model"].as_str())
                            .unwrap_or(id)
                            .to_string(),
                        connected: connected.contains(&id.as_str()),
                        state: if message.is_empty() {
                            phase.to_string()
                        } else {
                            format!("{phase} · {message}")
                        },
                        installed: if s["installed"].is_object() {
                            build_label(&s["installed"])
                        } else {
                            "not reported".into()
                        },
                        available: if available > 0 {
                            format!("#{available}")
                        } else {
                            "none announced".into()
                        },
                        last_attempt_ms: s["last_attempt"].as_i64().unwrap_or(0),
                        last_status: match code {
                            Some(_) => s["last_status_text"].as_str().unwrap_or("").to_string(),
                            None => "none yet".into(),
                        },
                        last_error: s["last_error"].as_str().unwrap_or("").to_string(),
                        unattended: s["unattended"].as_bool().unwrap_or(false),
                        authorized: s["authorized"].as_bool().unwrap_or(false),
                        device: format!(
                            "{} · API {} · installer {}",
                            s["model"].as_str().unwrap_or("?"),
                            s["sdk"].as_i64().unwrap_or(0),
                            s["installer"].as_str().unwrap_or("?")
                        ),
                        reported_ms: w["received"].as_i64().unwrap_or(0),
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    watches.sort_by(|a, b| b.connected.cmp(&a.connected).then(a.name.cmp(&b.name)));
    let la = &v["last_announce"];
    Status {
        auto: v["auto"].as_bool().unwrap_or(false),
        phone: if v["phone"].is_object() {
            build_label(&v["phone"])
        } else {
            "unknown".into()
        },
        last_announce: la["result"].as_str().unwrap_or("Not yet").to_string(),
        watches,
    }
}

#[cfg(target_os = "android")]
fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// The cached status: re-read every 2 s, and the watches asked for theirs every 30 s.
#[cfg(target_os = "android")]
fn status() -> Status {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static CACHE: Mutex<Option<(Instant, Status)>> = Mutex::new(None);
    static ASKED: Mutex<Option<Instant>> = Mutex::new(None);
    {
        let mut asked = ASKED.lock().unwrap_or_else(|e| e.into_inner());
        if asked.is_none_or(|t| t.elapsed() > Duration::from_secs(30)) {
            *asked = Some(Instant::now());
            crate::platform::watch_update_action("refresh");
        }
    }
    let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((t, s)) = c.as_ref() {
        if t.elapsed() < Duration::from_secs(2) {
            return s.clone();
        }
    }
    let s = crate::paths::watch_update_status()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .map(|v| parse(&v))
        .unwrap_or_default();
    *c = Some((Instant::now(), s.clone()));
    s
}

#[cfg(target_os = "android")]
pub(super) fn section(ui: &mut egui::Ui) {
    ui.separator();
    if ui.button("Watch faces · Tabico and Scope").clicked() {
        crate::platform::watch_update_action("faces");
    }
    ui.strong("Software updates (experimental)");
    let s = status();
    let mut auto = s.auto;
    if ui
        .checkbox(&mut auto, "Automatically synchronize watch updates")
        .on_hover_text(
            "When this phone app is updated, tell paired watches the new build. Each watch then \
             downloads, checks and installs its matching build itself, if its own Software \
             updates settings allow it.",
        )
        .changed()
    {
        crate::platform::watch_update_action(if auto { "auto:on" } else { "auto:off" });
    }
    ui.label(format!("Installed phone build: {}", s.phone));
    ui.label(format!("Last announcement: {}", s.last_announce));
    ui.horizontal_wrapped(|ui| {
        if ui
            .button("Check for updates now")
            .on_hover_text("Announce this phone's build and ask every connected watch to check.")
            .clicked()
        {
            crate::platform::watch_update_action("check");
        }
        if ui
            .button("Retry pending watch update")
            .on_hover_text("Ask the watches to try their pending update again.")
            .clicked()
        {
            crate::platform::watch_update_action("retry");
        }
    });
    if s.watches.is_empty() {
        ui.weak("No watch has reported yet. Open HookEcho on the watch once.");
    }
    let now = now_ms();
    for w in &s.watches {
        ui.group(|ui| {
            ui.horizontal(|ui| {
                ui.strong(&w.name);
                if w.connected {
                    ui.label("· connected");
                } else {
                    ui.colored_label(
                        egui::Color32::from_rgb(230, 160, 60),
                        "· Watch disconnected",
                    );
                }
            });
            ui.label(format!("State: {}", w.state));
            ui.label(format!("Installed watch build: {}", w.installed));
            ui.label(format!("Available watch build: {}", w.available));
            ui.label(format!(
                "Last update attempt: {}",
                ago(w.last_attempt_ms, now)
            ));
            ui.label(format!("Last PackageInstaller status: {}", w.last_status));
            if !w.last_error.is_empty() {
                ui.colored_label(
                    egui::Color32::from_rgb(230, 90, 80),
                    format!("Last installation error: {}", w.last_error),
                );
            }
            ui.label(format!(
                "Unattended installation: {} · Installation authorization: {}",
                if w.unattended { "on" } else { "off" },
                if w.authorized {
                    "granted"
                } else {
                    "not granted"
                }
            ));
            ui.weak(format!(
                "{} · reported {}",
                w.device,
                ago(w.reported_ms, now)
            ));
        });
    }
    ui.weak(
        "Unattended installation and its one-time authorization are set on the watch: \
         HookEcho › Settings › Software updates. Android decides whether an update needs a tap.",
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_watch_report_reads_into_the_settings_rows() {
        let v: Value = serde_json::from_str(
            r#"{"auto":true,
                "phone":{"build":812,"sha":"0123456789abcdef0123456789abcdef01234567","version":"0.9.0"},
                "last_announce":{"at":1,"result":"Announced (phone updated)"},
                "connected":["n1"],
                "watches":{
                  "n1":{"name":"Pixel Watch 4","received":1000,
                        "status":{"phase":"WaitingConfirm","message":"Confirm the install on the watch",
                                  "target":{"build":812},"available":812,"last_attempt":5,
                                  "last_status":-1,"last_status_text":"PENDING_USER_ACTION",
                                  "last_error":"","unattended":true,"authorized":true,
                                  "installed":{"build":800,"sha":"fedcba9876543210fedcba9876543210fedcba98","version":"0.9.0"},
                                  "model":"Google Pixel Watch 4","sdk":34,"installer":"io.hookecho.HookEcho"}},
                  "n2":{"status":{"phase":"Updated","model":"Samsung SM-L705"}}}}"#,
        )
        .unwrap();
        let s = parse(&v);
        assert!(s.auto);
        assert_eq!(s.phone, "#812 · 0123456 · 0.9.0");
        assert_eq!(s.watches.len(), 2);
        let w = &s.watches[0];
        assert_eq!(w.name, "Pixel Watch 4");
        assert!(w.connected);
        assert_eq!(
            w.state,
            "Waiting for system confirmation · Confirm the install on the watch"
        );
        assert_eq!(w.installed, "#800 · fedcba9 · 0.9.0");
        assert_eq!(w.available, "#812");
        assert_eq!(w.last_status, "PENDING_USER_ACTION");
        let w2 = &s.watches[1];
        assert!(!w2.connected);
        assert_eq!(w2.name, "Samsung SM-L705");
        assert_eq!(w2.state, "Successfully updated");
        assert_eq!(w2.installed, "not reported");
        assert_eq!(w2.last_status, "none yet");
    }

    #[test]
    fn an_empty_or_missing_file_reads_as_nothing_yet() {
        let s = parse(&Value::Null);
        assert!(!s.auto);
        assert!(s.watches.is_empty());
        assert_eq!(s.phone, "unknown");
        assert_eq!(
            build_label(&serde_json::json!({"build":0,"version":"0.9.0"})),
            "local build 0.9.0"
        );
        assert_eq!(ago(0, 10), "never");
        assert_eq!(ago(1, 1 + 5 * 60_000), "5 min ago");
        assert_eq!(ago(1, 1 + 3 * 3_600_000), "3 h ago");
    }
}
