//! ECMA-376 ST_UniversalMeasure. Only union types that permit a qualified
//! length use these conversions. Bare numbers are in the caller's own units.
const EMU_PER_PT: f64 = 12_700.;

fn decimal(raw: &str) -> Option<f64> {
    let magnitude = raw.strip_prefix('-').unwrap_or(raw);
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let valid = match magnitude.split_once('.') {
        Some((whole, fraction)) => digits(whole) && digits(fraction),
        None => digits(magnitude),
    };
    valid
        .then(|| raw.parse::<f64>().ok())
        .flatten()
        .filter(|v| v.is_finite())
}

fn length(raw: &str, emu_per_unit: f64, min: i64, max: i64) -> Option<i64> {
    let value = raw.trim();
    if let Ok(n) = value.parse::<i64>() {
        return (min..=max).contains(&n).then_some(n);
    }
    let (amount, suffix) = value.split_at_checked(value.len().checked_sub(2)?)?;
    if min == 0 && amount.starts_with('-') {
        return None;
    }
    let factor = match suffix {
        "mm" => 36_000.,
        "cm" => 360_000.,
        "in" => 914_400.,
        "pt" => EMU_PER_PT,
        "pc" | "pi" => 12. * EMU_PER_PT,
        _ => return None,
    };
    let n = (decimal(amount)? * factor / emu_per_unit).round();
    (min as f64..=max as f64).contains(&n).then_some(n as i64)
}

pub fn signed_twips(value: &str) -> Option<i32> {
    length(value, EMU_PER_PT / 20., i32::MIN.into(), i32::MAX.into()).map(|v| v as i32)
}

pub fn twips(value: &str) -> Option<u32> {
    length(value, EMU_PER_PT / 20., 0, u32::MAX.into()).map(|v| v as u32)
}

pub fn half_points(value: &str) -> Option<u32> {
    length(value, EMU_PER_PT / 2., 0, u32::MAX.into()).map(|v| v as u32)
}

pub fn coordinate(value: &str) -> Option<f64> {
    length(value, 1., -27_273_042_329_600, 27_273_042_316_900).map(|v| v as f64)
}

pub fn coordinate32(value: &str) -> Option<f64> {
    length(value, 1., i32::MIN.into(), i32::MAX.into()).map(|v| v as f64)
}

/// ST_TblWidth uses a different integer unit from DrawingML.
pub fn table_percent(value: &str) -> Option<u32> {
    let value = value.trim();
    let Some(raw) = value.strip_suffix('%') else {
        return value.parse().ok();
    };
    let n = decimal(raw)? * 50.;
    (0.0..=f64::from(u32::MAX))
        .contains(&n)
        .then(|| n.round() as u32)
}

/// DrawingML percentages, in thousandths of one percent.
pub fn percent_units(value: &str) -> Option<i32> {
    let value = value.trim();
    let Some(raw) = value.strip_suffix('%') else {
        return value.parse().ok();
    };
    let n = (decimal(raw)? * 1000.).round();
    (i32::MIN as f64..=i32::MAX as f64)
        .contains(&n)
        .then_some(n as i32)
}

pub fn percentage(value: &str) -> Option<f64> {
    percent_units(value).map(|n| f64::from(n) / 100_000.)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_respect_the_declared_context_and_lexical_space() {
        for value in ["25.4mm", "2.54cm", "1in", "72pt", "6pc", "6pi"] {
            assert_eq!(twips(value), Some(1440));
            assert_eq!(half_points(value), Some(144));
            assert_eq!(coordinate(value), Some(914400.));
            assert_eq!(coordinate32(value), Some(914400.));
        }
        assert_eq!(twips("1"), Some(1));
        assert_eq!(half_points("1"), Some(1));
        assert_eq!(coordinate("1"), Some(1.));
        assert_eq!(signed_twips("-0.025pt"), Some(-1));
        assert_eq!(twips("0.024pt"), Some(0));
        assert_eq!(half_points("10.25pt"), Some(21));
        assert_eq!(twips("-0.001mm"), None);
        for bad in [
            "", "0.5", "mm", ".1cm", "1.in", "1.2.3in", "2 px", "3PT", "+1pt", "1e2mm", "0%",
            "NaN", "-inf", "1寸", "📏", "2.54CM",
        ] {
            assert_eq!(coordinate(bad), None, "{bad}");
        }
    }

    #[test]
    fn measures_reject_overflow_instead_of_saturating() {
        for (start, end, parse) in [
            (
                -27_273_042_329_600i64,
                27_273_042_316_900i64,
                coordinate as fn(&str) -> Option<f64>,
            ),
            (i32::MIN.into(), i32::MAX.into(), coordinate32),
        ] {
            for n in [start - 1, start, start + 1, end - 1, end, end + 1] {
                assert_eq!(
                    parse(&n.to_string()),
                    (start..=end).contains(&n).then_some(n as f64)
                );
            }
        }
        assert_eq!(coordinate32("-169094pt"), None);
        assert_eq!(twips("4294967295"), Some(u32::MAX));
        assert_eq!(twips("4294967296"), None);
        assert_eq!(signed_twips("107374182.4pt"), None);
        assert_eq!(signed_twips("-107374182.4pt"), Some(i32::MIN));
        assert_eq!(percentage("12.5%"), percentage("12500"));
        assert_eq!(percent_units("-0.0005%"), Some(-1));
        assert_eq!(percent_units("2147483.648%"), None);
        assert_eq!(percent_units("5cm"), None);
        assert_eq!(percent_units("1e3%"), None);
    }
}
