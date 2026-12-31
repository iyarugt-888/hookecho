//! From asking for a scan to its paint, over a link of a known speed: the whole app on a real
//! adapter, and the Moore volumes behind an HTTP server in this process that stands in for the
//! archive's bucket.
//!
//! ```text
//! HOOKECHO_MOORE_DIR=<dir> HOOKECHO_LINK_KBPS=2500 cargo test --release -p hookecho --lib \
//!   gpu_first_scan_timings -- --ignored --nocapture
//! ```
use super::*;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// The bucket's stand-in: where it listens, and how it behaves.
pub(super) struct Bucket {
    addr: String,
    /// Body bytes sent.
    pub sent: AtomicU64,
    /// Bytes a second, shared by every connection; 0 is no limit.
    pub rate: AtomicU64,
    /// Volumes it says it does not have.
    pub gone: Mutex<Vec<String>>,
    /// The next answers it breaks off, after so many bytes.
    pub cuts: Mutex<Vec<u64>>,
    /// Takes requests and says nothing.
    pub silent: AtomicBool,
    /// Every request: the volume, and the byte it was asked from.
    pub asked: Mutex<Vec<(String, u64)>>,
}

static BUCKET: OnceLock<Bucket> = OnceLock::new();

fn to_bucket(url: &str) -> String {
    let name = url.rsplit('/').next().unwrap_or("");
    format!("http://{}/{name}", BUCKET.get().unwrap().addr)
}

async fn serve(
    s: &mut tokio::net::TcpStream,
    link: &tokio::sync::Mutex<f64>,
    t0: wxdata::clock::Instant,
) -> std::io::Result<()> {
    let b = BUCKET.get().unwrap();
    let moore = std::path::PathBuf::from(std::env::var("HOOKECHO_MOORE_DIR").unwrap());
    loop {
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            head.push(s.read_u8().await?);
        }
        let head = String::from_utf8_lossy(&head).to_lowercase();
        let name = head
            .split_whitespace()
            .nth(1)
            .unwrap_or("/")
            .trim_start_matches('/');
        let name = name.to_uppercase().replace(".GZ", ".gz");
        let from = head
            .lines()
            .find_map(|l| l.strip_prefix("range: bytes="))
            .and_then(|r| r.split('-').next()?.parse::<u64>().ok());
        b.asked
            .lock()
            .unwrap()
            .push((name.clone(), from.unwrap_or(0)));
        while b.silent.load(Ordering::Relaxed) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        // One turn of a link to the bucket.
        tokio::time::sleep(Duration::from_millis(40)).await;
        let gone = b.gone.lock().unwrap().contains(&name);
        let body = std::fs::read(moore.join(&name)).ok().filter(|_| !gone);
        let Some(body) = body else {
            s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")
                .await?;
            continue;
        };
        let start = from.unwrap_or(0) as usize;
        let status = if from.is_some() {
            format!(
                "206 Partial Content\r\nContent-Range: bytes {start}-{}/{}",
                body.len() - 1,
                body.len()
            )
        } else {
            "200 OK".into()
        };
        let rest = &body[start..];
        let head = format!(
            "HTTP/1.1 {status}\r\nETag: \"{name}\"\r\nContent-Length: {}\r\n\r\n",
            rest.len()
        );
        s.write_all(head.as_bytes()).await?;
        let cut = {
            let mut cuts = b.cuts.lock().unwrap();
            (!cuts.is_empty()).then(|| cuts.remove(0))
        };
        let mut went = 0u64;
        for part in rest.chunks(16 << 10) {
            if cut.is_some_and(|c| went >= c) {
                return s.shutdown().await;
            }
            let rate = b.rate.load(Ordering::Relaxed);
            if rate > 0 {
                let due = {
                    let mut free = link.lock().await;
                    *free = free.max(t0.elapsed().as_secs_f64()) + part.len() as f64 / rate as f64;
                    *free
                };
                let wait = due - t0.elapsed().as_secs_f64();
                tokio::time::sleep(Duration::from_secs_f64(wait.max(0.0))).await;
            }
            s.write_all(part).await?;
            went += part.len() as u64;
            b.sent.fetch_add(part.len() as u64, Ordering::Relaxed);
        }
    }
}

/// Start it, on a thread of its own, and send every archive download there. Everything else the
/// app asks for goes to a closed port.
pub(super) fn bucket(kbps: u64) -> &'static Bucket {
    for key in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"] {
        std::env::set_var(key, "http://127.0.0.1:9");
    }
    std::env::set_var("NO_PROXY", "127.0.0.1");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let made = Bucket {
        addr: listener.local_addr().unwrap().to_string(),
        sent: AtomicU64::new(0),
        rate: AtomicU64::new(kbps * 1000),
        gone: Mutex::default(),
        cuts: Mutex::default(),
        silent: AtomicBool::new(false),
        asked: Mutex::default(),
    };
    assert!(BUCKET.set(made).is_ok(), "one bucket a process");
    wxdata::net::set_volume_url_rewriter(to_bucket);
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async move {
            let listener = tokio::net::TcpListener::from_std(listener).unwrap();
            let link: &'static _ = Box::leak(Box::new(tokio::sync::Mutex::new(0f64)));
            let t0 = wxdata::clock::Instant::now();
            while let Ok((mut s, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let _ = serve(&mut s, link, t0).await;
                });
            }
        });
    });
    BUCKET.get().unwrap()
}

impl Rig {
    fn at_name(&self) -> String {
        self.app.views[0].timeline.current().unwrap().name().into()
    }

    fn show_frame(&mut self, i: usize) {
        self.app.views[0].timeline.playhead = i;
    }

    /// The scan the map shows, and whether it is the whole of it.
    fn map_shows(&self) -> Option<(&str, bool)> {
        let v = self.app.views[0].volume.as_ref()?;
        Some((v.name.as_str(), !v.light))
    }

    /// Nothing loading, nothing decoded, and nothing on disk either when `disk`.
    fn start_over(&mut self, disk: bool) {
        self.app.views[0].timeline.playing = false;
        book(&self.app.archive_loads).release(0);
        let t = wxdata::clock::Instant::now();
        while !book(&self.app.archive_loads).is_empty() {
            assert!(t.elapsed().as_secs() < 30);
            std::thread::sleep(Duration::from_millis(5));
            self.app.poll_messages();
        }
        std::thread::sleep(Duration::from_millis(120));
        self.app.poll_messages();
        self.app.scan_cache.clear();
        self.app.light_frames.clear();
        self.app.views[0].forget_volumes();
        if disk {
            let _ = std::fs::remove_dir_all(crate::paths::cache_dir().unwrap().join("volumes"));
        }
    }

    /// Paint until the scan at the playhead is on the map, then until the whole of it is.
    /// Milliseconds from now to the end of each of those passes, and the longest one's own.
    fn until_paint(&mut self) -> (f64, f64) {
        let t = wxdata::clock::Instant::now();
        let want = self.at_name();
        let mut first = None;
        loop {
            self.paced_pass();
            let ms = t.elapsed().as_secs_f64() * 1e3;
            assert!(ms < 120_000.0, "{want} never came");
            match self.map_shows() {
                Some((n, whole)) if n == want => {
                    first.get_or_insert(ms);
                    if whole {
                        return (first.unwrap(), ms);
                    }
                }
                _ => assert!(first.is_none(), "it went away again"),
            }
        }
    }
}

fn line(what: &str, ms: &mut [f64], bytes: u64) -> serde_json::Value {
    let n = ms.len();
    let (p50, p95) = (quantile(ms, 0.5), quantile(ms, 0.95));
    let mb = bytes as f64 / 1e6 / n as f64;
    println!("{what:<44} n={n:<3} median {p50:>7.0}  p95 {p95:>7.0} ms  {mb:>5.1} MB each");
    serde_json::json!({"what": what, "samples": n, "median_ms": p50, "p95_ms": p95, "mb_each": mb})
}

#[test]
#[ignore = "timing: GPU + HOOKECHO_MOORE_DIR, in release, in its own process"]
fn gpu_first_scan_timings() {
    let var = |k: &str, d: u64| std::env::var(k).ok().map_or(d, |v| v.parse().unwrap());
    let (kbps, reps) = (
        var("HOOKECHO_LINK_KBPS", 0),
        var("HOOKECHO_REPS", 3) as usize,
    );
    let link = bucket(kbps);
    let mut rig = Rig::bare(false);
    let mut out = Vec::new();
    for (site, names) in [("KTLX", &KTLX), ("KINX", &KINX)] {
        rig.start_over(true);
        rig.set_site(0, site, names);
        rig.until_paint(); // the pipelines, the connection and the allocator are warm
        for cold in [true, false] {
            let from = if cold { "not on the device" } else { "on disk" };
            let _ = std::fs::write("/proc/self/clear_refs", "5");
            let sent = link.sent.load(Ordering::Relaxed);
            let (mut first, mut whole) = (Vec::new(), Vec::new());
            for i in 0..names.len() * reps {
                rig.start_over(cold);
                rig.app.views[0].timeline.playhead = i % names.len();
                let (a, b) = rig.until_paint();
                first.push(a);
                whole.push(b);
            }
            let bytes = link.sent.load(Ordering::Relaxed) - sent;
            out.push(line(
                &format!("{site} {from}: first paint"),
                &mut first,
                bytes,
            ));
            out.push(line(
                &format!("{site} {from}: whole volume"),
                &mut whole,
                bytes,
            ));
            let sent = link.sent.load(Ordering::Relaxed);
            let mut first = Vec::new();
            for i in 0..reps * 3 {
                rig.start_over(cold);
                let path: &[usize] = [
                    &[0, 1, 2, 3, 4, 5, 3][..],
                    &[5, 4, 3, 2, 1, 0, 2],
                    &[0, 3, 5, 1, 4],
                ][i % 3];
                for f in &path[..path.len() - 1] {
                    rig.app.views[0].timeline.playhead = *f;
                    let t = wxdata::clock::Instant::now();
                    while t.elapsed() < Duration::from_millis(80) {
                        rig.paced_pass();
                    }
                }
                rig.app.views[0].timeline.playhead = path[path.len() - 1];
                first.push(rig.until_paint().0);
            }
            let bytes = link.sent.load(Ordering::Relaxed) - sent;
            out.push(line(
                &format!("{site} {from}: scrub, then paint"),
                &mut first,
                bytes,
            ));
            println!("    peak memory {:.0} MiB", mem_mib("VmHWM"));
            out.push(serde_json::json!({"what": format!("{site} {from}: peak MiB"), "mib": mem_mib("VmHWM")}));
        }
        // One lap at 4 scans a second from nothing: how long the map stood still past its turn.
        rig.start_over(true);
        rig.app.views[0].timeline.playhead = 0;
        rig.play(4.0);
        let t = wxdata::clock::Instant::now();
        let (mut seen, mut since, mut stalls) = (None::<String>, t, Vec::new());
        while seen.as_deref() != Some(names[5]) {
            rig.paced_pass();
            assert!(t.elapsed().as_secs() < 120);
            let now = rig.map_shows().map(|(n, _)| n.to_string());
            if now != seen {
                let over = since.elapsed().as_secs_f64() * 1e3 - 250.0;
                if over > 100.0 {
                    stalls.push(over);
                }
                (seen, since) = (now, wxdata::clock::Instant::now());
            }
        }
        rig.app.views[0].timeline.playing = false;
        let (n, sum) = (stalls.len(), stalls.iter().sum::<f64>());
        println!(
            "{site} first lap at 4 a second: {n} stalls, {sum:.0} ms; lap {:.0} ms",
            t.elapsed().as_secs_f64() * 1e3
        );
        out.push(serde_json::json!({"what": format!("{site} first lap"), "stalls": n, "stalled_ms": sum}));
    }
    let to = out_dir().join(format!("first-scan-{kbps}.json"));
    std::fs::write(&to, serde_json::to_string_pretty(&out).unwrap()).unwrap();
    println!("{}", to.display());
}

/// The map shows a scan of the listing under its own time: none
/// whose radials are another scan's.
fn assert_own_time(rig: &Rig) {
    let Some(v) = &rig.app.views[0].volume else {
        return;
    };
    let named = Identifier::new(v.name.clone()).date_time().unwrap();
    let radials = v.scan.sweeps().iter().flat_map(|s| s.radials());
    let first = radials.map(|r| r.collection_timestamp()).min().unwrap();
    let off = (first - named.timestamp_millis()).abs();
    assert!(
        off < 60_000,
        "{} holds radials {off} ms from its name",
        v.name
    );
    let shown = rig.app.views[0].displayed_radar_time().unwrap();
    let after = (shown - named).num_seconds();
    assert!(
        (-60..600).contains(&after),
        "{} is labelled {shown}",
        v.name
    );
}

fn state(rig: &Rig, i: usize) -> playable_buffer::Frame {
    rig.app.frame_states(0)[i]
}

/// A slow link, scrubbed back and forth, broken off, with a scan the archive does not have and a
/// change of radar: the picture is always a listed scan's own under its own time, the newest
/// selection is what loads, and what cannot come says so and can be asked for again.
#[test]
#[ignore = "GPU + HOOKECHO_MOORE_DIR: run in its own process"]
fn gpu_buffer_scrubs_breaks_and_gaps() {
    use playable_buffer::Frame::*;
    let link = bucket(6000);
    let mut rig = Rig::bare(false);
    rig.set_site(0, "KTLX", &KTLX);
    assert_eq!(rig.app.frame_states(0), [Idle; 6]);
    let (first, whole) = rig.until_paint();
    println!("first tilt {first:.0} ms, whole {whole:.0} ms");
    assert!(first < whole * 0.7, "the first tilt came before the rest");
    assert_eq!(state(&rig, 0), Ready);

    // The first tilt on the map is the whole volume's own.
    rig.start_over(true);
    rig.show_frame(2);
    rig.until("a first tilt", 20, |r| {
        r.map_shows() == Some((KTLX[2], false))
    });
    assert_own_time(&rig);
    assert_eq!(state(&rig, 2), Decoded);
    let angle = |r: &Rig| r.app.views[0].volume.as_ref().unwrap().elevations[0];
    let before = angle(&rig);
    rig.until("the rest of it", 30, |r| {
        r.map_shows() == Some((KTLX[2], true))
    });
    assert_eq!(angle(&rig), before);

    // There and back faster than the link: the last scan stays up under its own time, and only
    // what is selected, and what was passed last, is on the link.
    rig.start_over(true);
    rig.show_frame(0);
    rig.until("a scan to start from", 30, |r| {
        r.map_shows() == Some((KTLX[0], true))
    });
    for f in [1, 2, 3, 4, 5, 4, 3, 2, 3, 4, 5, 3] {
        rig.show_frame(f);
        for _ in 0..3 {
            rig.pass();
            assert_own_time(&rig);
        }
        assert!(rig.app.buffer.first_tilts.len() <= 2);
        let on_link = book(&rig.app.archive_loads).receiving();
        assert!(on_link.len() <= 3, "{on_link:?}");
        let here = rig.map_shows() == Some((KTLX[f], true));
        assert!(here || on_link.contains(&KTLX[f].to_string()) || state(&rig, f) != Idle);
    }
    rig.until("where it stopped", 30, |r| {
        r.map_shows() == Some((KTLX[3], true))
    });

    // Broken off halfway: taken up again from there, not from the start.
    rig.start_over(true);
    link.asked.lock().unwrap().clear();
    link.cuts.lock().unwrap().push(5_000_000);
    rig.show_frame(4);
    rig.until("a download taken up again", 30, |r| {
        r.map_shows() == Some((KTLX[4], true))
    });
    assert_own_time(&rig);
    let asked = link.asked.lock().unwrap().clone();
    let of: Vec<u64> = asked
        .iter()
        .filter(|a| a.0 == KTLX[4])
        .map(|a| a.1)
        .collect();
    assert!(of.len() == 2 && of[0] == 0 && of[1] >= 4_000_000, "{of:?}");

    // One the archive does not have: said, passed over, and asked for again only on request.
    rig.start_over(true);
    link.gone.lock().unwrap().push(KTLX[1].into());
    rig.show_frame(1);
    rig.until("word of the gap", 20, |r| {
        state(r, 1) == Unavailable && r.app.views[0].error.is_some()
    });
    assert!(rig.app.views[0]
        .error
        .as_deref()
        .unwrap()
        .contains("does not have"));
    rig.app.load_stretch(0, 0, 3);
    rig.until("the rest of the stretch", 40, |r| {
        r.app.frame_states(0)[..4] == [Ready, Unavailable, Ready, Ready]
    });
    assert!(book(&rig.app.archive_loads).filling().is_none());
    let tries = |link: &Bucket| {
        let asked = link.asked.lock().unwrap();
        asked.iter().filter(|a| a.0 == KTLX[1]).count()
    };
    let before = tries(link);
    // What is ready plays, and only that.
    rig.show_frame(2);
    rig.app.play_ready(0);
    assert_eq!(rig.app.views[0].timeline.replay, Some((2, 3)));
    let from = rig.passes.len();
    while rig.passes.len() < from + 40 {
        rig.paced_pass();
        assert_own_time(&rig);
        let at = rig.app.views[0].timeline.playhead;
        assert!((2..=3).contains(&at), "{at}");
    }
    rig.app.views[0].timeline.playing = false;
    assert_eq!(tries(link), before, "asked again by itself");
    link.gone.lock().unwrap().clear();
    rig.app.retry_missing(0);
    rig.show_frame(1);
    rig.until("the scan that was missing", 30, |r| {
        r.map_shows() == Some((KTLX[1], true))
    });

    // Another radar while a stretch loads: nothing of the old one goes on, or is shown.
    rig.start_over(true);
    rig.app.load_stretch(0, 0, 5);
    rig.pass();
    rig.pass();
    rig.set_site(0, "KINX", &KINX);
    rig.show_frame(1);
    rig.until("the other radar", 30, |r| {
        if let Some((name, _)) = r.map_shows() {
            assert!(name.starts_with("KINX"), "{name}");
        }
        r.map_shows() == Some((KINX[1], true))
    });
    assert!(book(&rig.app.archive_loads).filling().is_none());
    assert_own_time(&rig);
}
