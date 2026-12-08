//! The end of each frame: what egui-winit cannot do on Android, and the answer to the GPU
//! running out of memory.

use super::HookEchoApp;

impl HookEchoApp {
    /// Hand egui's copies to the system's clipboard (egui-winit keeps them to itself on Android),
    /// and note what is on screen for the report a death without a panic leaves (see `crash`).
    pub(super) fn android_frame_end(&mut self, ctx: &egui::Context) {
        // The GPU ran out of memory (see `crash::gpu_error`): on a phone that memory is the
        // system's, so give back everything that can be rebuilt, as a hard memory warning does.
        #[cfg(not(target_arch = "wasm32"))]
        if crate::crash::take_gpu_oom() {
            let done = self.trim_memory(super::memory_trim::Trim::Background);
            log::warn!("GPU out of memory: {done}");
            ctx.request_repaint();
        }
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
