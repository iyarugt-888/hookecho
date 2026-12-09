//! Reading NetCDF files of either container: the classic format (`CDF\x01`, `CDF\x02`, as
//! [`crate::netcdf`] and [`crate::cfradial`] write and as most CF/Radial 1 archives are) and
//! NetCDF-4, which is HDF5 underneath and is read through [`hdf5lite`].
//!
//! [`Nc`] offers what a CF reader asks of a file — global and variable attributes, a variable's
//! shape, its values as unpacked `f64` (fill → `NaN`, then `scale_factor`/`add_offset`) and a
//! `char` array's strings — and nothing more: no writing, no groups in the classic container
//! (it has none), no 64-bit-data CDF-5.

use hdf5lite::Value;
use std::collections::HashMap;

/// An open NetCDF file of either container.
pub enum Nc {
    Hdf(hdf5lite::File),
    Classic(Classic),
}

/// The HDF5 signature at one of the offsets a user block may push it to.
pub fn is_hdf5(head: &[u8]) -> bool {
    const MAGIC: &[u8] = b"\x89HDF\r\n\x1a\n";
    [0usize, 512, 1024, 2048]
        .iter()
        .any(|&o| head.get(o..o + MAGIC.len()) == Some(MAGIC))
}

/// The classic-format signature (`CDF\x01` or the 64-bit-offset `CDF\x02`).
pub fn is_classic(head: &[u8]) -> bool {
    head.starts_with(b"CDF\x01") || head.starts_with(b"CDF\x02")
}

impl Nc {
    pub fn open(bytes: Vec<u8>) -> anyhow::Result<Nc> {
        if is_classic(&bytes) {
            Ok(Nc::Classic(Classic::parse(bytes)?))
        } else if is_hdf5(&bytes) {
            Ok(Nc::Hdf(
                hdf5lite::File::open(bytes).map_err(|e| anyhow::anyhow!("{e}"))?,
            ))
        } else {
            anyhow::bail!("not a NetCDF file")
        }
    }

    /// Which container: "NetCDF-4 (HDF5)" or "NetCDF classic".
    pub fn container(&self) -> &'static str {
        match self {
            Nc::Hdf(_) => "NetCDF-4 (HDF5)",
            Nc::Classic(c) if c.offset64 => "NetCDF classic (64-bit offset)",
            Nc::Classic(_) => "NetCDF classic",
        }
    }

    /// Global attributes: in file order for classic, by name for HDF5 (which keeps no order).
    pub fn globals(&self) -> Vec<(String, Value)> {
        match self {
            Nc::Hdf(f) => sorted(f.attributes("").unwrap_or_default()),
            Nc::Classic(c) => c.globals.clone(),
        }
    }

    pub fn global(&self, name: &str) -> Option<Value> {
        self.globals()
            .into_iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v)
    }

    /// A global attribute as text, numbers rendered.
    pub fn global_text(&self, name: &str) -> Option<String> {
        self.global(name).map(|v| text(&v))
    }

    pub fn has(&self, var: &str) -> bool {
        self.shape(var).is_some()
    }

    /// Variable names: file order for classic, sorted for HDF5. `prefix` is a group path
    /// (`"sweep_0001/"`) or `""`.
    pub fn variables(&self, group: &str) -> Vec<String> {
        match self {
            Nc::Hdf(f) => {
                let names = if group.is_empty() {
                    f.names().into_iter().map(str::to_string).collect()
                } else {
                    f.children(group.trim_end_matches('/')).unwrap_or_default()
                };
                names
                    .into_iter()
                    .filter(|n| f.dataset(&format!("{group}{n}")).is_ok())
                    .collect()
            }
            Nc::Classic(c) if group.is_empty() => c.vars.iter().map(|v| v.name.clone()).collect(),
            Nc::Classic(_) => Vec::new(),
        }
    }

    /// A variable's dimension lengths (the record dimension at its current length).
    pub fn shape(&self, var: &str) -> Option<Vec<usize>> {
        match self {
            Nc::Hdf(f) => f
                .dataset(var)
                .ok()
                .map(|d| d.dims.iter().map(|&n| n as usize).collect()),
            Nc::Classic(c) => c.var(var).map(|v| c.shape(v)),
        }
    }

    pub fn attrs(&self, var: &str) -> HashMap<String, Value> {
        match self {
            Nc::Hdf(f) => f.attributes(var).unwrap_or_default(),
            Nc::Classic(c) => c
                .var(var)
                .map(|v| v.attrs.iter().cloned().collect())
                .unwrap_or_default(),
        }
    }

    /// A variable's values unpacked: fill (or `missing_value`) → `NaN`, then scale and offset.
    pub fn f64s(&self, var: &str) -> anyhow::Result<Vec<f64>> {
        match self {
            Nc::Hdf(f) => {
                let mut v = f.read_f64(var).map_err(|e| anyhow::anyhow!("{var}: {e}"))?;
                // hdf5lite honours `_FillValue`; CF also allows `missing_value`.
                if let Some(Value::Num(m)) =
                    f.attributes(var).unwrap_or_default().get("missing_value")
                {
                    let ds = f.dataset(var).map_err(|e| anyhow::anyhow!("{e}"))?;
                    let packed = m * ds.scale_factor.unwrap_or(1.0) + ds.add_offset.unwrap_or(0.0);
                    for x in &mut v {
                        if *x == packed {
                            *x = f64::NAN;
                        }
                    }
                }
                Ok(v)
            }
            Nc::Classic(c) => c.f64s(var),
        }
    }

    /// A `char` variable as strings, one per row of its last dimension.
    pub fn strings(&self, var: &str) -> anyhow::Result<Vec<String>> {
        match self {
            Nc::Hdf(f) => f
                .read_strings(var)
                .map_err(|e| anyhow::anyhow!("{var}: {e}")),
            Nc::Classic(c) => c.strings(var),
        }
    }
}

fn sorted(m: HashMap<String, Value>) -> Vec<(String, Value)> {
    let mut v: Vec<_> = m.into_iter().collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

/// An attribute as text.
pub fn text(v: &Value) -> String {
    match v {
        Value::Str(s) => s.clone(),
        Value::Num(n) => {
            if n.fract() == 0.0 && n.abs() < 1e15 {
                format!("{}", *n as i64)
            } else {
                format!("{n}")
            }
        }
    }
}

/// A variable in a classic file.
#[derive(Debug, Clone)]
struct ClassicVar {
    name: String,
    dims: Vec<usize>,
    attrs: Vec<(String, Value)>,
    kind: u32,
    vsize: usize,
    begin: usize,
}

/// A parsed classic-format file: the header, and the bytes its offsets point into.
pub struct Classic {
    bytes: Vec<u8>,
    offset64: bool,
    numrecs: usize,
    dims: Vec<(String, usize)>,
    globals: Vec<(String, Value)>,
    vars: Vec<ClassicVar>,
    /// Bytes of one record across every record variable.
    recsize: usize,
}

/// Bytes per element of each classic type (1 byte, 2 char, 3 short, 4 int, 5 float, 6 double).
fn type_size(kind: u32) -> Option<usize> {
    [0, 1, 1, 2, 4, 4, 8]
        .get(kind as usize)
        .copied()
        .filter(|&n| n > 0)
}

struct Cur<'a> {
    b: &'a [u8],
    at: usize,
}

impl Cur<'_> {
    fn take(&mut self, n: usize) -> anyhow::Result<&[u8]> {
        let end = self
            .at
            .checked_add(n)
            .filter(|&e| e <= self.b.len())
            .ok_or_else(|| anyhow::anyhow!("NetCDF header truncated at byte {}", self.at))?;
        let s = &self.b[self.at..end];
        self.at = end;
        Ok(s)
    }
    fn u32(&mut self) -> anyhow::Result<u32> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into()?))
    }
    fn u64(&mut self) -> anyhow::Result<u64> {
        Ok(u64::from_be_bytes(self.take(8)?.try_into()?))
    }
    fn count(&mut self) -> anyhow::Result<usize> {
        let n = self.u32()? as usize;
        // Every listed thing takes at least four header bytes; a count beyond that is garbage.
        if n > self.b.len() / 4 {
            anyhow::bail!("NetCDF header count {n} is larger than the file");
        }
        Ok(n)
    }
    fn name(&mut self) -> anyhow::Result<String> {
        let n = self.count()?;
        let s = String::from_utf8_lossy(self.take(n)?).to_string();
        self.take(n.next_multiple_of(4) - n)?;
        Ok(s)
    }
    fn attrs(&mut self) -> anyhow::Result<Vec<(String, Value)>> {
        let (tag, n) = (self.u32()?, self.count()?);
        if !(tag == 0x0C || (tag == 0 && n == 0)) {
            anyhow::bail!("NetCDF attribute list tag {tag:#x}");
        }
        (0..n)
            .map(|_| {
                let name = self.name()?;
                let (kind, count) = (self.u32()?, self.count()?);
                let size = type_size(kind)
                    .ok_or_else(|| anyhow::anyhow!("attribute {name}: type {kind}"))?
                    * count;
                let raw = self.take(size)?.to_vec();
                self.take(size.next_multiple_of(4) - size)?;
                let value = if kind == 2 {
                    Value::Str(
                        String::from_utf8_lossy(&raw)
                            .trim_end_matches('\0')
                            .to_string(),
                    )
                } else if count == 0 {
                    Value::Str(String::new())
                } else {
                    // Arrays are rare in attributes a reader acts on; the first element stands.
                    Value::Num(element(kind, &raw[..type_size(kind).unwrap_or(1)]))
                };
                Ok((name, value))
            })
            .collect()
    }
}

/// One big-endian element of a classic type as `f64`.
fn element(kind: u32, b: &[u8]) -> f64 {
    match kind {
        1 => b[0] as i8 as f64,
        2 => b[0] as f64,
        3 => i16::from_be_bytes([b[0], b[1]]) as f64,
        4 => i32::from_be_bytes([b[0], b[1], b[2], b[3]]) as f64,
        5 => f32::from_be_bytes([b[0], b[1], b[2], b[3]]) as f64,
        _ => f64::from_be_bytes(b[..8].try_into().unwrap_or([0; 8])),
    }
}

impl Classic {
    pub fn parse(bytes: Vec<u8>) -> anyhow::Result<Classic> {
        let offset64 = match bytes.get(..4) {
            Some(b"CDF\x01") => false,
            Some(b"CDF\x02") => true,
            _ => anyhow::bail!("not a NetCDF classic file"),
        };
        let mut c = Cur { b: &bytes, at: 4 };
        let numrecs = match c.u32()? {
            // Streaming: the count was never written; it is worked out from the file length.
            u32::MAX => usize::MAX,
            n => n as usize,
        };
        let (tag, nd) = (c.u32()?, c.count()?);
        if !(tag == 0x0A || (tag == 0 && nd == 0)) {
            anyhow::bail!("NetCDF dimension list tag {tag:#x}");
        }
        let dims = (0..nd)
            .map(|_| Ok((c.name()?, c.u32()? as usize)))
            .collect::<anyhow::Result<Vec<_>>>()?;
        let globals = c.attrs()?;
        let (tag, nv) = (c.u32()?, c.count()?);
        if !(tag == 0x0B || (tag == 0 && nv == 0)) {
            anyhow::bail!("NetCDF variable list tag {tag:#x}");
        }
        let mut vars = Vec::with_capacity(nv);
        for _ in 0..nv {
            let name = c.name()?;
            let n = c.count()?;
            let vdims = (0..n)
                .map(|_| {
                    let d = c.u32()? as usize;
                    if d >= dims.len() {
                        anyhow::bail!("{name}: dimension id {d} of {}", dims.len());
                    }
                    Ok(d)
                })
                .collect::<anyhow::Result<Vec<_>>>()?;
            let attrs = c.attrs()?;
            let kind = c.u32()?;
            type_size(kind).ok_or_else(|| anyhow::anyhow!("{name}: type {kind}"))?;
            let vsize = c.u32()? as usize;
            let begin = if offset64 {
                c.u64()? as usize
            } else {
                c.u32()? as usize
            };
            vars.push(ClassicVar {
                name,
                dims: vdims,
                attrs,
                kind,
                vsize,
                begin,
            });
        }
        let mut f = Classic {
            bytes,
            offset64,
            numrecs,
            dims,
            globals,
            vars,
            recsize: 0,
        };
        let record: Vec<usize> = (0..f.vars.len())
            .filter(|&i| f.is_record(&f.vars[i]))
            .collect();
        f.recsize = match record.as_slice() {
            // One record variable is stored without padding between records.
            [only] => f.unpadded_record(&f.vars[*only]),
            many => many.iter().map(|&i| f.vars[i].vsize).sum(),
        };
        if f.numrecs == usize::MAX {
            let start = record.iter().map(|&i| f.vars[i].begin).min().unwrap_or(0);
            f.numrecs = f
                .bytes
                .len()
                .saturating_sub(start)
                .checked_div(f.recsize)
                .unwrap_or(0);
        }
        Ok(f)
    }

    fn var(&self, name: &str) -> Option<&ClassicVar> {
        self.vars.iter().find(|v| v.name == name)
    }

    fn is_record(&self, v: &ClassicVar) -> bool {
        v.dims.first().is_some_and(|&d| self.dims[d].1 == 0)
    }

    fn unpadded_record(&self, v: &ClassicVar) -> usize {
        v.dims[1..]
            .iter()
            .map(|&d| self.dims[d].1)
            .product::<usize>()
            * type_size(v.kind).unwrap_or(1)
    }

    fn shape(&self, v: &ClassicVar) -> Vec<usize> {
        v.dims
            .iter()
            .map(|&d| match self.dims[d].1 {
                0 => self.numrecs,
                n => n,
            })
            .collect()
    }

    /// A variable's raw big-endian bytes, records gathered into one run.
    fn raw(&self, v: &ClassicVar) -> anyhow::Result<Vec<u8>> {
        let size = type_size(v.kind).unwrap_or(1);
        let slice = |start: usize, len: usize| {
            self.bytes
                .get(start..start.saturating_add(len))
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "{}: data at byte {start}+{len} is past the end of the file ({} bytes)",
                        v.name,
                        self.bytes.len()
                    )
                })
        };
        if self.is_record(v) {
            let per = self.unpadded_record(v);
            let mut out = Vec::with_capacity(per * self.numrecs);
            for r in 0..self.numrecs {
                out.extend_from_slice(slice(v.begin + r * self.recsize, per)?);
            }
            Ok(out)
        } else {
            let n = self.shape(v).iter().product::<usize>() * size;
            Ok(slice(v.begin, n)?.to_vec())
        }
    }

    fn f64s(&self, name: &str) -> anyhow::Result<Vec<f64>> {
        let v = self
            .var(name)
            .ok_or_else(|| anyhow::anyhow!("no variable {name}"))?;
        let size = type_size(v.kind).unwrap_or(1);
        let raw = self.raw(v)?;
        let attr = |k: &str| {
            v.attrs
                .iter()
                .find(|(n, _)| n == k)
                .and_then(|(_, x)| x.as_f64())
        };
        let (fill, missing) = (attr("_FillValue"), attr("missing_value"));
        let (scale, offset) = (attr("scale_factor"), attr("add_offset"));
        Ok(raw
            .chunks_exact(size)
            .map(|b| {
                let x = element(v.kind, b);
                if Some(x) == fill || Some(x) == missing {
                    f64::NAN
                } else {
                    x * scale.unwrap_or(1.0) + offset.unwrap_or(0.0)
                }
            })
            .collect())
    }

    fn strings(&self, name: &str) -> anyhow::Result<Vec<String>> {
        let v = self
            .var(name)
            .ok_or_else(|| anyhow::anyhow!("no variable {name}"))?;
        if v.kind != 2 {
            anyhow::bail!("{name} is not text");
        }
        let width = self.shape(v).last().copied().unwrap_or(1).max(1);
        Ok(self
            .raw(v)?
            .chunks(width)
            .map(|c| {
                String::from_utf8_lossy(c)
                    .trim_end_matches(['\0', ' '])
                    .to_string()
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::netcdf::{texts, Attr, Data, NcFile, Var};

    fn file() -> Vec<u8> {
        NcFile {
            dims: vec![("time".into(), 3), ("range".into(), 2), ("n".into(), 4)],
            globals: texts(&[("Conventions", "CF/Radial")]),
            vars: vec![
                Var {
                    name: "time".into(),
                    dims: vec![0],
                    attrs: texts(&[("units", "seconds since 2024-05-06T22:10:00Z")]),
                    data: Data::Double(vec![0.0, 1.5, 3.0]),
                },
                Var {
                    name: "DBZ".into(),
                    dims: vec![0, 1],
                    attrs: vec![
                        ("scale_factor".into(), Attr::Float(0.5)),
                        ("add_offset".into(), Attr::Float(10.0)),
                        ("_FillValue".into(), Attr::Byte(-128)),
                    ],
                    data: Data::Byte(vec![0, 2, -128, 4, 6, 8]),
                },
                Var {
                    name: "mode".into(),
                    dims: vec![2],
                    attrs: Vec::new(),
                    data: Data::Char(b"ppi\0".to_vec()),
                },
            ],
        }
        .to_bytes()
        .unwrap()
    }

    #[test]
    fn the_classic_reader_reads_what_the_writer_wrote() {
        let nc = Nc::open(file()).unwrap();
        assert_eq!(nc.container(), "NetCDF classic");
        assert_eq!(nc.global_text("Conventions").as_deref(), Some("CF/Radial"));
        assert_eq!(nc.shape("DBZ"), Some(vec![3, 2]));
        assert_eq!(nc.f64s("time").unwrap(), vec![0.0, 1.5, 3.0]);
        let dbz = nc.f64s("DBZ").unwrap();
        assert_eq!(dbz[..2], [10.0, 11.0]);
        assert!(dbz[2].is_nan(), "the fill byte is missing, not a value");
        assert_eq!(nc.strings("mode").unwrap(), vec!["ppi"]);
        assert_eq!(nc.variables(""), vec!["time", "DBZ", "mode"]);
    }

    #[test]
    fn a_truncated_or_garbage_classic_file_is_an_error_not_a_panic() {
        let b = file();
        for cut in [3, 8, 20, 60, b.len() - 3] {
            let r =
                Nc::open(b[..cut].to_vec()).and_then(|nc| nc.f64s("DBZ").and(nc.strings("mode")));
            assert!(r.is_err(), "cut at {cut}");
        }
        let mut junk = b"CDF\x01".to_vec();
        junk.extend([0xff; 64]);
        assert!(Nc::open(junk).is_err());
    }
}
