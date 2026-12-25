//! Taking an archive scene. Its scan has to be here before the scene goes on: until then program
//! keeps the whole picture it has, rather than showing the old scan under the new scene's title,
//! camera and clock. The listing and the scan are fetched on the side, and the scene and its scan
//! are installed in one pass. A scan that cannot be had refuses the scene and says why.
use super::*;
use crate::broadcast::{Scene, SceneTime};
use std::sync::mpsc::{Receiver, TryRecvError};
use wxdata::level2::Scan;

/// How far the nearest scan listed may be from the instant a scene was saved at. A scene names a
/// scan it was looking at, so one further off is another scan.
const SAME_SCAN: chrono::Duration = chrono::Duration::minutes(10);

/// A scene's day of scans, which of them is the scene's, and that one decoded.
struct Found {
    frames: Vec<Identifier>,
    at: usize,
    scan: Arc<Scan>,
}

/// A scene that was taken and is waiting for its scan.
pub(crate) struct PendingTake {
    scene: Scene,
    target: usize,
    site: String,
    utc: DateTime<Utc>,
    /// Where its scan will come from, once it is being looked for.
    rx: Option<Receiver<Result<Found, String>>>,
}

impl PendingTake {
    /// What the scene list says while it waits.
    pub(crate) fn line(&self) -> String {
        format!(
            "Taking \u{201c}{}\u{201d}: loading {} {} UTC. Program stays as it is until then.",
            self.scene.name,
            self.site,
            self.utc.format("%Y-%m-%d %H:%M")
        )
    }
}

/// The scan of `frames` a scene saved at `utc` was looking at.
fn scene_frame(frames: &[Identifier], utc: DateTime<Utc>) -> Option<usize> {
    let gap = |id: &Identifier| id.date_time().map(|t| (t - utc).abs());
    let near = frames
        .iter()
        .enumerate()
        .filter_map(|(i, id)| Some((gap(id)?, i)));
    let (gap, i) = near.min()?;
    (gap <= SAME_SCAN).then_some(i)
}

impl HookEchoApp {
    /// Start taking `scene` into pane `target` if its scan is not on hand. False when there is
    /// nothing to wait for: a live scene, or one that keeps the pane's time.
    pub(crate) fn start_pending_take(&mut self, target: usize, scene: &Scene) -> bool {
        let v = &self.views[target];
        let site = scene.site.clone().or_else(|| v.site.clone());
        let (Some(SceneTime::Fixed { utc }), Some(site)) = (scene.time, site) else {
            return false;
        };
        if !wxdata::sites::is_nexrad(&site) {
            return false; // no archive to load from: a file the person opened
        }
        self.output.taking = Some(PendingTake {
            scene: scene.clone(),
            target,
            site,
            utc,
            rx: None,
        });
        true
    }

    /// Look for the scene's scan: in the pane and the caches first, else fetch it on the side.
    fn find_scene_scan(
        &mut self,
        (target, site, utc): (usize, String, DateTime<Utc>),
        ctx: &egui::Context,
    ) -> Receiver<Result<Found, String>> {
        let v = &self.views[target];
        let key = Some((site.clone(), utc.date_naive()));
        let listed = (v.timeline.frames_key == key).then(|| v.timeline.frames.clone());
        let held = listed.and_then(|frames| {
            let at = scene_frame(&frames, utc)?;
            let name = frames[at].name();
            let scan = self.scan_cache.get(name).cloned();
            let scan = scan.or_else(|| self.views[target].held_scan(name))?;
            Some(Found { frames, at, scan })
        });
        let (tx, rx) = std::sync::mpsc::channel();
        if let Some(found) = held {
            let _ = tx.send(Ok(found));
            return rx;
        }
        let ctx = ctx.clone();
        self.spawner.spawn(async move {
            let found = async {
                let list = level2::list_volumes(&site, utc.date_naive());
                let frames = wxdata::task::timeout(VOLUME_TIMEOUT, list).await??;
                let at = scene_frame(&frames, utc)
                    .ok_or_else(|| anyhow::anyhow!("{site} has no scan near that time"))?;
                let load =
                    crate::volume::fetch(frames[at].clone(), true, crate::paths::cache_dir());
                let scan = wxdata::task::timeout(VOLUME_TIMEOUT, load).await??;
                anyhow::Ok(Found {
                    frames,
                    at,
                    scan: Arc::new(scan),
                })
            };
            let _ = tx.send(found.await.map_err(|e| e.to_string()));
            ctx.request_repaint();
        });
        rx
    }

    /// Put the scene being taken on once its scan is here, or give it up and say why.
    pub(crate) fn drive_pending_take(&mut self, ctx: &egui::Context) {
        let Some(mut taking) = self.output.taking.take() else {
            return;
        };
        let rx = match taking.rx.take() {
            Some(rx) => rx,
            None if taking.target >= self.views.len() => return,
            None => self.find_scene_scan((taking.target, taking.site.clone(), taking.utc), ctx),
        };
        let answer = match rx.try_recv() {
            Ok(answer) => answer,
            Err(TryRecvError::Empty) => {
                taking.rx = Some(rx);
                self.output.taking = Some(taking);
                return;
            }
            Err(TryRecvError::Disconnected) => Err("its scan did not load".into()),
        };
        let PendingTake {
            scene,
            target,
            site,
            utc,
            ..
        } = taking;
        // The pane may have been closed, or program moved to another, while it loaded.
        let gone = (self.scene_target() != Ok(target))
            .then(|| "program moved to another pane while it loaded".to_string());
        let found = match (answer, gone) {
            (Ok(found), None) => found,
            (Err(why), _) | (_, Some(why)) => {
                let msg = format!("Scene \u{201c}{}\u{201d} not taken: {why}", scene.name);
                self.toast(ToastKind::Error, msg);
                return;
            }
        };
        self.apply_scene_to(target, &scene);
        let v = &mut self.views[target];
        if v.site != v.loaded_site {
            // Let go of the old radar as any change of radar does, which strict playback would
            // otherwise put off to the next pass.
            v.volume = None;
            self.sync_pane(target, ctx);
        }
        let id = found.frames[found.at].clone();
        self.scan_cache
            .put(id.name().to_string(), Arc::clone(&found.scan));
        let v = &mut self.views[target];
        v.timeline.seek_target = None;
        v.timeline
            .set_frames(found.frames, (site, utc.date_naive()));
        v.timeline.park_on(found.at);
        if self.strict_owns(target) {
            // Its section and 3D come up with it; until they are built an empty map, not the
            // last scene's scan.
            self.views[target].volume = None;
        } else {
            self.show_archive_volume(target, &id, found.scan);
        }
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn a_scene_finds_its_own_scan_or_none() {
        let id = |n: &str| Identifier::new(n.to_string());
        let frames = [
            id("KTLX20130520_195941_V06.gz"),
            id("KTLX20130520_200356_V06.gz"),
            id("KTLX20130520_213000_V06.gz"),
        ];
        let at = |h, m, s| Utc.with_ymd_and_hms(2013, 5, 20, h, m, s).unwrap();
        assert_eq!(scene_frame(&frames, at(20, 3, 56)), Some(1));
        assert_eq!(scene_frame(&frames, at(20, 1, 0)), Some(0));
        assert_eq!(
            scene_frame(&frames, at(20, 45, 0)),
            None,
            "a gap in the day"
        );
        assert_eq!(scene_frame(&[], at(20, 0, 0)), None);
    }
}
