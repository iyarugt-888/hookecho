//! The app's font set, and the browser build's lazy half of it.
//!
//! Native and Android get egui's default faces the normal way, through eframe's `default_fonts`
//! feature. The web build does not: those four faces were ~776 KB gzipped, a fifth of the whole
//! wasm, on the critical path of a first visit — for glyphs that only ever appear as a fallback
//! behind Inter. On the web they are four files instead (see `web/fonts/README.md`), fetched
//! right after boot and hot-added with `set_fonts`.
//!
//! The end state is byte-identical to native: [`full`] rebuilds exactly what epaint's
//! `FontDefinitions::default()` builds — same faces, same family order, same `FontTweak` scales —
//! and then applies the app's own two faces on top the same way [`base`] does. What differs is
//! only *when* the fallbacks arrive.

#[cfg(target_arch = "wasm32")]
use egui::FontTweak;
use egui::{FontData, FontDefinitions, FontFamily};
use std::sync::Arc;

/// Inter, subsetted (SIL OFL, see `data/fonts/Inter-LICENSE.txt`) — ~26 KB gzipped, and the face
/// essentially every glyph the app draws comes from.
const INTER: &[u8] = include_bytes!("../data/fonts/Inter-Regular-subset.ttf");

/// The Phosphor icons this app names and no others: 14 KB gzipped where the whole face is 200 KB.
/// Rebuilt by `scripts/web/subset-icons.py`; `icon_subset_has_every_icon_the_app_names` fails when
/// it falls behind. Native keeps the whole face.
#[cfg(any(target_arch = "wasm32", test))]
const PHOSPHOR_SUBSET: &[u8] = include_bytes!("../data/fonts/Phosphor-subset.ttf");

/// The font set to start with.
///
/// Native: egui's defaults, plus Phosphor's icon glyphs (the mobile chrome draws line icons egui's
/// default face has none of) and Inter in front as the proportional face.
///
/// Web: the same two faces and nothing behind them, because `default_fonts` is off there. Not an
/// empty family in sight — Inter covers Latin, punctuation and symbols, so first paint looks the
/// same; what is missing until [`full`] lands is the fallback for glyphs Inter's subset dropped.
pub fn base() -> FontDefinitions {
    decorate(FontDefinitions::default())
}

/// Add the app's own faces to `fonts`, whatever it already holds.
///
/// Order matters and is the reason this is one function rather than two call sites: Phosphor
/// inserts itself at index 1 of Proportional, Inter goes in front of everything at 0. Run against
/// egui's defaults that yields `[Inter, Ubuntu-Light, phosphor, …]`, which is what native has had
/// all along — so the web build reaching the same list is a matter of feeding this the same input.
fn decorate(mut fonts: FontDefinitions) -> FontDefinitions {
    fonts
        .font_data
        .insert("Inter".to_owned(), Arc::new(FontData::from_static(INTER)));
    let prop = fonts.families.entry(FontFamily::Proportional).or_default();
    prop.insert(0, "Inter".to_owned());
    // `add_to_fonts` does `insert(1, …)`, which panics on a list shorter than that — on the web,
    // before Inter goes in, the list is empty. Ordering the two this way is not cosmetic.
    #[cfg(not(target_arch = "wasm32"))]
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    #[cfg(target_arch = "wasm32")]
    {
        fonts.font_data.insert(
            "phosphor".to_owned(),
            Arc::new(FontData::from_static(PHOSPHOR_SUBSET)),
        );
        let prop = fonts.families.entry(FontFamily::Proportional).or_default();
        prop.insert(1, "phosphor".to_owned());
    }
    // Monospace is empty on the web until the fetched Hack arrives; Inter is a readable stand-in
    // and an empty family is a panic in egui, not a fallback.
    let mono = fonts.families.entry(FontFamily::Monospace).or_default();
    if mono.is_empty() {
        mono.push("Inter".to_owned());
    }
    fonts
}

/// The web build's four fetched faces, in the order [`FILES`] names them.
#[cfg(target_arch = "wasm32")]
pub type Fetched = [Vec<u8>; 4];

/// The files the browser fetches, in the order [`full`] expects them. Names match `web/fonts/`.
#[cfg(target_arch = "wasm32")]
pub const FILES: [&str; 4] = [
    "Hack-Regular",
    "NotoEmoji-Regular",
    "Ubuntu-Light",
    "emoji-icon-font",
];

/// The complete font set, built from faces fetched at runtime.
///
/// This is epaint's `FontDefinitions::default()`, restated: the same four faces under the same
/// names, the same two `FontTweak` scales (0.81 and 0.90 — the emoji faces are drawn smaller than
/// their metrics ask for), the same family order. Restated rather than reused because the whole
/// point is that the web build does not compile those faces in, and `default()` without them is
/// empty. Mirror any change epaint makes here; `web/fonts/README.md` says so too.
#[cfg(target_arch = "wasm32")]
pub fn full(fetched: Fetched) -> FontDefinitions {
    let [hack, noto, ubuntu, emoji] = fetched;
    let mut fonts = FontDefinitions::empty();
    let tweaked = |bytes: Vec<u8>, scale: f32| {
        Arc::new(FontData::from_owned(bytes).tweak(FontTweak {
            scale,
            ..Default::default()
        }))
    };
    fonts
        .font_data
        .insert("Hack".to_owned(), Arc::new(FontData::from_owned(hack)));
    fonts
        .font_data
        .insert("NotoEmoji-Regular".to_owned(), tweaked(noto, 0.81));
    fonts.font_data.insert(
        "Ubuntu-Light".to_owned(),
        Arc::new(FontData::from_owned(ubuntu)),
    );
    fonts
        .font_data
        .insert("emoji-icon-font".to_owned(), tweaked(emoji, 0.90));
    fonts.families.insert(
        FontFamily::Monospace,
        vec![
            "Hack".to_owned(),
            "Ubuntu-Light".to_owned(), // fallback for √ etc
            "NotoEmoji-Regular".to_owned(),
            "emoji-icon-font".to_owned(),
        ],
    );
    fonts.families.insert(
        FontFamily::Proportional,
        vec![
            "Ubuntu-Light".to_owned(),
            "NotoEmoji-Regular".to_owned(),
            "emoji-icon-font".to_owned(),
        ],
    );
    decorate(fonts)
}

/// Fetch the four faces and install them, then repaint. Failure is not fatal and never leaves a
/// broken UI: the boot fonts stay, the app keeps working without its fallback glyphs, and the
/// reason goes to the console.
///
/// The URLs are hashed at build time and published by the page as `globalThis.__deferredUrls` — the
/// same shape the rest of the shell uses to hand hashed asset names to Rust.
///
// ponytail: three tries with a flat backoff and no persistence beyond the browser's own HTTP
// cache, which is where a year-long immutable response belongs anyway.
#[cfg(target_arch = "wasm32")]
pub fn spawn_load(ctx: egui::Context) {
    wasm_bindgen_futures::spawn_local(async move {
        for attempt in 0..3u32 {
            match load().await {
                Ok(fetched) => {
                    ctx.set_fonts(full(fetched));
                    ctx.request_repaint();
                    log::info!("fonts: fallback faces installed");
                    return;
                }
                Err(e) => {
                    log::warn!("fonts: fetch failed ({e}), attempt {}", attempt + 1);
                    sleep_ms(2000 * (attempt + 1)).await;
                }
            }
        }
        log::error!("fonts: giving up — running on the boot faces, fallback glyphs unavailable");
    });
}

/// `setTimeout` as a future. The browser build has no runtime timer of its own — see `rt.rs`.
#[cfg(target_arch = "wasm32")]
pub(crate) async fn sleep_ms(ms: u32) {
    let promise = js_sys::Promise::new(&mut |resolve, _| {
        if let Some(w) = web_sys::window() {
            let _ = w.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, ms as i32);
        }
    });
    let _ = wasm_bindgen_futures::JsFuture::from(promise).await;
}

#[cfg(target_arch = "wasm32")]
async fn load() -> Result<Fetched, String> {
    let mut out: Vec<Vec<u8>> = Vec::with_capacity(FILES.len());
    for name in FILES {
        out.push(fetch_deferred(name).await?);
    }
    let n = out.len();
    out.try_into()
        .map_err(|_| format!("expected {} faces, got {n}", FILES.len()))
}

/// Fetch one file `scripts/web/build.sh` left out of the wasm, by its unhashed name.
#[cfg(target_arch = "wasm32")]
pub(crate) async fn fetch_deferred(name: &str) -> Result<Vec<u8>, String> {
    let url = deferred_url(name).ok_or_else(|| format!("the page published no URL for {name}"))?;
    let resp = reqwest::get(&url).await.map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("{url}: HTTP {}", resp.status()));
    }
    Ok(resp.bytes().await.map_err(|e| e.to_string())?.to_vec())
}

#[cfg(target_arch = "wasm32")]
fn deferred_url(name: &str) -> Option<String> {
    let urls = js_sys::Reflect::get(&js_sys::global(), &"__deferredUrls".into()).ok()?;
    if urls.is_undefined() || urls.is_null() {
        return None;
    }
    let path = js_sys::Reflect::get(&urls, &name.into())
        .ok()?
        .as_string()?;
    // The page publishes site-absolute paths ("/dist/font-…"); reqwest wants a whole URL, and a
    // relative one is a "builder error" it reports long after the useful stack has gone.
    let origin = web_sys::window()?.location().origin().ok()?;
    Some(if path.starts_with("http") {
        path
    } else {
        format!("{origin}{path}")
    })
}

#[cfg(test)]
mod tests {
    /// The two faces the app supplies itself must be in front on every platform, and no family
    /// may be empty — egui panics on an empty family, and on the web these lists start bare.
    #[test]
    fn base_puts_inter_first_and_leaves_no_family_empty() {
        let fonts = super::base();
        for (family, list) in &fonts.families {
            assert!(!list.is_empty(), "{family:?} is empty");
        }
        let prop = &fonts.families[&egui::FontFamily::Proportional];
        assert_eq!(prop[0], "Inter");
        assert!(prop.contains(&"phosphor".to_owned()));
    }

    /// The browser build draws a blank box for any icon missing from the subset.
    #[test]
    fn icon_subset_has_every_icon_the_app_names() {
        fn sources(dir: &std::path::Path, out: &mut String) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    sources(&path, out);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    let text = std::fs::read_to_string(&path).unwrap();
                    if text.contains("egui_phosphor") {
                        out.push_str(&text);
                    }
                }
            }
        }
        let mut text = String::new();
        sources(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut text,
        );
        let named: std::collections::HashSet<&str> = text
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .collect();

        let mut fonts = egui::FontDefinitions::empty();
        fonts.font_data.insert(
            "icons".into(),
            std::sync::Arc::new(egui::FontData::from_static(super::PHOSPHOR_SUBSET)),
        );
        for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
            fonts.families.insert(family, vec!["icons".into()]);
        }
        let ctx = egui::Context::default();
        ctx.set_fonts(fonts);
        let id = egui::FontId::proportional(16.0);
        let mut missing = Vec::new();
        let mut checked = 0;
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            for (name, glyph) in egui_phosphor::regular::ICONS {
                let constant = name.to_uppercase().replace('-', "_");
                if named.contains(constant.as_str()) {
                    checked += 1;
                    if !ui.fonts_mut(|f| f.has_glyphs(&id, glyph)) {
                        missing.push(constant);
                    }
                }
            }
        });
        assert!(checked > 100, "only {checked} icons found in the source");
        assert!(
            missing.is_empty(),
            "run scripts/web/subset-icons.py: {missing:?}"
        );
    }
}
