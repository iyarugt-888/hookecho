//! A volume decoded while it is still arriving.
//!
//! An Archive II file is a run of records, each compressed by itself, in the order the antenna
//! took them; or, from before about 2016, one run of messages compressed as a whole. Either way
//! what is here can be unpacked while the rest is on the link, a few pieces side by side, and the
//! tilt someone is waiting for can be shown as soon as it, and the cuts that share its angle, are
//! whole ([`Arriving::first_tilt`]). What comes out at the end is the scan that
//! [`super::decode_volume`] makes of the same bytes: for anything this does not recognize it
//! stands aside ([`Arriving::finish`]) and that decoder has the file from its first byte.

use super::*;
use nexrad_data::volume::{DecodedRecord, File, Record};
use std::io::Write as _;

const HEADER: usize = 24;
/// Bytes taken in at a time: a record or two of an ordinary volume.
const PIECE: usize = 256 << 10;
/// Fewer than this do not make a trip to another thread worth it.
const WORTH_IT: usize = 64 << 10;
/// Times a broken download is taken up again where it stopped, and how long the first wait is.
const RESUMES: u32 = 4;
const RESUME_WAIT: std::time::Duration = std::time::Duration::from_millis(400);
/// Longest record believed. The largest seen is under a megabyte.
const RECORD_MAX: usize = 32 << 20;
/// What a file without records is cut into, between two messages.
const PACKED_PIECE: usize = 512 << 10;
/// A message that is not a radial of the current kind fills a frame of this.
const FRAME: usize = 2432;

/// See the module.
#[derive(Default)]
pub struct Arriving {
    gunzip: Option<flate2::write::GzDecoder<Vec<u8>>>,
    /// The first bytes, until there are enough to tell what this is.
    head: Vec<u8>,
    started: bool,
    /// Inflated bytes not decoded yet, starting on a record once the header is off.
    raw: Vec<u8>,
    header: Vec<u8>,
    /// One run of messages, with no records.
    packed: bool,
    parts: Vec<DecodedRecord>,
    /// The cut that had begun when the first tilt was last looked for.
    looked_at: u8,
    /// Not a run of records this can take one by one.
    aside: bool,
}

impl Arriving {
    /// The next bytes of the file.
    pub fn push(&mut self, bytes: &[u8]) {
        if self.aside {
            return;
        }
        let first = std::mem::take(&mut self.head);
        let joined;
        let mut bytes = bytes;
        if !self.started {
            joined = [&first[..], bytes].concat();
            if joined.len() < 2 {
                self.head = joined;
                return;
            }
            self.started = true;
            if joined[..2] == [0x1f, 0x8b] {
                self.gunzip = Some(flate2::write::GzDecoder::new(Vec::new()));
            }
            bytes = &joined;
        }
        match &mut self.gunzip {
            Some(z) => {
                if z.write_all(bytes).is_err() {
                    self.aside = true;
                    return;
                }
                self.raw.append(z.get_mut());
            }
            None => self.raw.extend_from_slice(bytes),
        }
        if self.header.is_empty() && self.raw.len() >= HEADER {
            self.header = self.raw.drain(..HEADER).collect();
        }
        if !self.header.is_empty() && self.parts.is_empty() && self.raw.len() >= 4 {
            self.packed = self.raw[..4] == [0; 4];
        }
    }

    /// Unpack up to `most` of the records that are here. Returns how many there were.
    pub fn decode(&mut self, most: usize) -> usize {
        if self.aside || self.header.is_empty() {
            return 0;
        }
        let (whole, at) = if self.packed {
            self.packed_pieces(most)
        } else {
            match self.records(most) {
                Some(found) => found,
                None => {
                    self.aside = true;
                    return 0;
                }
            }
        };
        let unpack = |r: &&[u8]| nexrad_data::volume::decode_record(Record::from_slice(r));
        let got: Result<Vec<_>, _> = {
            use rayon::prelude::*;
            whole.par_iter().map(unpack).collect()
        };
        match got {
            Ok(mut got) => {
                let n = got.len();
                self.parts.append(&mut got);
                self.raw.drain(..at);
                n
            }
            Err(_) => {
                self.aside = true;
                0
            }
        }
    }

    /// The whole records that are here, at most `most`, and how many bytes they take. `None` for
    /// what cannot be a record.
    fn records(&self, most: usize) -> Option<(Vec<&[u8]>, usize)> {
        let mut whole = Vec::new();
        let mut at = 0;
        while whole.len() < most {
            let Some(size) = self.raw.get(at..at + 4) else {
                break;
            };
            let size = i32::from_be_bytes(size.try_into().expect("four")).unsigned_abs() as usize;
            if size == 0 || size > RECORD_MAX {
                return None;
            }
            let Some(record) = self.raw.get(at..at + 4 + size) else {
                break;
            };
            whole.push(record);
            at += 4 + size;
        }
        Some((whole, at))
    }

    /// Pieces of a run of messages, cut only after a radial, so that no message of several
    /// segments is ever parted.
    fn packed_pieces(&self, most: usize) -> (Vec<&[u8]>, usize) {
        let mut pieces = Vec::new();
        let (mut from, mut at) = (0, 0);
        while pieces.len() < most {
            let Some(head) = self.raw.get(at..at + 28) else {
                break;
            };
            let half = |i: usize| u16::from_be_bytes([head[i], head[i + 1]]);
            // A radial says its own length; the message before 2008 is one frame like the rest.
            let (radial, len) = match (head[15], half(12)) {
                (31, 0xffff) => (true, 12 + ((half(24) as usize) << 16 | half(26) as usize)),
                (31, halves) => (true, 12 + 2 * halves as usize),
                (1, _) => (half(24) <= 1, FRAME),
                _ => (false, FRAME),
            };
            if at + len > self.raw.len() {
                break;
            }
            at += len;
            if radial && at - from >= PACKED_PIECE {
                pieces.push(&self.raw[from..at]);
                from = at;
            }
        }
        (pieces, from)
    }

    /// The volume as far as it has come, once the tilt `want`ed is whole in it: every cut begun
    /// after it has a greater angle, and none still to come has a smaller one that would move it
    /// in the list. `None` until then, and for a volume that does not say what is still to come.
    ///
    /// The lowest tilts are often scanned again later in the volume. This is the first look at
    /// them, under its own time; the whole volume brings the last.
    pub fn first_tilt(&mut self, want: Wanted, name: &str) -> Option<Scan> {
        if self.aside {
            return None;
        }
        // Cheap to ask of every batch: how many cuts have begun.
        let mut radials = self.parts.iter().rev().flat_map(|p| p.radials.last());
        let last = radials.next()?.elevation_number();
        if last < 2 || last == self.looked_at {
            return None;
        }
        self.looked_at = last;
        let whole = self.parts.iter();
        let here = nexrad_data::volume::assemble(
            File::new(self.header.clone()).header(),
            whole
                .map(|p| p.filtered(|r| r.elevation_number() < last))
                .collect(),
        );
        let angles = elevation_angles(&here);
        let angle = *angles.get(want.tilt)?;
        let plan = here.coverage_pattern().elevation_cuts();
        let done = here.sweeps().len();
        // With most of the cuts here the whole volume is nearly here too.
        if done * 2 > plan.len() || last as usize != done + 1 {
            return None;
        }
        let near = |a: f32, b: f32| (a - b).abs() < 0.15;
        let later = plan[done..]
            .iter()
            .map(|c| c.elevation_angle_degrees() as f32);
        // The next cut still belongs to this tilt, or a later one goes below it.
        if near(plan[done].elevation_angle_degrees() as f32, angle)
            || later
                .into_iter()
                .any(|a| a < angle && !angles.iter().any(|b| near(a, *b)))
        {
            return None;
        }
        newest_moment_sweep(&here, angle, want.moment)?;
        Some(match here.site() {
            Some(_) => here,
            None => with_registry_site(here, &name[..4.min(name.len())]),
        })
    }

    /// The whole scan of `file`, of which the first `fed` bytes have been [`push`](Self::push)ed;
    /// and the file again.
    pub fn finish(mut self, file: Vec<u8>, fed: usize) -> anyhow::Result<(Scan, Vec<u8>)> {
        for part in file[fed..].chunks(8 * PIECE) {
            self.push(part);
            self.decode(usize::MAX);
        }
        if let Some(z) = &mut self.gunzip {
            // It holds the end back until it is told that this is all.
            self.aside |= z.try_finish().is_err();
            self.raw.append(z.get_mut());
        }
        self.decode(usize::MAX);
        if self.packed && !self.aside && !self.raw.is_empty() {
            // The last piece is as long as it is.
            match nexrad_data::volume::decode_record(Record::from_slice(&self.raw)) {
                Ok(part) => self.parts.push(part),
                Err(_) => self.aside = true,
            }
            self.raw.clear();
        }
        // Anything left over, or nothing at all, is for the decoder that knows the odd cases.
        if !self.aside && self.raw.is_empty() && !self.parts.is_empty() {
            let header = File::new(self.header);
            let scan = nexrad_data::volume::assemble(header.header(), self.parts);
            if !scan.sweeps().is_empty() {
                return Ok((scan, file));
            }
        }
        Ok((decode_volume(file.clone())?, file))
    }

    /// Take in `bytes` until the picture `want`ed is whole. How many it took, and the picture.
    fn take_in(&mut self, bytes: &[u8], want: Option<Wanted>, name: &str) -> (usize, Option<Scan>) {
        let mut took = 0;
        for piece in bytes.chunks(PIECE) {
            self.push(piece);
            took += piece.len();
            if self.decode(usize::MAX) > 0 {
                if let Some(scan) = want.and_then(|w| self.first_tilt(w, name)) {
                    return (took, Some(scan));
                }
            }
        }
        (took, None)
    }
}

/// What of a file is unpacked, and how many of its bytes that took.
pub(super) type Begun = (Arriving, usize);

/// Unpack `bytes`, all of which are here, as far as the picture `want`ed.
pub(super) async fn until_first(
    bytes: Vec<u8>,
    begun: Begun,
    want: Wanted,
    name: &str,
) -> anyhow::Result<(Vec<u8>, Begun, Option<Scan>)> {
    let name = name.to_string();
    crate::task::blocking(move || {
        let (mut arriving, fed) = begun;
        let (took, first) = arriving.take_in(&bytes[fed..], Some(want), &name);
        (bytes, (arriving, fed + took), first)
    })
    .await
}

/// Download `id`, unpacking what is here meanwhile; `early` is told as soon as the picture
/// `want`ed is whole. A download that breaks off goes on from where it stopped. Returns the file,
/// what of it is unpacked, and `want` again if it was not met.
pub(super) async fn download(
    id: &Identifier,
    mut want: Option<Wanted>,
    early: &mut impl FnMut(Scan),
) -> anyhow::Result<(Vec<u8>, Begun, Option<Wanted>)> {
    use nexrad_data::aws::archive::open_file;
    let mut answer = open_file(id, None).await.map_err(download_error)?;
    let tag = answer.headers().get("etag").and_then(|v| v.to_str().ok());
    let tag = tag.map(str::to_string);
    let length = answer.content_length();
    let mut bytes = Vec::with_capacity(length.unwrap_or(0).min(64 << 20) as usize);
    let (mut idle, mut fed) = (Some(Arriving::default()), 0);
    let mut work: Option<tokio::task::JoinHandle<(Arriving, Option<Scan>)>> = None;
    let mut resumes = 0;
    loop {
        if bytes.len() - fed >= WORTH_IT {
            if let Some(mut arriving) = idle.take() {
                let (new, name) = (bytes[fed..].to_vec(), id.name().to_string());
                fed = bytes.len();
                work = Some(tokio::task::spawn_blocking(move || {
                    let (took, first) = arriving.take_in(&new, want, &name);
                    arriving.push(&new[took..]);
                    (arriving, first)
                }));
            }
        }
        let working = work.is_some();
        tokio::select! {
            done = async { work.as_mut().expect("working").await }, if working => {
                work = None;
                let (arriving, first) = done?;
                idle = Some(arriving);
                if let Some(scan) = first {
                    want = None;
                    early(scan);
                }
            }
            part = answer.chunk() => match part {
                Ok(Some(part)) => bytes.extend_from_slice(&part),
                Ok(None) => break,
                Err(e) => {
                    // The same version of the file, from the next byte; or not at all.
                    let Some(tag) = tag.as_deref().filter(|_| resumes < RESUMES) else {
                        anyhow::bail!("the download broke off: {e}");
                    };
                    resumes += 1;
                    log::debug!("{} broke off at {} bytes: {e}", id.name(), bytes.len());
                    loop {
                        crate::task::sleep(RESUME_WAIT * 2u32.pow(resumes - 1)).await;
                        match open_file(id, Some((bytes.len() as u64, tag))).await {
                            Ok(again) => {
                                answer = again;
                                break;
                            }
                            Err(_) if resumes < RESUMES => resumes += 1,
                            Err(e) => return Err(download_error(e)),
                        }
                    }
                }
            }
        }
    }
    if let Some(work) = work {
        let (arriving, first) = work.await?;
        idle = Some(arriving);
        if let Some(scan) = first {
            want = None;
            early(scan);
        }
    }
    Ok((bytes, (idle.expect("not working"), fed), want))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DENVER: &[u8] =
        include_bytes!("../../tests/data/corpus/denver-hail-2017-first-records.ar2");

    fn same(a: &Scan, b: &Scan) {
        assert_eq!(a.site(), b.site());
        assert_eq!(a.coverage_pattern(), b.coverage_pattern());
        assert_eq!(a.sweeps().len(), b.sweeps().len());
        for (x, y) in a.sweeps().iter().zip(b.sweeps()) {
            let at = x
                .radials()
                .iter()
                .zip(y.radials())
                .position(|(a, b)| a != b);
            let of = (x.radials().len(), y.radials().len());
            assert!(
                x == y,
                "cut {}: radial {at:?} of {of:?}",
                x.elevation_number()
            );
        }
    }

    fn arrive(file: &[u8], piece: usize, batch: usize) -> Scan {
        let mut a = Arriving::default();
        for part in file.chunks(piece) {
            a.push(part);
            a.decode(batch);
        }
        a.finish(file.to_vec(), file.len()).unwrap().0
    }

    #[test]
    fn in_pieces_or_whole_it_is_the_same_scan() {
        let whole = decode_volume(DENVER.to_vec()).unwrap();
        for (piece, batch) in [(1000, 1), (70_000, 3), (usize::MAX, usize::MAX)] {
            same(&arrive(DENVER, piece.min(DENVER.len()), batch), &whole);
        }
        let mut z = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        z.write_all(DENVER).unwrap();
        same(&arrive(&z.finish().unwrap(), 9_999, 2), &whole);
        // The same messages in one run, as files were before about 2016.
        let mut run = DENVER[..24].to_vec();
        for r in File::new(DENVER.to_vec()).records().unwrap() {
            run.extend_from_slice(r.decompress().unwrap().data());
        }
        let old = decode_volume(run.clone()).unwrap();
        let mut a = Arriving::default();
        a.push(&run);
        assert!(a.decode(usize::MAX) > 1 && a.packed);
        for piece in [100_000, run.len()] {
            same(&arrive(&run, piece, 4), &old);
        }
    }

    /// Cut anywhere, spoiled or no volume at all: what the ordinary decoder says of it.
    #[test]
    fn what_it_cannot_take_goes_to_the_ordinary_decoder() {
        let mut spoiled = DENVER.to_vec();
        let mid = spoiled.len() / 2;
        spoiled[mid..mid + 400].fill(0xa5);
        let odd: Vec<Vec<u8>> = vec![
            DENVER[..DENVER.len() * 2 / 3].to_vec(),
            spoiled,
            vec![0; 9000],
            b"<Error><Code>NoSuchKey</Code></Error>".repeat(4),
            DENVER[..20].to_vec(),
            Vec::new(),
        ];
        for file in odd {
            let mut a = Arriving::default();
            for part in file.chunks(4096) {
                a.push(part);
                a.decode(4);
            }
            match (a.finish(file.clone(), file.len()), decode_volume(file)) {
                (Ok((a, _)), Ok(b)) => same(&a, &b),
                (Err(a), Err(b)) => assert_eq!(a.to_string(), b.to_string()),
                (a, b) => panic!("{:?} against {:?}", a.err(), b.err()),
            }
        }
    }

    /// Real volumes: the same scan, and a first tilt that is one of the whole volume's own cuts,
    /// at the same place in its list of angles.
    #[test]
    #[ignore = "HOOKECHO_MOORE_DIR"]
    fn moore_first_tilts_are_the_volumes_own() {
        let dir = std::env::var("HOOKECHO_MOORE_DIR").unwrap();
        let mut files: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|f| f.unwrap())
            .collect();
        files.sort_by_key(|f| f.file_name());
        assert!(files.len() >= 12);
        // Every third: the older kind of file and the newer, and both radars.
        for f in files.into_iter().step_by(3) {
            let name = f.file_name().into_string().unwrap();
            let file = std::fs::read(f.path()).unwrap();
            let whole = decode_volume(file.clone()).unwrap();
            let angles = elevation_angles(&whole);
            for (moment, tilt) in [
                (Moment::Reflectivity, 0),
                (Moment::Velocity, 0),
                (Moment::CorrelationCoefficient, 1),
                (Moment::Reflectivity, 4),
            ] {
                let want = Wanted { moment, tilt };
                let mut a = Arriving::default();
                let (mut first, mut at) = (None, 0);
                for (i, part) in file.chunks(1 << 16).enumerate() {
                    a.push(part);
                    a.decode(usize::MAX);
                    if first.is_none() {
                        first = a.first_tilt(want, &name);
                        at = i << 16;
                    }
                }
                let Some(first) = first else {
                    assert!(tilt > 1, "{name} {want:?} never came early");
                    same(&a.finish(file.clone(), file.len()).unwrap().0, &whole);
                    continue;
                };
                println!(
                    "{name} {} {tilt}: at {:.0}%",
                    moment.short_name(),
                    100.0 * at as f64 / file.len() as f64
                );
                let angle = elevation_angles(&first)[tilt];
                assert_eq!(angle, angles[tilt], "{name}");
                assert_eq!(first.site(), whole.site());
                for cut in first.sweeps() {
                    let own = whole
                        .sweeps()
                        .iter()
                        .find(|s| s.elevation_number() == cut.elevation_number());
                    assert!(own.unwrap() == cut, "{name} cut {}", cut.elevation_number());
                }
                same(&a.finish(file.clone(), file.len()).unwrap().0, &whole);
            }
        }
    }
}
