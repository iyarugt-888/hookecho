use crate::volume::{split_compressed_records, Header, Record};
use std::fmt::Debug;
use zerocopy::Ref;

/// Gzip magic bytes (RFC 1952).
const GZIP_MAGIC: [u8; 2] = [0x1f, 0x8b];

/// A NEXRAD Archive II volume data file.
///
/// Older NEXRAD archives (pre-~2016) may be gzip-compressed. Call
/// [`decompress`](Self::decompress) to inflate before accessing records.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct File(Vec<u8>);

impl File {
    /// Creates a new Archive II volume file with the provided data.
    ///
    /// The data is stored as-is. Call [`decompress`](Self::decompress) before
    /// accessing records if the file may be gzip-compressed.
    pub fn new(data: Vec<u8>) -> Self {
        Self(data)
    }

    /// Whether this file's data is gzip-compressed.
    ///
    /// Some older NEXRAD archive files (pre-~2016) are gzip-wrapped. These must
    /// be decompressed before records can be accessed.
    pub fn compressed(&self) -> bool {
        self.0.len() >= 2 && self.0[..2] == GZIP_MAGIC
    }

    /// Decompresses a gzip-compressed volume file.
    ///
    /// Returns a new `File` containing the decompressed data. If the file is not
    /// gzip-compressed, returns it unchanged. Returns an error only if decompression
    /// fails.
    pub fn decompress(self) -> crate::result::Result<File> {
        use flate2::read::GzDecoder;
        use std::io::Read;

        if !self.compressed() {
            return Ok(self);
        }

        let mut decoder = GzDecoder::new(self.0.as_slice());
        let mut decompressed = Vec::new();
        decoder.read_to_end(&mut decompressed)?;

        Ok(File(decompressed))
    }

    /// The file's raw data.
    ///
    /// If the file is gzip-compressed, this returns the compressed bytes.
    /// Call [`decompress`](Self::decompress) first to get the decompressed content.
    pub fn data(&self) -> &[u8] {
        &self.0
    }

    /// The file's decoded Archive II volume header.
    ///
    /// Returns `None` if the header cannot be parsed (e.g. if the file is still
    /// gzip-compressed).
    pub fn header(&self) -> Option<&Header> {
        Ref::<_, Header>::from_prefix(self.0.as_slice())
            .ok()
            .map(|(header, _rest)| Ref::into_ref(header))
    }

    /// The file's LDM records.
    ///
    /// Returns an error if the file is gzip-compressed (call [`decompress`](Self::decompress)
    /// first) or if the record data is truncated or malformed.
    pub fn records(&self) -> crate::result::Result<Vec<Record<'_>>> {
        if self.compressed() {
            return Err(crate::result::Error::CompressedFile);
        }
        split_compressed_records(&self.0[size_of::<Header>()..])
    }

    /// Decodes this volume file into a common model scan containing sweeps and radials with moment
    /// data.
    #[cfg(feature = "nexrad-model")]
    pub fn scan(&self) -> crate::result::Result<nexrad_model::data::Scan> {
        let records = self.records()?;

        #[cfg(feature = "parallel")]
        let parts: Vec<_> = {
            use rayon::prelude::*;
            records
                .into_par_iter()
                .map(decode_record)
                .collect::<crate::result::Result<Vec<_>>>()?
        };

        #[cfg(not(feature = "parallel"))]
        let parts: Vec<_> = records
            .into_iter()
            .map(decode_record)
            .collect::<crate::result::Result<Vec<_>>>()?;

        Ok(assemble(self.header(), parts))
    }
}

/// hookecho patch: what one record of a volume holds. [`File::scan`] is every record through
/// [`decode_record`] and then [`assemble`]; split so that a volume can be decoded record by record
/// while the rest of it is still arriving.
#[cfg(feature = "nexrad-model")]
pub struct DecodedRecord {
    vcp: Option<nexrad_decode::messages::volume_coverage_pattern::Message<'static>>,
    /// The radials it carries, in the order they were taken.
    pub radials: Vec<nexrad_model::data::Radial>,
    site: Option<SiteLocation>,
}

/// Site location extracted from a DigitalRadarData volume data block.
#[cfg(feature = "nexrad-model")]
#[derive(Clone, Copy)]
struct SiteLocation {
    latitude: f32,
    longitude: f32,
    site_height: i16,
    tower_height: u16,
}

#[cfg(feature = "nexrad-model")]
impl DecodedRecord {
    /// A copy with only the radials `keep` takes.
    pub fn filtered(&self, keep: impl Fn(&nexrad_model::data::Radial) -> bool) -> Self {
        Self {
            vcp: self.vcp.clone(),
            radials: self.radials.iter().filter(|r| keep(r)).cloned().collect(),
            site: self.site,
        }
    }
}

/// hookecho patch: see [`DecodedRecord`].
#[cfg(feature = "nexrad-model")]
pub fn decode_record(record: Record<'_>) -> crate::result::Result<DecodedRecord> {
    use nexrad_decode::messages::MessageContents;
    use nexrad_model::data::Radial;

    let record = if record.compressed() {
        record.decompress()?
    } else {
        Record::new(record.data().to_vec())
    };

    let mut vcp = None;
    let mut radials: Vec<Radial> = Vec::new();
    let mut site_location = None;
    for message in record.messages()? {
        match message.into_contents() {
            MessageContents::DigitalRadarData(m) => {
                if site_location.is_none() {
                    if let Some(vol_block) = m.volume_data_block() {
                        site_location = Some(SiteLocation {
                            latitude: vol_block.inner().latitude_raw(),
                            longitude: vol_block.inner().longitude_raw(),
                            site_height: vol_block.inner().site_height_raw(),
                            tower_height: vol_block.inner().tower_height_raw(),
                        });
                    }
                }
                radials.push(model_radial(m)?);
            }
            // hookecho patch: pre-2008 volumes carry Type-1 legacy radar data messages.
            // They have no volume data block, so the site comes from the registry later.
            MessageContents::DigitalRadarDataLegacy(m) => {
                radials.push(m.into_radial()?);
            }
            MessageContents::VolumeCoveragePattern(m) => {
                if vcp.is_none() {
                    vcp = Some(m.into_owned());
                }
            }
            _ => {}
        }
    }
    Ok(DecodedRecord {
        vcp,
        radials,
        site: site_location,
    })
}

/// hookecho patch: see [`DecodedRecord`]. The records in the order of the file.
#[cfg(feature = "nexrad-model")]
pub fn assemble(header: Option<&Header>, parts: Vec<DecodedRecord>) -> nexrad_model::data::Scan {
    use nexrad_decode::messages::volume_coverage_pattern as vcp;
    use nexrad_model::data::{
        ChannelConfiguration, ElevationCut, PulseWidth, Scan, Sweep, VolumeCoveragePattern,
        WaveformType,
    };

    let mut coverage_pattern_message = None;
    let mut radials = Vec::new();
    let mut site_location = None;
    for part in parts {
        if coverage_pattern_message.is_none() {
            coverage_pattern_message = part.vcp;
        }
        if site_location.is_none() {
            site_location = part.site;
        }
        radials.extend(part.radials);
    }

    // Convert the VCP message to the model representation.
    //
    // hookecho patch: pre-2008 volumes carry no message type 5 at all — the archive reaches
    // back to June 1991, and refusing those files threw away a decade of storms. Without a
    // VCP message the scan strategy is simply unknown; the radials still decode.
    let coverage_pattern = match coverage_pattern_message {
        Some(vcp_msg) => {
            let header = vcp_msg.header();

            let pulse_width = match header.pulse_width() {
                vcp::PulseWidth::Short => PulseWidth::Short,
                vcp::PulseWidth::Long => PulseWidth::Long,
                vcp::PulseWidth::Unknown => PulseWidth::Unknown,
            };

            let elevation_cuts: Vec<ElevationCut> = vcp_msg
                .elevations()
                .iter()
                .map(|elev| {
                    let channel_config = match elev.channel_configuration() {
                        vcp::ChannelConfiguration::ConstantPhase => ChannelConfiguration::ConstantPhase,
                        vcp::ChannelConfiguration::RandomPhase => ChannelConfiguration::RandomPhase,
                        vcp::ChannelConfiguration::SZ2Phase => ChannelConfiguration::SZ2Phase,
                        vcp::ChannelConfiguration::UnknownPhase => ChannelConfiguration::Unknown,
                    };

                    let waveform = match elev.waveform_type() {
                        vcp::WaveformType::CS => WaveformType::CS,
                        vcp::WaveformType::CDW => WaveformType::CDW,
                        vcp::WaveformType::CDWO => WaveformType::CDWO,
                        vcp::WaveformType::B => WaveformType::B,
                        vcp::WaveformType::SPP => WaveformType::SPP,
                        vcp::WaveformType::Unknown => WaveformType::Unknown,
                    };

                    ElevationCut::new(
                        elev.elevation_angle(),
                        channel_config,
                        waveform,
                        elev.azimuth_rate(),
                        elev.super_resolution_half_degree_azimuth(),
                        elev.super_resolution_quarter_km_reflectivity(),
                        elev.super_resolution_doppler_to_300km(),
                        elev.super_resolution_dual_pol_to_300km(),
                        elev.surveillance_prf_number(),
                        elev.surveillance_prf_pulse_count_radial(),
                        elev.reflectivity_threshold(),
                        elev.velocity_threshold(),
                        elev.spectrum_width_threshold(),
                        elev.differential_reflectivity_threshold(),
                        elev.differential_phase_threshold(),
                        elev.correlation_coefficient_threshold(),
                        elev.is_sails_cut(),
                        elev.sails_sequence_number(),
                        elev.is_mrle_cut(),
                        elev.mrle_sequence_number(),
                        elev.is_mpda_cut(),
                        elev.is_base_tilt_cut(),
                    )
                })
                .collect();

            VolumeCoveragePattern::new(
                header.pattern_number(),
                header.version(),
                header.doppler_velocity_resolution(),
                pulse_width,
                header.is_sails_vcp(),
                header.number_of_sails_cuts(),
                header.is_mrle_vcp(),
                header.number_of_mrle_cuts(),
                header.is_mpda_vcp(),
                header.is_base_tilt_vcp(),
                header.number_of_base_tilts(),
                header.vcp_sequencing_sequence_active(),
                header.vcp_sequencing_truncated(),
                elevation_cuts,
            )
        }
        None => VolumeCoveragePattern::new(
            0,
            0,
            0.0,
            PulseWidth::Unknown,
            false,
            0,
            false,
            0,
            false,
            false,
            0,
            false,
            false,
            Vec::new(),
        ),
    };

    // Build the site from the volume header ICAO and the location from radar messages.
    let site = site_location.map(|loc| {
        let identifier = header
            .and_then(|h| h.icao_of_radar())
            .map(|icao| {
                let bytes = icao.as_bytes();
                let mut id = [0u8; 4];
                let len = bytes.len().min(4);
                id[..len].copy_from_slice(&bytes[..len]);
                id
            })
            .unwrap_or([0u8; 4]);

        nexrad_model::meta::Site::new(
            identifier,
            loc.latitude,
            loc.longitude,
            loc.site_height,
            loc.tower_height,
        )
    });

    let sweeps = Sweep::from_radials(radials);
    match site {
        Some(site) => Scan::with_site(site, coverage_pattern, sweeps),
        None => Scan::new(coverage_pattern, sweeps),
    }
}

impl Debug for File {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut debug = f.debug_struct("File");
        debug.field("data.len()", &self.data().len());
        debug.field("header", &self.header());

        #[cfg(feature = "nexrad-model")]
        debug.field(
            "records.len()",
            &self.records().map(|records| records.len()),
        );

        debug.finish()
    }
}

/// hookecho patch: a Message 31 as a model radial, keeping its radial block's Nyquist velocity
/// and unambiguous range (`Radial::with_doppler_metadata`) — the one place every archive and
/// real-time path turns a message into a radial.
#[cfg(feature = "nexrad-model")]
pub(crate) fn model_radial(
    m: Box<nexrad_decode::messages::digital_radar_data::Message<'_>>,
) -> crate::result::Result<nexrad_model::data::Radial> {
    let doppler = m.radial_data_block().map(|b| {
        (
            b.inner().nyquist_velocity_raw(),
            b.inner().unambiguous_range_raw(),
        )
    });
    let radial = m.into_radial()?;
    Ok(match doppler {
        Some((nyquist, range)) => radial.with_doppler_metadata(nyquist, range),
        None => radial,
    })
}
