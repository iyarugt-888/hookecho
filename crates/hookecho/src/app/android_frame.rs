//! The end of each frame on Android: what egui-winit cannot do there.

use super::HookEchoApp;

impl HookEchoApp {
    /// Hand egui's copies to the system's clipboard (egui-winit keeps them to itself on Android),
    /// and note what is on screen for the report a death without a panic leaves (see `crash`).
    pub(super) fn android_frame_end(&mut self, ctx: &egui::Context) {
        if !cfg!(target_os = "android") {
            return;
        }
        let copied: Vec<String> = ctx.output(|o| {
            o.commands
                .iter()
                .filter_map(|c| match c {
                    egui::OutputCommand::CopyText(t) => Some(t.clone()),
                    _ => None,
                })
                .collect()
        });
        for text in copied {
            crate::platform::set_clipboard_text(&text);
        }
        #[cfg(not(target_arch = "wasm32"))]
        crate::crash::note_on_screen(&self.on_screen_note());
    }
}
