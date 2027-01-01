//! Word list and note labels. Only the trusted, generated integer subset
//! of ICU rules is interpreted. Documents supply a locale, never a rule.
use super::chinese_number;
use intl::plural::{PluralCategory, PluralOperands, ordinal_category, plural_category};

// Each table is sorted by base. The generator resolves references and
// calculates the divisor (largest power of the rule's radix <= its base).
type Book = &'static [&'static [(u32, u32, &'static str)]];
// Locale, book, entry points (cardinal, spelled ordinal, digits), zero and separator.
type Locale = (&'static str, usize, [i16; 3], &'static str);

#[path = "spelling_data.rs"]
mod data;

fn lookup(key: &str) -> Option<&'static Locale> {
    data::LOCALES
        .binary_search_by_key(&key, |l| l.0)
        .ok()
        .map(|i| &data::LOCALES[i])
}

fn decimal(out: &mut String, n: u32, pattern: &str, symbols: &str) -> Option<()> {
    let mut chars = symbols.chars();
    let zero = chars.next()? as u32;
    let gap = chars.next();
    let width = if pattern == "#,##,##0" { 2 } else { 3 };
    let s = n.to_string();
    for (i, d) in s.bytes().enumerate() {
        let left = s.len() - i;
        if let Some(separator) = gap
            && pattern != "#"
            && i != 0
            && left >= 3
            && (left - 3).is_multiple_of(width)
        {
            out.push(separator);
        }
        out.push(char::from_u32(zero + u32::from(d - b'0'))?);
    }
    Some(())
}

fn agreement<'a>(lang: &str, quotient: u32, choice: &'a str) -> Option<&'a str> {
    let (kind, forms) = choice.split_once(',')?;
    let number = PluralOperands::from_int(i64::from(quotient));
    let category = if kind == "ordinal" {
        ordinal_category(lang, &number)
    } else {
        plural_category(lang, &number)
    };
    let key = match category {
        PluralCategory::Zero => "zero",
        PluralCategory::One => "one",
        PluralCategory::Two => "two",
        PluralCategory::Few => "few",
        PluralCategory::Many => "many",
        PluralCategory::Other => "other",
    };
    let mut other = None;
    for form in forms.split_terminator('}') {
        let (label, value) = form.split_once('{')?;
        if label == key {
            return Some(value);
        }
        if label == "other" {
            other = Some(value);
        }
    }
    other
}

struct Spelling<'a> {
    lang: &'a str,
    book: Book,
    symbols: &'static str,
}

impl Spelling<'_> {
    fn render(&self, out: &mut String, id: usize, n: u32, depth: u8) -> Option<()> {
        let depth = depth.checked_sub(1)?;
        let rules = self.book.get(id)?;
        let i = rules.partition_point(|r| r.0 <= n).saturating_sub(1);
        let (base, mut divisor, mut body) = *rules.get(i)?;
        // ICU rolls a rule with a remainder substitution back at an exact multiple.
        if i > 0 && !base.is_multiple_of(divisor) && n.is_multiple_of(divisor) && body.contains('>')
        {
            (_, divisor, body) = rules[i - 1];
        }
        while let Some(pos) = body.find(['<', '>', '=', '$']) {
            out.push_str(&body[..pos]);
            let op = body.as_bytes()[pos] as char;
            let (target, tail) = body[pos + 1..].split_once(op)?;
            body = tail;
            if op == '$' {
                out.push_str(agreement(
                    self.lang,
                    n / divisor,
                    target.strip_prefix('(')?.strip_suffix(')')?,
                )?);
            } else if target.starts_with('#') {
                decimal(out, n, target, self.symbols)?;
            } else {
                let value = match op {
                    '<' => n / divisor,
                    '>' => n % divisor,
                    _ => n,
                };
                self.render(out, target.parse().ok()?, value, depth)?;
            }
        }
        out.push_str(body);
        Some(())
    }
}

// ECMA-376 §17.18.59 uses the language of the reference run. Word
// leaves spelled-out counters above 999,999 blank (MS-OI29500 §2.1.548 j).
pub(super) fn localized(number: u32, format: &str, language: Option<&str>) -> Option<String> {
    let numeric = format == "ordinal";
    if !numeric && number > 999_999 {
        return Some(String::new());
    }
    let name = language
        .filter(|s| !s.is_empty())
        .unwrap_or("en")
        .to_ascii_lowercase();
    let mut tags = name.split(['-', '_']);
    let lang = tags.next()?;
    let mut script = None;
    let mut region = None;
    for tag in tags.take_while(|t| t.len() > 1) {
        match tag.len() {
            4 if script.is_none() => script = Some(tag),
            2 | 3 if region.is_none() => region = Some(tag),
            _ => (),
        }
    }
    let script = script.or_else(|| data::script(lang, region))?;
    if (lang, script, format) == ("kl", "latn", "ordinalText") {
        // Only the attested short series. Preserve a diagnostic for other
        // counters instead of inferring an ordinal from the cardinal form.
        const SHORT: [&str; 19] = [
            "Siulleq",
            "Aappaa",
            "Pingajuat",
            "Sisamaat",
            "Tallimaat",
            "Arfernat",
            "Arfineq-aappaat",
            "Arfineq-pingajuat",
            "Qulingiluaat",
            "Qulingat",
            "Aqqarnat",
            "Aqqaneq-aappaat",
            "Aqqaneq-pingajuat",
            "Aqqaneq-sisamaat",
            "Aqqaneq-tallimaat",
            "Arfersarnat",
            "Arfersaneq-aappaat",
            "Arfersaneq-pingajuat",
            "Arfersaneq-sisamaat",
        ];
        return SHORT
            .get(number.checked_sub(1)? as usize)
            .map(|s| (*s).to_owned());
    }
    if lang == "zh" {
        if !matches!(script, "hans" | "hant") {
            return None;
        }
        return Some(if numeric {
            format!("第{number}")
        } else {
            let mut text = chinese_number(number, "chineseCounting");
            if script == "hant" {
                text = text.replace('万', "萬");
            }
            if format == "ordinalText" {
                format!("第{text}")
            } else {
                text
            }
        });
    }
    // A region may inherit spellings only within the requested script.
    let key = format!("{lang}-{script}");
    let &(_, book, roots, symbols) = region
        .and_then(|r| lookup(&format!("{key}-{r}")))
        .or_else(|| lookup(&key))?;
    let style = match format {
        "cardinalText" => 0,
        "ordinalText" => 1,
        _ => 2,
    };
    let engine = Spelling {
        lang,
        book: data::BOOKS[book],
        symbols,
    };
    let mut text = String::new();
    engine.render(&mut text, usize::try_from(roots[style]).ok()?, number, 48)?;
    if !numeric && let Some(first) = text.chars().next() {
        if matches!(lang, "tr" | "az") && first == 'i' {
            text.replace_range(..1, "İ");
        } else if first.is_lowercase() {
            text.replace_range(..first.len_utf8(), &first.to_uppercase().to_string());
        }
    }
    Some(text)
}
