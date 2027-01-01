//! Worksheet AutoFilter. Column keys are absolute in the model and relative
//! only in SpreadsheetML. The first row is the header, never a candidate.
use super::{AxisEdit, CellRef, CellValue, MergedRange, Sheet, SheetAxis};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutoFilter {
    pub range: MergedRange,
    #[serde(deserialize_with = "crate::index_map::<_, u32, FilterRule, _>")]
    pub columns: BTreeMap<u32, FilterRule>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum FilterRule {
    Color(ColorFilter),
    /// Ranked among the numeric cells in the whole column of the filter area.
    Rank {
        top: bool,
        percent: bool,
        amount: u16,
    },
    Values {
        values: BTreeSet<String>,
        #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
        dates: BTreeSet<DateGroup>,
        blank: bool,
    },
    Custom {
        and: bool,
        predicates: Vec<Predicate>,
    },
}

/// The workbook style table is a serialization detail. Keep the resolved
/// color in the rule so moving a sheet cannot invalidate its criterion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ColorFilter {
    pub font: bool,
    /// None selects automatic font color or no fill, including unstored cells.
    pub rgb: Option<[u8; 3]>,
}

impl ColorFilter {
    pub fn matches_runs(self, inherited: bool, runs: &[super::TextRun]) -> bool {
        use super::RunColor;
        if !self.font || runs.is_empty() {
            return inherited;
        }
        runs.iter().any(|run| match run.color {
            RunColor::Inherit => inherited,
            RunColor::Automatic => self.rgb.is_none(),
            RunColor::Rgb(rgb) => self.rgb == Some(rgb),
        })
    }

    pub fn parse(font: bool, text: &str) -> Option<Self> {
        if text.eq_ignore_ascii_case(if font { "auto" } else { "none" }) {
            return Some(Self { font, rgb: None });
        }
        let hex = text.strip_prefix('#').unwrap_or(text);
        if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let [_, r, g, b] = u32::from_str_radix(hex, 16).ok()?.to_be_bytes();
        Some(Self {
            font,
            rgb: Some([r, g, b]),
        })
    }

    pub fn matches(self, text: &str) -> bool {
        Self::parse(self.font, text) == Some(self)
    }
}

/// Inclusive calendar prefix, from a single year through a second.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "Vec<u16>")]
pub struct DateGroup(Vec<u16>);

impl TryFrom<Vec<u16>> for DateGroup {
    type Error = &'static str;
    fn try_from(parts: Vec<u16>) -> Result<Self, Self::Error> {
        let invalid = "Invalid worksheet filter date";
        if !(1..=6).contains(&parts.len()) {
            return Err(invalid);
        }
        let mut full = [0, 1, 1, 0, 0, 0];
        full[..parts.len()].copy_from_slice(&parts);
        let [y, m, d, h, min, s] = full;
        if !(1..=9999).contains(&y)
            || h > 23
            || min > 59
            || s > 59
            || ([y, m, d] != [1900, 2, 29]
                && chrono::NaiveDate::from_ymd_opt(y.into(), m.into(), d.into()).is_none())
        {
            return Err(invalid);
        }
        Ok(Self(parts))
    }
}

impl std::borrow::Borrow<[u16]> for DateGroup {
    fn borrow(&self) -> &[u16] {
        &self.0
    }
}

impl DateGroup {
    pub fn components(&self) -> &[u16] {
        &self.0
    }
    pub fn parse(input: &str) -> Option<Self> {
        let input = input.trim();
        if !matches!(input.len(), 4 | 7 | 10 | 13 | 16 | 19) {
            return None;
        }
        for (i, ch) in input.bytes().enumerate() {
            let ok = match i {
                4 | 7 => ch == b'-',
                10 => ch == b'T' || ch == b' ',
                13 | 16 => ch == b':',
                _ => ch.is_ascii_digit(),
            };
            if !ok {
                return None;
            }
        }
        let parts = input
            .split(['-', 'T', ' ', ':'])
            .map(str::parse)
            .collect::<Result<Vec<u16>, _>>()
            .ok()?;
        Self::try_from(parts).ok()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Predicate {
    pub operator: Comparison,
    pub value: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Comparison {
    Equal,
    NotEqual,
    LessThan,
    LessThanOrEqual,
    GreaterThan,
    GreaterThanOrEqual,
}

fn valid_rank(amount: u16, percent: bool) -> bool {
    (1..=if percent { 100 } else { 500 }).contains(&amount)
}

impl AutoFilter {
    pub fn validate(&self) -> Result<(), String> {
        let MergedRange { start, end } = &self.range;
        if start.row > end.row
            || start.col > end.col
            || end.row >= CellRef::WORKSHEET_ROWS
            || end.col >= CellRef::WORKSHEET_COLUMNS
            || self.columns.iter().any(|(&col, rule)| {
                !(start.col..=end.col).contains(&col)
                    || match rule {
                        FilterRule::Color(_) => false,
                        FilterRule::Rank {
                            percent, amount, ..
                        } => !valid_rank(*amount, *percent),
                        FilterRule::Values {
                            values,
                            dates,
                            blank,
                        } => values.is_empty() && dates.is_empty() && !blank,
                        FilterRule::Custom { predicates, .. } => {
                            !(1..=2).contains(&predicates.len())
                        }
                    }
            })
        {
            return Err("Invalid worksheet AutoFilter range or criteria".into());
        }
        Ok(())
    }

    pub(super) fn edited(mut self, edit: AxisEdit) -> Option<Self> {
        if matches!(edit.interval().0, SheetAxis::Row) {
            // Deleting the header must not promote a data row to a header.
            edit.index(self.range.start.row)?;
        } else {
            self.columns = self
                .columns
                .into_iter()
                .filter_map(|(col, rule)| Some((edit.index(col)?, rule)))
                .collect();
        }
        (self.range.start, self.range.end) = edit.range(&self.range.start, &self.range.end)?;
        Some(self)
    }

    /// Visit populated cells once. Start each row with the number of criteria
    /// that reject a blank, then account for each nonblank cell's contribution.
    pub fn project<'a>(
        &self,
        cells: impl Iterator<Item = (u32, u32, &'a CellValue)>,
        date1904: bool,
        matches_color: impl Fn(u32, u32, &CellValue, ColorFilter) -> bool,
    ) -> FilterMask {
        let mut result = FilterMask::default();
        if self.columns.is_empty() || self.validate().is_err() {
            return result;
        }
        result.first = self.range.start.row + 1;
        result.last = self.range.end.row;
        let rules: HashMap<_, _> = self
            .columns
            .iter()
            .map(|(&col, rule)| {
                let prepared = rule.lowercase();
                let rejects_blank = !prepared.matches("");
                (col, (prepared, rejects_blank))
            })
            .collect();
        let initial = rules.values().filter(|(_, rejected)| *rejected).count() as i32;
        result.hide_blanks = initial > 0;
        let mut failures = HashMap::new();
        let mut ranks = HashMap::<u32, Vec<(f64, u32)>>::new();
        for (row, col, value) in cells {
            if row < result.first || row > result.last {
                continue;
            }
            let Some((rule, rejects_blank)) = rules.get(&col) else {
                continue;
            };
            if matches!(rule, FilterRule::Rank { .. }) {
                if let CellValue::Number(number) = value
                    && number.is_finite()
                {
                    ranks.entry(col).or_default().push((*number, row));
                }
                continue;
            }
            let matched = match rule {
                FilterRule::Color(color) => matches_color(row, col, value, *color),
                _ if rule.matches_date(value, date1904) => true,
                FilterRule::Values { values, .. }
                    if values.is_empty()
                        && matches!(value, CellValue::Number(_) | CellValue::Date(_)) =>
                {
                    false
                }
                _ => match value {
                    CellValue::Error(code) => rule.matches(&code.to_lowercase()),
                    _ => rule.matches(&value.as_text().to_lowercase()),
                },
            };
            let delta = i32::from(!matched) - i32::from(*rejects_blank);
            if delta != 0 {
                *failures.entry(row).or_insert(initial) += delta;
            }
        }
        // Rank before combining predicates. Do not let another column, manual
        // hiding, or the previous XLSX filterVal change the population.
        for (col, mut numbers) in ranks {
            let FilterRule::Rank {
                top,
                percent,
                amount,
            } = self.columns[&col]
            else {
                unreachable!()
            };
            let count = if percent {
                (numbers.len() * usize::from(amount) / 100).max(1)
            } else {
                usize::from(amount).min(numbers.len())
            };
            let k = if top {
                numbers.len() - count
            } else {
                count - 1
            };
            let threshold = numbers
                .select_nth_unstable_by(k, |a, b| a.0.total_cmp(&b.0))
                .1
                .0;
            std::sync::Arc::make_mut(&mut result.thresholds).insert(col, threshold);
            for (number, row) in numbers {
                let accepted = if top {
                    number >= threshold
                } else {
                    number <= threshold
                };
                if accepted {
                    *failures.entry(row).or_insert(initial) -= 1;
                }
            }
        }
        let mut exceptions: Vec<_> = failures
            .into_iter()
            .filter_map(|(row, n)| ((n > 0) != result.hide_blanks).then_some(row))
            .collect();
        exceptions.sort_unstable();
        result.exceptions = exceptions.into();
        result
    }
}

impl FilterRule {
    pub fn rank(top: bool, percent: bool, amount: u16) -> Option<Self> {
        valid_rank(amount, percent).then_some(Self::Rank {
            top,
            percent,
            amount,
        })
    }

    pub fn contains(query: &str) -> Self {
        let escaped = query
            .replace('~', "~~")
            .replace('*', "~*")
            .replace('?', "~?");
        Self::Custom {
            and: false,
            predicates: vec![Predicate {
                operator: Comparison::Equal,
                value: format!("*{escaped}*"),
            }],
        }
    }

    fn matches_date(&self, value: &CellValue, date1904: bool) -> bool {
        let Self::Values { dates, .. } = self else {
            return false;
        };
        if dates.is_empty() {
            return false;
        }
        super::display_format::date_components(value, date1904)
            .is_some_and(|parts| (1..=6).any(|len| dates.contains(&parts[..len])))
    }

    fn lowercase(&self) -> Self {
        match self {
            Self::Color(_) | Self::Rank { .. } => self.clone(),
            Self::Values {
                values,
                dates,
                blank,
            } => Self::Values {
                dates: dates.clone(),
                blank: *blank,
                values: values.iter().map(|s| s.to_lowercase()).collect(),
            },
            Self::Custom { and, predicates } => Self::Custom {
                and: *and,
                predicates: predicates
                    .iter()
                    .map(|p| Predicate {
                        operator: p.operator,
                        value: p.value.to_lowercase(),
                    })
                    .collect(),
            },
        }
    }

    fn matches(&self, text: &str) -> bool {
        match self {
            Self::Color(color) => color.rgb.is_none(),
            Self::Rank { .. } => false,
            Self::Values { values, blank, .. } => {
                (text.is_empty() && *blank) || values.contains(text)
            }
            Self::Custom {
                and: true,
                predicates,
            } => predicates.iter().all(|p| p.matches(text)),
            Self::Custom {
                and: false,
                predicates,
            } => predicates.iter().any(|p| p.matches(text)),
        }
    }
}

impl Predicate {
    fn matches(&self, text: &str) -> bool {
        use Comparison::*;
        let target = self.value.as_str();
        if matches!(self.operator, Equal | NotEqual) {
            let matched = if target.contains(['*', '?', '~']) {
                !text.is_empty() && wildcard(text, target)
            } else {
                text == target
                    || matches!(
                        (text.parse::<f64>(), target.parse::<f64>()),
                        (Ok(value), Ok(limit)) if value.is_finite() && value == limit
                    )
            };
            return matched == (self.operator == Equal);
        }
        if text.is_empty() {
            return false;
        }
        let order = if let Ok(limit) = target.parse::<f64>() {
            let Some(order) = text
                .parse::<f64>()
                .ok()
                .and_then(|value| value.partial_cmp(&limit))
            else {
                return false;
            };
            order
        } else {
            text.cmp(target)
        };
        match self.operator {
            LessThan => order.is_lt(),
            LessThanOrEqual => order.is_le(),
            GreaterThan => order.is_gt(),
            GreaterThanOrEqual => order.is_ge(),
            Equal | NotEqual => unreachable!(),
        }
    }
}

// Excel uses '~' to quote '*', '?' and '~'. Backtrack only to the last star.
fn wildcard(mut text: &str, mut pattern: &str) -> bool {
    let mut star = None;
    loop {
        if let Some(rest) = pattern.strip_prefix('*') {
            pattern = rest;
            star = Some((text, rest));
        } else if text.is_empty() {
            return pattern.is_empty();
        } else if let Some(rest) = pattern.strip_prefix('?') {
            text = &text[text.chars().next().unwrap().len_utf8()..];
            pattern = rest;
        } else {
            let literal = pattern
                .strip_prefix('~')
                .filter(|s| s.starts_with(['*', '?', '~']))
                .unwrap_or(pattern);
            if let Some(ch) = literal.chars().next()
                && text.starts_with(ch)
            {
                text = &text[ch.len_utf8()..];
                pattern = &literal[ch.len_utf8()..];
            } else if let Some((tail, rest)) = star
                && let Some(ch) = tail.chars().next()
            {
                text = &tail[ch.len_utf8()..];
                pattern = rest;
                star = Some((text, rest));
            } else {
                return false;
            }
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct FilterMask {
    first: u32,
    last: u32,
    hide_blanks: bool,
    exceptions: std::sync::Arc<[u32]>,
    thresholds: std::sync::Arc<BTreeMap<u32, f64>>,
}

impl FilterMask {
    pub fn rank_threshold(&self, col: u32) -> Option<f64> {
        self.thresholds.get(&col).copied()
    }

    pub fn hidden(&self, row: u32) -> bool {
        (self.first..=self.last).contains(&row)
            && (self.hide_blanks != self.exceptions.binary_search(&row).is_ok())
    }

    /// Count excluded rows before an anchor without expanding blank runs.
    pub(super) fn hidden_before(&self, count: u32) -> u32 {
        let exceptions = self.exceptions.partition_point(|&row| row < count) as u32;
        if self.hide_blanks {
            count.min(self.last + 1).saturating_sub(self.first) - exceptions
        } else {
            exceptions
        }
    }

    /// Skip blank runs in a full-column filter in one binary search.
    pub fn visible_from(&self, mut row: u32, forward: bool) -> Option<u32> {
        if self.hide_blanks && (self.first..=self.last).contains(&row) {
            row = if forward {
                let i = self.exceptions.partition_point(|&r| r < row);
                self.exceptions.get(i).copied().unwrap_or(self.last + 1)
            } else {
                let i = self.exceptions.partition_point(|&r| r <= row);
                self.exceptions[..i]
                    .last()
                    .copied()
                    .unwrap_or(self.first - 1)
            };
        } else {
            while self.hidden(row) {
                row = row.checked_add_signed(if forward { 1 } else { -1 })?;
            }
        }
        (row < CellRef::WORKSHEET_ROWS).then_some(row)
    }

    /// SpreadsheetML needs explicit row elements, including hidden empty rows.
    pub fn hidden_rows(&self) -> impl Iterator<Item = u32> + '_ {
        let mut exceptions = self.exceptions.iter().copied().peekable();
        let mut rows = self.first..=self.last;
        std::iter::from_fn(move || {
            if self.hide_blanks {
                rows.find(|r| exceptions.next_if_eq(r).is_none())
            } else {
                exceptions.next()
            }
        })
    }
}

impl Sheet {
    pub fn filter_mask(&self, date1904: bool) -> FilterMask {
        self.auto_filter
            .as_ref()
            .map(|filter| {
                filter.project(
                    self.cells.iter().map(|(p, c)| (p.row, p.col, &c.value)),
                    date1904,
                    |row, col, _, color| {
                        let selected = |format: &super::CellFormat| {
                            if color.font {
                                format.text_color.as_deref()
                            } else {
                                format.bg_color.as_deref()
                            }
                            .map(|text| color.matches(text))
                        };
                        let cell = self.get_cell(row, col);
                        let inherited = self
                            .conditional_format_for(row, col)
                            .and_then(selected)
                            .or_else(|| cell.and_then(|c| selected(&c.format)))
                            .unwrap_or(color.rgb.is_none());
                        color.matches_runs(inherited, cell.map_or(&[], |c| c.text_runs.as_slice()))
                    },
                )
            })
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calendar_precision_and_serial_dates_are_typed() {
        let date = CellValue::Date("2024-02-29T09:30:12.125".into());
        for text in [
            "2024",
            "2024-02",
            "2024-02-29",
            "2024-02-29T09",
            "2024-02-29 09:30",
            "2024-02-29T09:30:12",
        ] {
            let group = DateGroup::parse(text).unwrap();
            let rule = FilterRule::Values {
                values: Default::default(),
                dates: [group].into(),
                blank: false,
            };
            assert!(rule.matches_date(&date, false), "{text}");
            assert!(rule.matches_date(&date, true));
            assert!(!rule.matches_date(&CellValue::Text(text.into()), false));
            assert!(!rule.matches_date(&CellValue::Date("2023-02-28".into()), false));
        }
        for text in [
            "",
            "2024-2",
            "2023-02-29",
            "2024-02-29 24",
            "2024-02-29T00:60",
            "2024-02-29T00:00:60",
        ] {
            assert!(DateGroup::parse(text).is_none(), "{text}");
        }
        let rule = FilterRule::Values {
            values: Default::default(),
            dates: [DateGroup::parse("1900-02-29").unwrap()].into(),
            blank: false,
        };
        assert!(rule.matches_date(&CellValue::Number(60.5), false));
        assert!(!rule.matches_date(&CellValue::Number(59.5), false));
        assert!(!rule.matches_date(&CellValue::Number(60.5), true));
        assert!(serde_json::from_str::<DateGroup>("[2023,2,29]").is_err());
    }

    #[test]
    fn ranked_columns_use_numeric_population_and_include_cutoff_ties() {
        let mut sheet = Sheet::new("Rank".into());
        for (row, n) in [
            (0, 999.),
            (1, 10.),
            (2, 40.),
            (4, 30.),
            (5, 30.),
            (6, -10.),
            (7, 10.),
            (8, 0.),
            (11, 1000.),
        ] {
            sheet.set_cell(row, 1, CellValue::Number(n));
        }
        sheet.set_cell(3, 1, CellValue::Text("500".into()));
        sheet.set_cell(9, 1, CellValue::Boolean(true));
        sheet.set_cell(10, 1, CellValue::Error("#DIV/0!".into()));
        for (top, percent, amount, threshold, included) in [
            (true, false, 2, 30., vec![2, 4, 5]),
            (false, false, 3, 10., vec![1, 6, 7, 8]),
            (true, true, 25, 40., vec![2]),
            (false, true, 25, -10., vec![6]),
            (false, true, 100, 40., vec![1, 2, 4, 5, 6, 7, 8]),
            (true, false, 500, -10., vec![1, 2, 4, 5, 6, 7, 8]),
        ] {
            sheet.auto_filter = Some(AutoFilter {
                range: MergedRange {
                    start: CellRef::new(0, 0),
                    end: CellRef::new(10, 2),
                },
                columns: [(1, FilterRule::rank(top, percent, amount).unwrap())].into(),
            });
            let mask = sheet.filter_mask(false);
            assert_eq!(mask.rank_threshold(1), Some(threshold));
            assert!((1..=10).filter(|&r| !mask.hidden(r)).eq(included));
            assert!(!mask.hidden(0) && !mask.hidden(11));
        }
        assert!(FilterRule::rank(true, false, 0).is_none());
        assert!(FilterRule::rank(true, false, 501).is_none());
        assert!(FilterRule::rank(true, true, 101).is_none());
    }

    #[test]
    fn ranking_precedes_other_columns_and_follows_new_values() {
        let mut sheet = Sheet::new("Scores".into());
        for row in 1..=4 {
            sheet.set_cell(row, 0, CellValue::Number(row.into()));
            if row != 4 {
                sheet.set_cell(row, 1, CellValue::Text("ok".into()));
            }
        }
        sheet.hidden_rows.insert(4);
        sheet.auto_filter = Some(AutoFilter {
            range: MergedRange {
                start: CellRef::new(0, 0),
                end: CellRef::new(CellRef::WORKSHEET_ROWS - 1, 2),
            },
            columns: [
                (0, FilterRule::rank(true, false, 2).unwrap()),
                (1, FilterRule::contains("ok")),
            ]
            .into(),
        });
        let mask = sheet.filter_mask(false);
        assert_eq!(mask.visible_from(1, true), Some(3));
        assert_eq!(mask.visible_from(4, true), None);
        sheet.set_cell(1, 0, CellValue::Number(8.));
        let mask = sheet.filter_mask(false);
        assert_eq!(mask.rank_threshold(0), Some(4.));
        assert_eq!(mask.visible_from(1, true), Some(1));
        assert_eq!(mask.visible_from(2, true), None);
        sheet.cells.clear();
        assert_eq!(sheet.filter_mask(false).visible_from(1, true), None);
        assert_eq!(sheet.filter_mask(false).rank_threshold(0), None);
    }

    #[test]
    fn custom_rules_match_unicode_literals_and_numeric_alternatives() {
        let literal = FilterRule::contains("A*?~").lowercase();
        assert!(literal.matches("xxa*?~yy"));
        assert!(!literal.matches("a12~"));
        assert!(wildcard("a\u{732b}bb\u{732b}b", "a?*?b"));
        assert!(!wildcard("a\u{732b}b", "a??b"));
        let rule = FilterRule::Custom {
            and: false,
            predicates: vec![
                Predicate {
                    operator: Comparison::Equal,
                    value: "10.00".into(),
                },
                Predicate {
                    operator: Comparison::LessThan,
                    value: "-1".into(),
                },
            ],
        };
        for (v, expected) in [
            ("10", true),
            ("-2", true),
            ("-1", false),
            ("", false),
            ("x", false),
        ] {
            assert_eq!(rule.matches(v), expected, "{v}");
        }
    }

    #[test]
    fn sparse_projection_agrees_with_dense_row_predicate_in_both_directions() {
        let mut filter = AutoFilter {
            range: MergedRange {
                start: CellRef::new(2, 1),
                end: CellRef::new(999, 3),
            },
            columns: BTreeMap::new(),
        };
        let mut cells = vec![];
        for r in 0..1005 {
            if r % 5 != 0 {
                cells.push((
                    r,
                    1,
                    CellValue::Text(if r % 2 == 0 { "OK" } else { "no" }.into()),
                ));
            }
            if r % 3 == 0 {
                cells.push((r, 3, CellValue::Number((r % 7) as f64)));
            }
        }
        for blank in [true, false] {
            filter.columns.insert(
                1,
                FilterRule::Values {
                    dates: Default::default(),
                    values: BTreeSet::from(["Ok".into()]),
                    blank,
                },
            );
            filter.columns.insert(
                3,
                FilterRule::Values {
                    dates: Default::default(),
                    values: BTreeSet::from(["1".into(), "3".into()]),
                    blank,
                },
            );
            let mask = filter.project(
                cells.iter().map(|(r, c, v)| (*r, *c, v)),
                false,
                |_, _, _, _| unreachable!(),
            );
            let hidden = |r: u32| {
                let group = if r.is_multiple_of(5) {
                    blank
                } else {
                    r.is_multiple_of(2)
                };
                let score = if r.is_multiple_of(3) {
                    matches!(r % 7, 1 | 3)
                } else {
                    blank
                };
                (3..=999).contains(&r) && !(group && score)
            };
            assert!(mask.hidden_rows().eq((0..1005).filter(|&r| hidden(r))));
            for r in 0..1005 {
                assert_eq!(mask.hidden(r), hidden(r));
                assert_eq!(
                    mask.hidden_before(r),
                    (0..r).filter(|&i| hidden(i)).count() as u32
                );
                assert_eq!(mask.visible_from(r, true), (r..1005).find(|&i| !hidden(i)));
                assert_eq!(
                    mask.visible_from(r, false),
                    (0..=r).rev().find(|&i| !hidden(i))
                );
            }
        }
    }
}
