//! Activity-independent weather queries. All grids are north-up, sampled at pixel centres.
use super::ForecastRequest;
use crate::{
    colormap,
    render::{
        field_ramps::{self, FieldScale, RampScale},
        FieldLayer,
    },
    volume::{LatestVolume, Level2LiveProvider, UnidataLevel2Provider},
};
use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use chrono::{DateTime, Timelike, Utc};
use serde_json::{json, Value};
use std::{
    io::Write,
    sync::{Arc, Mutex},
    time::Instant,
};
use wxdata::{
    goes_abi::{self, Satellite},
    hrrr::{self, Model},
    level2::{self, Moment},
    model::ModelField,
    mrms::{self, MrmsField},
    sounding::{self, ParcelKind},
    spc,
};

type Volume = (String, Instant, i64, Arc<level2::Scan>);
static VOLUME: Mutex<Option<Volume>> = Mutex::new(None);
type Grid = (String, Instant, i64, i64, Arc<MrmsField>);
static GRID: Mutex<Option<Grid>> = Mutex::new(None);

async fn volume(site: &str, pinned: i64) -> Result<(i64, Arc<level2::Scan>)> {
    ensure!(
        site.len() == 4
            && site
                .bytes()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
    );
    if let Some((key, at, t, scan)) = VOLUME.lock().unwrap().as_ref() {
        if key == site && ((pinned == 0 && at.elapsed().as_secs() < 120) || pinned == *t) {
            return Ok((*t, scan.clone()));
        }
    }
    let LatestVolume::New { time, scan, .. } = UnidataLevel2Provider
        .latest_complete_volume(site, None)
        .await?
    else {
        bail!("No volume")
    };
    ensure!(pinned == 0 || time.timestamp() == pinned);
    let scan = Arc::new(scan);
    *VOLUME.lock().unwrap() = Some((site.into(), Instant::now(), time.timestamp(), scan.clone()));
    Ok((time.timestamp(), scan))
}

fn source(id: &str) -> Result<Model> {
    Ok(match id {
        "hrrr" | "hrrr15" => Model::Hrrr,
        "rap" => Model::Rap,
        "nam-nest" => Model::NamNest,
        _ => bail!("model"),
    })
}

async fn grid(
    http: &reqwest::Client,
    src: &str,
    product: &str,
    init: i64,
    lead: i64,
) -> Result<(i64, i64, Arc<MrmsField>)> {
    let key = format!("{src}/{product}/{init}/{lead}");
    if let Some((id, at, r, t, field)) = GRID.lock().unwrap().as_ref() {
        // The first frame resolves "latest". Probes and pans pin its exact timestamp.
        let same_frame = matches!(src, "mrms" | "storm" | "goes18" | "goes19")
            && init > 0
            && lead == 0
            && *t == init
            && id == &format!("{src}/{product}/0/0");
        if (id == &key || same_frame) && at.elapsed().as_secs() < 120 {
            return Ok((*r, *t, field.clone()));
        }
    }
    *GRID.lock().unwrap() = None;
    let (run, valid, field) = if matches!(src, "goes18" | "goes19") {
        ensure!(
            product == "ir"
                && (-180..=0).contains(&lead)
                && lead % 5 == 0
                && (init > 0 || lead == 0)
        );
        let satellite = if src == "goes18" {
            Satellite::West
        } else {
            Satellite::East
        };
        let target = if init == 0 {
            None
        } else {
            Some(DateTime::from_timestamp(init + lead * 60, 0).context("scan time")?)
        };
        let field = goes_abi::fetch_conus_ir(http, satellite, target).await?;
        (0, field.time.timestamp(), field)
    } else if matches!(src, "mrms" | "storm") {
        let name = if src == "storm" {
            ensure!(
                matches!(
                    product,
                    "lightning"
                        | "mesh"
                        | "hailswath"
                        | "posh"
                        | "shi"
                        | "mrms-vil"
                        | "mrms-etop18"
                        | "mrms-etop50"
                ) && (init > 0 || lead == 0)
                    && (-180..=0).contains(&lead)
                    && lead % 2 == 0
            );
            // Five-minute CG density and rolling one-hour maximum MESH.
            mrms::catalog::find(product)
                .context("storm product")?
                .path(30, 5, 60)
        } else {
            match product {
                "refc" => mrms::REFLECTIVITY,
                "low" => mrms::LOW_LEVEL_COMPOSITE_REFLECTIVITY,
                "lowest" => mrms::REFLECTIVITY_LOWEST_ALTITUDE,
                "preciprate" | "qpe1h" | "qpe3h" | "qpe6h" | "qpe12h" | "qpe24h" => {
                    let hourly = product.starts_with("qpe");
                    ensure!(
                        (init != 0 || lead == 0)
                            && if hourly {
                                (-1440..=0).contains(&lead) && lead % 60 == 0
                            } else {
                                (-180..=0).contains(&lead) && lead % 2 == 0
                            }
                    );
                    mrms::catalog::find(product)
                        .context("rain product")?
                        .path(0, 0, 0)
                }
                _ => bail!("MRMS product"),
            }
        };
        let frame = if init == 0 {
            mrms::fetch_latest_stamped(http, name).await?
        } else {
            mrms::fetch_nearest_stamped(
                http,
                name,
                DateTime::from_timestamp(init + lead * 60, 0).context("time")?,
                chrono::Duration::seconds(90),
            )
            .await?
        };
        (0, frame.stamp.valid_time.timestamp(), frame.data)
    } else {
        let m = source(src)?;
        let var = match product {
            "refc" => ModelField::CompositeReflectivity,
            "temp" => ModelField::Temperature2m,
            "dew" => ModelField::Dewpoint2m,
            "cape" => ModelField::SurfaceCape,
            "pressure" => ModelField::MeanSeaLevelPressure,
            "srh" => ModelField::Srh1km,
            "wind" | "gust" | "snow" if src == "hrrr" => ModelField::Temperature2m,
            _ => bail!("product"),
        };
        let k = var.grib(m).context("unsupported")?;
        let runs = if init == 0 {
            hrrr::run_choices(m, Utc::now(), 4)
        } else {
            vec![DateTime::from_timestamp(init, 0).context("cycle")?]
        };
        let mut got = None;
        for r in runs {
            let minutes = if init == 0 {
                let step = if src == "hrrr15" { 15 } else { 60 };
                ((Utc::now() - r).num_minutes() + step / 2) / step * step
            } else {
                lead
            };
            let fh = u8::try_from(minutes / 60)?;
            ensure!(minutes >= 0 && u16::from(fh) <= m.max_lead_for_cycle(r.hour()));
            let valid = r + chrono::Duration::minutes(minutes);
            let result = if src == "hrrr15" {
                ensure!(product == "refc" && (15..=1080).contains(&minutes) && minutes % 15 == 0);
                hrrr::fetch_forecast_subhourly_at_run(http, r, minutes as u16)
                    .await
                    .map(|x| x.field)
            } else if product == "wind" {
                hrrr::fetch_wind_at_run(http, r, fh, hrrr::WindLevel::Surface)
                    .await
                    .map(|(mut u, v)| {
                        for (x, y) in u.values.iter_mut().zip(v.values) {
                            *x = x.hypot(y);
                        }
                        u
                    })
            } else {
                ensure!(minutes % 60 == 0);
                let (v, l, min) = match product {
                    "gust" => ("GUST", "surface", 0.),
                    "snow" => ("SNOD", "surface", 0.),
                    _ => (k.var, k.level, k.min_valid),
                };
                hrrr::fetch_field_at_run(http, m, r, v, l, fh, min)
                    .await
                    .map(|x| x.field)
            };
            if let Ok(field) = result {
                got = Some((r.timestamp(), valid.timestamp(), field));
                break;
            }
        }
        got.context("run unavailable")?
    };
    let field = Arc::new(field);
    *GRID.lock().unwrap() = Some((key, Instant::now(), run, valid, field.clone()));
    Ok((run, valid, field))
}

fn encode(
    q: &ForecastRequest,
    b: &Value,
    range: (f32, f32),
    unit: &str,
    moment: Option<Moment>,
    sample: impl Fn(f64, f64) -> Option<f32>,
) -> Result<Value> {
    let n = b["size"].as_u64().context("size")? as usize;
    let span = b["span"].as_f64().context("span")?;
    ensure!(matches!(n, 192 | 256 | 384) && (0.00001..=0.2).contains(&span) && q.lat.abs() < 85.1);
    let centre = q.lat.to_radians().tan().asinh();
    let coord = |i: usize| ((i as f64 + 0.5) / n as f64 - 0.5) * std::f64::consts::TAU * span;
    let mut bytes = Vec::with_capacity(n * n + 1024);
    // Encode the same indices as the main renderer. Reserve the second
    // transparent slot for measured values below the colour floor, separate from missing.
    let rain = matches!(unit, "mm" | "mm/hr") && b["source"] == "mrms";
    let lightning = b["source"] == "storm" && b["field"] == "lightning";
    let indexed = if rain || (b["source"] == "storm" && !lightning) {
        let layer =
            FieldLayer::from_slug(b["field"].as_str().context("field")?).context("map layer")?;
        Some(field_ramps::ramp_for(layer).context("map ramp")?)
    } else {
        None
    };
    let (range, palette) = if b["source"] == "goes" {
        let ramp = field_ramps::ramp_for(FieldLayer::GoesIr).context("IR palette")?;
        let FieldScale::Ramp { stops, .. } = &ramp.scale else {
            bail!("IR scale")
        };
        let mut lut = field_ramps::bake_ramp_lut(stops, ramp.alpha);
        // Preserve the basemap under warm surfaces without discarding probe values.
        for (i, rgba) in lut.chunks_exact_mut(4).enumerate().skip(2) {
            let kelvin = 180. + (i - 2) as f32 * 140. / 253.;
            rgba[3] = (255. - (kelvin - 250.).clamp(0., 45.) * 4.) as u8;
        }
        (range, lut)
    } else if lightning {
        let mut lut = vec![0; 1024];
        for rgba in lut.chunks_exact_mut(4).skip(2) {
            rgba.copy_from_slice(&[255, 225, 65, 255]);
        }
        (range, lut)
    } else if let Some(ramp) = indexed {
        let FieldScale::Ramp {
            lo,
            hi,
            scale,
            stops,
        } = &ramp.scale
        else {
            bail!("map scale")
        };
        ensure!(matches!(scale, RampScale::Log) == rain);
        ((*lo, *hi), field_ramps::bake_ramp_lut(stops, ramp.alpha))
    } else {
        (
            range,
            match moment {
                Some(m) => colormap::bake_lut(colormap::default_table(m), range, None),
                None => colormap::bake_lut(&colormap::ramp_table(range.0, range.1), range, None),
            }
            .to_vec(),
        )
    };
    bytes.extend(palette);
    for y in 0..n {
        let lat = (centre - coord(y)).sinh().atan().to_degrees();
        for x in 0..n {
            let v = sample(q.lon + coord(x).to_degrees(), lat);
            bytes.push(match (indexed, v) {
                (Some(ramp), Some(a)) if a.is_finite() && a >= 0. => ramp.index(a).max(1),
                (None, Some(a)) if a.is_finite() => {
                    2 + (((a - range.0) / (range.1 - range.0)).clamp(0., 1.) * 253.).round() as u8
                }
                _ => 0,
            });
        }
    }
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    z.write_all(&bytes)?;
    let compressed = z.finish()?;
    use sha2::Digest;
    Ok(
        json!({"scale":if rain {"log"} else {"linear"},"size":n,"span":span,"projection":"EPSG:3857","min":range.0,"max":range.1,"unit":unit,
        "pixels":STANDARD.encode(&compressed),"sha":format!("{:x}",sha2::Sha256::digest(&compressed))}),
    )
}

async fn layer(http: &reqwest::Client, q: &ForecastRequest, b: &Value) -> Result<Value> {
    let src = b["source"].as_str().context("source")?;
    let product = b["field"].as_str().context("field")?;
    let init = b["run"].as_i64().context("run")?;
    let lead = b["lead"].as_i64().context("lead")?;
    let manifest = b["service"] == "map-manifest";
    let probe = b["service"] == "map-probe";
    if src == "l2" {
        let (time, scan) = volume(b["site"].as_str().context("site")?, init).await?;
        let angles = level2::elevation_angles(&scan);
        if manifest {
            let mut products = json!({});
            for m in Moment::ALL {
                let cuts: Vec<_> = angles
                    .iter()
                    .enumerate()
                    .filter(|(_, a)| level2::newest_moment_sweep(&scan, **a, m).is_some())
                    .map(|(i, a)| json!([i, a]))
                    .collect();
                if !cuts.is_empty() {
                    products[m.short_name()] = json!(cuts);
                }
            }
            return Ok(json!({"run":time,"cuts":products}));
        }
        if product == "section" {
            // A west-east transect at the selected latitude. Preserve actual beam centres.
            let mut rows = Vec::new();
            for i in 0..angles.len().min(32) {
                let Ok(s) = level2::bin_scan(&scan, Moment::Reflectivity, i) else {
                    continue;
                };
                let values: Vec<_> = (-48..=48)
                    .map(|x| {
                        let lon =
                            q.lon + f64::from(x) * 1.25 / (111.195 * q.lat.to_radians().cos());
                        s.sample_at(lon, q.lat).and_then(|g| {
                            g.value
                                .map(|v| json!([s.beam_height_ft(g.range_km) / 1000., v]))
                        })
                    })
                    .collect();
                rows.push(values);
            }
            ensure!(!rows.is_empty());
            return Ok(json!({"run":time,"valid":time,"section":rows}));
        }
        let mut frame = if matches!(product, "vil" | "etop") {
            let sweeps: Vec<_> = (0..angles.len())
                .filter_map(|i| level2::bin_scan(&scan, Moment::Reflectivity, i).ok())
                .collect();
            ensure!(sweeps.len() >= 3);
            let d = wxdata::derived::derive(&sweeps, &Default::default()).context("volume")?;
            let (f, u) = if product == "vil" {
                (d.vil, "kg/m²")
            } else {
                (d.etop, "kft")
            };
            encode(q, b, (0., 100.), u, None, |lon, lat| {
                f.sample_bilinear(lon, lat)
            })?
        } else {
            let m = if product == "srv" {
                Moment::Velocity
            } else {
                Moment::from_code(product).context("moment")?
            };
            let tilt = usize::try_from(lead)?;
            ensure!(tilt < angles.len());
            let mut s = level2::bin_scan(&scan, m, tilt)?;
            if product == "srv" {
                level2::storm_relative(
                    &mut s,
                    b["east"].as_f64().context("motion")? as f32,
                    b["north"].as_f64().context("motion")? as f32,
                );
            }
            if probe {
                let g = s.sample_at(q.lon, q.lat).context("gate")?;
                return Ok(
                    json!({"run":time,"value":g.value,"folded":g.folded,"az":g.azimuth_deg,"km":g.range_km,"unit":m.units(),"at":g.collected_ms}),
                );
            }
            let mut v = encode(
                q,
                b,
                (s.value_min, s.value_max),
                m.units(),
                Some(m),
                |lon, lat| s.sample_at(lon, lat)?.value,
            )?;
            v["angle"] = json!(s.elevation_deg);
            v
        };
        frame["valid"] = json!(time);
        frame["run"] = json!(time);
        return Ok(frame);
    }
    if manifest {
        let m = source(src)?;
        let cycles: Vec<_> = hrrr::run_choices(m, Utc::now(), 6)
            .iter()
            .map(|r| json!([r.timestamp(), m.max_lead_for_cycle(r.hour())]))
            .collect();
        return Ok(json!({"cycles":cycles}));
    }
    let grid_source = if src == "goes" {
        if q.lon < -114. {
            "goes18"
        } else {
            "goes19"
        }
    } else {
        src
    };
    let (run, valid, field) = grid(http, grid_source, product, init, lead).await?;
    let (limits, unit, mult, offset) = match product {
        "lightning" if src == "storm" => ((0., 1.), "CG", 1., 0.),
        _ if src == "storm" => {
            let ramp =
                field_ramps::ramp_for(FieldLayer::from_slug(product).context("storm layer")?)
                    .context("storm palette")?;
            let FieldScale::Ramp { lo, hi, .. } = &ramp.scale else {
                bail!("storm scale")
            };
            ((*lo, *hi), ramp.units, 1., 0.)
        }
        "ir" if src == "goes" => ((-93.15, 46.85), "°C", 1., -273.15),
        "preciprate" => ((0., 100.), "mm/hr", 1., 0.),
        "qpe1h" | "qpe3h" | "qpe6h" | "qpe12h" | "qpe24h" => ((0., 250.), "mm", 1., 0.),
        "temp" | "dew" => ((-65., 61.5), "°C", 1., -273.15),
        "cape" => ((0., 10120.), "J/kg", 1., 0.),
        "srh" => ((-506., 1518.), "m²/s²", 1., 0.),
        "pressure" => ((850., 1103.), "hPa", 0.01, 0.),
        "wind" | "gust" => ((0., 126.5), "m/s", 1., 0.),
        "snow" => ((0., 253.), "cm", 100., 0.),
        _ => ((-32., 94.5), "dBZ", 1., 0.),
    };
    let half = if src == "storm" && !probe {
        180. * b["span"].as_f64().context("span")? / b["size"].as_f64().context("size")?
    } else {
        0.
    };
    if src == "storm"
        && (!(field.lon_west..field.lon_east).contains(&q.lon)
            || q.lat <= field.lat_south
            || q.lat > field.lat_north)
    {
        return Ok(json!({"unavailable":"coverage"}));
    }
    let read = |lon: f64, lat: f64| {
        if src == "storm" {
            let value = field.storm_peak(lon, lat, half, half * lat.to_radians().cos());
            if product == "lightning" {
                value.filter(|&x| x > 0.).map(|_| 1.)
            } else {
                value
            }
        } else {
            field.sample_bilinear(lon, lat).map(|x| x * mult + offset)
        }
    };
    if src == "goes" && !read(q.lon, q.lat).is_some_and(f32::is_finite) {
        return Ok(json!({"unavailable":"coverage"}));
    }
    let mut frame = if probe {
        json!({"value":read(q.lon,q.lat),"unit":unit})
    } else {
        encode(
            q,
            b,
            limits,
            unit,
            (unit == "dBZ").then_some(Moment::Reflectivity),
            read,
        )?
    };
    if src == "goes" {
        frame["satellite"] = json!(grid_source);
    }
    frame["valid"] = json!(valid);
    frame["run"] = json!(run);
    Ok(frame)
}

async fn profile(http: &reqwest::Client, q: &ForecastRequest, b: &Value) -> Result<Value> {
    use sounding::SoundingModel::*;
    let model = match b["source"].as_str() {
        Some("hrrr") => Hrrr,
        Some("rap") => Rap,
        Some("nam-nest") => NamNest,
        _ => bail!("model"),
    };
    let fh = u8::try_from(b["lead"].as_u64().context("lead")?)?;
    let s = sounding::fetch_model_at(http, model, q.lon, q.lat, fh).await?;
    ensure!(s.fh == fh && s.levels.len() >= 2);
    let levels: Vec<_> = s
        .levels
        .iter()
        .zip(s.heights_m())
        .map(|(l, z)| json!([l.pressure_hpa, z, l.temp_c, l.dewpt_c, l.u_ms, l.v_ms]))
        .collect();
    let p = s.parcel();
    let shear = s
        .wind_at_height(0.)
        .zip(s.wind_at_height(6000.))
        .map(|((u, v), (a, b))| (u - a).hypot(v - b));
    let srh1 = s.srh(1000.);
    let srh3 = s.srh(3000.);
    let stp = p
        .as_ref()
        .zip(srh1)
        .zip(shear)
        .map(|((p, h), v)| wxdata::severe::stp(p.cape, h, v, p.lcl_m));
    let scp = p
        .as_ref()
        .zip(srh3)
        .zip(shear)
        .map(|((p, h), v)| wxdata::severe::scp(p.cape, h, v));
    Ok(
        json!({"run":s.run.timestamp(),"valid":s.run.timestamp()+i64::from(fh)*3600,"levels":levels,
        "indices":{"sb":p.as_ref().map(|p|p.cape),"ml":s.parcel_of(ParcelKind::MixedLayer).map(|x|x.0.cape),
        "mu":s.parcel_of(ParcelKind::MostUnstable).map(|x|x.0.cape),"cin":p.as_ref().map(|p|p.cin),
        "lcl":p.as_ref().map(|p|p.lcl_m),"shear":shear.map(|v|v*1.943844),"srh1":srh1,"srh3":srh3,
        "stp":stp,"scp":scp,"pwat":s.pwat_mm(),"dcape":s.dcape(),"lapse":s.lapse_rate_c_km(0.,3000.)}}),
    )
}

async fn outlook(http: &reqwest::Client, q: &ForecastRequest, b: &Value) -> Result<Value> {
    let day = u8::try_from(b["day"].as_u64().context("day")?)?;
    let wpc = b["service"] == "wpc";
    ensure!((1..=if wpc { 5 } else { 3 }).contains(&day));
    let kind = b["field"].as_str().context("hazard")?;
    let mut rows = Vec::new();
    let mut add = |f: wxdata::overlay::GeoFeature, meta: &Value| {
        let distance = f.distance_km(q.lon, q.lat);
        if distance > 500. {
            return;
        }
        // Local classification always uses the original rings including holes.
        let rings: Vec<_> = f
            .rings
            .iter()
            .take(16)
            .map(|r| {
                let step = r.len().div_ceil(100).max(1);
                r.iter()
                    .step_by(step)
                    .map(|p| {
                        [
                            (p[0] * 10000.).round() as i32,
                            (p[1] * 10000.).round() as i32,
                        ]
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
        let detail: String = f.detail.chars().take(1200).collect();
        rows.push((distance,json!({"title":f.title,"detail":detail,"inside":f.contains(q.lon,q.lat),
            "km":distance,"color":f.stroke,"rings":rings,"issue":meta["ISSUE"],"valid":meta["VALID"],"expires":meta["EXPIRE"]})));
    };
    if wpc {
        ensure!(kind == "ero" && b["source"] == "wpc");
        for f in wxdata::ero::fetch(http, day).await? {
            add(f, &Value::Null);
        }
    } else if kind == "watch" || kind == "md" {
        let features = if kind == "watch" {
            spc::fetch_watches(http).await?
        } else {
            spc::fetch_mesoscale_discussions(http).await?
        };
        for f in features {
            add(f, &Value::Null);
        }
    } else {
        let k = spc::OutlookKind::ALL
            .into_iter()
            .find(|k| k.slug() == kind)
            .context("hazard")?;
        ensure!(day == 1 || kind == "cat");
        let root: Value = serde_json::from_str(&spc::outlook_body(http, day, k).await?)?;
        for feat in root["features"].as_array().context("GeoJSON")? {
            let single = json!({"type":"FeatureCollection","features":[feat]}).to_string();
            for f in spc::parse_outlook_kind(&single, day, k)? {
                add(f, &feat["properties"]);
            }
        }
    }
    // Nested outlooks can all contain the point. Keep the highest risk first
    // before applying the payload budget.
    let severity = |v: &Value| match v["title"]
        .as_str()
        .and_then(|s| s.split_whitespace().last())
    {
        Some("HIGH") => 4,
        Some("MDT") => 3,
        Some("SLGT") => 2,
        Some("MRGL") => 1,
        _ => 0,
    };
    rows.sort_by(|a, b| {
        a.0.total_cmp(&b.0).then_with(|| {
            if wpc {
                severity(&b.1).cmp(&severity(&a.1))
            } else {
                std::cmp::Ordering::Equal
            }
        })
    });
    let count = rows.len();
    let mut items = Vec::new();
    let mut budget = 65000usize;
    for (_, mut row) in rows.into_iter().take(20) {
        if row.to_string().len() > budget {
            row["rings"] = json!([]);
        }
        if row.to_string().len() > budget {
            break;
        }
        budget -= row.to_string().len();
        items.push(row);
    }
    Ok(json!({"items":items,"total":count}))
}

pub(super) async fn query(http: &reqwest::Client, q: &ForecastRequest, b: &Value) -> Result<Value> {
    let mut result = match b["service"].as_str() {
        Some("sounding") => profile(http, q, b).await?,
        Some("spc" | "wpc") => outlook(http, q, b).await?,
        _ => layer(http, q, b).await?,
    };
    for k in [
        "id", "lat", "lon", "site", "source", "field", "lead", "day", "east", "north",
    ] {
        result[k] = b[k].clone();
    }
    result["requestedRun"] = b["run"].clone();
    result["v"] = json!(1);
    result["done"] = json!(true);
    result["now"] = json!(Utc::now().timestamp());
    Ok(result)
}
