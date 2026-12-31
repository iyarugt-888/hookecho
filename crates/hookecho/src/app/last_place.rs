//! Where the phone was looking, kept as it is left there. Android ends an app in the background
//! without telling it, so what a computer writes on its way out is never written, and coming back
//! opened the default radar instead of the storm that was on the screen.
//!
//! A small file of its own: the alert service reads `settings.json` while this one is written.
use super::*;

/// A scan is gone back to for this long. After it the radar opens live: an old scan at breakfast
/// is not what the app is opened for.
const SCAN_MINUTES: i64 = 60;

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
struct Place {
    site: String,
    /// The camera's centre in the world's own `[0,1]` square, as in `StartView`.
    x: f64,
    y: f64,
    zoom: f64,
    /// The scan held, where the newest is not being followed.
    #[serde(default)]
    scan: Option<DateTime<Utc>>,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Kept {
    place: Place,
    at: DateTime<Utc>,
}

/// What was on the screen and since when, and what is in the file.
#[derive(Clone, Default)]
struct Watch {
    seen: Option<(Place, Instant)>,
    kept: Option<Place>,
}

fn file() -> Option<std::path::PathBuf> {
    Some(crate::paths::data_dir()?.join("last_place.json"))
}

impl Kept {
    /// What to open on `now`: nothing that no longer makes sense, and no scan that is old news.
    fn usable(self, now: DateTime<Utc>) -> Option<Place> {
        let mut p = self.place;
        let inside = (0.0..=1.0).contains(&p.x) && (0.0..=1.0).contains(&p.y);
        if !inside || !p.zoom.is_finite() || wxdata::sites::site_by_id(&p.site).is_none() {
            return None;
        }
        let age = (now - self.at).num_minutes();
        if !(0..SCAN_MINUTES).contains(&age) {
            p.scan = None;
        }
        Some(p)
    }
}

impl HookEchoApp {
    fn place(&self) -> Option<Place> {
        let v = &self.views[self.active];
        let tl = &v.timeline;
        Some(Place {
            site: v.site.clone()?,
            x: v.camera.center.0,
            y: v.camera.center.1,
            zoom: v.camera.zoom,
            scan: tl.seek_target.or_else(|| {
                let shown = tl.current().and_then(|f| f.date_time());
                shown.filter(|_| !tl.following)
            }),
        })
    }

    /// Write down where the map is once it has been left there a second, or at once when the app
    /// is being left. Not while a loop plays: every frame would be a place of its own.
    pub(super) fn keep_place(&mut self, ctx: &egui::Context) {
        if !crate::platform::phone_layout() || self.views[self.active].timeline.playing {
            return;
        }
        let Some(place) = self.place() else { return };
        let id = egui::Id::new("last_place");
        let mut w: Watch = ctx.data(|d| d.get_temp(id)).unwrap_or_default();
        if w.kept.as_ref() == Some(&place) {
            return;
        }
        let since = match &w.seen {
            Some((seen, since)) if *seen == place => *since,
            _ => Instant::now(),
        };
        let leaving = !ctx.input(|i| i.focused);
        if leaving || since.elapsed().as_secs() >= 1 {
            write(&place, Utc::now());
            w.kept = Some(place.clone());
        }
        w.seen = Some((place, since));
        ctx.data_mut(|d| d.insert_temp(id, w));
    }

    /// Open where the phone was left, unless a view to start on was chosen.
    pub(super) fn open_last_place(&mut self) {
        if !crate::platform::phone_layout() || self.settings.start_view.is_some() {
            return;
        }
        let Some(p) = read(Utc::now()) else { return };
        let (lon, lat) = crate::render::mercator::world_to_lonlat(p.x, p.y);
        self.goto_view(&p.site, lon, lat, p.zoom, p.scan);
    }
}

fn write(place: &Place, at: DateTime<Utc>) {
    let Some(path) = file() else { return };
    let kept = Kept {
        place: place.clone(),
        at,
    };
    let done = serde_json::to_vec(&kept)
        .map_err(std::io::Error::other)
        .and_then(|b| {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            crate::settings::atomic_write(&path, &b)
        });
    if let Err(e) = done {
        log::warn!("where the map is could not be kept: {e}");
    }
}

fn read(now: DateTime<Utc>) -> Option<Place> {
    let bytes = std::fs::read(file()?).ok()?;
    serde_json::from_slice::<Kept>(&bytes).ok()?.usable(now)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_old_scan_is_not_opened_and_nonsense_opens_nothing() {
        let now = Utc::now();
        let kept = |minutes: i64, site: &str, x: f64| Kept {
            place: Place {
                site: site.into(),
                x,
                y: 0.4,
                zoom: 8.0,
                scan: Some(now),
            },
            at: now - chrono::Duration::minutes(minutes),
        };
        assert!(kept(59, "KTLX", 0.2).usable(now).unwrap().scan.is_some());
        let old = kept(61, "KTLX", 0.2).usable(now).unwrap();
        assert_eq!((old.scan, old.x), (None, 0.2), "the map, but live");
        // A clock put back says nothing about the scan's age.
        assert!(kept(-5, "KTLX", 0.2).usable(now).unwrap().scan.is_none());
        assert!(kept(1, "NOPE", 0.2).usable(now).is_none());
        assert!(kept(1, "KTLX", f64::NAN).usable(now).is_none());
        assert!(serde_json::from_str::<Kept>("{\"place\":").is_err());
    }
}
