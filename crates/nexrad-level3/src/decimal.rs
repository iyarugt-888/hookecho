//! Plain decimals, such as `-12.5`, read and written without the standard library's float
//! conversions. Those handle every number there is, exactly, and bring 20 KB of tables and code to
//! a browser page that only has a few short ones.

/// The number `s` spells: an optional sign, digits and an optional fraction. `None` for anything
/// else, exponents, `inf` and `nan` included. The same value as `str::parse` for up to 15 digits.
pub fn parse(s: &str) -> Option<f32> {
    let (negative, digits) = match s.as_bytes() {
        [b'-', rest @ ..] => (true, rest),
        [b'+', rest @ ..] => (false, rest),
        all => (false, all),
    };
    let (mut whole, mut places, mut seen, mut point) = (0u64, 0i32, 0, false);
    for &c in digits {
        match c {
            b'0'..=b'9' => {
                whole = whole.checked_mul(10)?.checked_add(u64::from(c - b'0'))?;
                seen += 1;
                places += i32::from(point);
            }
            b'.' if !point => point = true,
            _ => return None,
        }
    }
    // Both sides are exact in an f64, so this one division is the only rounding.
    let size = (seen > 0).then(|| whole as f64 / (0..places).fold(1.0, |p, _| p * 10.0))?;
    Some(if negative { -size } else { size } as f32)
}

/// `v` with `places` decimals, as `format!("{v:.places$}")` writes it.
pub fn fixed(v: f64, places: usize) -> String {
    let scale = 10u64.pow(places as u32);
    let (size, by) = (v.abs(), scale as f64);
    let scaled = size * by;
    let mut n = scaled.round_ties_even() as u64;
    // A half may only look like one: the product was rounded, and this is what that left out.
    let left_out = size.mul_add(by, -scaled);
    if scaled.fract() == 0.5 && left_out != 0.0 {
        n = scaled as u64 + u64::from(left_out > 0.0);
    }
    let sign = if v.is_sign_negative() { "-" } else { "" };
    if places == 0 {
        return format!("{sign}{n}");
    }
    format!("{sign}{}.{:0places$}", n / scale, n % scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_the_standard_library_reads() {
        for places in 0..=4 {
            for n in 0..200_000u32 {
                let s = format!("{:.places$}", f64::from(n) / 10f64.powi(places as i32));
                assert_eq!(parse(&s), s.parse().ok(), "{s}");
            }
        }
        for s in [
            "",
            "-",
            ".",
            "+7",
            "-0",
            "-3.25",
            ".5",
            "5.",
            "1.2.3",
            "12a",
            "123456789.125",
            "0.000001",
        ] {
            assert_eq!(parse(s), s.parse().ok(), "{s}");
        }
    }

    #[test]
    fn writes_what_the_standard_library_writes() {
        for n in -200_000..200_000 {
            let v = f64::from(n) * 0.000_917;
            assert_eq!(fixed(v, 4), format!("{v:.4}"));
            assert_eq!(fixed(v, 0), format!("{v:.0}"));
        }
        for v in [0.5, 1.5, 2.5, -0.5, -0.0, 0.00005, 359.9999, 35.3331] {
            assert_eq!(fixed(v, 4), format!("{v:.4}"), "{v}");
            assert_eq!(fixed(v, 0), format!("{v:.0}"), "{v}");
        }
    }
}
