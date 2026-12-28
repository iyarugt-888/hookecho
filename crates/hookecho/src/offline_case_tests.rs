use super::*;

/// One test at a time: the library is the process's own.
static ONE: Mutex<()> = Mutex::new(());
const CAP: u64 = 1 << 20;

struct Dir(
    PathBuf,
    #[allow(dead_code)] std::sync::MutexGuard<'static, ()>,
);

impl Dir {
    fn new() -> Self {
        let one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let n = TMP.fetch_add(1, Ordering::Relaxed);
        let d = std::env::temp_dir().join(format!("hookecho-cases-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        reopen(&d.join("a"));
        Dir(d, one)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn t(s: &str) -> DateTime<Utc> {
    s.parse().unwrap()
}

fn volumes(site: &str, minutes: std::ops::Range<u32>) -> Vec<StoredVolume> {
    let one = |m: u32| {
        let name = format!(
            "{site}20130520_20{m:02}00_V06{}",
            if site == "KINX" { ".gz" } else { "" }
        );
        StoredVolume {
            time: inventory::volume_time(&name).unwrap(),
            bytes: body(&name).len() as u64,
            name,
        }
    };
    minutes.step_by(5).map(one).collect()
}

fn body(name: &str) -> Vec<u8> {
    if name.starts_with('K') {
        [b"AR2V0006.", name.as_bytes(), &[7; 700]].concat()
    } else {
        format!("{{\"features\":[], \"of\":\"{name}\"}}").into_bytes()
    }
}

fn case(from: &str, to: &str) -> SavedCase {
    let event = Event {
        name: "Moore, OK".into(),
        site: "KTLX".into(),
        partner: Some("KINX".into()),
        from: t(from).timestamp(),
        to: t(to).timestamp(),
        at: t(from).timestamp(),
        tolerance_min: 5,
        lon: -97.48123,
        lat: 35.33456,
        zoom: 9.0,
        offline: None,
    };
    let all = Choice {
        partner: true,
        warnings: true,
        reports: true,
        discussions: false,
    };
    let (a, b) = (volumes("KTLX", 0..60), volumes("KINX", 0..60));
    SavedCase::plan(&event, &a, &b, all, None, Utc::now())
}

fn lib<R>(f: impl FnOnce(&mut Library) -> R) -> R {
    with(f).unwrap()
}

/// Bring everything it lacks, as a download does.
fn fill(id: &str) {
    for i in lib(|l| l.pending(id)).unwrap() {
        lib(|l| l.put(id, &i.name, &body(&i.name), CAP)).unwrap();
    }
}

fn tally(id: &str) -> Tally {
    lib(|l| l.case(id).unwrap().tally())
}

#[test]
fn a_plan_is_the_scans_listed_and_the_marks_they_fall_on() {
    let c = case("2013-05-20T20:10:00Z", "2013-05-20T20:20:00Z");
    let of = |k| c.items.iter().filter(move |i| i.kind == k);
    let names: Vec<_> = of(Kind::Radar).map(|i| i.name[..17].to_string()).collect();
    // The second radar's reach one tolerance further.
    let k = |s: &str, m: &str| format!("{s}20130520_20{m}");
    let want = [
        ("KTLX", ["10", "15", "20"].to_vec()),
        ("KINX", ["05", "10", "15", "20", "25"].to_vec()),
    ];
    let want: Vec<_> = want
        .iter()
        .flat_map(|(s, m)| m.iter().map(|m| k(s, m)))
        .collect();
    assert_eq!(names, want);
    assert_eq!(of(Kind::Warnings).count(), 5);
    assert_eq!(of(Kind::Reports).count(), 1);
    assert_eq!(
        c.items[0].source,
        "https://unidata-nexrad-level2.s3.amazonaws.com/2013/05/20/KTLX/KTLX20130520_201000_V06"
    );
    let r = of(Kind::Reports).next().unwrap();
    assert!(
        r.source
            .ends_with("?sts=2013-05-20T14%3A30Z&ets=2013-05-20T20%3A30Z"),
        "{}",
        r.source
    );
    assert_eq!(c.file_name(), "moore-ok.hookcase");
}

#[test]
fn two_cases_share_a_scan_and_removing_one_leaves_the_other_whole() {
    let _d = Dir::new();
    let a = case("2013-05-20T20:00:00Z", "2013-05-20T20:20:00Z");
    let mut b = case("2013-05-20T20:10:00Z", "2013-05-20T20:40:00Z");
    b.id = "00000000000000bb".into();
    lib(|l| l.add(a.clone())).unwrap();
    fill(&a.id);
    let first = lib(|l| l.used());
    let need = lib(|l| l.to_fetch(&b));
    assert!(
        need < b.tally().all_bytes,
        "what is here is not fetched again"
    );
    lib(|l| l.add(b.clone())).unwrap();
    assert!(tally(&b.id).have >= 3 + 3, "{:?}", tally(&b.id));
    fill(&b.id);
    let both = lib(|l| l.used());
    assert!(both < tally(&a.id).bytes + tally(&b.id).bytes);
    let alone = lib(|l| l.alone(&a.id));
    let gone = lib(|l| l.remove(&a.id)).unwrap();
    assert!(!gone.is_empty());
    assert_eq!(lib(|l| l.used()), both - alone);
    assert_eq!(verify(&b.id, &Progress::default()), Ok(0));
    assert!(tally(&b.id).whole());
    lib(|l| l.remove(&b.id)).unwrap();
    assert_eq!(lib(|l| l.used()), 0);
    let left = lib(|l| std::fs::read_dir(l.root.join("objects")).unwrap().count());
    assert_eq!((left, first > 0), (0, true));
}

#[test]
fn an_interrupted_download_goes_on_and_a_damaged_file_is_found() {
    let d = Dir::new();
    let c = case("2013-05-20T20:00:00Z", "2013-05-20T20:20:00Z");
    lib(|l| l.add(c.clone())).unwrap();
    let todo = lib(|l| l.pending(&c.id)).unwrap();
    for i in &todo[..4] {
        lib(|l| l.put(&c.id, &i.name, &body(&i.name), CAP)).unwrap();
    }
    // Wrong answers are not kept: a page in place of a scan, a scan cut short.
    let (page, cut) = (&todo[4], body(&todo[4].name));
    for bad in [&b"<Error>Slow Down</Error>"[..], &cut[..100]] {
        let got = lib(|l| l.put(&c.id, &page.name, bad, CAP));
        assert!(matches!(got, Err(Refused::Bad(_))), "{got:?}");
    }
    // Closed in the middle of a write.
    std::fs::write(d.0.join("a/objects/part-1-1"), b"half").unwrap();
    std::fs::write(d.0.join("a/cases/x.tmp"), b"{").unwrap();
    reopen(&d.0.join("a"));
    let now = tally(&c.id);
    assert_eq!((now.have, now.total), (4, todo.len()));
    assert_eq!(lib(|l| l.pending(&c.id)).unwrap().len(), todo.len() - 4);
    fill(&c.id);
    assert!(tally(&c.id).whole());

    // One flipped bit.
    let sha = lib(|l| l.case(&c.id).unwrap().items[1].sha256.clone()).unwrap();
    let path = d.0.join("a/objects").join(&sha);
    let mut bytes = std::fs::read(&path).unwrap();
    bytes[300] ^= 1;
    std::fs::write(&path, &bytes).unwrap();
    let why = read_checked(&path, &sha).unwrap_err().to_string();
    assert_eq!(why, "the saved file is damaged");
    let t = tally(&c.id);
    assert_eq!((t.total - t.have, t.failed), (1, 1));
    fill(&c.id);
    assert_eq!(verify(&c.id, &Progress::default()), Ok(0));

    // One taken away while the app was closed.
    std::fs::remove_file(&path).unwrap();
    reopen(&d.0.join("a"));
    assert_eq!(tally(&c.id).failed, 1);

    // A case that cannot be read is left where it is, and so are files it may name.
    std::fs::write(d.0.join("a/cases/odd.json"), b"{\"version\": 9}").unwrap();
    reopen(&d.0.join("a"));
    assert_eq!(lib(|l| (l.unreadable, l.cases.len())), (1, 1));
}

#[test]
fn the_library_stays_within_its_limit() {
    let _d = Dir::new();
    let c = case("2013-05-20T20:00:00Z", "2013-05-20T20:20:00Z");
    lib(|l| l.add(c.clone())).unwrap();
    let todo = lib(|l| l.pending(&c.id)).unwrap();
    let put = |i: &Item| lib(|l| l.put(&c.id, &i.name, &body(&i.name), 1500));
    assert_eq!(put(&todo[0]), Ok(()));
    assert_eq!(put(&todo[1]), Ok(()));
    assert_eq!(put(&todo[2]), Err(Refused::Full));
    assert_eq!(tally(&c.id).have, 2);
}

#[test]
fn a_case_travels_and_only_what_it_promised_gets_in() {
    let d = Dir::new();
    let c = case("2013-05-20T20:00:00Z", "2013-05-20T20:20:00Z");
    lib(|l| l.add(c.clone())).unwrap();
    fill(&c.id);
    lib(|l| l.failed(&c.id, "nothing", "/home/me/secret", false));
    let file = d.0.join("moore.hookcase");
    let p = Progress::default();
    let size = export(&c.id, &file, true, &p).unwrap();
    let whole = std::fs::read(&file).unwrap();
    assert_eq!(size, whole.len() as u64);
    assert!(is_package(&whole[..512]));
    // Any tar reader opens it, the scans under their own names.
    let inside = wxdata::tar::entries(&whole).unwrap();
    assert_eq!(inside.len(), 1 + c.items.len());
    assert_eq!(inside[1].name, "data/KTLX20130520_200000_V06");
    let json = wxdata::tar::read(&whole, &inside[0], CAP).unwrap();
    let v: serde_json::Value = serde_json::from_slice(&json).unwrap();
    let mut keys: Vec<_> = v.as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        ["app_version", "created", "event", "id", "items", "version"]
    );
    assert_eq!(
        (v["event"]["lon"].as_f64(), v["event"]["lat"].as_f64()),
        (Some(-97.48), Some(35.33))
    );

    // On another device.
    let other = |n: &str| reopen(&d.0.join(n));
    let bring = |bytes: &[u8]| {
        let f = d.0.join("in.hookcase");
        std::fs::write(&f, bytes).unwrap();
        import(&f, CAP, &Progress::default())
    };
    other("b");
    let got = bring(&whole).unwrap();
    assert_eq!(
        (got.added, got.damaged, got.ignored, got.missing),
        (c.items.len(), 0, 0, 0)
    );
    assert_eq!(verify(&c.id, &Progress::default()), Ok(0));
    assert_eq!(bring(&whole).unwrap().missing, 0, "twice is once");
    assert_eq!(lib(|l| l.cases.len()), 1);

    // One file damaged on the way: the rest is in, and that one can be downloaded.
    other("c");
    let at = whole
        .windows(24)
        .position(|w| w == b"KTLX20130520_200500_V06\x07")
        .unwrap();
    let mut bad = whole.clone();
    bad[at + 60] ^= 1;
    let got = bring(&bad).unwrap();
    assert_eq!(
        (got.added, got.damaged, got.missing),
        (c.items.len() - 1, 1, 1)
    );
    assert!(got.words().contains("1 damaged"));
    let left = lib(|l| l.pending(&c.id)).unwrap();
    assert_eq!(left[0].name, "KTLX20130520_200500_V06");

    // Cut short in the third scan.
    other("d");
    let got = bring(&whole[..at + 1400]).unwrap();
    assert_eq!((got.added, got.missing), (2, c.items.len() - 2));

    // Files nobody promised, whatever they are called, go nowhere.
    other("e");
    let tar = |files: &[(&str, &[u8])]| {
        let mut out = Vec::new();
        for (name, b) in files {
            out.extend(tar_header(name, b.len() as u64));
            out.extend(*b);
            out.extend(&[0u8; 512][..padding(b.len() as u64)]);
        }
        out.extend([0; 1024]);
        out
    };
    let mine = body("KTLX20130520_200000_V06");
    let got = bring(&tar(&[
        ("case.json", &json),
        ("../../escaped", b"x"),
        ("/tmp/escaped", b"x"),
        ("data/../escaped", b"x"),
        ("data/KTLX20130520_200000_V06", &mine),
        ("data/KTLX20130520_200000_V06", b"again"),
        ("data/KTLX20130520_200500_V06", b"another size"),
    ]));
    let got = got.unwrap();
    assert_eq!((got.added, got.damaged, got.ignored), (1, 1, 4));
    let objects = std::fs::read_dir(d.0.join("e/objects")).unwrap().count();
    assert_eq!(objects, 1);
    assert!(!d.0.join("escaped").exists() && !d.0.join("e/escaped").exists());

    // Manifests from elsewhere.
    let with_json = |f: &dyn Fn(&mut serde_json::Value)| {
        let mut v = v.clone();
        f(&mut v);
        tar(&[("case.json", &serde_json::to_vec(&v).unwrap())])
    };
    other("f");
    let newer = bring(&with_json(&|v| v["version"] = 2.into()));
    assert_eq!(newer.unwrap_err(), "it was saved by a newer HookEcho");
    assert!(bring(&with_json(&|v| v["id"] = "../../../x".into())).is_err());
    assert!(bring(&with_json(&|v| v["event"]["site"] = "WXYZ".into())).is_err());
    assert!(bring(b"PK\x03\x04 nothing of ours").is_err());
    let odd = bring(&with_json(&|v| {
        v["items"][0]["kind"] = "lightning".into();
        v["items"][1]["name"] = "../../KTLX20130520_200500_V06".into();
        v["items"][2]["source"] = "http://evil.example/".into();
    }));
    assert_eq!(odd.unwrap().ignored, 2);
    let c0 = lib(|l| l.cases[0].clone());
    assert!(c0.items.iter().all(|i| !i.source.contains("evil")));
    // Too big for the space there is.
    other("g");
    let f = d.0.join("in.hookcase");
    std::fs::write(&f, &whole).unwrap();
    let why = import(&f, 3000, &Progress::default()).unwrap_err();
    assert!(why.contains("more than the space left"), "{why}");
    assert_eq!(lib(|l| l.cases.len()), 0);
    // Called off half way: nothing of it stays.
    let p = Progress::default();
    p.stop.store(true, Ordering::Relaxed);
    assert!(import(&f, CAP, &p).is_err());
    assert_eq!(lib(|l| (l.cases.len(), l.used())), (0, 0));
}

// ---- Maps ----

use crate::map_pack::{packed, Area, MapPack, Shown};
use crate::render::TileId;

const MAP_CAP: u64 = 1 << 24;

fn area(half: f64, depth: u8) -> Area {
    Area::around(-97.48, 35.33, half, depth)
}

/// A tile that is the size of its zoom, so that no two zooms are one file.
fn tile_body(t: TileId) -> Vec<u8> {
    use std::io::Write as _;
    let mut z = flate2::GzBuilder::new()
        .comment(format!("{t:?}"))
        .write(Vec::new(), flate2::Compression::fast());
    z.write_all(&[]).unwrap();
    packed(z.finish().unwrap()).unwrap()
}

/// Bring at most `most` tiles the map lacks. How many were asked for.
fn fill_map(id: &str, most: usize) -> usize {
    let left = lib(|l| l.map_pending(id)).unwrap();
    for t in left.iter().take(most) {
        let build = Some("20261220_080001_pt");
        lib(|l| l.put_tile(id, (Part::Map, *t), &tile_body(*t), build, MAP_CAP)).unwrap();
    }
    lib(|l| l.map_stopped(id, None));
    left.len().min(most)
}

fn missing(id: &str) -> usize {
    lib(|l| l.map(id).unwrap().missing().len())
}

fn two_cases() -> (SavedCase, SavedCase) {
    let a = case("2013-05-20T20:00:00Z", "2013-05-20T20:20:00Z");
    let mut b = case("2013-05-20T20:30:00Z", "2013-05-20T20:40:00Z");
    b.id = "00112233445566ff".into();
    (a, b)
}

#[test]
fn two_cases_share_a_map_and_each_can_lose_only_its_own() {
    let d = Dir::new();
    let (a, b) = two_cases();
    for c in [&a, &b] {
        lib(|l| l.add(c.clone())).unwrap();
        fill(&c.id);
    }
    let scans = lib(|l| l.used());
    lib(|l| l.add_map(&a.id, area(60.0, 10), Shown::default())).unwrap();
    let all = fill_map(&a.id, 10_000);
    assert_eq!((missing(&a.id), all > 20), (0, true));
    let with_map = lib(|l| l.used());
    let a_map = with_map - scans;
    assert_eq!(lib(|l| l.map_alone(&a.id)), a_map);

    // The second one's is a little wider: only what the first lacks is asked for.
    lib(|l| l.add_map(&b.id, area(80.0, 10), Shown::default())).unwrap();
    let whole = lib(|l| l.map(&b.id).unwrap().wanted().len());
    let asked = fill_map(&b.id, 10_000);
    assert!(
        asked + all / 2 < whole && missing(&b.id) == 0,
        "{asked} of {whole}"
    );
    assert_eq!(lib(|l| l.map_alone(&a.id)), 0);

    // The first case's map goes: its scans stay, and the second's map is whole.
    lib(|l| l.remove_map(&a.id)).unwrap();
    assert!(tally(&a.id).whole() && lib(|l| l.map(&a.id).is_none()));
    assert_eq!(
        (missing(&b.id), verify(&b.id, &Progress::default())),
        (0, Ok(0))
    );
    // Closed and opened again it is the same.
    reopen(&d.0.join("a"));
    assert_eq!((lib(|l| l.cases.len()), missing(&b.id)), (2, 0));
    // The second goes, map and all: what is left is the first one's scans.
    lib(|l| l.remove(&b.id)).unwrap();
    assert!(tally(&a.id).whole());
    let on_disk = std::fs::read_dir(d.0.join("a/objects")).unwrap().count();
    let named: HashSet<_> = a.items.iter().map(|i| &i.name).collect();
    assert_eq!(on_disk, named.len());
    assert_eq!(std::fs::read_dir(d.0.join("a/maps")).unwrap().count(), 0);
}

#[test]
fn a_map_download_goes_on_where_it_stopped_and_mends_itself() {
    let d = Dir::new();
    let (a, _) = two_cases();
    lib(|l| l.add(a.clone())).unwrap();
    // The case is one from before there were maps. It gets one now.
    let before = std::fs::read(d.0.join(format!("a/cases/{}.json", a.id))).unwrap();
    assert!(!String::from_utf8_lossy(&before).contains("map"));
    lib(|l| l.add_map(&a.id, area(60.0, 11), Shown::default())).unwrap();
    let whole = missing(&a.id);
    fill_map(&a.id, 70);
    assert_eq!(missing(&a.id), whole - 70);
    // The app is killed with a few more on the disk than were written down.
    let more = lib(|l| l.map_pending(&a.id)).unwrap();
    for t in &more[..5] {
        lib(|l| l.put_tile(&a.id, (Part::Map, *t), &tile_body(*t), None, MAP_CAP)).unwrap();
    }
    reopen(&d.0.join("a"));
    assert_eq!(
        missing(&a.id),
        whole - 75,
        "none of them is asked for again"
    );
    assert_eq!(fill_map(&a.id, 10_000), whole - 75);
    assert_eq!(missing(&a.id), 0);
    let after = std::fs::read(d.0.join(format!("a/cases/{}.json", a.id))).unwrap();
    assert_eq!(
        after, before,
        "the case file is as an older version left it"
    );

    // A tile goes bad: reading it says so, and it alone is missing.
    let t = *lib(|l| l.map(&a.id).unwrap().wanted()).last().unwrap();
    assert!(tile(&a.id, t).is_ok());
    let sha = lib(|l| l.map(&a.id).unwrap().tiles[&t].sha.clone());
    let rev = map_rev();
    std::fs::write(lib(|l| l.object(&sha)), b"rubbish").unwrap();
    assert!(tile(&a.id, t).is_err());
    assert!(missing(&a.id) == 1 && map_rev() > rev);
    assert_eq!(fill_map(&a.id, 10_000), 1);
    assert!(tile(&a.id, t).is_ok());

    // More detail in a smaller place, and the space it may take is kept to.
    lib(|l| l.add_map(&a.id, area(10.0, 14), Shown::default())).unwrap();
    let t = lib(|l| l.map_pending(&a.id)).unwrap()[0];
    let full = lib(|l| l.put_tile(&a.id, (Part::Map, t), &tile_body(t), None, 100));
    assert_eq!(full, Err(Refused::Full));
}

/// A saved area for a chase beside a case whose map it overlaps.
#[test]
fn an_area_shares_with_a_case_outlives_a_kill_and_goes_alone() {
    use crate::map_pack::{Relief, Route};
    let d = Dir::new();
    let (a, _) = two_cases();
    lib(|l| l.add(a.clone())).unwrap();
    fill(&a.id);
    lib(|l| l.add_map(&a.id, area(60.0, 10), Shown::default())).unwrap();
    fill_map(&a.id, 10_000);
    let before = lib(|l| l.used());

    let route = Route {
        points: vec![[-97.5, 35.3], [-96.0, 36.1]],
        half: 15.0,
        depth: 10,
    };
    let mut m = MapPack::along(route, Shown::default());
    m.name = Some("Tulsa run".into());
    m.relief = Some(Relief {
        zoom: 10,
        tiles: Default::default(),
    });
    let (map, ground) = lib(|l| l.new_tiles(&m));
    let whole = m.wanted().len();
    assert!(
        map.len() < whole && !ground.is_empty(),
        "{} of {whole}",
        map.len()
    );
    let id = lib(|l| l.add_area(m)).unwrap();
    assert!(is_area(&id));
    let left = lib(|l| l.map_pending(&id)).unwrap();
    assert_eq!(left, map, "the case's tiles are taken as they are");
    for t in &left[..9] {
        lib(|l| l.put_tile(&id, (Part::Map, *t), &tile_body(*t), None, MAP_CAP)).unwrap();
    }
    for t in &ground {
        let body = format!("terrain {t:?}");
        lib(|l| l.put_tile(&id, (Part::Terrain, *t), body.as_bytes(), None, MAP_CAP)).unwrap();
    }
    // Killed: nothing was written but the log, whose last line was cut.
    let log = d.0.join(format!("a/areas/{id}.log"));
    let text = std::fs::read_to_string(&log).unwrap();
    std::fs::write(&log, &text[..text.len() - 20]).unwrap();
    reopen(&d.0.join("a"));
    assert_eq!(missing(&id), left.len() - 9);
    assert_eq!(lib(|l| l.map(&id).unwrap().missing_relief().len()), 1);
    assert_eq!(
        any_tile(Part::Terrain, ground[0]).unwrap(),
        format!("terrain {:?}", ground[0]).as_bytes()
    );
    assert_eq!(fill_map(&id, 10_000), left.len() - 9);
    let deep = *lib(|l| l.map(&id).unwrap().wanted()).last().unwrap();
    assert!(any_tile(Part::Map, deep).is_some() && lib(|l| l.saved_tiles()).contains(&deep));

    // A piece goes bad. The check takes it out, and only it is missing.
    let sha = lib(|l| l.map(&id).unwrap().tiles[&deep].sha.clone());
    std::fs::write(lib(|l| l.object(&sha)), b"rubbish").unwrap();
    assert_eq!(verify(&id, &Progress::default()), Ok(1));
    assert_eq!((missing(&id), fill_map(&id, 10)), (1, 1));

    // Almost no room on the device: refused before it is written.
    *TEST_FREE.lock().unwrap() = Some(RESERVE);
    let t = lib(|l| l.map(&id).unwrap().missing_relief())[0];
    let got = lib(|l| l.put_tile(&id, (Part::Terrain, t), b"x", None, MAP_CAP));
    *TEST_FREE.lock().unwrap() = None;
    assert!(matches!(got, Err(Refused::Disk(why)) if why.contains("almost full")));

    // The area goes: the case has its map whole, and the space is as it was.
    let alone = lib(|l| l.map_alone(&id));
    let used = lib(|l| l.used());
    lib(|l| l.remove_map(&id)).unwrap();
    assert_eq!((lib(|l| l.used()), used - alone), (before, before));
    assert_eq!(
        (missing(&a.id), verify(&a.id, &Progress::default())),
        (0, Ok(0))
    );
    assert_eq!(std::fs::read_dir(d.0.join("a/areas")).unwrap().count(), 0);
    // An area is kept without any case.
    let id = lib(|l| l.add_area(MapPack::new(area(20.0, 9), Shown::default()))).unwrap();
    fill_map(&id, 100);
    lib(|l| l.remove(&a.id)).unwrap();
    reopen(&d.0.join("a"));
    assert_eq!((lib(|l| l.areas().len()), missing(&id)), (1, 0));
}

#[test]
fn a_map_travels_with_its_case_or_stays_behind() {
    let d = Dir::new();
    let (a, _) = two_cases();
    lib(|l| l.add(a.clone())).unwrap();
    fill(&a.id);
    lib(|l| l.add_map(&a.id, area(60.0, 10), Shown::default())).unwrap();
    let whole = missing(&a.id);
    fill_map(&a.id, whole - 3);
    let out = |map| {
        let file = d.0.join(format!("{map}.hookcase"));
        let size = export(&a.id, &file, map, &Progress::default()).unwrap();
        assert_eq!(size, std::fs::metadata(&file).unwrap().len());
        file
    };
    let (with, without) = (out(true), out(false));
    let inside = wxdata::tar::entries(&std::fs::read(&without).unwrap()).unwrap();
    assert!(!inside.iter().any(|e| e.name.contains("map")));

    reopen(&d.0.join("b"));
    let got = import(&without, MAP_CAP, &Progress::default()).unwrap();
    assert!(!got.map && tally(&a.id).whole() && lib(|l| l.map(&a.id).is_none()));
    // The one with the map, into the same case: it gains it.
    let got = import(&with, MAP_CAP, &Progress::default()).unwrap();
    assert_eq!((got.map, got.map_missing, got.ignored), (true, 3, 0));
    assert!(got.words().contains("part of its map"), "{}", got.words());
    assert_eq!(missing(&a.id), 3);
    assert_eq!(verify(&a.id, &Progress::default()), Ok(0));
    let credit = lib(|l| l.map(&a.id).unwrap().credit.clone());
    assert_eq!(credit, crate::map_pack::CREDIT);
    assert_eq!(fill_map(&a.id, 100), 3, "and the rest can be had here");

    // No room for the map: the scans are in all the same.
    reopen(&d.0.join("c"));
    let room: u64 = 200
        + a.items
            .iter()
            .map(|i| body(&i.name).len() as u64)
            .sum::<u64>();
    let got = import(&with, room, &Progress::default()).unwrap();
    assert!(got.missing == 0 && got.map_missing > 0 && tally(&a.id).whole());
    assert!(lib(|l| l.map(&a.id).unwrap().error.is_some()));

    // A map that cannot be read is not touched, nor is a file it may name.
    reopen(&d.0.join("b"));
    let at = d.0.join(format!("b/maps/{}.json", a.id));
    std::fs::write(&at, b"{\"version\": 9}").unwrap();
    reopen(&d.0.join("b"));
    assert_eq!(
        lib(|l| (l.unreadable_maps, l.map(&a.id).is_none())),
        (1, true)
    );
    assert!(at.exists() && tally(&a.id).whole());
    let _ = MapPack::read(b"");
}
