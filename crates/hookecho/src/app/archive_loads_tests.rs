//! The book driven by hand: every start, answer and failure happens where the test says, on a
//! clock the test moves. `Sim` does per frame what `sync_archive_frame` does, against a set of
//! names in place of the scan cache.

use super::*;
use crate::timeline::Timeline;
use std::collections::HashSet;

const DAY: &str = "20130520";

fn name(site: &str, hhmm: u32) -> String {
    format!("{site}{DAY}_{hhmm:04}00_V06.gz")
}

/// A started load, as its task would hold it.
struct Load {
    name: String,
    token: u64,
    registration: AbortRegistration,
}

impl Load {
    fn dropped(&self) -> bool {
        self.registration.handle().is_aborted()
    }
}

struct Sim {
    book: ArchiveLoads,
    tl: Timeline,
    site: String,
    now: Instant,
    cache: HashSet<String>,
    shown: Option<String>,
    error: Option<String>,
    /// Every load begun, in order.
    loads: Vec<Load>,
}

impl Sim {
    /// A pane parked on frame `at` of a listing with a volume at each of `times`.
    fn new(times: &[u32], at: usize) -> Self {
        let mut tl = Timeline::default();
        tl.frames = times
            .iter()
            .map(|t| Identifier::new(name("KTLX", *t)))
            .collect();
        tl.following = false;
        tl.playhead = at;
        Self {
            book: ArchiveLoads::default(),
            tl,
            site: "KTLX".into(),
            now: Instant::now(),
            cache: HashSet::new(),
            shown: None,
            error: None,
            loads: Vec::new(),
        }
    }

    fn begin(&mut self, name: String) {
        assert!(!self.cache.contains(&name), "{name} is cached already");
        let (token, registration) = self.book.begin(&name, false, self.now);
        self.loads.push(Load {
            name,
            token,
            registration,
        });
    }

    fn frame(&mut self) -> Ask {
        let id = self.tl.current().unwrap().clone();
        if self.book.select(0, &self.site, &id) {
            self.error = None;
        }
        let name = id.name().to_string();
        let mut missing = self.shown.as_ref() != Some(&name);
        if missing && self.cache.contains(&name) {
            (self.shown, self.error, missing) = (Some(name), None, false);
        }
        let near = if self.tl.playing {
            crate::loop3d::upcoming(&self.tl, 3)
        } else {
            neighbours(self.tl.playhead, self.tl.frames.len(), self.book.travel(0))
        };
        let near = near.iter().map(|i| self.tl.frames[*i].name().to_string());
        self.book.want(0, missing, near.collect(), self.tl.playing);
        let ask = self.book.ask(0, self.now);
        match &ask {
            Ask::Start => self.begin(id.name().to_string()),
            Ask::Failed { error: Some(e), .. } => self.error = Some(e.clone()),
            _ => {}
        }
        while let Some(next) = self
            .book
            .next_neighbour(0, false, self.now, |n| self.cache.contains(n))
        {
            self.begin(next);
        }
        ask
    }

    fn go(&mut self, at: usize) -> Ask {
        self.tl.playhead = at;
        self.frame()
    }

    fn pass(&mut self, ms: u64) {
        self.now += Duration::from_millis(ms);
    }

    /// The newest load of the volume at `hhmm`.
    fn load(&self, hhmm: u32) -> &Load {
        let n = name("KTLX", hhmm);
        let mut all = self.loads.iter().rev();
        all.find(|l| l.name == n)
            .unwrap_or_else(|| panic!("{hhmm} was never asked for"))
    }

    fn started(&self, hhmm: u32) -> usize {
        let n = name("KTLX", hhmm);
        self.loads.iter().filter(|l| l.name == n).count()
    }

    /// The bytes of `hhmm` come off the disk. Returns whether it goes on to decode.
    fn bytes(&mut self, hhmm: u32) -> bool {
        let (n, token) = (name("KTLX", hhmm), self.load(hhmm).token);
        self.book.decoding(&n, token, false, self.now)
    }

    /// The same over the network.
    fn download(&mut self, hhmm: u32) -> bool {
        let (n, token) = (name("KTLX", hhmm), self.load(hhmm).token);
        self.book.decoding(&n, token, true, self.now)
    }

    /// `hhmm` finishes, all the way into the cache. Returns whether it did, as a dropped load
    /// does not.
    fn finish(&mut self, hhmm: u32) -> bool {
        if !self.bytes(hhmm) {
            return false;
        }
        let (n, token) = (name("KTLX", hhmm), self.load(hhmm).token);
        self.book.landed(&n, token, self.now);
        self.book.received(&n, token);
        self.cache.insert(n);
        true
    }

    fn fail(&mut self, hhmm: u32) {
        let (n, token) = (name("KTLX", hhmm), self.load(hhmm).token);
        self.book
            .failed(&n, token, format!("{hhmm} gone"), false, self.now);
    }

    /// Volumes loading now, oldest first, by their HHMM.
    fn loading(&self) -> Vec<u32> {
        let live = |l: &&Load| {
            self.book
                .jobs
                .get(&l.name)
                .is_some_and(|j| j.token == l.token)
        };
        let hhmm = |l: &Load| l.name[13..17].parse().unwrap();
        self.loads.iter().filter(live).map(hhmm).collect()
    }
}

/// Five minutes apart from 19:00.
fn regular(n: u32) -> Vec<u32> {
    (0..n).map(|i| 1900 + i / 12 * 100 + i % 12 * 5).collect()
}

#[test]
fn neighbours_follow_the_direction_of_travel_and_stay_bounded() {
    assert_eq!(neighbours(5, 20, None), [6, 4, 7, 3]);
    assert_eq!(neighbours(5, 20, Some(Travel::Later)), [6, 7, 4, 8]);
    assert_eq!(neighbours(5, 20, Some(Travel::Earlier)), [4, 3, 6, 2]);
    // At an end the other side makes up the number, and never past the listing.
    assert_eq!(neighbours(19, 20, Some(Travel::Later)), [18, 17, 16, 15]);
    assert_eq!(neighbours(0, 20, Some(Travel::Earlier)), [1, 2, 3, 4]);
    assert_eq!(neighbours(1, 3, None), [2, 0]);
    assert!(neighbours(0, 1, None).is_empty());
    assert!(neighbours(0, 0, None).is_empty());
}

#[test]
fn the_selected_volume_loads_alone_and_its_neighbours_after_it() {
    let mut s = Sim::new(&regular(12), 5);
    assert_eq!(s.frame(), Ask::Start);
    assert_eq!(s.loading(), [1925], "nothing competes with it");
    assert_eq!(s.frame(), Ask::Wait, "nor is it asked for twice");
    // It is off the link: now they can have it.
    assert!(s.bytes(1925));
    assert_eq!(s.frame(), Ask::Wait);
    assert_eq!(
        s.loading(),
        [1925, 1930, 1920],
        "two of them, until the link is seen to be quick"
    );

    assert!(s.finish(1925));
    assert_eq!(s.frame(), Ask::Nothing);
    assert_eq!(s.shown, Some(name("KTLX", 1925)));
}

#[test]
fn a_rapid_scrub_always_loads_where_it_is_and_drops_what_it_passed() {
    let mut s = Sim::new(&regular(40), 0);
    s.frame();
    for at in 1..=30 {
        s.pass(20);
        assert_eq!(s.go(at), Ask::Start, "frame {at} waited for an earlier one");
        assert!(
            s.loading().len() <= 1 + MAX_PREFETCH_INFLIGHT,
            "{:?}",
            s.loading()
        );
    }
    // Only the last, and those just behind it that are still its neighbours.
    let last = *s.loading().last().unwrap();
    assert_eq!(last, 2130);
    for passed in &s.loads[..25] {
        assert!(passed.dropped(), "{} is still loading", passed.name);
    }
    // They answer anyway, late: nothing is decoded for them, and nothing is shown.
    assert!(!s.finish(1900) && !s.finish(1955));
    s.frame();
    assert_eq!(s.shown, None);
    assert!(s.finish(2130));
    s.frame();
    assert_eq!(s.shown, Some(name("KTLX", 2130)));
    // Then its neighbours in the direction it was going, around the one still loading behind it.
    let mut near = s.loading();
    near.sort();
    assert_eq!(
        near,
        [2125, 2135],
        "two at a time on a link not seen to be quick"
    );
}

/// Volumes that come off the disk are decoding before the next step, and that cannot be stopped.
#[test]
fn a_scrub_over_cached_files_cannot_pile_up_decodes() {
    let mut s = Sim::new(&regular(40), 0);
    s.frame();
    assert!(s.bytes(1900));
    let times = regular(40);
    for (at, time) in times.iter().enumerate().take(31).skip(1) {
        if s.go(at) == Ask::Start {
            assert!(s.bytes(*time));
        }
        assert!(s.loading().len() <= 2 + MAX_PREFETCH_INFLIGHT);
    }
    // Full: the selection waits for one decode to end, and is next.
    assert_eq!(s.frame(), Ask::Wait);
    let oldest = s.loading()[0];
    assert!(s.finish(oldest));
    assert_eq!(s.frame(), Ask::Start);
    assert!(s.finish(2130));
    s.frame();
    assert_eq!(s.shown, Some(name("KTLX", 2130)));
}

#[test]
fn reversing_turns_the_prefetch_round_and_keeps_what_is_still_near() {
    let mut s = Sim::new(&regular(20), 8);
    s.book.open_link = true;
    s.frame();
    s.finish(1940);
    s.go(9);
    assert_eq!(s.book.travel(0), Some(Travel::Later));
    s.finish(1945);
    s.frame();
    // From 19:45 going later: 19:50, 19:55, (19:40 is held), 20:00.
    assert_eq!(s.loading(), [1950, 1955, 2000]);

    // Back to 19:40, which is held, so it shows at once.
    assert_eq!(s.go(8), Ask::Nothing);
    assert_eq!(s.shown, Some(name("KTLX", 1940)));
    assert_eq!(s.book.travel(0), Some(Travel::Earlier));
    // 19:35, 19:30, (19:45), 19:25 now, with what was ahead and is no neighbour dropped.
    let mut now = s.loading();
    now.sort();
    assert_eq!(now, [1925, 1930, 1935]);
    assert!(s.load(1955).dropped() && s.load(2000).dropped());

    // And back again: 19:35 was on its way and is not started over.
    let before = s.started(1935);
    s.go(7);
    assert_eq!(s.started(1935), before);
    assert!(!s.load(1935).dropped());
}

#[test]
fn selecting_a_volume_already_on_its_way_joins_it() {
    let mut s = Sim::new(&regular(20), 8);
    s.frame();
    s.finish(1940);
    s.frame();
    assert!(s.loading().contains(&1945));
    assert_eq!(s.go(9), Ask::Wait);
    assert_eq!(s.started(1945), 1);
    // The rest of the link is its own while it loads: nothing new starts.
    let before = s.loads.len();
    s.frame();
    assert_eq!(s.loads.len(), before);
}

/// The radar was down from 19:10 to 21:40. The scan across the gap is the next one; nothing is
/// asked for inside it, and the listing keeps its real times.
#[test]
fn a_gap_in_the_day_stays_a_gap() {
    let times = [1900, 1905, 1910, 2140, 2145, 2150];
    let mut s = Sim::new(&times, 1);
    s.book.open_link = true;
    s.frame();
    s.finish(1905);
    s.go(2);
    s.finish(1910);
    s.frame();
    assert_eq!(
        s.loading(),
        [2140, 2145, 2150],
        "nearest scans, not nearest times"
    );
    assert!(s
        .loads
        .iter()
        .all(|l| times.contains(&l.name[13..17].parse().unwrap())));
    s.finish(2140);
    s.go(3);
    let shown = Identifier::new(s.shown.clone().unwrap());
    assert_eq!(
        shown.date_time().unwrap().to_rfc3339(),
        "2013-05-20T21:40:00+00:00"
    );
    assert_eq!(s.tl.frames.len(), times.len());
}

#[test]
fn a_failed_volume_is_reported_kept_and_retried_after_a_growing_wait() {
    let mut s = Sim::new(&regular(12), 5);
    s.frame();
    s.fail(1925);
    let Ask::Failed { error, retry_in } = s.frame() else {
        panic!("asked again at once");
    };
    assert_eq!(error.as_deref(), Some("1925 gone"));
    assert_eq!(retry_in, Duration::from_secs(2));
    // Said once, so a dismissed message stays dismissed.
    assert!(matches!(s.frame(), Ask::Failed { error: None, .. }));
    assert_eq!(s.shown, None, "no other scan stands in for it");
    assert_eq!(s.tl.frames.len(), 12);
    // Its neighbours load all the same.
    assert_eq!(s.loading(), [1930, 1920]);

    s.pass(1999);
    assert_eq!(s.started(1925), 1);
    s.pass(1);
    assert_eq!(s.frame(), Ask::Start);
    s.fail(1925);
    let Ask::Failed { retry_in, .. } = s.frame() else {
        panic!("asked again at once");
    };
    assert_eq!(retry_in, Duration::from_secs(4));

    // Moving off it clears the message; coming back tries at once, and success forgets the past.
    s.go(6);
    assert_eq!(s.error, None);
    assert_eq!(s.go(5), Ask::Start);
    assert!(s.finish(1925));
    s.frame();
    assert_eq!(s.shown, Some(name("KTLX", 1925)));
    assert!(s.book.failures.is_empty());
}

#[test]
fn a_failed_neighbour_is_quiet_and_given_up_until_it_is_selected() {
    let mut s = Sim::new(&regular(12), 5);
    s.book.open_link = true;
    s.frame();
    s.finish(1925);
    s.frame();
    for tries in 1..=PREFETCH_TRIES {
        assert_eq!(s.started(1930), tries as usize);
        s.fail(1930);
        s.frame();
        assert_eq!(s.started(1930), tries as usize, "retried at once");
        s.pass(60_000);
        s.frame();
    }
    assert_eq!(s.started(1930), PREFETCH_TRIES as usize);
    assert_eq!(s.error, None, "nobody had asked to see it");
    assert_eq!(s.go(6), Ask::Start);
}

#[test]
fn a_failure_that_arrives_late_is_not_the_new_selections() {
    let mut s = Sim::new(&regular(30), 5);
    s.frame();
    s.go(20);
    s.fail(1925);
    assert_eq!(s.frame(), Ask::Wait);
    assert_eq!(s.error, None);
    assert!(s.book.failures.is_empty(), "it was dropped, not broken");
}

/// Dropped, asked for again, and then the first task ends: the second is untouched.
#[test]
fn an_answer_from_a_dropped_load_cannot_end_its_successor() {
    let mut s = Sim::new(&regular(30), 5);
    s.frame();
    let n = name("KTLX", 1925);
    let first = s.load(1925).token;
    s.go(20);
    s.go(5);
    let second = s.load(1925).token;
    assert_ne!(first, second);

    assert!(!s.book.decoding(&n, first, true, s.now));
    s.book.failed(&n, first, "late".into(), false, s.now);
    s.book.received(&n, first);
    assert_eq!(s.frame(), Ask::Wait);
    assert!(s.book.contains_key(&n));
    assert!(s.finish(1925));
}

#[test]
fn another_radar_or_live_takes_nothing_from_the_archive() {
    // Another radar, on the same minute of the same day.
    let mut s = Sim::new(&regular(12), 5);
    s.go(6);
    s.site = "KINX".into();
    s.tl.frames = regular(12)
        .iter()
        .map(|t| Identifier::new(name("KINX", *t)))
        .collect();
    assert_eq!(s.frame(), Ask::Start);
    assert_eq!(
        s.book.travel(0),
        None,
        "a change of radar is not a direction"
    );
    assert!(s.load(1930).dropped());
    assert!(!s.finish(1930));
    s.frame();
    assert_eq!(s.shown, None);

    // Live: the pane is released, and nothing goes on loading for it.
    let mut s = Sim::new(&regular(12), 5);
    s.frame();
    s.finish(1925);
    s.go(6);
    s.book.release(0);
    assert!(s.loads.iter().skip(1).all(Load::dropped));
    assert!(s.book.jobs.is_empty() && s.book.wanted(0).is_none());
    assert_eq!(s.book.ask(0, s.now), Ask::Nothing);
}

/// Decoded and sent, but the app has not drained its channel: neither cached nor to be loaded.
#[test]
fn a_volume_between_the_task_and_the_cache_is_not_started_again() {
    let mut s = Sim::new(&regular(12), 5);
    s.frame();
    let (n, token) = (name("KTLX", 1925), s.load(1925).token);
    s.bytes(1925);
    s.book.landed(&n, token, s.now);
    assert_eq!(s.frame(), Ask::Wait);
    assert_eq!(s.started(1925), 1);
}

#[test]
fn a_loop_loads_ahead_in_its_own_order_and_keeps_what_it_passes() {
    let mut s = Sim::new(&regular(12), 10);
    (s.tl.playing, s.tl.loop_enabled) = (true, true);
    s.book.open_link = true;
    s.frame();
    // The one it is on first, then on past the wrap, as many as there are slots.
    let order = [1950, 1955, 1900, 1905];
    let slots = (1 + MAX_PREFETCH_INFLIGHT).min(order.len());
    assert_eq!(s.loading(), order[..slots]);
    // Passed over by a loop that comes round again.
    s.go(11);
    assert!(!s.load(1950).dropped());
    // Stopped, the rest is dropped as in any paused pane.
    s.tl.playing = false;
    s.go(1);
    assert!(s.load(1950).dropped());
}

#[test]
fn two_panes_on_one_volume_share_it_until_neither_wants_it() {
    let mut book = ArchiveLoads::default();
    let now = Instant::now();
    let id = Identifier::new(name("KTLX", 1900));
    for view in [0, 1] {
        book.select(view, "KTLX", &id);
        book.want(view, true, Vec::new(), false);
    }
    assert_eq!(book.ask(0, now), Ask::Start);
    let (token, registration) = book.begin(id.name(), false, now);
    assert_eq!(book.ask(1, now), Ask::Wait);
    book.release(0);
    assert!(!registration.handle().is_aborted());
    // It fails: the pane still there is told.
    book.failed(id.name(), token, "gone".into(), false, now);
    assert!(matches!(
        book.ask(1, now),
        Ask::Failed { error: Some(_), .. }
    ));
    assert_eq!(book.ask(0, now), Ask::Nothing);
}

#[test]
fn a_volume_owed_to_a_tool_outlives_the_selection_and_gives_no_slot_away() {
    let mut s = Sim::new(&regular(30), 5);
    s.frame();
    s.finish(1925);
    s.frame();
    assert!(s.book.adopt(&name("KTLX", 1930)));
    assert!(!s.book.adopt(&name("KTLX", 2100)));
    s.go(20);
    assert_eq!(
        s.loading(),
        [1930, 2040],
        "the trail's, and the selection's"
    );
}

#[test]
fn a_task_that_vanished_is_forgotten_after_its_deadline() {
    let mut s = Sim::new(&regular(12), 5);
    s.frame();
    let limit = Duration::from_secs(115);
    s.pass(114_000);
    s.book.reap(s.now, limit);
    assert_eq!(s.frame(), Ask::Wait);
    s.pass(1_000);
    s.book.reap(s.now, limit);
    assert_eq!(s.frame(), Ask::Start);
}

/// A link that has just carried a volume in a moment is shared with prefetch, still inside the
/// same bounds, so a scrub finds the next volumes on their way.
#[test]
fn an_open_link_carries_the_neighbours_beside_the_selected_volume() {
    let mut s = Sim::new(&regular(40), 5);
    s.frame();
    s.pass(120);
    assert!(s.download(1925));
    s.finish(1925);
    s.frame();
    for at in 6..=30 {
        s.pass(40);
        assert_ne!(s.go(at), Ask::Nothing);
        assert!(s.loading().len() <= 1 + MAX_PREFETCH_INFLIGHT);
        assert!(at == 6 || s.loading().contains(&regular(40)[at + 1]));
    }
    assert!(s.load(1935).dropped(), "what it passed is still dropped");
}

/// The guess is wrong, or the link got worse: the selected volume has it to itself again within
/// [`OPEN_LINK`], and nothing is shared until a volume has been quick again.
#[test]
fn a_link_that_turns_slow_goes_back_to_the_selected_volume() {
    let mut s = Sim::new(&regular(40), 5);
    s.frame();
    s.pass(120);
    s.download(1925);
    s.finish(1925);
    s.go(20);
    assert_eq!(s.loading().len(), 1 + MAX_PREFETCH_INFLIGHT);
    s.pass(OPEN_LINK.as_millis() as u64 + 1);
    s.frame();
    assert_eq!(s.loading(), [2040], "all of the link is the selected one's");
    s.pass(3000);
    s.download(2040);
    s.finish(2040);
    s.go(30);
    assert_eq!(s.loading(), [2130], "and the next one's");
}

/// A file off the disk says nothing about the link.
#[test]
fn a_cached_file_does_not_open_the_link() {
    let mut s = Sim::new(&regular(40), 5);
    s.frame();
    s.finish(1925);
    s.go(20);
    assert_eq!(s.loading(), [2040]);
}

/// A strict set may need another radar's volume that no pane has selected yet. It is kept while
/// that set is prepared, gives way only when nothing else can, and goes when the set does.
#[test]
fn a_volume_reserved_for_a_set_lives_as_long_as_the_set() {
    let mut s = Sim::new(&regular(40), 5);
    s.frame();
    s.finish(1925);
    s.frame();
    let other = name("KINX", 1930);
    s.book.reserve(vec![other.clone()]);
    let (_, registration) = s.book.begin(&other, false, s.now);
    // A jump over a full book: neighbours go, not this.
    s.go(20);
    assert!(!registration.handle().is_aborted());
    s.book.reserve(Vec::new());
    assert!(registration.handle().is_aborted());
}

/// Two radars stepping as one set: each one's next scan is begun before either one's scan after
/// next, whichever pane is asked first. Panes that are no set each look after themselves.
#[test]
fn the_panes_of_a_set_take_turns_with_their_nearest_scans() {
    let now = Instant::now();
    let at = |site: &str, t: u32| Identifier::new(name(site, t));
    let near = |site: &str| vec![name(site, 1930), name(site, 1935)];
    let started = |as_set: bool, order: [usize; 2]| {
        let mut book = ArchiveLoads::default();
        let mut begun = Vec::new();
        for (view, site) in [(0, "KTLX"), (1, "KINX")] {
            book.select(view, site, &at(site, 1925));
            book.want(view, false, near(site), false);
        }
        for view in order.into_iter().chain(order) {
            while let Some(n) = book.next_neighbour(view, as_set, now, |_| false) {
                book.begin(&n, false, now);
                begun.push(n);
            }
        }
        begun
    };
    for order in [[0, 1], [1, 0]] {
        let mut set = started(true, order);
        set.sort();
        assert_eq!(set, [name("KINX", 1930), name("KTLX", 1930)]);
    }
    assert_eq!(started(false, [0, 1]), near("KTLX"));
}
