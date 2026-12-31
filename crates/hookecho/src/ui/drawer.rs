//! One slide-over drawer, one page at a time, with a back-stack.
//!
//! Every browsable tool (settings, events, rules, verify, palettes…) used to be its own free
//! floating window: draggable, overlappable, and on a phone a full-screen surface pretending to
//! be a window. They are all the same thing — a page you open, read, and leave — so they all get
//! the same surface now. The map keeps the rest of the screen.
//!
//! The stack is titles, not pages: each tool still owns its `open` flag and still draws its own
//! body. Opening a second page hides the first without closing it, and leaving the second brings
//! it back. That is the whole router.
//!
//! ponytail: still `egui::Window` under the header, because it already does the fixed rect, the
//! scrolling body and the frame — the drawer only takes over the chrome and the ordering. If
//! pages ever need transitions of their own, that's the seam to cut at.

use crate::ui::a11y::Named as _;
use egui::{pos2, vec2, Rect};

/// The drawer's geometry on a desktop-sized screen. On a phone it takes the whole content rect,
/// which is Material 3's answer for the compact width class and what the old `phone_surface` did.
const X: f32 = 10.0;
const TOP: f32 = 58.0;
const WIDTH: f32 = 380.0;
/// Room along the bottom edge for the floating scrubber.
const BOTTOM_CLEARANCE: f32 = 96.0;
const HEADER_H: f32 = 44.0;

#[derive(Default)]
pub struct Drawer {
    /// Titles of every page currently open, oldest first. The last one is what shows.
    stack: Vec<String>,
    /// Titles that asked to draw this frame; a page that closed itself simply stops asking.
    seen: Vec<String>,
    /// Which frame `seen` belongs to, so the stack can prune itself without the app calling us.
    /// `None` before the first call: `egui`'s own pass counter also starts at 0, and comparing
    /// against a `0` sentinel let the very first call's transition go unrecorded, one real frame
    /// too late, whenever it landed on pass 0.
    frame: Option<u64>,
    /// App time the drawer last went from empty to showing something, so the slide-in animates
    /// from where the drawer actually came from rather than from wherever egui last latched it.
    opened_at: f64,
    /// Is the top page's quick-settings row expanded? Per-page state would outlive the page it
    /// belongs to; a single flag reset on every page change is the honest scope.
    pub gear: bool,
    /// A page the workstation's Page window was closed on: it closes the next time it draws.
    closing: Option<String>,
}

impl Drawer {
    /// Is a page showing? The floating panel steps aside when one is: they share the same lane,
    /// and the drawer is where the panel just sent the user.
    pub fn is_open(&self) -> bool {
        !self.stack.is_empty()
    }

    /// Call once per frame, unconditionally, after every page has had its chance to call
    /// [`page`](Self::page)/[`page_sized`](Self::page_sized).
    ///
    /// `page_sized` prunes its own stack when a *different* page calls it in a new frame — but
    /// that self-healing needs *something* to still be calling in, and the case that most needs
    /// pruning is exactly the one where nothing is: the last open page closes, so nothing calls
    /// `page_sized` again, so its prune never runs, so `stack` keeps that page's title forever.
    /// `is_open()` then reads `true` forever, and the floating layers/alerts panel — which steps
    /// aside whenever a page is open — stays hidden until the app restarts and the drawer resets.
    /// This is the same prune, just driven by a call the app makes regardless of whether any page
    /// is open, so the empty case gets cleaned up too.
    pub fn end_frame(&mut self, ctx: &egui::Context) {
        let frame = ctx.cumulative_pass_nr();
        if Some(frame) != self.frame {
            self.stack.retain(|t| self.seen.contains(t));
            // A page gone by itself needs no closing, nor does the next one of that name.
            if self
                .closing
                .as_ref()
                .is_some_and(|t| !self.stack.contains(t))
            {
                self.closing = None;
            }
            self.seen.clear();
            self.frame = Some(frame);
        }
    }

    /// The page on top, if any. What a workspace saves; the pages underneath it are a back-stack,
    /// which is a history, not an arrangement.
    pub fn top(&self) -> Option<&str> {
        self.stack.last().map(String::as_str)
    }

    /// Bring an open page back on top: asked for again while another page covers it.
    pub fn raise(&mut self, title: &str) {
        if let Some(i) = self.stack.iter().position(|t| t == title) {
            let t = self.stack.remove(i);
            self.stack.push(t);
        }
    }

    /// Close the page on top: the workstation's Page window, which shows it, was closed. The
    /// page beneath it, if any, comes back.
    pub fn close_top(&mut self) {
        self.closing = self.stack.last().cloned();
    }

    /// Claim the drawer for `title`, drawing its header. Returns the window to render the page
    /// body in, or `None` when another page is on top — the caller draws nothing that frame but
    /// stays open, and comes back when the page above it closes.
    ///
    /// `open` is the caller's own flag: the header's back arrow and ✕ clear it, which is the same
    /// thing the old title bar's ✕ did.
    pub fn page<'a>(
        &mut self,
        ctx: &egui::Context,
        title: &str,
        open: &mut bool,
        gear: bool,
        w: egui::Window<'a>,
    ) -> Option<egui::Window<'a>> {
        self.page_sized(ctx, title, open, gear, WIDTH, w)
    }

    /// Same, for a page that carries a drawing rather than a list — a hodograph, a cross-section,
    /// a 3D volume. `width` is what the old floating window asked for; the drawer still clamps it
    /// to the screen, and the phone still takes the whole thing.
    pub fn page_sized<'a>(
        &mut self,
        ctx: &egui::Context,
        title: &str,
        open: &mut bool,
        gear: bool,
        width: f32,
        w: egui::Window<'a>,
    ) -> Option<egui::Window<'a>> {
        // A page that isn't open doesn't get a slot: several callers reach `page` before their
        // own `open` check, and a closed page silently holding the top of the stack would hide
        // the one the user actually asked for.
        if !*open {
            return None;
        }
        // A page that stopped drawing has closed itself (its own ✕, a hotkey, an action) — see
        // `end_frame`'s doc comment for the case this alone can't catch.
        self.end_frame(ctx);
        self.seen.push(title.to_string());
        if self.stack.is_empty() {
            self.opened_at = ctx.input(|i| i.time);
        }
        if !self.stack.iter().any(|t| t == title) {
            self.stack.push(title.to_string());
            self.gear = false;
        }
        if self.stack.last().map(String::as_str) != Some(title) {
            return None;
        }
        if self.closing.as_deref() == Some(title) {
            self.closing = None;
            *open = false;
            return None;
        }
        // In the workstation the page is a tiling window: drawn into the Page window's body,
        // whose own header (tabs, dock, close) replaces the drawer's.
        match slot(ctx) {
            Slot::Free => {}
            Slot::Hidden => {
                // Not shown this frame (another tab is in front, or the Page window is about to
                // open for it): stays open, and comes back when it is. The window takes one more
                // frame to open; a page left behind a tab is not worth one after another.
                let id = egui::Id::new(("drawer_hidden", title));
                let pass = ctx.cumulative_pass_nr();
                let last: Option<u64> = ctx.data(|d| d.get_temp(id));
                if last.is_none_or(|p| p + 1 < pass) {
                    ctx.request_repaint();
                }
                ctx.data_mut(|d| d.insert_temp(id, pass));
                return None;
            }
            Slot::At(body) => {
                let frame = egui::Frame::NONE
                    .fill(ctx.style_of(ctx.theme()).visuals.panel_fill)
                    .inner_margin(egui::Margin::same(8));
                return Some(
                    w.title_bar(false)
                        .fixed_rect(body)
                        .resizable(false)
                        .collapsible(false)
                        .vscroll(true)
                        .order(egui::Order::Foreground)
                        .frame(frame),
                );
            }
        }

        let (head, body) = rects(ctx, width);
        let (head, body) = self.slide(ctx, head, body);
        let depth = self.stack.len();
        let mut gear_on = self.gear;
        let mut close = false;
        egui::Area::new(egui::Id::new("drawer_header"))
            .fixed_pos(head.min)
            .show(ctx, |ui| {
                let header = egui::Frame::NONE
                    .fill(ui.visuals().window_fill)
                    .stroke(ui.visuals().window_stroke)
                    .corner_radius(0)
                    .inner_margin(egui::Margin::symmetric(6, 5));
                header.show(ui, |ui| {
                    ui.set_width(head.width() - 24.0);
                    ui.horizontal(|ui| {
                        // One button, two meanings: with a page underneath it goes back, without
                        // one it closes the drawer. Both leave this page, so both clear `open`.
                        let (glyph, hint) = if depth > 1 {
                            (egui_phosphor::regular::CARET_LEFT, "Back")
                        } else {
                            (egui_phosphor::regular::X, "Close")
                        };
                        if ui
                            .add(
                                egui::Button::new(
                                    egui::RichText::new(glyph).size(crate::ui::style::FONT_LG),
                                )
                                .fill(egui::Color32::TRANSPARENT)
                                .stroke(egui::Stroke::NONE),
                            )
                            .named(hint)
                            .clicked()
                        {
                            close = true;
                        }
                        let title = egui::RichText::new(title)
                            .size(crate::ui::style::FONT_LG)
                            .strong();
                        ui.label(title.monospace());
                        if gear {
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                egui::RichText::new(egui_phosphor::regular::GEAR)
                                                    .size(crate::ui::style::FONT_LG),
                                            )
                                            .fill(egui::Color32::TRANSPARENT)
                                            .stroke(egui::Stroke::NONE),
                                        )
                                        .named_toggle("Quick settings for this page", gear_on)
                                        .clicked()
                                    {
                                        gear_on = !gear_on;
                                    }
                                },
                            );
                        }
                    });
                });
            });
        self.gear = gear_on;
        if close {
            *open = false;
            return None;
        }

        let frame = egui::Frame::window(&ctx.style_of(ctx.theme()))
            .corner_radius(0)
            .shadow(egui::epaint::Shadow::NONE)
            .inner_margin(egui::Margin::same(7));
        Some(
            w.title_bar(false)
                .fixed_rect(body)
                .resizable(false)
                .collapsible(false)
                .vscroll(true)
                .frame(frame),
        )
    }

    /// Walk the drawer in from the edge it lives on, overshooting a hair before it settles.
    ///
    /// ponytail: translation only — no fade, no scale. The drawer is opaque glass over a map, so
    /// sliding is the only one of the three that reads at all, and it is the one that says where
    /// the thing came from.
    fn slide(&self, ctx: &egui::Context, head: Rect, body: Rect) -> (Rect, Rect) {
        let dur = crate::ui::m3::DUR_MED as f64;
        let t = (ctx.input(|i| i.time) - self.opened_at) / dur;
        if crate::ui::motion::reduced() || t >= 1.0 {
            return (head, body);
        }
        ctx.request_repaint();
        let off = (1.0 - crate::ui::motion::ease_out_back(t as f32)) * (head.width() + X);
        (
            head.translate(vec2(-off, 0.0)),
            body.translate(vec2(-off, 0.0)),
        )
    }
}

/// Where this frame's page goes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Slot {
    /// The drawer's own surface, with its own header (the classic layouts).
    Free,
    /// Nowhere: the workstation's Page window is not showing it this frame.
    Hidden,
    /// Into the workstation's Page window, at this rect.
    At(Rect),
}

fn slot_id() -> egui::Id {
    egui::Id::new("drawer_slot")
}

/// Say where pages go this frame: the workstation sets [`Slot::Hidden`] before its docks are
/// laid out, and its Page window sets [`Slot::At`] when it draws.
///
/// Only for the frame it is set in: a layout that stops setting it (the classic ones) gets the
/// drawer's own surface back.
pub fn set_slot(ctx: &egui::Context, slot: Slot) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| d.insert_temp(slot_id(), (pass, slot)));
}

fn slot(ctx: &egui::Context) -> Slot {
    let pass = ctx.cumulative_pass_nr();
    match ctx.data(|d| d.get_temp::<(u64, Slot)>(slot_id())) {
        Some((p, s)) if p == pass => s,
        _ => Slot::Free,
    }
}

/// Header and body rectangles for the current screen.
/// Where pages open this frame: inside `area` (the dock's map, clear of its bars, rail and
/// windows), or `None` for the screen-edge lane the floating layouts leave free for them.
pub fn set_area(ctx: &egui::Context, area: Option<Rect>) {
    ctx.data_mut(|d| d.insert_temp(area_id(), area));
}

fn area_id() -> egui::Id {
    egui::Id::new("drawer_area")
}

fn rects(ctx: &egui::Context, width: f32) -> (Rect, Rect) {
    let full = ctx.content_rect();
    let area = ctx
        .data(|d| d.get_temp::<Option<Rect>>(area_id()))
        .flatten();
    let (x, w, top, bottom) = if crate::platform::phone_layout() {
        (full.left(), full.width(), full.top(), full.bottom())
    } else if let Some(a) = area {
        // Inside the dock's map: a small inset from its top-left, down to its foot.
        const INSET: f32 = 8.0;
        (
            a.left() + INSET,
            width.min(a.width() - 2.0 * INSET),
            a.top() + INSET,
            (a.bottom() - INSET).max(a.top() + INSET + HEADER_H + 120.0),
        )
    } else {
        (
            full.left() + X,
            width.min(full.width() - 2.0 * X),
            full.top() + TOP,
            (full.bottom() - BOTTOM_CLEARANCE).max(full.top() + TOP + 200.0),
        )
    };
    let head = Rect::from_min_size(pos2(x, top), vec2(w, HEADER_H));
    let body = Rect::from_min_max(pos2(x, head.bottom() + 4.0), pos2(x + w, bottom));
    (head, body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_the_dock_a_page_opens_inside_the_map_not_over_its_chrome() {
        let ctx = egui::Context::default();
        ctx.begin_pass(egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1600.0, 900.0))),
            ..Default::default()
        });
        // The dock's map: right of its Layers column and rail, under its bars, over its timeline.
        let map = Rect::from_min_max(pos2(330.0, 90.0), pos2(1270.0, 780.0));
        set_area(&ctx, Some(map));
        let (head, body) = rects(&ctx, 380.0);
        assert!(
            map.contains_rect(head.union(body)),
            "{head:?} {body:?} in {map:?}"
        );
        // Without one, the screen-edge lane the floating layouts leave free.
        set_area(&ctx, None);
        let (head, _) = rects(&ctx, 380.0);
        assert_eq!(head.left(), X);
        let _ = ctx.end_pass();
    }

    /// Run one simulated frame: `f` gets a fresh pass to make whatever `page_sized` calls it
    /// wants, then `end_frame` runs, matching the app's own unconditional per-frame call.
    fn tick(ctx: &egui::Context, d: &mut Drawer, f: impl FnOnce(&egui::Context, &mut Drawer)) {
        ctx.begin_pass(Default::default());
        f(ctx, d);
        d.end_frame(ctx);
        let _ = ctx.end_pass();
    }

    /// The bug this app actually hit: a page closes itself (its own ✕, a hotkey), nothing else is
    /// open, so nothing calls `page`/`page_sized` again — and `is_open()` stayed `true` forever,
    /// permanently hiding the floating layers/alerts panel that steps aside for an open page.
    /// `end_frame` is the unconditional per-frame call that catches the case `page_sized`'s own
    /// self-pruning can't: it only runs when *something* is still calling in.
    ///
    /// Convergence takes one extra quiet frame beyond the one the page stops calling in — `seen`
    /// reflects the frame the *previous* prune consumed, not the one just finished — which is a
    /// couple of milliseconds at any real frame rate, not the "stuck until restart" this is
    /// actually guarding against.
    #[test]
    fn a_page_that_stops_asking_is_eventually_dropped_with_nothing_left_open() {
        let mut d = Drawer::default();
        let ctx = egui::Context::default();

        tick(&ctx, &mut d, |ctx, d| {
            let mut open = true;
            let _ = d.page_sized(
                ctx,
                "Test",
                &mut open,
                false,
                300.0,
                egui::Window::new("Test"),
            );
        });
        assert!(d.is_open(), "the page claimed the stack");

        // The page closed itself; the caller's own `open` flag now gates it out, so nothing calls
        // `page_sized` from here on — only `end_frame` runs, inside `tick`.
        tick(&ctx, &mut d, |_, _| {});
        tick(&ctx, &mut d, |_, _| {});
        assert!(
            !d.is_open(),
            "two quiet frames is enough to notice nothing is open"
        );
    }

    /// The back-stack feature this module's doc comment describes: opening a second page hides
    /// the first without closing it, and closing the second eventually brings the first back.
    #[test]
    fn opening_a_second_page_hides_the_first_without_closing_it() {
        let mut d = Drawer::default();
        let ctx = egui::Context::default();
        let mut open_a = true;

        // A alone.
        let mut a_top = false;
        tick(&ctx, &mut d, |ctx, d| {
            a_top = d
                .page_sized(ctx, "A", &mut open_a, false, 300.0, egui::Window::new("A"))
                .is_some();
        });
        assert!(a_top, "A is alone, so it's on top");

        // B opens on top of it (both now ask every frame).
        let mut open_b = true;
        tick(&ctx, &mut d, |ctx, d| {
            let _ = d.page_sized(ctx, "A", &mut open_a, false, 300.0, egui::Window::new("A"));
            let _ = d.page_sized(ctx, "B", &mut open_b, false, 300.0, egui::Window::new("B"));
        });

        // Steady state: both still ask, B stays on top, A stays open underneath.
        let (mut a_shown, mut b_shown) = (true, false);
        tick(&ctx, &mut d, |ctx, d| {
            a_shown = d
                .page_sized(ctx, "A", &mut open_a, false, 300.0, egui::Window::new("A"))
                .is_some();
            b_shown = d
                .page_sized(ctx, "B", &mut open_b, false, 300.0, egui::Window::new("B"))
                .is_some();
        });
        assert!(!a_shown, "A is hidden under B");
        assert!(b_shown, "B is on top");
        assert!(open_a, "A is still open, just not showing");

        // B closes itself; its own `open` flag now gates it out, so only A calls in. Two quiet
        // frames (from B's perspective) for the same reason emptying the stack takes two above.
        for _ in 0..2 {
            tick(&ctx, &mut d, |ctx, d| {
                let _ = d.page_sized(ctx, "A", &mut open_a, false, 300.0, egui::Window::new("A"));
            });
        }
        let mut a_back_on_top = false;
        tick(&ctx, &mut d, |ctx, d| {
            a_back_on_top = d
                .page_sized(ctx, "A", &mut open_a, false, 300.0, egui::Window::new("A"))
                .is_some();
        });
        assert!(a_back_on_top, "B closed; A is back on top");
        assert!(d.is_open());
    }
}
