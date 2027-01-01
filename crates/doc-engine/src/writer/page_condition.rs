//! Page-dependent conditions. Compare the rendered operands and expand only
//! the chosen branch, after physical page and section counts are available.
use super::bookmarks::{Reader, Target};
use super::{FieldRun, FieldSymbols, OBJECT, PageField, PageFormat, SequenceState, page_format};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::cmp::Ordering;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageCondition {
    pub left: PageOperand,
    pub op: PageComparison,
    pub right: PageOperand,
    pub yes: Vec<FieldRun>,
    pub no: Vec<FieldRun>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageOperand {
    pub quoted: bool,
    pub runs: Vec<FieldRun>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageComparison {
    Equal,
    NotEqual,
    Less,
    Greater,
    LessEqual,
    GreaterEqual,
}

impl PageComparison {
    fn compare(self, left: &str, right: &str, quoted: bool, symbols: FieldSymbols) -> bool {
        let numeric = |s: &str| s.trim().parse::<i128>().ok();
        let decimal = |s: &str| symbols.parse(s);
        let order = if let Some((a, b)) = numeric(left).zip(numeric(right)).filter(|_| !quoted) {
            a.cmp(&b)
        } else if let Some((a, b)) = decimal(left).zip(decimal(right)).filter(|_| !quoted) {
            a.partial_cmp(&b).unwrap()
        } else {
            let (a, b) = (left.to_lowercase(), right.to_lowercase());
            if matches!(self, Self::Equal | Self::NotEqual) && b.contains(['?', '*']) {
                return wildcard(&a, &b) == (self == Self::Equal);
            }
            a.cmp(&b)
        };
        match self {
            Self::Equal => order == Ordering::Equal,
            Self::NotEqual => order != Ordering::Equal,
            Self::Less => order == Ordering::Less,
            Self::Greater => order == Ordering::Greater,
            Self::LessEqual => order != Ordering::Greater,
            Self::GreaterEqual => order != Ordering::Less,
        }
    }
}

// Match the literal prefix once. Word bounds the suffix after the first
// asterisk to 128 characters. Keep just one row of possible match positions.
fn wildcard(text: &str, pattern: &str) -> bool {
    let mut chars = text.chars();
    let mut tokens = pattern.chars();
    for token in tokens.by_ref() {
        if token == '*' {
            let tail: Vec<_> = chars.take(129).collect();
            if tail.len() > 128 {
                return false;
            }
            let mut possible = [true; 129];
            let mut star = true;
            let mut required = 0;
            for c in tokens {
                if c == '*' {
                    if star {
                        continue;
                    }
                    star = true;
                    for i in 1..=tail.len() {
                        possible[i] |= possible[i - 1];
                    }
                } else {
                    star = false;
                    required += 1;
                    if required > tail.len() {
                        return false;
                    }
                    for i in (1..=tail.len()).rev() {
                        possible[i] = possible[i - 1] && (c == '?' || c == tail[i - 1]);
                    }
                    possible[0] = false;
                }
            }
            return possible[tail.len()];
        }
        if !chars.next().is_some_and(|c| token == '?' || c == token) {
            return false;
        }
    }
    chars.next().is_none()
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PageCounters<'a> {
    pub symbols: FieldSymbols,
    pub page: u64,
    pub physical: usize,
    pub sequences: Option<&'a super::SequenceIndex>,
    pub total: usize,
    pub section: usize,
    pub page_format: Option<&'a str>,
}

impl PageOperand {
    pub(super) fn reference(&self) -> Option<&str> {
        match self.runs.as_slice() {
            [FieldRun::Text(t)] if !self.quoted && super::bookmark_name(t) => Some(t),
            _ => None,
        }
    }
}

pub(super) enum FieldError {
    Deferred,
    Invalid,
}

impl PageCounters<'_> {
    pub(super) fn render(&self, field: &FieldRun, sequences: Option<&mut SequenceState>) -> String {
        let mut eval = Evaluation {
            counters: *self,
            remaining: 65536,
            sequences,
        };
        match eval.field(field) {
            Ok(label) => label,
            Err(FieldError::Deferred) => OBJECT.into(),
            Err(FieldError::Invalid) => "!Calculation Error".into(),
        }
    }
}

struct Evaluation<'a, 'b> {
    counters: PageCounters<'a>,
    remaining: usize,
    sequences: Option<&'b mut SequenceState>,
}

impl Evaluation<'_, '_> {
    fn preceding(&self, name: &str) -> Option<i64> {
        self.counters
            .sequences?
            .preceding(name, self.counters.physical)
    }

    fn format<'a>(&self, fmt: &'a PageFormat) -> Result<Cow<'a, PageFormat>, FieldError> {
        match self.sequences.as_deref() {
            Some(seq) => seq.resolve(fmt),
            None => fmt.resolve_sequences(|name| self.preceding(name).map(Some)),
        }
    }

    fn reader(&mut self) -> Result<Reader<'_>, FieldError> {
        if let Some(state) = self.sequences.as_deref_mut() {
            state.reader(&mut self.remaining)
        } else {
            Ok(self
                .counters
                .sequences
                .ok_or(FieldError::Invalid)?
                .reader(None, &mut self.remaining))
        }
    }

    fn operand(&mut self, operand: &PageOperand) -> Result<String, FieldError> {
        if let Some(name) = operand.reference() {
            self.reader()?.resolve(Target::Name(name))
        } else {
            self.parts(&operand.runs)
        }
    }

    fn parts(&mut self, runs: &[FieldRun]) -> Result<String, FieldError> {
        let mut result = String::new();
        let mut deferred = false;
        for run in runs {
            if let FieldRun::Text(text) = run {
                result.push_str(text);
                continue;
            }
            match self.field(run) {
                Ok(value) => result.push_str(&value),
                // The branch has already been selected. A missing page
                // count cannot suppress writes in its later siblings.
                Err(FieldError::Deferred) => deferred = true,
                Err(e) => return Err(e),
            }
        }
        if deferred {
            Err(FieldError::Deferred)
        } else {
            Ok(result)
        }
    }

    fn field(&mut self, run: &FieldRun) -> Result<String, FieldError> {
        let counters = self.counters;
        let symbols = counters.symbols;
        match run {
            FieldRun::Text(s) => Ok(s.clone()),
            FieldRun::Reference {
                name,
                position,
                number,
            } => self.reader()?.reference(name, *position, number.as_ref()),
            FieldRun::Sequence {
                name,
                action,
                hidden,
                format,
            } => {
                if let Some(state) = self.sequences.as_deref_mut() {
                    return state.sequence(name, action, *hidden, format.as_ref(), counters);
                }
                let key = name.to_ascii_lowercase();
                let n = match action {
                    super::SequenceAction::Repeat => {
                        let Some(n) = self.preceding(&key) else {
                            return Ok("!Undefined sequence".into());
                        };
                        Some(n)
                    }
                    super::SequenceAction::Bookmark(bookmark) => {
                        let Some(n) = counters.sequences.and_then(|idx| idx.named(&key, bookmark))
                        else {
                            return Ok("!Bookmark not defined".into());
                        };
                        n
                    }
                    _ => return Err(FieldError::Invalid),
                };
                let format = format.as_ref().map(|fmt| self.format(fmt)).transpose()?;
                SequenceState::label(n, *hidden, format.as_deref(), symbols)
            }
            FieldRun::Field { kind, format } => {
                if counters.total == 0 && self.sequences.is_some() {
                    return Err(FieldError::Deferred);
                }
                let (value, default) = match kind {
                    PageField::Page => (counters.page, counters.page_format),
                    PageField::NumPages => (counters.total as u64, None),
                    PageField::SectionPages => (counters.section as u64, None),
                };
                Ok(match format {
                    Some(fmt) => self
                        .format(fmt)?
                        .render(value, symbols)
                        .unwrap_or_else(|| value.to_string()),
                    None => page_format::number(value, default.unwrap_or("decimal")),
                })
            }
            FieldRun::Formula { parts, format } => {
                // Still evaluate every operand in source order when a text
                // export lacks a page count. Later SEQ operands can write.
                let mut deferred = false;
                let value = super::page_formula::calculate(parts, symbols, |child| {
                    use super::page_formula::{Numbers, Operand};
                    let scalar = |s: String| Numbers::One(symbols.parse(&s).unwrap_or(f64::NAN));
                    let result = match child {
                        Operand::Field(field) => self.field(field).map(scalar),
                        Operand::Name(name) => self
                            .reader()
                            .and_then(|mut reader| reader.resolve(Target::Name(name)))
                            .map(scalar),
                        Operand::Qualified(table, name) => self
                            .reader()
                            .and_then(|mut reader| reader.resolve(Target::Qualified(table, name)))
                            .map(scalar),
                        Operand::Cells(selection) => self
                            .reader()
                            .and_then(|mut reader| reader.numbers(selection, symbols))
                            .map(Numbers::List),
                    };
                    result.unwrap_or_else(|error| {
                        deferred |= matches!(error, FieldError::Deferred);
                        Numbers::One(f64::NAN)
                    })
                });
                if deferred {
                    return Err(FieldError::Deferred);
                }
                let n = value.filter(|n| n.is_finite()).ok_or(FieldError::Invalid)?;
                if let Some(fmt) = format
                    && let Some(label) = self.format(fmt)?.formula(n, symbols)
                {
                    return Ok(label);
                }
                Ok(n.to_string()
                    .chars()
                    .map(|c| if c == '.' { symbols.radix() } else { c })
                    .collect())
            }
            FieldRun::If(test) => {
                let left = self.operand(&test.left);
                let right = self.operand(&test.right);
                match (left, right) {
                    (Ok(a), Ok(b)) => {
                        let yes = test.op.compare(&a, &b, test.right.quoted, symbols);
                        self.parts(if yes { &test.yes } else { &test.no })
                    }
                    (Err(FieldError::Invalid), _) | (_, Err(FieldError::Invalid)) => {
                        Err(FieldError::Invalid)
                    }
                    _ => {
                        if let Some(state) = self.sequences.as_deref_mut() {
                            state.defer_branches(test);
                        }
                        Err(FieldError::Deferred)
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::PageComparison::*;
    #[test]
    fn comparisons_respect_quotes_numbers_and_unicode_wildcards() {
        assert!(Less.compare("9", "10", false, Default::default()));
        assert!(Greater.compare("9", "10", true, Default::default()));
        assert!(GreaterEqual.compare("003", "3", false, Default::default()));
        assert!(LessEqual.compare("-1", "0", false, Default::default()));
        assert!(NotEqual.compare("003", "3", true, Default::default()));
        assert!(Equal.compare("Part 七/12", "p?rt ?/*2", true, Default::default()));
        assert!(!Equal.compare("ABC", "A*BC?", true, Default::default()));
        assert!(Equal.compare(&"A".repeat(129), "A*", true, Default::default()));
        assert!(!Equal.compare(&"A".repeat(129), "*", true, Default::default()));
    }
}
