//! A briefing: saved views in an order, with a heading and a note each, as one HTML file that
//! needs nothing else. It has no script and may load nothing (its own policy says so), and every
//! word put in it is escaped.

use crate::library::{Fact, Snapshot};
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, Ordering};
use wxdata::tz::Tz;

/// The briefing being put together, kept with the settings.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Draft {
    pub title: String,
    pub note: String,
    /// Say nothing of where: no radar names, local times or, unless allowed one by one, pictures.
    pub hide_where: bool,
    pub scenes: Vec<Pick>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pick {
    /// The saved view's id.
    pub view: String,
    pub heading: String,
    pub note: String,
    /// Its picture may go with a briefing that hides where.
    pub picture_anyway: bool,
}

/// One scene, ready to write.
#[derive(Debug, Clone, PartialEq)]
pub struct Scene {
    pub heading: String,
    pub note: String,
    /// "May 20, 2013, 3:12 PM CDT (20:12 UTC)", and whether it was live.
    pub when: String,
    pub lines: Vec<Line>,
    /// The view whose picture goes with it.
    pub picture: Option<String>,
    /// Said in place of a picture.
    pub no_picture: Option<&'static str>,
    pub credits: Vec<String>,
}

/// One layer in words.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub sort: &'static str,
    pub model: bool,
    pub words: String,
    pub late: Option<String>,
    pub units: String,
    pub legend: Vec<([u8; 3], String)>,
}

fn stamp(t: i64, tz: Option<Tz>, hide: bool) -> String {
    let Some(t) = chrono::DateTime::from_timestamp(t, 0) else {
        return "time unknown".into();
    };
    let utc = t.format("%b %-d, %Y, %H:%M:%S UTC").to_string();
    if hide || tz.is_none() {
        return utc;
    }
    let day = crate::archive_events::stamp(t, tz);
    format!("{day} ({})", t.format("%H:%M:%S UTC"))
}

/// A layer as the briefing and its preview say it.
pub fn line(f: &Fact, panes: usize, tz: Option<Tz>, hide: bool) -> Line {
    let mut words = String::new();
    if panes > 1 {
        let _ = write!(words, "Pane {}: ", f.pane + 1);
    }
    words += &f.what;
    match f.site.as_ref().filter(|_| !hide) {
        Some(site) => {
            let _ = write!(words, ", {site} {}", f.source);
        }
        None => {
            let _ = write!(words, ", {}", f.source);
        }
    }
    if let Some(run) = f.run {
        let _ = write!(words, ", run of {}", stamp(run, None, true));
    }
    let valid = if f.run.is_some() { "valid " } else { "" };
    match (f.time, f.to) {
        (Some(a), Some(b)) => {
            let _ = write!(words, ", {} to {}", stamp(a, tz, hide), stamp(b, tz, hide));
        }
        (Some(t), None) => {
            let _ = write!(words, ", {valid}{}", stamp(t, tz, hide));
        }
        (None, _) => words += ", not loaded when this was saved",
    }
    use crate::library::Sort;
    Line {
        sort: f.sort.words(),
        model: matches!(f.sort, Sort::Forecast | Sort::Analysis),
        words,
        late: f.late.clone(),
        units: f.units.clone(),
        legend: f.legend.iter().map(|k| (k.rgb, k.says.clone())).collect(),
    }
}

/// Scene `pick` of a draft from the snapshot it names.
pub fn scene(pick: &Pick, name: &str, s: &Snapshot, tz: Option<Tz>, hide: bool) -> Scene {
    let heading = pick.heading.trim();
    // A view's own name often says the radar and the place.
    let heading = match heading.is_empty() {
        false => heading.to_string(),
        true if hide => "Scene".into(),
        true => name.to_string(),
    };
    let live = if s.live {
        ", live when saved"
    } else {
        ", a recorded event"
    };
    let shown = !hide || pick.picture_anyway;
    Scene {
        heading,
        note: pick.note.trim().into(),
        when: stamp(s.time, tz, hide) + live,
        lines: s
            .facts
            .iter()
            .map(|f| line(f, s.scans.len(), tz, hide))
            .collect(),
        picture: shown.then(|| pick.view.clone()),
        no_picture: (!shown).then_some("Picture left out: a map shows where it is."),
        credits: if shown { s.credits.clone() } else { Vec::new() },
    }
}

fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out += "&amp;",
            '<' => out += "&lt;",
            '>' => out += "&gt;",
            '"' => out += "&quot;",
            '\'' => out += "&#39;",
            '\n' => out += "<br>",
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// A JPEG by its first bytes: nothing else is put in the file.
fn jpeg(b: &[u8]) -> bool {
    b.starts_with(&[0xff, 0xd8, 0xff])
}

const STYLE: &str = "body{font:16px/1.5 system-ui,sans-serif;max-width:60rem;margin:0 auto;\
padding:1rem;color:#16202c;background:#fff}h1{font-size:1.7rem;margin:.5rem 0}\
h2{font-size:1.3rem;margin:0 0 .25rem}article{border-top:2px solid #cfd8e3;padding:1.25rem 0;\
break-inside:avoid}img{max-width:100%;max-height:80vh;height:auto;display:block;margin:.75rem 0;\
border:1px solid #cfd8e3}ul{padding-left:0;list-style:none}li{margin:.6rem 0}\
.s{font-size:.75rem;font-weight:700;padding:.1rem .4rem;border:1px solid #16202c}\
.m{background:#16202c;color:#fff}.l{font-weight:700;color:#8a3b00}.k{display:flex;\
flex-wrap:wrap;gap:.15rem .5rem;font-size:.8rem;margin-top:.25rem}.k i{display:inline-block;\
width:1rem;height:.8rem;border:1px solid #777;margin-right:.25rem;vertical-align:middle}\
footer{border-top:2px solid #cfd8e3;padding-top:1rem;font-size:.85rem}\
@media (prefers-color-scheme:dark){body{background:#0e141b;color:#e8eef5}.s{border-color:#e8eef5}\
.m{background:#e8eef5;color:#0e141b}.l{color:#ffc27a}}";

/// The words of a briefing with no pictures or colours, in reading order.
pub fn text(d: &Draft, scenes: &[Scene], made: i64) -> Vec<String> {
    let mut out = vec![title(d)];
    if !d.note.trim().is_empty() {
        out.push(d.note.trim().into());
    }
    for (i, s) in scenes.iter().enumerate() {
        out.push(format!("{}. {}. {}.", i + 1, s.heading, s.when));
        for l in &s.lines {
            let units = if l.units == crate::library::COUNTS {
                // What is there is the point, not its colours.
                let each: Vec<&str> = l.legend.iter().map(|k| k.1.as_str()).collect();
                match each.is_empty() {
                    true => " None.".into(),
                    false => format!(" {}.", each.join(", ")),
                }
            } else if l.units.is_empty() {
                String::new()
            } else {
                format!(" In {}.", l.units)
            };
            let late = l.late.as_ref().map_or(String::new(), |w| format!(" {w}."));
            out.push(format!("{}: {}.{units}{late}", l.sort, l.words));
        }
        if !s.note.is_empty() {
            out.push(format!("Note: {}", s.note));
        }
    }
    out.push(format!("Made {} with HookEcho.", stamp(made, None, true)));
    out.push(NOT_OFFICIAL.into());
    out.push(credits(scenes));
    out
}

pub fn title(d: &Draft) -> String {
    match d.title.trim() {
        "" => "Weather briefing".into(),
        t => t.into(),
    }
}

pub const PICTURE_GONE: &str = "The picture of this view is not on this device.";

/// "Moore-supercell.html".
pub fn file_name(d: &Draft) -> String {
    let mut name = String::new();
    for c in title(d).chars().take(60) {
        if c.is_alphanumeric() {
            name.push(c);
        } else if !name.is_empty() && !name.ends_with('-') {
            name.push('-');
        }
    }
    match name.trim_end_matches('-') {
        "" => "briefing.html".into(),
        n => format!("{n}.html"),
    }
}

pub const NOT_OFFICIAL: &str =
    "Not an official product. For warnings follow the National Weather Service, weather.gov.";

/// Whose data and maps these are.
pub fn credits(scenes: &[Scene]) -> String {
    let mut out = String::from("Radar, satellite, lightning and warnings: NOAA.");
    let mut maps: Vec<&String> = scenes.iter().flat_map(|s| &s.credits).collect();
    maps.sort();
    maps.dedup();
    if !maps.is_empty() {
        let maps: Vec<&str> = maps.into_iter().map(String::as_str).collect();
        let _ = write!(out, " Map: {}.", maps.join(", "));
    }
    out
}

pub const CALLED_OFF: &str = "called off";

/// The whole file. `picture` hands over a view's JPEG; `stop` ends the work between scenes.
pub fn html(
    d: &Draft,
    scenes: &[Scene],
    made: i64,
    picture: &dyn Fn(&str) -> Option<Vec<u8>>,
    stop: &AtomicBool,
) -> Result<String, String> {
    let title = esc(&title(d));
    let mut out = format!(
        "<!DOCTYPE html>\n<html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; \
         img-src data:; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <meta name=\"referrer\" content=\"no-referrer\"><title>{title}</title>\
         <style>{STYLE}</style></head>\n<body><header><h1>{title}</h1>"
    );
    if !d.note.trim().is_empty() {
        let _ = write!(out, "<p>{}</p>", esc(d.note.trim()));
    }
    out += "</header><main>\n";
    for (i, s) in scenes.iter().enumerate() {
        if stop.load(Ordering::Relaxed) {
            return Err(CALLED_OFF.into());
        }
        let _ = write!(
            out,
            "<article aria-labelledby=\"s{i}\"><h2 id=\"s{i}\">{}. {}</h2><p>{}</p>",
            i + 1,
            esc(&s.heading),
            esc(&s.when)
        );
        let bytes = s.picture.as_deref().and_then(picture).filter(|b| jpeg(b));
        match (&bytes, s.no_picture) {
            (Some(b), _) => {
                let of: Vec<&str> = s.lines.iter().map(|l| l.words.as_str()).collect();
                let _ = write!(out, "<img alt=\"Map. {}\" src=\"data:image/jpeg;base64,", {
                    esc(&of.join("; "))
                });
                base64::engine::general_purpose::STANDARD.encode_string(b, &mut out);
                out += "\">";
            }
            (None, why) => {
                let why = why.unwrap_or(PICTURE_GONE);
                let _ = write!(out, "<p>{why}</p>");
            }
        }
        out += "<ul>";
        for l in &s.lines {
            let class = if l.model { "s m" } else { "s" };
            let _ = write!(
                out,
                "<li><span class=\"{class}\">{}</span> {}",
                l.sort,
                esc(&l.words)
            );
            if let Some(late) = &l.late {
                let _ = write!(out, " <span class=\"l\">{}</span>", esc(late));
            }
            if !l.legend.is_empty() {
                let units = match l.units.as_str() {
                    "" => "no units".into(),
                    u => esc(u),
                };
                let _ = write!(out, "<div class=\"k\"><span>Legend, {units}:</span>");
                for ([r, g, b], says) in &l.legend {
                    let _ = write!(
                        out,
                        "<span><i style=\"background:rgb({r},{g},{b})\"></i>{}</span>",
                        esc(says)
                    );
                }
                out += "</div>";
            }
            out += "</li>";
        }
        out += "</ul>";
        if !s.note.is_empty() {
            let _ = write!(out, "<p>{}</p>", esc(&s.note));
        }
        out += "</article>\n";
    }
    out += "</main><section aria-labelledby=\"t\"><h2 id=\"t\">In words</h2>";
    let words = text(d, scenes, made);
    for p in &words[..words.len() - 2] {
        let _ = write!(out, "<p>{}</p>", esc(p));
    }
    let _ = writeln!(
        out,
        "</section><footer><p>{NOT_OFFICIAL}</p><p>{}</p></footer></body></html>",
        esc(&credits(scenes))
    );
    Ok(out)
}

/// Write `bytes` to `to` whole or not at all: what was there stays until the new file is ready.
#[cfg(not(target_arch = "wasm32"))]
pub fn write(to: &std::path::Path, bytes: &[u8], stop: &AtomicBool) -> Result<(), String> {
    use std::io::Write as _;
    let name = to.file_name().ok_or("no file name")?.to_string_lossy();
    let part = to.with_file_name(format!(".{name}.part"));
    let done = (|| {
        let mut f = std::fs::File::create(&part).map_err(|e| e.to_string())?;
        for chunk in bytes.chunks(256 * 1024) {
            if stop.load(Ordering::Relaxed) {
                return Err(CALLED_OFF.to_string());
            }
            f.write_all(chunk).map_err(|e| e.to_string())?;
        }
        f.sync_all().map_err(|e| e.to_string())?;
        drop(f);
        crate::settings::replace_file(&part, to).map_err(|e| e.to_string())
    })();
    if done.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::tests::fact;
    use crate::library::Sort;

    fn draft(hide: bool) -> (Draft, Vec<Scene>) {
        let mut model = fact("Composite reflectivity", Sort::Forecast, 1_369_083_600);
        model.site = None;
        model.source = "HRRR".into();
        model.run = Some(1_369_072_800);
        let mut old = fact("Reflectivity", Sort::Observed, 1_369_080_749);
        old.late = Some("22 min before the time on the clock".into());
        let s = Snapshot {
            time: 1_369_080_749,
            live: false,
            scans: vec![Some(1_369_080_749)],
            facts: vec![old, model],
            case: None,
            storm: None,
            strokes: Vec::new(),
            bookmarks: Vec::new(),
            credits: vec!["\u{a9} OpenStreetMap contributors".into()],
        };
        let pick = Pick {
            view: "aabbccdd".into(),
            heading: String::new(),
            note: "<script>alert(1)</script> & \"quotes\"".into(),
            picture_anyway: false,
        };
        let d = Draft {
            title: "Moore <b>".into(),
            note: String::new(),
            hide_where: hide,
            scenes: vec![pick.clone()],
        };
        let tz = wxdata::tz::Tz::America__Chicago;
        let scenes = vec![scene(&pick, "KTLX hook at Moore", &s, Some(tz), hide)];
        (d, scenes)
    }

    const JPEG: &[u8] = &[0xff, 0xd8, 0xff, 1, 2, 3];

    #[test]
    fn a_briefing_is_one_closed_file_that_says_what_each_layer_is() {
        let (d, s) = draft(false);
        let go = AtomicBool::new(false);
        let page = html(
            &d,
            &s,
            0,
            &|id| (id == "aabbccdd").then(|| JPEG.into()),
            &go,
        )
        .unwrap();
        for want in [
            "data:image/jpeg;base64,/9j/AQID",
            "KTLX weather radar",
            "3:12 PM CDT (20:12:29 UTC)",
            "MODEL FORECAST",
            "run of May 20, 2013, 18:00:00 UTC, valid ",
            "OBSERVED",
            "22 min before the time on the clock",
            "Legend, dBZ:",
            "In words",
            "&lt;script&gt;alert(1)&lt;/script&gt; &amp; &quot;quotes&quot;",
            "default-src &#39;none&#39;",
        ] {
            let want = want.replace("&#39;", "'");
            assert!(page.contains(&want), "{want}\n{page}");
        }
        for never in [
            "<script",
            "http://",
            "https://",
            "<link",
            "<iframe",
            "Moore <b>",
        ] {
            assert!(!page.contains(never), "{never}");
        }
        // A file that is no picture, and one that is gone.
        let odd = html(&d, &s, 0, &|_| Some(b"<svg onload=x>".to_vec()), &go).unwrap();
        assert!(!odd.contains("<img") && odd.contains("not on this device"));
    }

    #[test]
    fn hiding_where_leaves_out_the_radar_the_local_time_and_the_picture() {
        let (d, s) = draft(true);
        let go = AtomicBool::new(false);
        let page = html(&d, &s, 0, &|_| Some(JPEG.into()), &go).unwrap();
        for never in ["KTLX", "CDT", "<img", "hook at"] {
            assert!(!page.contains(never), "{never}");
        }
        assert!(page.contains("20:12:29 UTC") && page.contains("Picture left out"));
        assert!(page.contains("22 min before") && page.contains("MODEL FORECAST"));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_stopped_export_leaves_the_file_that_was_there() {
        let dir = std::env::temp_dir().join(format!("hookecho-brief-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let to = dir.join("b.html");
        let (go, stop) = (AtomicBool::new(false), AtomicBool::new(true));
        write(&to, b"first", &go).unwrap();
        assert_eq!(write(&to, b"second", &stop), Err(CALLED_OFF.into()));
        let (d, s) = draft(false);
        assert_eq!(html(&d, &s, 0, &|_| None, &stop), Err(CALLED_OFF.into()));
        assert_eq!(std::fs::read(&to).unwrap(), b"first");
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            1,
            "nothing half written"
        );
        write(&to, b"second", &go).unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), b"second");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
