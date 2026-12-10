//! Just enough of the tar format to read radar volumes shipped as `.tar` or `.tar.gz` (how NCEI
//! and many campaign archives deliver them): POSIX ustar headers, GNU long names (`L`) and pax
//! `path` records (`x`), regular files only. Every header's checksum and every size is checked
//! against the archive, and a member is refused rather than copied past the caller's cap.

use std::io::Read;

/// One regular file in the archive.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// The path inside the archive, as written (`/`-separated).
    pub name: String,
    /// Byte offset of the file's data in the (uncompressed) archive.
    offset: usize,
    pub size: u64,
}

/// Is this the start of a ustar archive (the `ustar` magic at byte 257)?
pub fn is_tar(head: &[u8]) -> bool {
    head.get(257..262) == Some(b"ustar")
}

/// Is this a gzip stream whose content starts as a tar archive?
pub fn is_tar_gz(head: &[u8]) -> bool {
    if !head.starts_with(&[0x1f, 0x8b]) {
        return false;
    }
    let mut out = Vec::with_capacity(512);
    let _ = flate2::read::MultiGzDecoder::new(head)
        .take(512)
        .read_to_end(&mut out);
    is_tar(&out)
}

/// Inflate a `.tar.gz`, refusing more than `max` bytes of tar.
pub fn gunzip(bytes: &[u8], max: u64) -> anyhow::Result<Vec<u8>> {
    let mut out = Vec::new();
    flate2::read::MultiGzDecoder::new(bytes)
        .take(max + 1)
        .read_to_end(&mut out)
        .map_err(|e| anyhow::anyhow!("gzip: {e}"))?;
    anyhow::ensure!(
        out.len() as u64 <= max,
        "the archive inflates past {} MB",
        max / (1024 * 1024)
    );
    Ok(out)
}

fn text(b: &[u8]) -> String {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).into_owned()
}

/// A numeric header field: octal text, or GNU base-256 when the top bit is set.
fn number(b: &[u8]) -> anyhow::Result<u64> {
    if b.first().is_some_and(|c| c & 0x80 != 0) {
        let mut v: u64 = u64::from(b[0] & 0x7f);
        for &c in &b[1..] {
            v = v
                .checked_mul(256)
                .and_then(|v| v.checked_add(u64::from(c)))
                .ok_or_else(|| anyhow::anyhow!("a size too large to be real"))?;
        }
        return Ok(v);
    }
    let t = text(b);
    let t = t.trim_matches([' ', '\0']);
    if t.is_empty() {
        return Ok(0);
    }
    u64::from_str_radix(t, 8).map_err(|_| anyhow::anyhow!("a header number {t:?} is not octal"))
}

/// Every regular file in the archive, in archive order.
pub fn entries(tar: &[u8]) -> anyhow::Result<Vec<Entry>> {
    let mut out = Vec::new();
    let mut at = 0usize;
    let mut long_name: Option<String> = None;
    while at + 512 <= tar.len() {
        let h = &tar[at..at + 512];
        if h.iter().all(|&c| c == 0) {
            break;
        }
        let want = number(&h[148..156])?;
        let sum: u64 = h
            .iter()
            .enumerate()
            .map(|(i, &c)| {
                if (148..156).contains(&i) {
                    32
                } else {
                    u64::from(c)
                }
            })
            .sum();
        anyhow::ensure!(sum == want, "byte {at}: a tar header fails its checksum");
        let size = number(&h[124..136])?;
        let data = at + 512;
        let end = data
            .checked_add(usize::try_from(size)?)
            .filter(|&e| e <= tar.len())
            .ok_or_else(|| {
                anyhow::anyhow!("byte {at}: a member of {size} bytes runs past the end — the archive is cut short")
            })?;
        let kind = h[156];
        let mut name = text(&h[0..100]);
        if is_tar(h) {
            let prefix = text(&h[345..500]);
            if !prefix.is_empty() {
                name = format!("{prefix}/{name}");
            }
        }
        match kind {
            b'L' => long_name = Some(text(&tar[data..end])),
            b'x' => {
                // pax records: "<len> key=value\n"…; only `path` matters here.
                let recs = String::from_utf8_lossy(&tar[data..end]).into_owned();
                for r in recs.lines() {
                    if let Some(p) = r
                        .split_once(' ')
                        .and_then(|(_, kv)| kv.strip_prefix("path="))
                    {
                        long_name = Some(p.to_string());
                    }
                }
            }
            b'0' | 0 | b'7' => {
                out.push(Entry {
                    name: long_name.take().unwrap_or(name),
                    offset: data,
                    size,
                });
            }
            _ => long_name = None,
        }
        at = data + (usize::try_from(size)?).next_multiple_of(512);
    }
    Ok(out)
}

/// A member's bytes, refused when larger than `max`.
pub fn read(tar: &[u8], e: &Entry, max: u64) -> anyhow::Result<Vec<u8>> {
    anyhow::ensure!(
        e.size <= max,
        "{} is {} MB, over the {} MB limit",
        e.name,
        e.size / (1024 * 1024),
        max / (1024 * 1024)
    );
    tar.get(e.offset..e.offset + e.size as usize)
        .map(<[u8]>::to_vec)
        .ok_or_else(|| anyhow::anyhow!("{} runs past the end of the archive", e.name))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Write;

    fn header(name: &str, size: usize, kind: u8, ustar: bool) -> [u8; 512] {
        let mut h = [0u8; 512];
        h[..name.len().min(100)].copy_from_slice(&name.as_bytes()[..name.len().min(100)]);
        h[100..108].copy_from_slice(b"0000644\0");
        h[124..136].copy_from_slice(format!("{size:011o}\0").as_bytes());
        h[136..148].copy_from_slice(b"00000000000\0");
        h[156] = kind;
        if ustar {
            h[257..263].copy_from_slice(b"ustar\0");
            h[263..265].copy_from_slice(b"00");
        }
        h[148..156].copy_from_slice(b"        ");
        let sum: u32 = h.iter().map(|&c| u32::from(c)).sum();
        h[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        h
    }

    /// A tar of `(name, bytes)` files, with a directory and a GNU long name.
    pub(crate) fn tar(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = header("data/", 0, b'5', true).to_vec();
        for (name, b) in files {
            if name.len() > 100 {
                let long = format!("{name}\0");
                out.extend(header("././@LongLink", long.len(), b'L', true));
                out.extend(long.as_bytes());
                out.resize(out.len().next_multiple_of(512), 0);
            }
            out.extend(header(name, b.len(), b'0', true));
            out.extend(*b);
            out.resize(out.len().next_multiple_of(512), 0);
        }
        out.extend([0u8; 1024]);
        out
    }

    #[test]
    fn files_long_names_and_gzip_wrapping_read_back() {
        let long = format!("data/{}/KTLX20261210_020320_V06", "x".repeat(120));
        let t = tar(&[("data/a.bin", b"hello"), (&long, &[7u8; 1300])]);
        assert!(is_tar(&t));
        let e = entries(&t).unwrap();
        assert_eq!(e.len(), 2);
        assert_eq!(read(&t, &e[0], 10).unwrap(), b"hello");
        assert_eq!(e[1].name, long);
        assert_eq!(read(&t, &e[1], 2000).unwrap(), vec![7u8; 1300]);
        assert!(read(&t, &e[1], 1000).is_err());

        let mut z = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        z.write_all(&t).unwrap();
        let gz = z.finish().unwrap();
        assert!(is_tar_gz(&gz[..gz.len().min(4096)]));
        assert_eq!(gunzip(&gz, 1 << 20).unwrap(), t);
        assert!(gunzip(&gz, 1000).is_err());
    }

    #[test]
    fn a_cut_or_corrupt_archive_says_so() {
        let t = tar(&[("a.bin", &[1u8; 2000])]);
        let e = entries(&t[..1500]).unwrap_err().to_string();
        assert!(e.contains("cut short"), "{e}");
        let mut bad = t.clone();
        bad[512 + 3] ^= 0x20;
        assert!(entries(&bad).unwrap_err().to_string().contains("checksum"));
        let mut plain = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        plain.write_all(b"AR2V0006.").unwrap();
        assert!(!is_tar_gz(&plain.finish().unwrap()));
    }
}
