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
/// More than one may be, and then what is in any of them is.
pub fn only(ctx: &egui::Context, id: egui::Id) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| {
        let kept: &mut (u64, Vec<egui::Id>) = d.get_temp_mut_or_default(only_id());
        if kept.0 != pass {
            *kept = (pass, Vec::new());
        }
        kept.1.push(id);
    });
}

fn only_id() -> egui::Id {
    egui::Id::new("reader_only")
}

/// The menu that is open and those opened from it. A finger's press beside one shuts it, so what
/// is beside it does not do what it says.
fn menus(ctx: &egui::Context) -> Vec<egui::Id> {
    let layers = ctx.memory(|m| m.areas().visible_layer_ids());
    let open = layers.iter().map(|l| l.id);
    let mut all: Vec<_> = open
        .filter(|id| egui::Popup::is_id_open(ctx, *id))
        .take(1)
        .collect();
    while let Some(last) = all.last() {
        match egui::containers::menu::MenuState::from_id(ctx, *last, |s| s.open_item) {
            Some(id) if !all.contains(&id) => all.push(id),
            _ => break,
        }
    }
    all
}

/// Hide everything beside the way down to what is in `keep`, if any of it is in the tree. Not
/// what cuts in by itself: a new warning is read whatever is open. Returns where the focus has to
/// go if it was left on something hidden, or nothing if it may stay.
fn contain(update: &mut TreeUpdate, keep: &[NodeId]) -> Option<NodeId> {
    let nodes: std::collections::HashMap<NodeId, usize> = update
        .nodes
        .iter()
        .enumerate()
        .map(|(i, (id, _))| (*id, i))
        .collect();
    let mut above = std::collections::HashMap::new();
    for (id, node) in &update.nodes {
        for child in node.children() {
            above.insert(*child, *id);
        }
    }
    let keep: Vec<NodeId> = keep
        .iter()
        .filter(|id| nodes.contains_key(id))
        .copied()
        .collect();
    if keep.is_empty() {
        return None;
    }
    let up = |from: NodeId| std::iter::successors(Some(from), |id| above.get(id).copied());
    let urgent = update
        .nodes
        .iter()
        .filter(|(_, node)| node.live() == Some(egui::accesskit::Live::Assertive))
        .map(|(id, _)| *id);
    // What stays, and what is above it and may lose its other children.
    let way: std::collections::HashSet<NodeId> =
        keep.iter().copied().chain(urgent).flat_map(up).collect();
    let inside = |id: NodeId| up(id).any(|id| keep.contains(&id));
    let beside: Vec<usize> = way
        .iter()
        .filter(|id| !inside(**id))
        .filter_map(|id| nodes.get(id))
        .flat_map(|i| update.nodes[*i].1.children())
        .filter(|child| !way.contains(child))
        .filter_map(|child| nodes.get(child).copied())
        .collect();
    let mut go = None;
    if !inside(update.focus) {
        let mut next: Vec<NodeId> = keep.iter().rev().copied().collect();
        while let Some(id) = next.pop() {
            let Some(i) = nodes.get(&id) else { continue };
            let node = &update.nodes[*i].1;
            if node.is_hidden() {
                continue;
            }
            if node.supports_action(Action::Focus) && !node.is_disabled() {
                go = Some(id);
                break;
            }
            next.extend(node.children().iter().rev());
        }
    }
    for i in beside {
        update.nodes[i].1.set_hidden();
    }
    go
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
    /// Where the focus goes with the next frame, for somebody moving by it.
    go: Option<NodeId>,
    /// What had the focus when a menu or a panel took it, to be given it back.
    left: Option<NodeId>,
    /// What a reader last pressed: a press by one does not give the focus.
    pressed: Option<NodeId>,
    #[cfg(target_os = "android")]
    bridge: android::Bridge,
}

impl Reader {
    /// Take the focus into what covers the rest, and back to where it was once that is gone.
    fn keep_focus(
        &mut self,
        update: &TreeUpdate,
        covered: bool,
        go: Option<NodeId>,
        typing: bool,
    ) {
        if !in_use() {
            self.left = None;
            return;
        }
        let there = |id: NodeId| update.nodes.iter().any(|(n, node)| *n == id && !node.is_hidden());
        let root = update.tree.as_ref().map(|t| t.root);
        if covered {
            if go.is_some() && self.left.is_none() {
                self.left = Some(update.focus).filter(|id| Some(*id) != root);
                self.left = self.left.or(self.pressed);
            }
            self.go = go;
        } else if let Some(left) = self.left.take() {
            // Not from a field that what was pressed has just opened.
            if !typing && there(left) {
                self.go = Some(left);
            }
        }
    }
}

impl egui::Plugin for Reader {
    fn debug_name(&self) -> &'static str {
        "reader"
    }

    fn input_hook(&mut self, _ctx: &egui::Context, input: &mut egui::RawInput) {
        #[cfg(target_os = "android")]
        self.bridge.requests(_ctx, input);
        if let Some(target_node) = self.go.take() {
            let request = egui::accesskit::ActionRequest {
                action: Action::Focus,
                target_tree: egui::accesskit::TreeId::ROOT,
                target_node,
                data: None,
            };
            input
                .events
                .push(egui::Event::AccessKitActionRequest(request));
        }
        for e in &input.events {
            if let egui::Event::AccessKitActionRequest(r) = e {
                if r.action == Action::Click {
                    self.pressed = Some(r.target_node);
                }
            }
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
        let mut keep = if crate::platform::phone_layout() {
            menus(_ctx)
        } else {
            Vec::new()
        };
        let only: Option<(u64, Vec<egui::Id>)> = _ctx.data(|d| d.get_temp(only_id()));
        // The pass just ended is one behind the count. A menu opened from a panel is over it.
        if let Some((_, ids)) =
            only.filter(|(pass, _)| keep.is_empty() && pass + 1 >= _ctx.cumulative_pass_nr())
        {
            keep = ids;
        }
        let keep: Vec<NodeId> = keep.iter().map(|id| id.accesskit_id()).collect();
        let go = contain(update, &keep);
        self.keep_focus(update, !keep.is_empty(), go, _ctx.text_edit_focused());
        if self.go.is_some() {
            _ctx.request_repaint();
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
