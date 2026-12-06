//! When a radar last scanned its lowest tilt, from the real-time Level II chunks it is publishing
//! now. Of the radars near a storm, the one that swept low over it most recently has the newest
//! look at what is near the ground, even when it is further away. A radar running SAILS or MESO-
//! SAILS sweeps the lowest tilt again partway through each volume, so this is often well after the
//! volume's start.
//!
//! The newest volume directory is found and listed, its Start chunk is read for the volume
//! coverage pattern, and each chunk's sequence number is mapped through that pattern to the tilt it
//! carries. The newest lowest-tilt sweep's start is its first chunk's upload time less that chunk's
//! scan time.

use chrono::{DateTime, Duration, Utc};
use nexrad_data::aws::realtime::{
    download_chunk, get_latest_volume, list_chunks_in_volume, Chunk, ChunkIdentifier,
    ChunkTimingModel, ChunkType, ElevationChunkMapper, VolumeIndex,
};

/// The newest lowest-tilt sweep a radar has published.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LowScan {
    /// When the sweep started (estimated from its first chunk's upload).
    pub time: DateTime<Utc>,
    pub elevation_deg: f32,
    /// Whether every chunk of the sweep is up yet.
    pub complete: bool,
    /// A supplemental sweep of the lowest tilt partway through the volume (SAILS/MESO-SAILS).
    pub supplemental: bool,
}

/// One published chunk, as the pattern places it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placed {
    pub uploaded: DateTime<Utc>,
    /// 1-based sweep number within the volume.
    pub sweep: usize,
    pub elevation_deg: f64,
    pub first_in_sweep: bool,
    pub last_in_sweep: bool,
    /// How long the radar takes to scan one chunk of this sweep, seconds.
    pub chunk_secs: f64,
}

/// Tilts this close (degrees) to the lowest count as it: a split cut or a slightly different
/// supplemental angle is still the low tilt.
const LOW_TOLERANCE_DEG: f64 = 0.25;

/// The newest sweep at the lowest tilt among `chunks` (any order), from one volume.
pub fn newest_low(chunks: &[Placed]) -> Option<LowScan> {
    let lowest = chunks
        .iter()
        .map(|c| c.elevation_deg)
        .fold(f64::INFINITY, f64::min);
    let low: Vec<&Placed> = chunks
        .iter()
        .filter(|c| c.elevation_deg <= lowest + LOW_TOLERANCE_DEG)
        .collect();
    let sweep = low.iter().map(|c| c.sweep).max()?;
    let first_sweep = low.iter().map(|c| c.sweep).min()?;
    let of_sweep: Vec<&&Placed> = low.iter().filter(|c| c.sweep == sweep).collect();
    // Its start: the first chunk's upload less its scan time; without the first chunk (not
    // listed), the earliest one there.
    let start = of_sweep
        .iter()
        .find(|c| c.first_in_sweep)
        .or_else(|| of_sweep.iter().min_by_key(|c| c.uploaded))?;
    Some(LowScan {
        time: start.uploaded - Duration::milliseconds((start.chunk_secs * 1000.0) as i64),
        elevation_deg: start.elevation_deg as f32,
        complete: of_sweep.iter().any(|c| c.last_in_sweep),
        supplemental: sweep != first_sweep,
    })
}

/// The pattern in a Start chunk.
fn mapper(chunk: &Chunk) -> anyhow::Result<ElevationChunkMapper> {
    if let Chunk::Start(file) = chunk {
        for mut record in file.records()? {
            if record.compressed() {
                record = record.decompress()?;
            }
            for message in record.messages()? {
                if let nexrad_decode::messages::MessageContents::VolumeCoveragePattern(vcp) =
                    message.contents()
                {
                    return Ok(ElevationChunkMapper::new(vcp));
                }
            }
        }
    }
    anyhow::bail!("no volume coverage pattern in the Start chunk")
}

/// One volume's chunks, placed: `None` when it has no Start chunk to read the pattern from.
async fn placed(site: &str, volume: VolumeIndex) -> anyhow::Result<Option<Vec<Placed>>> {
    let ids: Vec<ChunkIdentifier> = list_chunks_in_volume(site, volume, 1000).await?;
    let Some(start) = ids.iter().find(|c| c.chunk_type() == ChunkType::Start) else {
        return Ok(None);
    };
    let (_, chunk) = download_chunk(site, start).await?;
    let map = mapper(&chunk)?;
    Ok(Some(
        ids.iter()
            .filter_map(|id| {
                let m = map.get_chunk_metadata(id.sequence())?;
                let sweep = m.elevation_number()?;
                Some(Placed {
                    uploaded: id.upload_date_time()?,
                    sweep,
                    elevation_deg: m.elevation_angle_deg(),
                    first_in_sweep: m.is_first_in_sweep(),
                    last_in_sweep: m.is_last_in_sweep(),
                    chunk_secs: ChunkTimingModel::chunk_duration_secs(
                        m.azimuth_rate_dps(),
                        m.chunks_in_sweep(),
                    )
                    .unwrap_or(0.0),
                })
            })
            .collect(),
    ))
}

/// `site`'s newest lowest-tilt sweep. Looks in the volume being published and, when that has
/// no low sweep yet (it has only just started), the one before it. WSR-88D sites only: the TDWRs
/// publish no real-time chunks.
pub async fn latest(site: &str) -> anyhow::Result<LowScan> {
    let volume = get_latest_volume(site)
        .await?
        .volume
        .ok_or_else(|| anyhow::anyhow!("no real-time volume for {site}"))?;
    let previous = VolumeIndex::new(if volume.as_number() <= 1 {
        999
    } else {
        volume.as_number() - 1
    });
    for v in [volume, previous] {
        if let Some(low) = placed(site, v).await?.as_deref().and_then(newest_low) {
            return Ok(low);
        }
    }
    anyhow::bail!("no low-tilt sweep in {site}'s newest volumes")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(1_760_000_000 + s, 0).unwrap()
    }

    /// A SAILS volume: 0.5° (3 chunks), 0.9°, then 0.5° again, the last only two chunks in.
    fn volume(with_supplemental: bool) -> Vec<Placed> {
        let mut out = Vec::new();
        let mut t = 0;
        let mut sweep = |n: usize, deg: f64, chunks: usize, total: usize, out: &mut Vec<Placed>| {
            for k in 0..chunks {
                t += 10;
                out.push(Placed {
                    uploaded: at(t),
                    sweep: n,
                    elevation_deg: deg,
                    first_in_sweep: k == 0,
                    last_in_sweep: k + 1 == total,
                    chunk_secs: 6.0,
                });
            }
        };
        sweep(1, 0.48, 3, 3, &mut out);
        sweep(2, 0.88, 3, 3, &mut out);
        sweep(3, 1.32, 3, 3, &mut out);
        if with_supplemental {
            sweep(4, 0.52, 2, 3, &mut out);
        }
        out
    }

    #[test]
    fn the_newest_low_sweep_is_the_supplemental_one_when_there_is_one() {
        let low = newest_low(&volume(true)).unwrap();
        // Sweep 4's first chunk went up at 100 s; it took 6 s to scan.
        assert_eq!(low.time, at(94));
        assert!(low.supplemental && !low.complete);
        assert!((low.elevation_deg - 0.52).abs() < 1e-6);

        let low = newest_low(&volume(false)).unwrap();
        assert_eq!(low.time, at(4));
        assert!(!low.supplemental && low.complete);
        // Nothing listed yet: nothing to say.
        assert!(newest_low(&[]).is_none());
    }

    /// Against the live bucket: KTLX's newest low sweep is recent.
    #[cfg(not(target_arch = "wasm32"))]
    #[tokio::test]
    #[ignore = "network: the live NEXRAD chunk bucket"]
    async fn ktlx_low_scan_is_recent() {
        let low = latest("KTLX").await.unwrap();
        eprintln!("{low:?}");
        assert!(Utc::now() - low.time < Duration::minutes(20), "{low:?}");
        assert!(low.elevation_deg < 0.7);
    }
}
