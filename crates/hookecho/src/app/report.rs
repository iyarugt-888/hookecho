//! The analysis export (ROADMAP_NEW K4): one ZIP holding what an external tool needs to pick the
//! analysis up — the map as a PNG, the case manifest (panes, time window, bookmarks, product
//! definitions), the annotations as GeoJSON, provenance for every pane, the detections on the
//! active volume, and whichever probes are open (region statistics, the gate inspector's profile
//! and time series, the cross-section) as CSV. Not a word processor: every file is a plain format
//! something else already reads.
//!
//! The screenshot is asynchronous (a viewport command, answered by an event a frame later), so
//! "Export analysis…" requests one with [`super::ShotDest::Report`] and the archive is assembled
//! when the image arrives, from the state as it is then.

use super::{HookEchoApp, ToastKind};
use serde_json::json;

/// What the README says is in the archive, file by file.
const README: &str = "HookEcho analysis export\n\
\n\
map.png               The map as it was on screen.\n\
case.hookecho.json    The case: every pane's radar, product, tilt, camera and layers, the\n\
                      analysis time and replay window, bookmarks, markers, zones, drawings and\n\
                      user-defined products. Open it in HookEcho with Share > Open case.\n\
annotations.geojson   Drawings, markers and watch zones, for QGIS/ArcGIS or any GeoJSON reader.\n\
provenance.json       Which radar volume each pane showed (the NOAA object name and scan time),\n\
                      its VCP, tilt and elevation, the detector algorithm versions, Tornado ID's\n\
                      lineage (pipeline, versions, input scan times) and the melting level in use.\n\
impacts.csv           Every manual storm motion's estimated arrival at each saved place, watch
                      zone, imported impact target and town found in its path: time (UTC),
                      minutes after the motion's analysis time, closest approach, in path or not.
impacts.md            The same as a readable report, motion by motion, with the people counted in
                      each hour's swath and which lookups were not made or failed.
detections.csv        The debris signatures, rotation couplets and Tornado ID verdicts on the active\n\
                      pane's volume, as shown, with their score and algorithm version, and when\n\
                      the sweeps each was read from were scanned (blank where that was not\n\
                      recorded). Tornado ID rows also say which pipeline made them, and give the\n\
                      debris sweeps' scan times apart from the rotation sweeps'.\n\
                      They are experimental radar markers, not warnings. tornado_confirmed is\n\
                      the detector's name for a signature near a tornado report, not a confirmed\n\
                      tornado, and no row is not an all-clear.\n\
probes/*.csv          Whichever probes were open: region statistics, the gate inspector's vertical\n\
                      profile and time series, the cross-section.\n\
grid.tif              The top gridded layer on the active pane, as a float32 GeoTIFF (EPSG:4326,\n\
                      NaN = no data), when one is on.\n\
wind-barbs.geojson    A wind picked in the Model fields browser, as barb points across the view:\n\
                      speed (kt and m/s), the direction it blows from, valid time and source.\n\
\n\
Radar data is public (NOAA NEXRAD Level II via the AWS Open Data programme) and is not included;\n\
provenance.json names every volume used, so it can be fetched again.\n";

/// An input record's scan interval as two CSV fields, UTC RFC 3339; blank when not recorded or
/// when no row of it carries a clock.
fn interval_fields(inputs: Option<&wxdata::level2::temporal::TemporalCoverage>) -> String {
    let utc = |ms: i64| {
        chrono::DateTime::from_timestamp_millis(ms)
            .map(|t| t.to_rfc3339())
            .unwrap_or_default()
    };
    inputs
        .and_then(|c| c.acquisition_range_ms())
        .map_or_else(|| ",".into(), |(a, b)| format!("{},{}", utc(a), utc(b)))
}

/// Tornado ID verdicts as `detections.csv` rows: the score in the confidence column, the
/// pipeline's own version, and the rotation and debris input sweeps' scan intervals (blank when
/// not recorded).
fn tornado_csv_rows(
    ids: &[wxdata::tornado_id::TornadoId],
    lineage: &wxdata::detection_lineage::DetectionLineage,
) -> String {
    use wxdata::detection_lineage::Pipeline;
    let (pipeline, version) = match lineage.pipeline {
        Pipeline::Fused => ("fused", wxdata::tornado_fusion::ALGORITHM_VERSION),
        Pipeline::Original => ("original", wxdata::tornado_id::ALGORITHM_VERSION),
    };
    let rotation = interval_fields(lineage.inputs.as_ref());
    let debris = interval_fields(lineage.debris_inputs.as_ref());
    ids.iter()
        .map(|t| {
            format!(
                "tornado_id,{:.4},{:.4},{:.3},,,{version},{},{pipeline},{rotation},{debris}\n",
                t.lat,
                t.lon,
                t.score,
                t.tier.label().replace(' ', "_").to_ascii_lowercase()
            )
        })
        .collect()
}

impl HookEchoApp {
    /// The active pane's topmost visible gridded layer that holds a grid, as a GeoTIFF with its
    /// slug for a file name — the layer the cursor probe would read first, in draw order. The
    /// comparison layers (difference, A/B, ensemble) keep their grids elsewhere and are skipped.
    fn top_grid_geotiff(&self) -> Option<(&'static str, Vec<u8>)> {
        let (layer, grid, product, source, time) = self.top_grid()?;
        let description = format!(
            "{product} | {source} | valid {} | values as delivered by the source",
            time.format("%Y-%m-%dT%H:%MZ")
        );
        Some((layer.slug(), wxdata::geotiff::write(grid, &description)?))
    }

    /// The same grid as [`Self::top_grid_geotiff`], as CF NetCDF.
    fn top_grid_netcdf(&self) -> Option<(&'static str, Vec<u8>)> {
        let (layer, grid, product, source, time) = self.top_grid()?;
        // The file's time is the grid's; the layer's stamp is the better valid time when it has one.
        let grid = &wxdata::mrms::MrmsField {
            time,
            ..grid.clone()
        };
        // A NetCDF variable name is letters, digits and underscores; the slug has dashes.
        let name = layer.slug().replace('-', "_");
        // A column user product's units are its own; every other layer's are in its long name.
        let units = (layer == crate::render::FieldLayer::UserColumn)
            .then(|| self.column_shown(self.active).map(|a| a.units.clone()))
            .flatten()
            .filter(|u| !u.is_empty());
        let nc = wxdata::netcdf::write(grid, &name, &product, units.as_deref(), &source)?;
        Some((layer.slug(), nc))
    }

    /// The active pane's topmost visible layer that holds a grid, with its product and source
    /// names and valid time (the layer's stamp when it has one) — the one both grid exports write.
    fn top_grid(
        &self,
    ) -> Option<(
        crate::render::FieldLayer,
        &wxdata::mrms::MrmsField,
        String,
        String,
        chrono::DateTime<chrono::Utc>,
    )> {
        use crate::render::FieldLayer as FL;
        let view = &self.views[self.active];
        FL::DRAW_ORDER.iter().rev().find_map(|layer| {
            // Only a grid this pane is actually drawing: a local radar field built for another
            // pane's selection is not this pane's to export.
            if !view.fields_on.contains(layer)
                || !self.mrms_ready(*layer)
                || !self.radar_field_ready(self.active, *layer)
            {
                return None;
            }
            let state = self.field_state_for(self.active, *layer)?;
            let grid = state.grid.as_ref()?;
            let product =
                match self
                    .column_shown(self.active)
                    .filter(|_| *layer == FL::UserColumn)
                {
                    // The formula travels with the grid, and where any isotherm in it came from.
                    Some(a) => {
                        let formula = self
                            .settings
                            .udp_products
                            .iter()
                            .find(|p| p.name == a.name)
                            .map_or_else(String::new, |p| p.expression.clone());
                        let env = a
                            .env_source
                            .as_ref()
                            .map_or_else(String::new, |s| format!(" | environment {s}"));
                        format!(
                            "{} [{}] = {formula} (column user product, {} tilts){env}",
                            a.name, a.units, a.product.tilts
                        )
                    }
                    None if *layer == FL::UserColumnTrail => {
                        match self
                            .column_trail_shown(self.active)
                            .and_then(|t| Some((t, t.shown.as_ref()?)))
                        {
                            Some((t, w)) => {
                                format!(
                            "{} [{}] trail: {} over {} min ending at the playhead, {} volumes \
                             {}..{} ({} missing, {} s of the window without history)",
                            t.name,
                            t.units,
                            if self.filters.trail_keep_min { "minimum" } else { "maximum" },
                            self.filters.trail_window_min,
                            w.coverage.frames,
                            w.coverage.from,
                            w.coverage.to,
                            w.coverage.missing,
                            w.coverage.short_s
                        )
                            }
                            None => Self::probe_field_product(*layer),
                        }
                    }
                    None => Self::probe_field_product(*layer),
                };
            // An interpolated frame is exported as one, never as a frame the source published.
            let product = match state
                .stamp
                .as_ref()
                .and_then(crate::ui::data_inspector::blend_note)
            {
                Some(note) => format!("{product} ({note})"),
                None => product,
            };
            Some((
                *layer,
                grid,
                product,
                self.probe_field_source(*layer, Some(state)),
                state
                    .stamp
                    .as_ref()
                    .map_or(grid.time, |stamp| stamp.valid_time),
            ))
        })
    }

    /// Save the active pane's volume as CF/Radial 1.4 (ROADMAP_NEW M5): every tilt of every
    /// moment it carries, binned as displayed, velocity dealiased as the detectors read it.
    pub(crate) fn export_cfradial(&mut self) {
        let idx = self.active;
        let site_id = self.views[idx].site.clone();
        let Some(vol) = self.views[idx].volume.as_mut() else {
            self.toast(ToastKind::Error, "No radar volume on this pane to export");
            return;
        };
        let time = vol.time;
        let tilts: Vec<Vec<wxdata::level2::BinnedSweep>> = (0..vol.elevations.len())
            .map(|tilt| {
                wxdata::level2::Moment::ALL
                    .into_iter()
                    .filter_map(|m| {
                        vol.binned(m, tilt, m == wxdata::level2::Moment::Velocity)
                            .ok()
                            .cloned()
                    })
                    .collect()
            })
            .collect();
        let Some(s) = site_id.as_deref().and_then(wxdata::sites::site_by_id) else {
            self.toast(ToastKind::Error, "This pane's radar site is not known");
            return;
        };
        let site = wxdata::cfradial::Site {
            id: s.id,
            lat: s.latitude as f64,
            lon: s.longitude as f64,
            altitude_m: s.elevation_meters as f64 + wxdata::towers::tower_m(s.id),
        };
        // A volume opened from local files names them and how its position was set.
        let files = crate::open_volume::provenance(&vol.name);
        let stamp_text = files.as_ref().map(file_stamp);
        let json = files.as_ref().map(|f| f.to_string()).unwrap_or_default();
        let stamp = stamp_text
            .as_ref()
            .map(|(source, history)| wxdata::cfradial::Stamp {
                source,
                history,
                source_files_json: &json,
            });
        let Some(nc) = wxdata::cfradial::write_stamped(site, time, &tilts, stamp) else {
            self.toast(ToastKind::Error, "Nothing in this volume to export");
            return;
        };
        let file = format!("{}_{}.nc", s.id, time.format("%Y%m%d_%H%M%S"));
        match crate::dialog::save_bytes(&file, "nc", &nc) {
            crate::dialog::Saved::Where(w) => {
                self.toast(ToastKind::Success, format!("Volume saved to {w}"))
            }
            crate::dialog::Saved::Failed(e) => {
                log::warn!("CF/Radial export failed: {e}");
                self.toast(ToastKind::Error, format!("CF/Radial export failed: {e}"));
            }
            crate::dialog::Saved::Cancelled => {}
        }
    }

    /// Save the active pane's top gridded layer as CF NetCDF (ROADMAP_NEW M5).
    pub(crate) fn export_netcdf(&mut self) {
        let Some((slug, nc)) = self.top_grid_netcdf() else {
            self.toast(
                ToastKind::Error,
                "No gridded layer on this pane \u{2014} turn on MRMS, a derived or a model field",
            );
            return;
        };
        match crate::dialog::save_bytes(&format!("{slug}.nc"), "nc", &nc) {
            crate::dialog::Saved::Where(w) => {
                self.toast(ToastKind::Success, format!("Grid saved to {w}"))
            }
            crate::dialog::Saved::Failed(e) => {
                log::warn!("NetCDF export failed: {e}");
                self.toast(ToastKind::Error, format!("NetCDF export failed: {e}"));
            }
            crate::dialog::Saved::Cancelled => {}
        }
    }

    /// Save the active pane's top gridded layer as a GeoTIFF (ROADMAP_NEW M5).
    pub(crate) fn export_geotiff(&mut self) {
        let Some((slug, tif)) = self.top_grid_geotiff() else {
            self.toast(
                ToastKind::Error,
                "No gridded layer on this pane \u{2014} turn on MRMS, a derived or a model field",
            );
            return;
        };
        match crate::dialog::save_bytes(&format!("{slug}.tif"), "tif", &tif) {
            crate::dialog::Saved::Where(w) => {
                self.toast(ToastKind::Success, format!("Grid saved to {w}"))
            }
            crate::dialog::Saved::Failed(e) => {
                log::warn!("GeoTIFF export failed: {e}");
                self.toast(ToastKind::Error, format!("GeoTIFF export failed: {e}"));
            }
            crate::dialog::Saved::Cancelled => {}
        }
    }

    /// Start an analysis export: capture the map, then build the archive when the image lands.
    pub(crate) fn export_analysis(&mut self, ctx: &egui::Context) {
        self.request_capture(ctx, super::ShotDest::Report);
    }

    /// Every pane's data provenance, plus what the detectors and hail algorithm were running on.
    fn provenance(&self) -> serde_json::Value {
        let panes: Vec<serde_json::Value> = self
            .views
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let vol = v.volume.as_ref();
                json!({
                    "pane": i + 1,
                    "site": v.site,
                    "radar": v.site.as_deref().and_then(wxdata::sites::site_by_id).map(|s| json!({
                        "lat": s.latitude,
                        "lon": s.longitude,
                        "elevation_m": s.elevation_meters,
                    })),
                    "product": v.moment.short_name(),
                    "tilt_index": v.tilt,
                    "elevation_deg": vol.and_then(|vol| vol.elevations.get(v.tilt).copied()),
                    "volume": vol.map(|vol| vol.name.clone()),
                    "volume_time_utc": vol.map(|vol| vol.time.to_rfc3339()),
                    // When an archived volume was received, from its cache receipt (1008.md A4);
                    // null when unknown (live, cached before receipts, or swept).
                    "archive_receipt": vol.and_then(|vol| {
                        #[cfg(not(target_arch = "wasm32"))]
                        {
                            crate::paths::cache_dir()
                                .and_then(|d| wxdata::level2::archive_receipt(&d, &vol.name))
                                .map(|r| json!({
                                    "received_utc": r.received_utc.to_rfc3339(),
                                    "source": r.source,
                                    "bytes": r.bytes,
                                }))
                        }
                        #[cfg(target_arch = "wasm32")]
                        {
                            let _ = vol;
                            None::<serde_json::Value>
                        }
                    }),
                    "vcp": vol.map(|vol| vol.vcp.clone()),
                    // A volume opened from files: what each file said, as written.
                    "source_files": vol.and_then(|vol| crate::open_volume::provenance(&vol.name)),
                    "following_live": v.timeline.following,
                })
            })
            .collect();
        json!({
            "app": "HookEcho",
            "app_version": env!("CARGO_PKG_VERSION"),
            "created_utc": chrono::Utc::now().to_rfc3339(),
            "panes": panes,
            "algorithms": {
                "debris_signature": wxdata::tds::ALGORITHM_VERSION,
                "rotation": wxdata::rotation::ALGORITHM_VERSION,
                "debris_min_confidence": self.settings.detectors.tds_min_confidence,
                "rotation_min_confidence": self.settings.detectors.rotation_min_confidence,
            },
            "tornado_id": self.tornado_lineage_json(),
            // Warnings and observations with their own clocks (1008.md A4).
            "warnings": self.warning_lineage_json(),
            "observations": self.metar_lineage_json(),
            "melting_level": self.env_levels_for(self.active).map(|l| json!({
                "site": l.site,
                "source": if l.epoch.is_some() { "observed sounding" } else { "HRRR analysis" },
                "source_detail": l.source,
                "synoptic_time_utc": l.epoch.map(|t| t.to_rfc3339()),
                "zero_c_m_msl": l.h0_m,
                "minus10_c_m_msl": l.hm10_m,
                "minus10_c_crossings": l.hm10_crossings,
                "minus20_c_m_msl": l.hm20_m,
                "minus30_c_m_msl": l.hm30_m,
                "minus30_c_crossings": l.hm30_crossings,
                "minus40_c_m_msl": l.hm40_m,
                "minus40_c_crossings": l.hm40_crossings,
            })),
            "sources": [
                "NOAA NEXRAD Level II (AWS Open Data: unidata-nexrad-level2)",
                "Panes with source_files: local files the user opened, decoded as recorded there",
                "Detections: HookEcho heuristics, not NWS products",
            ],
        })
    }

    /// Each warning in effect within 250 km of the active radar, with its own clocks and, for
    /// one that arrived while the app ran, when it was received.
    fn warning_lineage_json(&self) -> serde_json::Value {
        let near = self.active_site_bounds(250.0);
        let received = |id: &str| {
            self.alert_latency
                .samples()
                .chain(self.wire.latency.samples())
                .find(|s| s.id == id)
                .map(|s| s.received)
        };
        let mut seen = std::collections::HashSet::new();
        let records: Vec<serde_json::Value> = self
            .alert_features
            .iter()
            .filter(|f| f.kind == wxdata::overlay::FeatureKind::Warning)
            .filter(|f| match (near, f.bbox()) {
                (Some((x0, y0, x1, y1)), Some((a0, b0, a1, b1))) => {
                    a0 <= x1 && a1 >= x0 && b0 <= y1 && b1 >= y0
                }
                (None, _) => true,
                (_, None) => false,
            })
            .filter_map(|f| f.alert.as_ref())
            .filter(|a| seen.insert(a.id.clone()))
            .map(|a| wxdata::source_lineage::warning_record(a, received(&a.id)))
            .collect();
        serde_json::Value::Array(records)
    }

    /// The surface observations on the map, with the stations' own clocks.
    fn metar_lineage_json(&self) -> serde_json::Value {
        if self.metars.is_empty() {
            return serde_json::Value::Null;
        }
        let times: Vec<Option<i64>> = self.metars.iter().map(|o| o.obs_time).collect();
        wxdata::source_lineage::observations_record(
            "aviationweather.gov METAR",
            &times,
            self.metars_received,
        )
    }

    /// The active pane's shown debris signatures and couplets as CSV rows.
    fn detections_csv(&self) -> String {
        let mut out = String::from(
            "kind,lat,lon,confidence,range_km,tilts,algorithm,tier,pipeline,inputs_start_utc,inputs_end_utc,\
             debris_inputs_start_utc,debris_inputs_end_utc\n",
        );
        let Some(name) = self.views[self.active]
            .volume
            .as_ref()
            .map(|v| v.name.clone())
        else {
            return out;
        };
        // Each layer's own input sweeps, when they are of this volume.
        #[allow(clippy::type_complexity)]
        let of_this = |inputs: &Option<(
            (usize, String, usize),
            Option<wxdata::level2::temporal::TemporalCoverage>,
        )>| {
            interval_fields(
                inputs
                    .as_ref()
                    .filter(|(k, _)| k.1 == name)
                    .and_then(|(_, c)| c.as_ref()),
            )
        };
        let debris_inputs = of_this(&self.tds_inputs);
        let couplet_inputs = of_this(&self.couplet_inputs);
        for h in self.tds_shown_cache.peek(&name).into_iter().flatten() {
            out.push_str(&format!(
                "debris,{:.4},{:.4},{:.3},{:.1},{},{},,,{debris_inputs},,\n",
                h.lat,
                h.lon,
                h.confidence,
                h.range_km,
                h.tilts,
                wxdata::tds::ALGORITHM_VERSION
            ));
        }
        for c in self.rot_shown_cache.peek(&name).into_iter().flatten() {
            out.push_str(&format!(
                "rotation,{:.4},{:.4},{:.3},{:.1},{},{},,,{couplet_inputs},,\n",
                c.lat,
                c.lon,
                c.confidence,
                c.range_km,
                c.tilts,
                wxdata::rotation::ALGORITHM_VERSION
            ));
        }
        if let Some((_, ids, lineage)) = self.tornado_shown_for(&name) {
            out.push_str(&tornado_csv_rows(ids, lineage));
        }
        out
    }

    /// The active pane's Tornado ID verdicts and their lineage, when they are of its volume.
    #[allow(clippy::type_complexity)]
    pub(crate) fn tornado_shown_for(
        &self,
        volume: &str,
    ) -> Option<&(
        String,
        Vec<wxdata::tornado_id::TornadoId>,
        wxdata::detection_lineage::DetectionLineage,
    )> {
        self.tornado_shown.as_ref().filter(|(v, _, _)| v == volume)
    }

    /// Tornado ID's lineage on the active pane's volume, or why there is none.
    pub(crate) fn tornado_lineage_json(&self) -> serde_json::Value {
        let name = self.views[self.active]
            .volume
            .as_ref()
            .map(|v| v.name.clone())
            .unwrap_or_default();
        match self.tornado_shown_for(&name) {
            Some((_, ids, lineage)) => {
                let mut j = lineage.to_json();
                j["verdicts"] = serde_json::Value::from(ids.len());
                j
            }
            None => serde_json::json!({
                "shown": false,
                "note": "Tornado ID was not shown on this volume, so no verdicts or lineage were recorded",
            }),
        }
    }

    /// Assemble and save the archive, `image` being the map just captured.
    pub(crate) fn write_report(&mut self, image: &egui::ColorImage) {
        let now = chrono::Utc::now();
        let (name, file, entries) = self.analysis_entries(image, now);
        let zip = crate::zipwrite::zip(&entries, now);
        match crate::dialog::save_bytes(&file, "zip", &zip) {
            crate::dialog::Saved::Where(w) => self.toast(
                ToastKind::Success,
                format!("Analysis of {name} ({} files) saved to {w}", entries.len()),
            ),
            crate::dialog::Saved::Failed(e) => {
                log::warn!("analysis export failed: {e}");
                self.toast(ToastKind::Error, format!("Analysis export failed: {e}"));
            }
            crate::dialog::Saved::Cancelled => {}
        }
    }

    /// The analysis export's files: `(case name, zip file name, entries)`.
    pub(crate) fn analysis_entries(
        &mut self,
        image: &egui::ColorImage,
        now: chrono::DateTime<chrono::Utc>,
    ) -> (String, String, Vec<(String, Vec<u8>)>) {
        let mut entries: Vec<(String, Vec<u8>)> = vec![("README.txt".into(), README.into())];
        let (w, h) = (image.size[0] as u32, image.size[1] as u32);
        let rgba: Vec<u8> = image.pixels.iter().flat_map(|p| p.to_array()).collect();
        let mut png = Vec::new();
        match image::RgbaImage::from_raw(w, h, rgba)
            .map(|img| img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png))
        {
            Some(Ok(())) => entries.push(("map.png".into(), png)),
            _ => log::warn!("analysis export: the map image could not be encoded"),
        }
        let case = self.capture_case();
        let name = case.name.clone();
        entries.push(("case.hookecho.json".into(), case.to_json().into_bytes()));
        let annotations = crate::gis_export::to_features(&crate::gis_export::MapContents {
            strokes: &self.strokes,
            markers: &self.settings.markers,
            zones: &self.settings.alert_polygons,
            cells: &[],
            overlays: &[],
            imported: &[],
            tracks: &[],
            routes: &[],
            route_selected: 0,
            route_engine: "",
            contours: &[],
        });
        entries.push((
            "annotations.geojson".into(),
            wxdata::gis::to_geojson(&annotations).into_bytes(),
        ));
        entries.push((
            "provenance.json".into(),
            serde_json::to_string_pretty(&self.provenance())
                .unwrap_or_default()
                .into_bytes(),
        ));
        entries.push(("detections.csv".into(), self.detections_csv().into_bytes()));
        let (impacts_csv, impacts_md) = self.impact_report(now);
        entries.push(("impacts.csv".into(), impacts_csv.into_bytes()));
        entries.push((
            "impacts.html".into(),
            super::impact_report::impacts_html(&impacts_md).into_bytes(),
        ));
        entries.push(("impacts.md".into(), impacts_md.into_bytes()));
        if let Some(s) = self.region.samples() {
            entries.push(("probes/region.csv".into(), s.to_csv().into_bytes()));
        }
        if let Some(p) = &self.gate_popup {
            if p.column_inputs.len() >= 2 {
                entries.push((
                    "probes/profile.csv".into(),
                    crate::ui::gate_inspector::profile_csv(&p.column_inputs).into_bytes(),
                ));
            }
            if p.series.len() >= 2 {
                entries.push((
                    "probes/point-series.csv".into(),
                    crate::ui::gate_inspector::series_csv(p.moment, &p.series).into_bytes(),
                ));
            }
        }
        if let Some(xs) = &self.xsection {
            entries.push(("probes/xsection.csv".into(), xs.to_csv().into_bytes()));
        }
        if let Some((_, tif)) = self.top_grid_geotiff() {
            entries.push(("grid.tif".into(), tif));
        }
        // A browsed wind, as the barbs on the map read it (1008.md E3).
        if let Some(wind) = self.model_wind_for(self.active) {
            let state = self.field_state_for(self.active, crate::render::FieldLayer::ModelField);
            let valid = state
                .and_then(|s| s.stamp.as_ref().map(|stamp| stamp.valid_time))
                .unwrap_or(wind.0.time);
            let source = state
                .and_then(|s| s.stamp.as_ref().map(|stamp| stamp.product_id.clone()))
                .unwrap_or_else(|| "model wind".into());
            let points = super::model_field::wind_barb_features(
                &wind,
                self.view_bounds(),
                24,
                valid,
                &source,
            );
            if !points.is_empty() {
                entries.push((
                    "wind-barbs.geojson".into(),
                    wxdata::gis::to_geojson(&points).into_bytes(),
                ));
            }
        }
        let file = case.file_name().replace(".hookecho.json", "-analysis.zip");
        (name, file, entries)
    }
}

#[cfg(test)]
mod lineage_export_tests {
    use super::*;
    use wxdata::detection_lineage::{DetectionLineage, Pipeline};

    #[test]
    fn tornado_rows_name_their_pipeline_and_input_scan_times() {
        let id = wxdata::tornado_id::TornadoId {
            lon: -97.48,
            lat: 35.33,
            tier: wxdata::tornado_id::Tier::Debris,
            score: 0.82,
            terms: Vec::new(),
            vrot_ms: Some(40.0),
            min_cc: Some(0.6),
            reasons: Vec::new(),
        };
        let mut z = wxdata::level2::BinnedSweep {
            az_bins: 2,
            gate_count: 1,
            data: vec![10, 10],
            elevation_deg: 0.5,
            bin_time_ms: vec![1_369_080_749_000, 1_369_080_772_000],
            ..Default::default()
        };
        z.moment = wxdata::level2::Moment::Reflectivity;
        let lineage = DetectionLineage {
            pipeline: Pipeline::Fused,
            algorithms: wxdata::detection_lineage::fused_algorithms(),
            site: Some("KTLX".into()),
            volume: "KTLX20130520_201229_V06".into(),
            volume_time: None,
            inputs: wxdata::detection_lineage::input_coverage(vec![z.clone()]),
            debris_inputs: None,
            earlier_passes: Vec::new(),
            counted_passes: Vec::new(),
            stand_in: None,
        };
        let rows = tornado_csv_rows(std::slice::from_ref(&id), &lineage);
        assert_eq!(
            rows,
            "tornado_id,35.3300,-97.4800,0.820,,,fusion-3,tornado_debris,fused,\
             2013-05-20T20:12:29+00:00,2013-05-20T20:12:52+00:00,,\n"
        );
        // The debris sweeps' interval is a pair of columns of its own.
        let mut cc = z.clone();
        cc.moment = wxdata::level2::Moment::CorrelationCoefficient;
        cc.bin_time_ms = vec![1_369_080_750_000, 1_369_080_760_000];
        let mut zz = z;
        zz.bin_time_ms = cc.bin_time_ms.clone();
        let debris = DetectionLineage {
            debris_inputs: wxdata::detection_lineage::debris_input_coverage(
                vec![(zz, cc)],
                Vec::new(),
            ),
            ..lineage.clone()
        };
        let rows = tornado_csv_rows(std::slice::from_ref(&id), &debris);
        assert!(
            rows.ends_with(
                ",fused,2013-05-20T20:12:29+00:00,2013-05-20T20:12:52+00:00,\
                 2013-05-20T20:12:30+00:00,2013-05-20T20:12:40+00:00\n"
            ),
            "{rows}"
        );
        // Not recorded: blank, never the volume's nominal time.
        let original = DetectionLineage {
            pipeline: Pipeline::Original,
            algorithms: wxdata::detection_lineage::original_algorithms(),
            inputs: None,
            ..lineage
        };
        let rows = tornado_csv_rows(&[id], &original);
        assert!(
            rows.ends_with(",tornado-id-1,tornado_debris,original,,,,\n"),
            "{rows}"
        );
    }
}

/// The CF `source` and `history` of a volume opened from local files, from its per-file
/// provenance (`open_volume::provenance`): which files, what format, the radar as written, and
/// whether the position is the file's or one set by hand.
fn file_stamp(files: &serde_json::Value) -> (String, String) {
    let list = files.as_array().map(Vec::as_slice).unwrap_or_default();
    let names: Vec<String> = list
        .iter()
        .map(|f| {
            format!(
                "{} ({}, radar as written {})",
                f["file"].as_str().unwrap_or("?"),
                f["format"].as_str().unwrap_or("?"),
                f["radar_as_written"].as_str().unwrap_or("?"),
            )
        })
        .collect();
    let by_hand = list.iter().find_map(|f| {
        let p = &f["position_used"];
        p.is_object().then(|| {
            format!(
                "position set by hand to {:.5}, {:.5}, {:.0} m MSL",
                p["lat"].as_f64().unwrap_or(f64::NAN),
                p["lon"].as_f64().unwrap_or(f64::NAN),
                p["height_m_msl"].as_f64().unwrap_or(f64::NAN),
            )
        })
    });
    (
        format!(
            "Local file{} {}, binned by HookEcho (8-bit per field)",
            if names.len() == 1 { "" } else { "s" },
            names.join("; ")
        ),
        format!(
            "opened from local file{} by HookEcho; {}; written by HookEcho",
            if names.len() == 1 { "" } else { "s" },
            by_hand.unwrap_or_else(|| "position as recorded in the file".into())
        ),
    )
}

#[cfg(test)]
mod file_stamp_tests {
    #[test]
    fn names_the_files_and_a_hand_set_position() {
        let recorded = serde_json::json!([{
            "file": "KTLX20130520_200356_V06.gz", "format": "NEXRAD Level II",
            "radar_as_written": "KTLX", "position_used": "as recorded",
        }]);
        let (source, history) = super::file_stamp(&recorded);
        assert_eq!(
            source,
            "Local file KTLX20130520_200356_V06.gz (NEXRAD Level II, radar as written KTLX), \
             binned by HookEcho (8-bit per field)"
        );
        assert_eq!(
            history,
            "opened from local file by HookEcho; position as recorded in the file; written by HookEcho"
        );
        let moved = serde_json::json!([{
            "file": "a.h5", "format": "ODIM_H5", "radar_as_written": "WMO:06477",
            "position_used": {"lat": 51.0, "lon": 4.5, "height_m_msl": 100.0, "set_by": "hand"},
        }, {
            "file": "b.h5", "format": "ODIM_H5", "radar_as_written": "WMO:06477",
            "position_used": {"lat": 51.0, "lon": 4.5, "height_m_msl": 100.0, "set_by": "hand"},
        }]);
        let (source, history) = super::file_stamp(&moved);
        assert!(source.starts_with("Local files a.h5 (ODIM_H5"));
        assert!(history.contains("position set by hand to 51.00000, 4.50000, 100 m MSL"));
    }
}
