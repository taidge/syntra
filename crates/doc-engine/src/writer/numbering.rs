//! WordprocessingML ST_NumberFormat (ECMA-376 I §17.18.59).
//! Lists and both kinds of notes share these rules. The counter and its
//! restart policy belong to the caller, independently of the displayed text.
use super::{Block, ListItem, ListItemLayout, ListLevel, WriterDocument};

pub(super) fn visit_layouts(blocks: &mut [Block], visit: &mut impl FnMut(&mut ListItemLayout)) {
    fn list(items: &mut [ListItem], visit: &mut impl FnMut(&mut ListItemLayout)) {
        for item in items {
            if let Some(layout) = &mut item.layout {
                visit(layout);
            }
            list(&mut item.children, visit);
        }
    }
    for block in blocks {
        match block {
            Block::List(l) => list(&mut l.items, visit),
            Block::Table(t) => {
                for cell in t.rows.iter_mut().flat_map(|r| &mut r.cells) {
                    visit_layouts(&mut cell.blocks, visit);
                }
            }
            Block::Blockquote(q) => visit_layouts(&mut q.blocks, visit),
            _ => {}
        }
    }
}

impl ListItemLayout {
    fn level<'a>(&self, series: &'a [Vec<ListLevel>]) -> Option<&'a ListLevel> {
        let pos = self.numbering?;
        series
            .get(pos.series)?
            .iter()
            .find(|rule| rule.level == pos.level)
    }

    pub fn label_separator(&self, series: &[Vec<ListLevel>]) -> &'static str {
        match self.level(series).and_then(|rule| rule.suffix.as_deref()) {
            Some("nothing") => "",
            Some("space") => " ",
            _ => "\t",
        }
    }

    /// Generate identical marker boxes for the browser, HTML and PDF renderers.
    pub fn label_style(&self, layout: &super::ProfessionalLayout) -> (String, &'static str) {
        let series = &layout.list_series;
        let rule = self.level(series);
        let mut style = String::from("white-space:pre;unicode-bidi:isolate;");
        if rule.and_then(|l| l.bold).or(self.label_bold) == Some(true) {
            style.push_str("font-weight:bold;");
        }
        if rule.and_then(|l| l.italic).or(self.label_italic) == Some(true) {
            style.push_str("font-style:italic;");
        }
        let suffix = self.label_separator(series);
        if suffix == "\t" {
            use std::fmt::Write;
            let format = &self.format;
            let start = (format.start_indent_pt.unwrap_or_default() * 20.).round() as i32;
            let origin = start.saturating_add(
                (format.first_line_indent_pt.unwrap_or_default() * 20.).round() as i32,
            );
            // The hanging indent is a virtual stop unless disabled in settings.
            let mut stops: Vec<_> = format
                .tabs
                .iter()
                .chain(rule.into_iter().flat_map(|r| &r.tabs).filter(|tab| {
                    format
                        .tabs
                        .binary_search_by_key(&tab.position, |t| t.position)
                        .is_err()
                }))
                .filter(|t| !matches!(t.kind.as_str(), "clear" | "bar"))
                .map(|t| t.position)
                .chain((!layout.ignore_numbering_indent && start > origin).then_some(start))
                .filter(|&stop| stop > origin)
                .map(|stop| (i64::from(stop) - i64::from(origin)) as f64 / 20.)
                .collect();
            stops.sort_unstable_by(f64::total_cmp);
            stops.dedup();
            let step = layout.default_tab_twips.unwrap_or(720).clamp(1, 31680) as i32;
            let phase = origin.rem_euclid(step) as f64 / 20.;
            let step = step as f64 / 20.;
            // Measure the shaped glyphs in the rendering engine. A stop becomes
            // eligible only when the preceding one cannot fit the label + 1pt.
            // After the last custom stop, resume the page-relative default grid.
            style.push_str("display:inline-block;text-indent:0pt;tab-size:0;--need:calc(var(--ink,size) + 1pt);--advance:");
            let grid = format!("calc(round(up,var(--need) + {phase}pt,{step}pt) - {phase}pt)");
            if let Some(first) = stops.first() {
                write!(style, "max({first}pt").unwrap();
                for (i, stop) in stops.iter().enumerate() {
                    let next = stops
                        .get(i + 1)
                        .map_or_else(|| grid.clone(), |n| format!("{n}pt"));
                    write!(style, ",{next} * max(0,sign(var(--need) - {stop}pt))").unwrap();
                }
                style.push(')');
            } else {
                style.push_str(&grid);
            }
            style.push_str(";width:calc-size(max-content,var(--advance));");
        }
        (style, suffix)
    }
}

impl WriterDocument {
    pub(super) fn refresh_list_labels(&mut self) {
        if self.professional.list_series.is_empty() {
            return;
        }
        let mut counters = std::collections::HashMap::<usize, ListCounters>::new();
        visit_layouts(&mut self.body, &mut |layout| {
            if let Some(pos) = layout.numbering
                && let Some(levels) = self.professional.list_series.get(pos.series)
            {
                layout.format.numbering_label = counters.entry(pos.series).or_default().advance(
                    levels,
                    pos.level,
                    layout.label_language.as_deref(),
                    |_, _| {},
                );
            }
        });
    }
}

/// One counter set per numbering instance, shared by import and revision
/// review. Physical paragraph order matters even across nested block trees.
#[derive(Default)]
pub struct ListCounters([Option<u32>; 9]);

impl ListCounters {
    pub fn advance(
        &mut self,
        levels: &[ListLevel],
        level: u32,
        language: Option<&str>,
        unsupported: impl FnMut(u32, &str),
    ) -> Option<String> {
        self.step(levels, level)?;
        self.label(levels, level, language, unsupported, |_, _| {})
    }

    pub(super) fn step(&mut self, levels: &[ListLevel], level: u32) -> Option<()> {
        let rule = levels.iter().find(|r| r.level == level)?;
        // MS-OI29500 §2.1.282. A restart also fires for any ancestor
        // above the trigger. Continuous levels never lose their counter.
        for r in levels {
            if r.restart_after.is_some_and(|trigger| level <= trigger)
                && let Some(value) = self.0.get_mut(r.level as usize)
            {
                *value = None;
            }
        }
        let value = self.0.get_mut(level as usize)?;
        *value = Some(value.map_or(rule.start, |n| n.saturating_add(1)));
        Some(())
    }

    // Keep token boundaries for REF. Formatted letters and Roman numerals
    // must remain distinguishable from literal text in the level template.
    pub(super) fn label(
        &self,
        levels: &[ListLevel],
        level: u32,
        language: Option<&str>,
        mut unsupported: impl FnMut(u32, &str),
        mut token: impl FnMut(usize, std::ops::Range<usize>),
    ) -> Option<String> {
        let find = |n| levels.iter().find(|r| r.level == n);
        let rule = find(level)?;
        match rule.format.as_str() {
            "none" => return None,
            "bullet" => {
                // PUA bullet glyphs need the original symbol font. Keep the
                // actual glyph in the rule and use a safe preview substitute.
                return Some(
                    if rule
                        .text
                        .chars()
                        .any(|c| ('\u{f000}'..='\u{f8ff}').contains(&c))
                    {
                        "•".into()
                    } else {
                        rule.text.clone()
                    },
                );
            }
            _ => {}
        }
        // Only expand placeholders in lvlText, never in the resulting labels.
        let mut text = rule.text.as_str();
        let mut label = String::new();
        while let Some((literal, rest)) = text.split_once('%') {
            label.push_str(literal);
            text = rest;
            let Some(digit @ b'1'..=b'9') = text.as_bytes().first().copied() else {
                label.push('%');
                continue;
            };
            let n = u32::from(digit - b'1');
            if n > level {
                return None;
            }
            let Some(source) = find(n) else {
                label.push('%');
                continue;
            };
            text = &text[1..];
            if source.format == "none" {
                continue;
            }
            let number = self.0[n as usize].unwrap_or(source.start);
            let lang = source.language.as_deref().or(language);
            let format = if rule.legal {
                "decimal"
            } else {
                &source.format
            };
            let start = label.len();
            match try_format_number(number, format, source.pattern.as_deref(), lang) {
                Some(token) => label.push_str(&token),
                None => {
                    unsupported(n, lang.unwrap_or("en"));
                    label.push_str(&number.to_string());
                }
            }
            token(n as usize, start..label.len());
        }
        label.push_str(text);
        Some(label)
    }
}

const STEMS: &str = "甲乙丙丁戊己庚辛壬癸";
const BRANCHES: &str = "子丑寅卯辰巳午未申酉戌亥";

pub fn format_list_number(
    number: u32,
    format: &str,
    pattern: Option<&str>,
    language: Option<&str>,
) -> String {
    try_format_number(number, format, pattern, language).unwrap_or_else(|| number.to_string())
}

// A list level or note contributes a single number to XSLT xsl:number
// (§7.7.1). Use the first format token and the outer punctuation only.
// Bound repeated expansion of a shared, document-supplied pattern.
fn custom(number: u32, pattern: &str) -> Option<String> {
    use intl::unicode;
    if pattern.len() > 256 {
        return None;
    }
    let alphanumeric = |c| unicode::is_letter(c) || unicode::is_numeric(c);
    let rest = pattern.trim_start_matches(|c| !alphanumeric(c));
    let prefix = &pattern[..pattern.len() - rest.len()];
    let suffix = &rest[rest.trim_end_matches(|c| !alphanumeric(c)).len()..];
    let token = &rest[..rest.find(|c| !alphanumeric(c)).unwrap_or(rest.len())];
    let value = match token {
        "" => number.to_string(),
        "a" | "A" | "ア" | "あ" => {
            let alphabet = match token {
                "a" => "abcdefghijklmnopqrstuvwxyz",
                "A" => "ABCDEFGHIJKLMNOPQRSTUVWXYZ",
                "ア" => {
                    "アイウエオカキクケコサシスセソタチツテトナニヌネノハヒフヘホマミムメモヤユヨラリルレロワヲン"
                }
                _ => {
                    "あいうえおかきくけこさしすせそたちつてとなにぬねのはひふへほまみむめもやゆよらりるれろわをん"
                }
            };
            let size = alphabet.chars().count() as u32;
            let mut digits = Vec::new();
            let mut n = number;
            while n > 0 {
                n -= 1;
                digits.push(alphabet.chars().nth((n % size) as usize)?);
                n /= size;
            }
            if digits.is_empty() {
                "0".into()
            } else {
                digits.into_iter().rev().collect()
            }
        }
        "i" | "I" => format_list_number(
            number,
            if token == "I" {
                "upperRoman"
            } else {
                "lowerRoman"
            },
            None,
            None,
        ),
        _ => {
            let one = token.chars().next_back()?;
            let zero = char::from_u32(one as u32 - 1)?;
            if !unicode::is_decimal_digit(one)
                || unicode::numeric_value(one)?.numerator != 1
                || !token[..token.len() - one.len_utf8()]
                    .chars()
                    .all(|c| c == zero)
            {
                return None;
            }
            let width = token.chars().count();
            format!("{number:0width$}")
                .bytes()
                .map(|d| char::from_u32(zero as u32 + u32::from(d - b'0')))
                .collect::<Option<String>>()?
        }
    };
    Some(format!("{prefix}{value}{suffix}"))
}

mod spelling;

pub fn try_format_number(
    number: u32,
    format: &str,
    pattern: Option<&str>,
    language: Option<&str>,
) -> Option<String> {
    let digits = |set: &str| {
        number
            .to_string()
            .bytes()
            .map(|n| set.chars().nth((n - b'0') as usize).unwrap())
            .collect::<String>()
    };
    let single = |set: &str| {
        number
            .checked_sub(1)
            .and_then(|i| set.chars().nth(i as usize))
            .map_or_else(|| number.to_string(), |ch| ch.to_string())
    };
    // Word repeats the selected character (Z, AA, BB), not a radix-26
    // column address. Bound expansion even for untrusted numStart values.
    let repeated = |set: &str| {
        let n = number.saturating_sub(1) as usize;
        let size = set.chars().count();
        if number == 0 || n / size >= 128 {
            return number.to_string();
        }
        set.chars()
            .nth(n % size)
            .unwrap()
            .to_string()
            .repeat(1 + n / size)
    };
    Some(match format {
        "custom" => return custom(number, pattern?),
        "ordinal" | "ordinalText" | "cardinalText" => {
            return spelling::localized(number, format, language);
        }
        "decimal" | "decimalHalfWidth" | "bullet" | "bahtText" | "dollarText" => number.to_string(),
        "decimalZero" => format!("{number:02}"),
        "none" => String::new(),
        "numberInDash" => format!("- {number} -"),
        "hex" if number > 65535 => String::new(),
        "hex" => format!("{number:X}"),
        "chicago" if number > 116 => String::new(),
        "chicago" => repeated("*†‡§"),
        "lowerLetter" => repeated("abcdefghijklmnopqrstuvwxyz"),
        "upperLetter" => repeated("ABCDEFGHIJKLMNOPQRSTUVWXYZ"),
        "russianLower" => repeated("абвгдежзиклмнопрстуфхцчшщыэюя"),
        "russianUpper" => repeated("АБВГДЕЖЗИКЛМНОПРСТУФХЦЧШЩЫЭЮЯ"),
        "decimalEnclosedCircle" => single("①②③④⑤⑥⑦⑧⑨⑩⑪⑫⑬⑭⑮⑯⑰⑱⑲⑳"),
        "decimalEnclosedCircleChinese" => single("①②③④⑤⑥⑦⑧⑨⑩"),
        "decimalEnclosedFullstop" => single("⒈⒉⒊⒋⒌⒍⒎⒏⒐⒑⒒⒓⒔⒕⒖⒗⒘⒙⒚⒛"),
        "decimalEnclosedParen" => single("⑴⑵⑶⑷⑸⑹⑺⑻⑼⑽⑾⑿⒀⒁⒂⒃⒄⒅⒆⒇"),
        "ideographEnclosedCircle" => single("㈠㈡㈢㈣㈤㈥㈦㈧㈨㈩"),
        "ideographTraditional" => single(STEMS),
        "ideographZodiac" => single(BRANCHES),
        "ideographZodiacTraditional" if number > 0 => {
            let i = (number - 1) as usize;
            [
                STEMS.chars().nth(i % 10).unwrap(),
                BRANCHES.chars().nth(i % 12).unwrap(),
            ]
            .into_iter()
            .collect()
        }
        "decimalFullWidth" => digits("０１２３４５６７８９"),
        "hindiNumbers" => digits("०१२३४५६७८९"),
        "thaiNumbers" => digits("๐๑๒๓๔๕๖๗๘๙"),
        "ideographDigital" => digits("〇一二三四五六七八九"),
        "taiwaneseDigital" => digits("○一二三四五六七八九"),
        "koreanDigital" => digits("영일이삼사오육칠팔구"),
        "koreanDigital2" => digits("零一二三四五六七八九"),
        "chineseCounting" | "taiwaneseCounting" if number >= 100 || number == 0 => {
            digits("○一二三四五六七八九")
        }
        "chineseCounting" | "taiwaneseCounting" => chinese_number(number, "chineseCounting"),
        "chineseCountingThousand"
        | "taiwaneseCountingThousand"
        | "chineseLegalSimplified"
        | "ideographLegalTraditional" => chinese_number(number, format),
        "lowerRoman" | "upperRoman" if (1..4000).contains(&number) => {
            let mut value = number;
            let mut result = String::new();
            for (amount, symbol) in [
                (1000, "M"),
                (900, "CM"),
                (500, "D"),
                (400, "CD"),
                (100, "C"),
                (90, "XC"),
                (50, "L"),
                (40, "XL"),
                (10, "X"),
                (9, "IX"),
                (5, "V"),
                (4, "IV"),
                (1, "I"),
            ] {
                while value >= amount {
                    value -= amount;
                    result.push_str(symbol);
                }
            }
            if format == "lowerRoman" {
                result.to_ascii_lowercase()
            } else {
                result
            }
        }
        _ => return None,
    })
}

fn chinese_number(n: u32, format: &str) -> String {
    if n > 999_999 {
        return String::new();
    }
    let (digits, units) = match format {
        "chineseLegalSimplified" => ("零壹贰叁肆伍陆柒捌玖", "拾佰仟萬"),
        "ideographLegalTraditional" => ("零壹貳叁肆伍陸柒捌玖", "拾佰仟萬"),
        "taiwaneseCountingThousand" => ("零一二三四五六七八九", "十百千萬"),
        _ => ("零一二三四五六七八九", "十百千万"),
    };
    if n == 0 {
        return "零".into();
    }
    let mut text = String::new();
    let mut last = None;
    for i in (0..6).rev() {
        let d = (n / 10u32.pow(i) % 10) as usize;
        if d != 0 {
            if last.is_some_and(|j| {
                j > i + 1 && !(j == 4 && format == "chineseCountingThousand" && n < 100_000)
            }) {
                text.push('零');
            }
            if !(format == "chineseCounting" && i % 4 == 1 && last.is_none() && d == 1) {
                text.push(digits.chars().nth(d).unwrap());
            }
            if i != 0 && i != 4 {
                text.push(units.chars().nth((i % 4 - 1) as usize).unwrap());
            }
            last = Some(i);
        }
        if i == 4 && n >= 10_000 {
            last = Some(4);
            text.push(units.chars().last().unwrap());
        }
    }
    text
}
