//! Projected radar grids: Cartesian (x, y, z) volumes such as Py-ART's `write_grid`, LROSE
//! Radx2Grid and other CF gridded radar NetCDF files make from polar data.
//!
//! A grid is not a radar volume: its values were already interpolated onto a projection by
//! whatever made it, so nothing here re-samples it as if it were rays. [`Grid`] keeps the file's
//! axes (metres east and north of the projection origin, metres up), its fields as physical
//! values with `NaN` where the file has none, and the projection as the file names it.
//! [`Grid::cell_at`] is the one native cell a map point falls in, and [`Grid::lat_lon`] places a
//! cell for an azimuthal equidistant projection (Py-ART's and Radx2Grid's default) or a plain
//! latitude/longitude grid; other projections are refused with their name rather than drawn in
//! the wrong place.
//!
//! The reader looks for coordinate variables named `x`/`y`/`z` (Py-ART) or `x0`/`y0`/`z0`
//! (Radx2Grid), in `m` or `km`, a projection origin in `origin_latitude`/`origin_longitude` or
//! the `grid_mapping` variable's `latitude_of_projection_origin`/`longitude_of_projection_origin`,
//! and every float field whose last three dimensions are (z, y, x).

use crate::ncread::{text, Nc};
use chrono::{DateTime, Utc};
use hdf5lite::Value;

/// The start of [`read`]'s refusal for NetCDF that is not a grid either.
pub const NOT_A_GRID: &str = "not a projected radar grid";

/// One gridded field: `values` is `z × y × x`, row-major, `NaN` where the file has none.
#[derive(Debug, Clone)]
pub struct GridField {
    pub name: String,
    pub long_name: String,
    pub units: String,
    pub values: Vec<f32>,
}

/// How cells are placed on the earth.
#[derive(Debug, Clone, PartialEq)]
pub enum Projection {
    /// Metres east and north of the origin along great circles (spherical earth).
    AzimuthalEquidistant,
    /// x and y are longitude and latitude in degrees.
    LatLon,
    /// Named in the file but not placed by this build.
    Other(String),
}

/// A projected grid from a file.
#[derive(Debug, Clone)]
pub struct Grid {
    pub time: DateTime<Utc>,
    pub origin_lat: f64,
    pub origin_lon: f64,
    /// Origin altitude above mean sea level, metres, when the file records it.
    pub origin_alt_m: Option<f64>,
    pub projection: Projection,
    /// Cell centres: metres east, metres north (degrees for [`Projection::LatLon`]), metres up.
    pub x: Vec<f64>,
    pub y: Vec<f64>,
    pub z: Vec<f64>,
    /// What the height axis is measured from, as far as the file says.
    pub z_datum: String,
    pub fields: Vec<GridField>,
    pub attributes: Vec<(String, String)>,
    pub notes: Vec<String>,
}

/// The native cell a point falls in.
#[derive(Debug, Clone, PartialEq)]
pub struct CellReading {
    pub i: usize,
    pub j: usize,
    pub k: usize,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub value: Option<f32>,
}

const EARTH_M: f64 = 6_371_008.8;

/// Whether a NetCDF file looks like a projected grid: x, y and z coordinates and a field on them.
pub fn is_grid(nc: &Nc) -> bool {
    axes(nc).is_some()
}

/// The names of the x, y and z coordinate variables.
fn axes(nc: &Nc) -> Option<(String, String, String)> {
    for (x, y, z) in [("x", "y", "z"), ("x0", "y0", "z0"), ("lon", "lat", "z")] {
        if nc.has(x) && nc.has(y) && nc.has(z) {
            return Some((x.into(), y.into(), z.into()));
        }
    }
    None
}

fn to_m(nc: &Nc, var: &str) -> anyhow::Result<Vec<f64>> {
    let v = nc.f64s(var)?;
    let units = nc
        .attrs(var)
        .get("units")
        .map(text)
        .unwrap_or_default()
        .to_ascii_lowercase();
    Ok(
        if units == "km" || units == "kilometers" || units == "kilometres" {
            v.into_iter().map(|x| x * 1000.0).collect()
        } else {
            v
        },
    )
}

fn num(v: Option<&Value>) -> Option<f64> {
    v?.as_f64()
}

/// Read a projected grid from an open NetCDF file.
pub fn read(nc: &Nc) -> anyhow::Result<Grid> {
    let (xn, yn, zn) =
        axes(nc).ok_or_else(|| anyhow::anyhow!("{NOT_A_GRID}: no x, y and z coordinates"))?;
    let lat_lon_axes = xn == "lon";
    let (x, y) = if lat_lon_axes {
        (nc.f64s(&xn)?, nc.f64s(&yn)?)
    } else {
        (to_m(nc, &xn)?, to_m(nc, &yn)?)
    };
    let z = to_m(nc, &zn)?;
    let (nx, ny, nz) = (x.len(), y.len(), z.len());
    if nx < 2 || ny < 2 || nz == 0 {
        anyhow::bail!("{NOT_A_GRID}: axes of {nx} × {ny} × {nz} cells");
    }

    // Projection and origin.
    let mapping = nc
        .variables("")
        .into_iter()
        .find(|v| nc.attrs(v).contains_key("grid_mapping_name"));
    let mapping_attrs = mapping.as_deref().map(|m| nc.attrs(m)).unwrap_or_default();
    let mapping_name = mapping_attrs
        .get("grid_mapping_name")
        .map(text)
        .unwrap_or_default();
    let proj_attr = nc
        .has("projection")
        .then(|| nc.attrs("projection").get("proj").map(text))
        .flatten()
        .unwrap_or_default();
    let projection = if lat_lon_axes || mapping_name == "latitude_longitude" {
        Projection::LatLon
    } else if mapping_name == "azimuthal_equidistant"
        || proj_attr.contains("aeqd")
        || (mapping_name.is_empty() && proj_attr.is_empty())
    {
        Projection::AzimuthalEquidistant
    } else {
        Projection::Other(if mapping_name.is_empty() {
            proj_attr.clone()
        } else {
            mapping_name.clone()
        })
    };
    let scalar = |v: &str| nc.f64s(v).ok().and_then(|v| v.first().copied());
    let origin_lat = scalar("origin_latitude")
        .or_else(|| num(mapping_attrs.get("latitude_of_projection_origin")))
        .or_else(|| scalar("radar_latitude"))
        .or_else(|| lat_lon_axes.then(|| (y[0] + y[ny - 1]) / 2.0))
        .ok_or_else(|| anyhow::anyhow!("the grid's origin latitude is not recorded"))?;
    let origin_lon = scalar("origin_longitude")
        .or_else(|| num(mapping_attrs.get("longitude_of_projection_origin")))
        .or_else(|| scalar("radar_longitude"))
        .or_else(|| lat_lon_axes.then(|| (x[0] + x[nx - 1]) / 2.0))
        .ok_or_else(|| anyhow::anyhow!("the grid's origin longitude is not recorded"))?;
    let origin_alt_m = scalar("origin_altitude").or_else(|| scalar("radar_altitude"));
    let z_units = nc.attrs(&zn);
    let z_datum = z_units
        .get("positive")
        .map(text)
        .map(|p| format!("positive {p}"))
        .into_iter()
        .chain(z_units.get("long_name").map(text))
        .chain(z_units.get("standard_name").map(text))
        .collect::<Vec<_>>()
        .join(" · ");
    let z_datum = if z_datum.is_empty() {
        "not stated; Py-ART and Radx2Grid measure z from the grid origin's altitude".to_string()
    } else {
        z_datum
    };

    // Time: a `time` variable with CF units, or the file's start time.
    let time = grid_time(nc).unwrap_or(DateTime::<Utc>::UNIX_EPOCH);

    // Fields: everything whose trailing shape is (z, y, x).
    let skip = [
        xn.as_str(),
        yn.as_str(),
        zn.as_str(),
        "point_x",
        "point_y",
        "point_z",
        "point_latitude",
        "point_longitude",
        "point_altitude",
        "lat",
        "lon",
    ];
    let mut fields = Vec::new();
    let mut not_read = Vec::new();
    for v in nc.variables("") {
        if skip.contains(&v.as_str()) {
            continue;
        }
        let Some(shape) = nc.shape(&v) else { continue };
        let n = shape.len();
        if n < 3 || shape[n - 3..] != [nz, ny, nx] {
            continue;
        }
        if shape[..n - 3].iter().product::<usize>() != 1 {
            not_read.push(format!("{v} (more than one time)"));
        }
        match nc.f64s(&v) {
            Ok(vals) => {
                let a = nc.attrs(&v);
                fields.push(GridField {
                    long_name: a.get("long_name").map(text).unwrap_or_default(),
                    units: a.get("units").map(text).unwrap_or_default(),
                    values: vals
                        .into_iter()
                        .take(nx * ny * nz)
                        .map(|x| if x.is_finite() { x as f32 } else { f32::NAN })
                        .collect(),
                    name: v,
                });
            }
            Err(e) => not_read.push(format!("{v} ({e})")),
        }
    }
    if fields.is_empty() {
        anyhow::bail!("{NOT_A_GRID}: no field on the (z, y, x) axes");
    }

    let mut attributes: Vec<(String, String)> = nc
        .globals()
        .into_iter()
        .map(|(k, v)| {
            let mut t = text(&v);
            if t.len() > 400 {
                t.truncate(400);
                t.push('…');
            }
            (k, t)
        })
        .collect();
    attributes.push((
        "Projection".into(),
        match &projection {
            Projection::AzimuthalEquidistant => "azimuthal equidistant".into(),
            Projection::LatLon => "latitude/longitude".into(),
            Projection::Other(n) => n.clone(),
        },
    ));
    for (k, v) in &mapping_attrs {
        attributes.push((format!("grid_mapping {k}"), text(v)));
    }
    attributes.push((
        "Axes".into(),
        format!(
            "{xn} {nx} · {yn} {ny} · {zn} {nz} ({:.0}–{:.0} m)",
            z[0],
            z[nz - 1]
        ),
    ));
    let mut notes = vec![
        "A projected grid: the values were interpolated onto it by the tool that made the file; \
         each map cell shows the native grid cell under it, nothing is re-interpolated."
            .to_string(),
    ];
    if let Projection::Other(name) = &projection {
        notes.push(format!(
            "The projection ({name}) is recorded but not placed on the map by this build; the \
             grid view shows it in its own x/y."
        ));
    }
    if !not_read.is_empty() {
        notes.push(format!(
            "Fields not read, or only their first time: {}.",
            not_read.join(", ")
        ));
    }
    Ok(Grid {
        time,
        origin_lat,
        origin_lon,
        origin_alt_m,
        projection,
        x,
        y,
        z,
        z_datum,
        fields,
        attributes,
        notes,
    })
}

fn grid_time(nc: &Nc) -> Option<DateTime<Utc>> {
    let t = nc.f64s("time").ok()?.first().copied()?;
    let units = nc.attrs("time").get("units").map(text)?;
    let (per, since) = units.split_once(" since ")?;
    let per = match per.trim().to_ascii_lowercase().as_str() {
        "seconds" | "second" | "s" => 1.0,
        "minutes" | "minute" => 60.0,
        "hours" | "hour" | "h" => 3600.0,
        "days" | "day" => 86_400.0,
        _ => return None,
    };
    let since = since.trim().trim_end_matches('Z').replace('T', " ");
    let base = chrono::NaiveDateTime::parse_from_str(&since, "%Y-%m-%d %H:%M:%S")
        .or_else(|_| chrono::NaiveDateTime::parse_from_str(&since, "%Y-%m-%d %H:%M:%S%.f"))
        .or_else(|_| {
            chrono::NaiveDate::parse_from_str(&since, "%Y-%m-%d")
                .map(|d| d.and_hms_opt(0, 0, 0).unwrap_or_default())
        })
        .ok()?
        .and_utc();
    Some(base + chrono::Duration::milliseconds((t * per * 1000.0).round() as i64))
}

impl Grid {
    pub fn dims(&self) -> (usize, usize, usize) {
        (self.x.len(), self.y.len(), self.z.len())
    }

    /// One horizontal level of a field, `y × x`, row 0 at `y[0]`.
    pub fn level(&self, field: usize, k: usize) -> Option<&[f32]> {
        let (nx, ny, nz) = self.dims();
        if k >= nz {
            return None;
        }
        self.fields
            .get(field)
            .and_then(|f| f.values.get(k * nx * ny..(k + 1) * nx * ny))
    }

    /// The level whose height is nearest `z` metres.
    pub fn nearest_level(&self, z: f64) -> usize {
        nearest(&self.z, z)
    }

    /// Latitude and longitude of a point `x`, `y` in the grid's own coordinates, or `None` for a
    /// projection this build does not place.
    pub fn lat_lon(&self, x: f64, y: f64) -> Option<(f64, f64)> {
        match self.projection {
            Projection::LatLon => Some((y, x)),
            Projection::AzimuthalEquidistant => {
                let rho = x.hypot(y);
                if rho == 0.0 {
                    return Some((self.origin_lat, self.origin_lon));
                }
                let c = rho / EARTH_M;
                let (p0, l0) = (self.origin_lat.to_radians(), self.origin_lon.to_radians());
                let lat = (c.cos() * p0.sin() + y * c.sin() * p0.cos() / rho).asin();
                let lon =
                    l0 + (x * c.sin()).atan2(rho * p0.cos() * c.cos() - y * p0.sin() * c.sin());
                Some((
                    lat.to_degrees(),
                    (lon.to_degrees() + 540.0).rem_euclid(360.0) - 180.0,
                ))
            }
            Projection::Other(_) => None,
        }
    }

    /// The grid's own coordinates of a latitude and longitude (the inverse of [`Self::lat_lon`]).
    pub fn xy(&self, lat: f64, lon: f64) -> Option<(f64, f64)> {
        match self.projection {
            Projection::LatLon => Some((lon, lat)),
            Projection::AzimuthalEquidistant => {
                let (p0, l0) = (self.origin_lat.to_radians(), self.origin_lon.to_radians());
                let (p, l) = (lat.to_radians(), lon.to_radians());
                let cos_c = p0.sin() * p.sin() + p0.cos() * p.cos() * (l - l0).cos();
                let c = cos_c.clamp(-1.0, 1.0).acos();
                let k = if c.abs() < 1e-12 { 1.0 } else { c / c.sin() };
                Some((
                    EARTH_M * k * p.cos() * (l - l0).sin(),
                    EARTH_M * k * (p0.cos() * p.sin() - p0.sin() * p.cos() * (l - l0).cos()),
                ))
            }
            Projection::Other(_) => None,
        }
    }

    /// The native cell at grid coordinates `x`, `y` on level `k`, or `None` outside the grid.
    pub fn cell_at(&self, field: usize, x: f64, y: f64, k: usize) -> Option<CellReading> {
        let i = inside(&self.x, x)?;
        let j = inside(&self.y, y)?;
        let level = self.level(field, k)?;
        let v = level[j * self.x.len() + i];
        Some(CellReading {
            i,
            j,
            k,
            x: self.x[i],
            y: self.y[j],
            z: self.z[k],
            value: v.is_finite().then_some(v),
        })
    }

    /// The fraction of cells on level `k` of `field` that hold a value: how much of the level
    /// the radar(s) covered.
    pub fn coverage(&self, field: usize, k: usize) -> f32 {
        self.level(field, k).map_or(0.0, |l| {
            l.iter().filter(|v| v.is_finite()).count() as f32 / l.len().max(1) as f32
        })
    }
}

fn nearest(axis: &[f64], v: f64) -> usize {
    axis.iter()
        .enumerate()
        .min_by(|a, b| (a.1 - v).abs().total_cmp(&(b.1 - v).abs()))
        .map_or(0, |(i, _)| i)
}

/// The index of the cell whose centre is nearest `v`, if `v` is within half a cell of the axis.
fn inside(axis: &[f64], v: f64) -> Option<usize> {
    let n = axis.len();
    let half = (axis[n - 1] - axis[0]).abs() / (n - 1).max(1) as f64 / 2.0;
    let (lo, hi) = (axis[0].min(axis[n - 1]), axis[0].max(axis[n - 1]));
    (v >= lo - half && v <= hi + half).then(|| nearest(axis, v))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::netcdf::{texts, Attr, Data, NcFile, Var};

    /// A Py-ART-style grid: 3 levels (0, 1, 2 km) × 21 × 31 cells of 2 km about (35, −97),
    /// reflectivity = k·10 + i/10 − j/100, missing on the top level's west half.
    pub(crate) fn pyart_grid() -> Vec<u8> {
        let (nx, ny, nz) = (31usize, 21usize, 3usize);
        let mut f = NcFile {
            dims: vec![
                ("time".into(), 1),
                ("z".into(), nz),
                ("y".into(), ny),
                ("x".into(), nx),
            ],
            globals: texts(&[("Conventions", "PyART_GRID-1.1"), ("title", "test grid")]),
            vars: Vec::new(),
        };
        let axis = |n: usize, step: f64| -> Vec<f64> {
            (0..n)
                .map(|i| (i as f64 - (n - 1) as f64 / 2.0) * step)
                .collect()
        };
        f.vars.push(Var {
            name: "time".into(),
            dims: vec![0],
            attrs: texts(&[("units", "seconds since 2026-12-10T02:00:00Z")]),
            data: Data::Double(vec![300.0]),
        });
        for (name, d, vals) in [
            ("z", 1usize, (0..nz).map(|k| k as f64 * 1000.0).collect()),
            ("y", 2, axis(ny, 2000.0)),
            ("x", 3, axis(nx, 2000.0)),
        ] {
            f.vars.push(Var {
                name: name.into(),
                dims: vec![d],
                attrs: texts(&[("units", "m")]),
                data: Data::Double(vals),
            });
        }
        for (name, v) in [
            ("origin_latitude", 35.0),
            ("origin_longitude", -97.0),
            ("origin_altitude", 370.0),
        ] {
            f.vars.push(Var {
                name: name.into(),
                dims: vec![0],
                attrs: Vec::new(),
                data: Data::Double(vec![v]),
            });
        }
        f.vars.push(Var {
            name: "projection".into(),
            dims: vec![],
            attrs: texts(&[("proj", "pyart_aeqd")]),
            data: Data::Int(vec![0]),
        });
        let mut vals = Vec::new();
        for k in 0..nz {
            for j in 0..ny {
                for i in 0..nx {
                    vals.push(if k == 2 && i < nx / 2 {
                        f32::NAN
                    } else {
                        k as f32 * 10.0 + i as f32 / 10.0 - j as f32 / 100.0
                    });
                }
            }
        }
        let mut attrs = texts(&[("long_name", "Reflectivity"), ("units", "dBZ")]);
        attrs.push(("_FillValue".into(), Attr::Float(f32::NAN)));
        f.vars.push(Var {
            name: "reflectivity".into(),
            dims: vec![0, 1, 2, 3],
            attrs,
            data: Data::Float(vals),
        });
        f.to_bytes().unwrap()
    }

    #[test]
    fn a_pyart_grid_reads_its_axes_origin_time_and_cells() {
        let nc = Nc::open(pyart_grid()).unwrap();
        assert!(is_grid(&nc));
        let g = read(&nc).unwrap();
        assert_eq!(g.dims(), (31, 21, 3));
        assert_eq!(g.projection, Projection::AzimuthalEquidistant);
        assert_eq!((g.origin_lat, g.origin_lon), (35.0, -97.0));
        assert_eq!(g.origin_alt_m, Some(370.0));
        assert_eq!(g.time.to_rfc3339(), "2026-12-10T02:05:00+00:00");
        assert_eq!(g.fields.len(), 1);
        assert_eq!(g.fields[0].units, "dBZ");
        let c = g.cell_at(0, 4100.0, -2100.0, 1).unwrap();
        assert_eq!((c.i, c.j, c.k), (17, 9, 1));
        assert!((c.value.unwrap() - (10.0 + 1.7 - 0.09)).abs() < 1e-4);
        assert!(g.cell_at(0, 40_000.0, 0.0, 0).is_none());
        assert_eq!(g.cell_at(0, -20_000.0, 0.0, 2).unwrap().value, None);
        assert!((g.coverage(0, 2) - 16.0 / 31.0).abs() < 1e-6);
        assert_eq!(g.nearest_level(1400.0), 1);
    }

    #[test]
    fn azimuthal_equidistant_places_cells_and_inverts() {
        let nc = Nc::open(pyart_grid()).unwrap();
        let g = read(&nc).unwrap();
        let (lat, lon) = g.lat_lon(0.0, 111_195.0).unwrap();
        assert!(
            (lat - 36.0).abs() < 1e-3 && (lon + 97.0).abs() < 1e-9,
            "{lat} {lon}"
        );
        let (lat, lon) = g.lat_lon(30_000.0, -20_000.0).unwrap();
        let (x, y) = g.xy(lat, lon).unwrap();
        assert!(
            (x - 30_000.0).abs() < 0.01 && (y + 20_000.0).abs() < 0.01,
            "{x} {y}"
        );
    }
}
