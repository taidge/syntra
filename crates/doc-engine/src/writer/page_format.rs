//! Numeric pictures for Word page counters and calculated fields.
use super::*;

/// Word settings govern field syntax independently of the machine doing
/// pagination. A list separator is never a thousands separator by itself.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldSymbols {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decimal: Option<char>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub list: Option<char>,
}

impl FieldSymbols {
    pub(super) fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub fn radix(self) -> char {
        self.decimal.unwrap_or('.')
    }

    /// Bind missing settings before parsing any field. An explicit separator
    /// wins even when the other regional separator would collide with it.
    pub fn with_defaults(self, defaults: Self) -> Result<Self, &'static str> {
        self.validate()?;
        defaults.validate()?;
        let decimal = self
            .decimal
            .or(defaults.decimal)
            .map(|c| if self.list == Some(c) { '.' } else { c });
        let list = self
            .list
            .or(defaults.list)
            .map(|c| if decimal == Some(c) { ';' } else { c });
        Ok(Self { decimal, list })
    }

    pub fn validate(self) -> Result<(), &'static str> {
        if !matches!(self.radix(), '.' | ',' | '٫') {
            return Err("Unsupported field decimal symbol");
        }
        if let Some(list) = self.list
            && (list == self.radix() || !matches!(list, ',' | ';' | '،' | '؛' | '|'))
        {
            return Err("Invalid or unsupported field list separator");
        }
        Ok(())
    }

    pub(super) fn argument(self, c: char) -> bool {
        c != self.radix() && self.list.map_or(matches!(c, ',' | ';'), |list| list == c)
    }

    pub(super) fn grouping(self, c: char) -> bool {
        matches!(c, '.' | ',' | '٬' | '\u{a0}' | '\u{202f}') && c != self.radix()
    }

    /// Require groups of three. Joining arbitrary text here would let a
    /// malformed operand silently change an IF branch.
    pub fn parse(self, text: &str) -> Option<f64> {
        let text = text.trim();
        if self.radix() == '.' && text.is_ascii() && !text.contains(',') {
            return text.parse::<f64>().ok().filter(|n| n.is_finite());
        }
        let (whole, fraction) = text
            .split_once(self.radix())
            .map_or((text, None), |(a, b)| (a, Some(b)));
        let integer = whole.strip_prefix(['-', '+']).unwrap_or(whole);
        let mut normalized = String::new();
        if whole.starts_with('-') {
            normalized.push('-');
        }
        if let Some(group) = integer.chars().find(|&c| self.grouping(c)) {
            for (i, part) in integer.split(group).enumerate() {
                if !(if i == 0 { 1..=3 } else { 3..=3 }).contains(&part.len())
                    || !part.bytes().all(|c| c.is_ascii_digit())
                {
                    return None;
                }
                normalized.push_str(part);
            }
        } else {
            if !integer.bytes().all(|c| c.is_ascii_digit()) {
                return None;
            }
            normalized.push_str(integer);
        }
        if let Some(tail) = fraction {
            if !tail.bytes().all(|c| c.is_ascii_digit()) {
                return None;
            }
            normalized.push('.');
            normalized.push_str(tail);
        }
        normalized.parse::<f64>().ok().filter(|n| n.is_finite())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageFormat {
    General(String),
    Picture(String),
}

impl PageFormat {
    pub fn page_count(&self, total: usize, symbols: FieldSymbols) -> String {
        self.render(total as u64, symbols)
            .unwrap_or_else(|| total.to_string())
    }

    pub fn pattern(&self) -> &str {
        match self {
            Self::General(s) | Self::Picture(s) => s,
        }
    }

    pub(super) fn formula(&self, value: f64, symbols: FieldSymbols) -> Option<String> {
        match self {
            Self::Picture(pattern) if value.is_finite() => {
                let decimal = value.to_string();
                picture(symbols, pattern, if value == 0. { "0" } else { &decimal })
            }
            Self::General(_) if value.fract() == 0. && (0.0..u64::MAX as f64).contains(&value) => {
                self.render(value as u64, symbols)
            }
            _ => None,
        }
    }

    pub fn render(&self, value: u64, symbols: FieldSymbols) -> Option<String> {
        let style = match self {
            Self::Picture(s) => return picture(symbols, s, &value.to_string()),
            Self::General(s) => match s.as_str() {
                "Arabic" => "decimal",
                "ROMAN" => "upperRoman",
                "roman" => "lowerRoman",
                "ALPHABETIC" => "upperLetter",
                "alphabetic" => "lowerLetter",
                "Hex" => "hex",
                _ => return None,
            },
        };
        Some(number(value, style))
    }
}

pub(super) fn number(value: u64, style: &str) -> String {
    u32::try_from(value).map_or_else(
        |_| value.to_string(),
        |n| format_list_number(n, style, None, None),
    )
}

// Work from the displayed decimal digits so that counters keep all 64 bits,
// and rounding a decimal tie is independent of binary multiplication.
fn rounded(digits: &str, places: usize) -> std::borrow::Cow<'_, str> {
    let Some((whole, part)) = digits.split_once('.') else {
        return digits.into();
    };
    if part.len() <= places {
        return digits.into();
    }
    let mut all = format!("{whole}{}", &part[..places]).into_bytes();
    if part.as_bytes()[places] >= b'5' {
        let mut carry = true;
        for digit in all.iter_mut().rev() {
            if *digit < b'9' {
                *digit += 1;
                carry = false;
                break;
            }
            *digit = b'0';
        }
        if carry {
            all.insert(0, b'1');
        }
    }
    if places != 0 {
        all.insert(all.len() - places, b'.');
    }
    String::from_utf8(all).unwrap().into()
}

fn picture(symbols: FieldSymbols, pattern: &str, value: &str) -> Option<String> {
    if pattern.is_empty() || pattern.len() > 256 {
        return None;
    }
    let mut quoted = false;
    let mut branches = pattern.split(|c| {
        if c == '\'' {
            quoted = !quoted;
        }
        c == ';' && !quoted
    });
    let positive = branches.next()?;
    let negative = branches.next();
    let zero = branches.next();
    if branches.next().is_some() || quoted {
        return None;
    }
    let minus = value.starts_with('-');
    let branch = if minus {
        negative.unwrap_or(positive)
    } else if value == "0" {
        zero.unwrap_or(positive)
    } else {
        positive
    };
    let mut slots = 0usize;
    let mut places = 0;
    let mut fraction = false;
    let mut group = None;
    let mut sign = false;
    let mut truncate = false;
    for c in branch.chars() {
        match c {
            '\'' => quoted = !quoted,
            _ if quoted => {}
            '0' | '#' | 'x' if fraction => places += 1,
            '0' | '#' | 'x' => {
                if c == 'x' {
                    if slots != 0 {
                        return None;
                    }
                    truncate = true;
                }
                slots += 1;
            }
            '+' | '-' => sign = true,
            c if c == symbols.radix() && !fraction => fraction = true,
            c if symbols.grouping(c) && !fraction && group.is_none_or(|g| g == c) => {
                group = Some(c)
            }
            c if c == symbols.radix() || symbols.grouping(c) => return None,
            '`' | '"' | '\\' => return None,
            _ => {}
        }
    }
    if branch.is_empty() || (slots + places == 0 && (fraction || !branch.contains('\''))) {
        return None;
    }
    let decimal = rounded(value.trim_start_matches('-'), places);
    let (whole, part) = decimal.split_once('.').unwrap_or((&decimal, ""));
    let mut digits = if truncate {
        &whole[whole.len().saturating_sub(slots)..]
    } else {
        whole
    };
    let mut out = String::new();
    if minus && negative.is_none() && !sign {
        out.push('-');
    }
    let mut decimals = part.trim_end_matches('0').chars();
    fraction = false;
    for c in branch.chars() {
        match c {
            '\'' => quoted = !quoted,
            _ if quoted => out.push(c),
            c if c == symbols.radix() => {
                if digits != "0" && !digits.is_empty() {
                    out.push_str(digits);
                }
                fraction = true;
                out.push(c);
            }
            c if Some(c) == group => {}
            '0' | '#' | 'x' if fraction => {
                out.push(decimals.next().unwrap_or(if c == '#' { ' ' } else { '0' }))
            }
            '0' | '#' | 'x' => {
                slots -= 1;
                if digits.len() <= slots {
                    match c {
                        '0' => {
                            out.push('0');
                            if let Some(separator) = group
                                && slots != 0
                                && slots.is_multiple_of(3)
                            {
                                out.push(separator);
                            }
                        }
                        '#' => out.push(' '),
                        _ => {}
                    }
                } else {
                    // The first slot also takes overflow digits unless x clipped them.
                    while digits.len() > slots {
                        out.push(digits.as_bytes()[0] as char);
                        digits = &digits[1..];
                        if let Some(separator) = group
                            && !digits.is_empty()
                            && digits.len().is_multiple_of(3)
                        {
                            out.push(separator);
                        }
                    }
                }
            }
            '+' | '-' if minus => out.push('-'),
            '+' if value != "0" => out.push('+'),
            '+' | '-' => out.push(' '),
            _ => out.push(c),
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_separators_are_scoped_to_the_document() {
        for (decimal, group, list) in [(',', '.', ';'), (',', '\u{202f}', ';'), ('٫', '٬', '؛')]
        {
            let symbols = FieldSymbols {
                decimal: Some(decimal),
                list: Some(list),
            };
            let mask = format!("0{group}000{decimal}00");
            let fmt = PageFormat::Picture(mask);
            let value = fmt.formula(-1234567.895, symbols).unwrap();
            assert_eq!(value, format!("-1{group}234{group}567{decimal}90"));
            assert_eq!(symbols.parse(&value), Some(-1234567.9));
            let formula = format!("=SUM(1{group}234{decimal}5{list}0{decimal}5)");
            assert_eq!(
                page_formula::calculate(&[FieldRun::Text(formula)], symbols, |_| unreachable!()),
                Some(1235.)
            );
            for invalid in [
                format!("2{group}34"),
                format!("2{decimal}0{decimal}1"),
                format!("1{decimal}5{group}000"),
            ] {
                assert_eq!(symbols.parse(&invalid), None);
            }
        }
    }

    #[test]
    fn signed_decimal_pictures_round_and_select_sections() {
        for (pattern, n, want) in [
            ("0.00x", 0.125, "0.125"),
            (".x", 0.75, ".8"),
            ("0.00", 1.005, "1.01"),
            ("0.00", -1.005, "-1.01"),
            ("0.00", -9.999, "-10.00"),
            ("+##", -10., "-10"),
            ("-##", -80., "-80"),
            ("+0.0", 1.25, "+1.3"),
            ("0.0##", 3.25, "3.25 "),
            ("0.00", -0., "0.00"),
            ("$#,##0.00;($#,##0.00);$0", -345.56, "($ 345.56)"),
            ("$#,##0.00;($#,##0.00);$0", 0., "$0"),
            ("0,000.00", 999.995, "1,000.00"),
            ("0.0;'debit; '0.0;'nil'", -1.25, "debit; 1.3"),
            ("0.0;'debit; '0.0;'nil'", 0., "nil"),
            ("00.00", 0.003, "00.00"),
            ("0", 2.5, "3"),
        ] {
            assert_eq!(
                PageFormat::Picture(pattern.into())
                    .formula(n, FieldSymbols::default())
                    .as_deref(),
                Some(want),
                "{pattern} {n}"
            );
        }
    }

    #[test]
    fn integer_pictures() {
        for (pattern, value, result) in [
            ("00.00", 9, "09.00"),
            ("0,000", 12, "0,012"),
            ("$###", 15, "$ 15"),
            ("x##", 222492, "492"),
            ("$#,##0.00;-$#,##0.00", 2456800, "$2,456,800.00"),
            ("'p. '000' of X;'", 13, "p. 013 of X;"),
            ("+0%;-0%;'none'", 0, "none"),
            ("+0%;-0%;'none'", 17, "+17%"),
            ("-000", 0, " 000"),
            ("0", u64::MAX, "18446744073709551615"),
        ] {
            assert_eq!(
                picture(FieldSymbols::default(), pattern, &value.to_string()).as_deref(),
                Some(result),
                "{pattern}"
            );
        }
        for pattern in ["0.00.0", "0'broken", "0 `table`", "0;0;0;0", ""] {
            assert_eq!(picture(FieldSymbols::default(), pattern, "1"), None);
        }
    }
}
