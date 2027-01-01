//! Parse Word table references without expanding a rectangle into addresses.
use super::bookmark_name;

pub(super) type Point = (usize, usize);

fn number(s: &str) -> Option<usize> {
    if !s.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    s.parse().ok().filter(|n| *n > 0)
}

fn column(s: &str) -> Option<usize> {
    if s.is_empty() || !s.bytes().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    s.bytes().try_fold(0usize, |col, c| {
        col.checked_mul(26)?
            .checked_add(usize::from(c.to_ascii_uppercase() - b'A' + 1))
    })
}

pub(super) fn address(s: &str) -> Option<Point> {
    let (letters, digits) = s.split_at(s.find(|c: char| !c.is_ascii_alphabetic())?);
    if letters.eq_ignore_ascii_case("R")
        && let Some((r, c)) = digits.split_once(['C', 'c'])
    {
        return Some((number(r)?, number(c)?));
    }
    Some((number(digits)?, column(letters)?))
}

#[derive(Debug)]
pub(super) struct Selection {
    pub table: Option<String>,
    pub area: Area,
}

#[derive(Debug)]
pub(super) enum Area {
    Direction { vertical: bool, forward: bool },
    Rectangle { start: Point, end: Point },
    Current { row: bool },
}

impl Selection {
    pub fn parse(arg: &str) -> Option<Self> {
        let arg = arg.trim();
        let area = match arg.to_ascii_uppercase().as_str() {
            "ABOVE" => Area::Direction {
                vertical: true,
                forward: false,
            },
            "BELOW" => Area::Direction {
                vertical: true,
                forward: true,
            },
            "LEFT" => Area::Direction {
                vertical: false,
                forward: false,
            },
            "RIGHT" => Area::Direction {
                vertical: false,
                forward: true,
            },
            "R" => Area::Current { row: true },
            "C" => Area::Current { row: false },
            _ => {
                let (table, area) = match arg.split_once(char::is_whitespace) {
                    Some((name, rest))
                        if bookmark_name(name) && !rest.trim_start().starts_with(':') =>
                    {
                        (Some(name.to_lowercase()), rest.trim())
                    }
                    _ => (None, arg),
                };
                // Only complete aggregate arguments use Rn/Cn as axes.
                // C2+0, (C2) and C2:C2 still address a single A1-style cell.
                let (start, end) = if let Some((first, last)) = area.split_once(':') {
                    let (first, last) = (first.trim(), last.trim());
                    if let Some(a) = address(first) {
                        (a, address(last)?)
                    } else if let Some(col) = column(first) {
                        ((1, col), (usize::MAX, column(last)?))
                    } else {
                        ((number(first)?, 1), (number(last)?, usize::MAX))
                    }
                } else {
                    let (axis, digits) = area.split_at_checked(1)?;
                    let n = number(digits)?;
                    if axis.eq_ignore_ascii_case("R") {
                        ((n, 1), (n, usize::MAX))
                    } else if axis.eq_ignore_ascii_case("C") {
                        ((1, n), (usize::MAX, n))
                    } else {
                        return None;
                    }
                };
                if start.0 > end.0 || start.1 > end.1 {
                    return None;
                }
                return Some(Self {
                    table,
                    area: Area::Rectangle { start, end },
                });
            }
        };
        Some(Self { table: None, area })
    }
}
