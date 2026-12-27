//! What the phone gives someone who cannot see it or does not use a finger: a tidy accessibility
//! tree, a ring around what has the focus, and whether such a reader is at work, so that nothing
//! closes under them. On Android it also carries the tree to TalkBack and Switch Access.

use egui::accesskit::{Action, NodeId, Role, TreeUpdate};
use std::sync::atomic::{AtomicBool, Ordering};

/// The last press came from a key, a switch or a screen reader, not from a finger or a mouse.
static BY_READER: AtomicBool = AtomicBool::new(false);

/// Whether somebody is moving by focus. Controls that go away by themselves wait while they do.
pub fn in_use() -> bool {
    BY_READER.load(Ordering::Relaxed)
}

/// Icon-font glyphs have no sound: a reader says "private use" or nothing at all.
fn spoken(s: &str) -> String {
    let mut out = String::new();
    for word in s
        .split(|c: char| c.is_whitespace() || ('\u{e000}'..='\u{f8ff}').contains(&c))
        .filter(|w| !w.is_empty())
    {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
}

/// Take the glyphs out of every name, and take what then has none (a popup's own background, a
/// panel, a scroll bar) out of the way of a reader stepping from one control to the next.
pub fn tidy(update: &mut TreeUpdate) {
    let glyph = |s: &str| s.chars().any(|c| ('\u{e000}'..='\u{f8ff}').contains(&c));
    for (_, node) in &mut update.nodes {
        if let Some(s) = node.label().filter(|s| glyph(s)).map(spoken) {
            node.set_label(s);
        }
        if node.role() == Role::Label {
            if let Some(s) = node.value().filter(|s| glyph(s)).map(spoken) {
                node.set_value(s);
            }
        }
        let silent = node.label().unwrap_or_default().is_empty()
            && node.value().unwrap_or_default().is_empty();
        match node.role() {
            // egui's own, no wider than a finger, and the list under it scrolls by its rows.
            Role::Unknown | Role::ScrollBar if silent => {
                node.remove_action(Action::Click);
                node.remove_action(Action::Focus);
            }
            Role::Label if silent => node.set_hidden(),
            // Only so that its text can be picked out with a mouse; nothing happens on a press.
            Role::Label if !node.supports_action(Action::Focus) => {
                node.remove_action(Action::Click);
            }
            _ => {}
        }
        if node.is_hidden() {
            node.remove_action(Action::Click);
            node.remove_action(Action::Focus);
        }
    }
}

/// While this is called, only what is in `id` is read: a panel the rest of the screen waits for.
pub fn only(ctx: &egui::Context, id: egui::Id) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| d.insert_temp(egui::Id::new("reader_only"), (pass, id)));
}

/// Hide everything beside the way down to `keep`, if it is in the tree. Not what cuts in by
/// itself: a new warning is read whatever is open.
fn contain(update: &mut TreeUpdate, keep: NodeId) {
    let mut above = std::collections::HashMap::new();
    for (id, node) in &update.nodes {
        for child in node.children() {
            above.insert(*child, *id);
        }
    }
    if !update.nodes.iter().any(|(id, _)| *id == keep) {
        return;
    }
    let mut way = vec![keep];
    while let Some(up) = above.get(way.last().unwrap()) {
        way.push(*up);
    }
    let mut urgent = Vec::new();
    for (id, node) in &update.nodes {
        if node.live() == Some(egui::accesskit::Live::Assertive) {
            urgent.push(*id);
            while let Some(up) = above.get(urgent.last().unwrap()) {
                urgent.push(*up);
            }
        }
    }
    let beside: Vec<NodeId> = way[1..]
        .iter()
        .filter_map(|id| update.nodes.iter().find(|(n, _)| n == id))
        .flat_map(|(_, node)| node.children().to_vec())
        .filter(|child| !way.contains(child) && !urgent.contains(child))
        .collect();
    for (id, node) in &mut update.nodes {
        if beside.contains(id) {
            node.set_hidden();
        }
    }
}

/// Say `label` with a value of its own ("3 of 12, 2:40 PM"), which `WidgetInfo` cannot.
pub fn describe(ctx: &egui::Context, id: egui::Id, role: Role, label: &str, value: &str) {
    ctx.accesskit_node_builder(id, |node| {
        node.set_role(role);
        node.set_label(label);
        node.set_value(value);
    });
}

/// Have `id` read out when it appears or its words change, and not before or after: `now` cuts
/// in, for a warning; otherwise it waits its turn.
pub fn announce(ctx: &egui::Context, id: egui::Id, words: &str, now: bool) {
    ctx.accesskit_node_builder(id, |node| {
        node.set_label(words);
        node.set_live(if now {
            egui::accesskit::Live::Assertive
        } else {
            egui::accesskit::Live::Polite
        });
    });
}

/// Leave a part out of what is read, where the whole already says it.
pub fn unread(ctx: &egui::Context, id: egui::Id) {
    ctx.accesskit_node_builder(id, |node| node.set_hidden());
}

/// How many times a reader asked `id` to go up (`+`) or down (`-`) since the last frame.
pub fn steps(ctx: &egui::Context, id: egui::Id) -> i32 {
    ctx.input(|i| {
        let n = |a| i.num_accesskit_action_requests(id, a) as i32;
        n(Action::Increment) - n(Action::Decrement)
    })
}

#[derive(Default)]
pub struct Reader {
    /// The last tree sent, so that a screen nobody touches sends nothing.
    sent: Vec<(NodeId, egui::accesskit::Node)>,
    #[cfg(target_os = "android")]
    bridge: android::Bridge,
}

impl egui::Plugin for Reader {
    fn debug_name(&self) -> &'static str {
        "reader"
    }

    fn input_hook(&mut self, _ctx: &egui::Context, input: &mut egui::RawInput) {
        #[cfg(target_os = "android")]
        self.bridge.requests(_ctx, input);
        for e in &input.events {
            match e {
                egui::Event::AccessKitActionRequest(_)
                | egui::Event::Key {
                    key: egui::Key::Tab,
                    pressed: true,
                    ..
                } => BY_READER.store(true, Ordering::Relaxed),
                egui::Event::PointerButton { pressed: true, .. } => {
                    BY_READER.store(false, Ordering::Relaxed);
                }
                _ => {}
            }
        }
    }

    /// Most of the phone's buttons are painted by hand and egui marks the focused one in none.
    fn on_end_pass(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx();
        if !in_use() || ctx.text_edit_focused() {
            return;
        }
        let Some(r) = ctx
            .memory(|m| m.focused())
            .and_then(|id| ctx.read_response(id))
        else {
            return;
        };
        let p = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Tooltip,
            egui::Id::new("reader_focus"),
        ));
        // Two tones, so it shows on the map, on a panel and on an accent-coloured button.
        let rect = r.rect.shrink(1.0).intersect(ctx.content_rect());
        for (w, c) in [(5.0, egui::Color32::BLACK), (2.5, egui::Color32::WHITE)] {
            p.rect_stroke(rect, 6.0, (w, c), egui::StrokeKind::Inside);
        }
    }

    fn output_hook(&mut self, _ctx: &egui::Context, output: &mut egui::FullOutput) {
        let Some(update) = &mut output.platform_output.accesskit_update else {
            return;
        };
        tidy(update);
        let only: Option<(u64, egui::Id)> = _ctx.data(|d| d.get_temp(egui::Id::new("reader_only")));
        // The pass just ended is one behind the count.
        if let Some((_, id)) = only.filter(|(pass, _)| pass + 1 >= _ctx.cumulative_pass_nr()) {
            contain(update, id.accesskit_id());
        }
        let changed = update.nodes != self.sent;
        if changed {
            self.sent = update.nodes.clone();
        }
        #[cfg(target_os = "android")]
        self.bridge.show(_ctx, update, changed);
        #[cfg(not(target_os = "android"))]
        let _ = changed;
    }
}

#[cfg(any(target_os = "android", test))]
mod startup;

/// eframe builds the tree on Android and gives it to nobody. It could be told to (a feature of
/// `accesskit_winit`), but it attaches once, at the first start, and Android gives an app a new
/// window every time it comes back: after one look at another app the screen would be silent. The
/// view under the window stays, so this attaches to that, once, and keeps it.
#[cfg(target_os = "android")]
mod android {
    use egui::accesskit::{ActionHandler, ActionRequest, ActivationHandler, NodeId, TreeUpdate};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct Shared {
        /// Something asked for the tree; until then none is made.
        wanted: AtomicBool,
        /// Its own first look has to be a whole tree, whatever was sent before.
        fresh: AtomicBool,
        asked: Mutex<Vec<ActionRequest>>,
    }

    struct Handler(Arc<Shared>, egui::Context);

    impl ActivationHandler for Handler {
        fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
            self.0.wanted.store(true, Ordering::Relaxed);
            self.0.fresh.store(true, Ordering::Relaxed);
            self.1.request_repaint();
            None
        }
    }

    impl ActionHandler for Handler {
        fn do_action(&mut self, request: ActionRequest) {
            self.0.asked.lock().unwrap().push(request);
            self.1.request_repaint();
        }
    }

    #[derive(Default)]
    pub struct Bridge {
        shared: Arc<Shared>,
        adapter: Option<accesskit_android::InjectingAdapter>,
        startup: super::startup::Startup,
        focus: Option<NodeId>,
    }

    impl Bridge {
        pub fn requests(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
            let now = wxdata::clock::Instant::now();
            if self.startup.due(now) {
                let result = attach(&self.shared, ctx);
                let retry = self
                    .startup
                    .finish(wxdata::clock::Instant::now(), matches!(&result, Ok(None)));
                match result {
                    Ok(Some(a)) => self.adapter = Some(a),
                    Ok(None) => match retry {
                        Some(delay) => ctx.request_repaint_after(delay),
                        None => {
                            log::warn!("screen reader support timed out waiting for Android's view")
                        }
                    },
                    Err(e) => log::warn!("screen reader support is not available: {e}"),
                }
            } else if let Some(delay) = self.startup.remaining(now) {
                // An unrelated repaint may have consumed the scheduled wakeup early.
                ctx.request_repaint_after(delay);
            }
            if self.shared.wanted.load(Ordering::Relaxed) {
                ctx.enable_accesskit();
            }
            let asked = std::mem::take(&mut *self.shared.asked.lock().unwrap());
            input
                .events
                .extend(asked.into_iter().map(egui::Event::AccessKitActionRequest));
        }

        pub fn show(&mut self, _ctx: &egui::Context, update: &TreeUpdate, changed: bool) {
            let moved = self.focus.replace(update.focus) != Some(update.focus);
            let fresh = self.shared.fresh.swap(false, Ordering::Relaxed);
            if let (Some(a), true) = (&mut self.adapter, changed || moved || fresh) {
                a.update_if_active(|| update.clone());
            }
        }
    }

    fn attach(
        shared: &Arc<Shared>,
        ctx: &egui::Context,
    ) -> Result<Option<accesskit_android::InjectingAdapter>, String> {
        use jni::objects::JObject;
        let Some(app) = crate::platform::android::app() else {
            return Ok(None);
        };
        let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr() as *mut jni::sys::JavaVM) }
            .map_err(|e| e.to_string())?;
        // For good: the adapter asks for this thread's environment on every update.
        let mut env = vm
            .attach_current_thread_permanently()
            .map_err(|e| e.to_string())?;
        let activity = unsafe { JObject::from_raw(app.activity_as_ptr() as jni::sys::jobject) };
        let view = env
            .get_field(
                &activity,
                "mSurfaceView",
                "Lcom/google/androidgamesdk/GameActivity$InputEnabledSurfaceView;",
            )
            .and_then(|v| v.l());
        let view = match view {
            Ok(v) if !v.is_null() => v,
            Ok(_) => return Ok(None),
            Err(e) => {
                let _ = env.exception_clear();
                return Err(e.to_string());
            }
        };
        let handler = || Handler(shared.clone(), ctx.clone());
        Ok(Some(accesskit_android::InjectingAdapter::new(
            &mut env,
            &view,
            handler(),
            handler(),
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_glyph_is_never_read_out_and_what_is_left_nameless_is_passed_over() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut out = ctx.run_ui(Default::default(), |ui| {
            ui.label("\u{e4e2}");
            ui.label("\u{e4e2}  Alerts");
            let _ = ui.button("\u{e123} Save");
            ui.allocate_response(egui::vec2(40.0, 40.0), egui::Sense::click());
        });
        let mut update = out.platform_output.accesskit_update.take().unwrap();
        tidy(&mut update);
        let of = |role| {
            let nodes = update.nodes.iter().map(|(_, n)| n);
            nodes.filter(|n| n.role() == role).collect::<Vec<_>>()
        };
        let labels = of(Role::Label);
        assert!(labels.iter().any(|n| n.value() == Some("Alerts")));
        assert!(labels
            .iter()
            .any(|n| n.value() == Some("") && n.is_hidden()));
        assert_eq!(of(Role::Button)[0].label(), Some("Save"));
        assert!(of(Role::Unknown)
            .iter()
            .all(|n| !n.supports_action(Action::Click) && !n.supports_action(Action::Focus)));
    }
}
