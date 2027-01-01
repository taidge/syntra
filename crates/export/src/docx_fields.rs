//! Word fields in body text and running paragraphs. Keep instruction fragments separate from
//! cached results, including when a branch contains more fields.
use super::*;
use std::fmt::Write as _;
use syntra_doc_engine::writer::{
    FieldRun, FieldSymbols, PageComparison as Op, PageCondition, PageField, PageFormat,
    PageOperand, ReferenceContext, ReferenceNumber, RunningParagraph, RunningSpan, RunningStyle,
    RunningText, SequenceAction, bookmark_name, sequence_name, valid_page_formula,
};

// Field nesting uses sibling runs, so the XML depth limit cannot bound it.
const MAX_DEPTH: usize = 12;
const OPS: &[(&str, Op)] = &[
    ("=", Op::Equal),
    ("<>", Op::NotEqual),
    ("<", Op::Less),
    (">", Op::Greater),
    ("<=", Op::LessEqual),
    (">=", Op::GreaterEqual),
];

fn instr(xml: &mut String, s: &str) {
    if !s.is_empty() {
        write!(
            xml,
            r#"<w:r><w:instrText xml:space="preserve">{}</w:instrText></w:r>"#,
            escape_xml(s)
        )
        .unwrap();
    }
}

fn unquoted(symbols: FieldSymbols, runs: &[FieldRun]) -> bool {
    matches!(
        runs,
        [FieldRun::Field { .. }
            | FieldRun::Reference { .. }
            | FieldRun::If(_)
            | FieldRun::Formula { .. }
            | FieldRun::Sequence { .. }]
    ) || matches!(runs,[FieldRun::Text(t)] if symbols.parse(t).is_some() || bookmark_name(t))
}

#[derive(Clone, Copy)]
enum Story<'a> {
    Body { result_run: &'a str },
    Running { properties: &'a str },
}

fn argument(
    symbols: FieldSymbols,
    xml: &mut String,
    runs: &[FieldRun],
    quoted: bool,
    depth: usize,
    story: Story<'_>,
) -> Result<(), String> {
    if !quoted && !unquoted(symbols, runs) {
        return Err("Invalid unquoted Word IF operand".into());
    }
    let mut s = String::from(if quoted { " \"" } else { " " });
    for r in runs {
        if let FieldRun::Text(t) = r {
            for c in t.chars() {
                if matches!(c, '\\' | '"') {
                    s.push('\\');
                }
                s.push(c);
            }
        } else {
            instr(xml, &s);
            s.clear();
            write_run(symbols, xml, r, depth, story)?;
        }
    }
    if quoted {
        s.push('"');
    }
    instr(xml, &s);
    Ok(())
}

fn write_format(code: &mut String, format: Option<&PageFormat>) -> Result<(), String> {
    match format {
        None => {}
        Some(PageFormat::General(s)) if !s.is_empty() && s.chars().all(|c| c.is_alphanumeric()) => {
            write!(code, r" \* {s}").unwrap()
        }
        Some(PageFormat::Picture(s)) if !s.contains('"') => write!(code, r#" \# "{s}""#).unwrap(),
        _ => return Err("Invalid DOCX page field switch".into()),
    }
    Ok(())
}

fn write_run(
    symbols: FieldSymbols,
    xml: &mut String,
    run: &FieldRun,
    depth: usize,
    story: Story<'_>,
) -> Result<(), String> {
    let props = match story {
        Story::Running { properties } if depth == 0 => properties,
        _ => "",
    };
    if let FieldRun::Text(t) = run {
        write!(xml, "<w:r>{props}").unwrap();
        write_text_nodes(t, "t", xml);
        xml.push_str("</w:r>");
        return Ok(());
    }
    if depth >= MAX_DEPTH {
        return Err("Word page fields nested too deeply".into());
    }
    let body = matches!(story, Story::Body { .. });
    let dirty = if body { r#" w:dirty="true""# } else { "" };
    write!(
        xml,
        r#"<w:r>{props}<w:fldChar w:fldCharType="begin"{dirty}/></w:r>"#
    )
    .unwrap();
    match run {
        FieldRun::Text(_) => unreachable!(),
        _ if !body && run.writes_sequence() => {
            return Err("Unsupported running sequence".into());
        }
        FieldRun::Reference { .. } | FieldRun::Sequence { .. } | FieldRun::Field { .. } => {
            instr(xml, &simple_code(run, symbols)?)
        }
        FieldRun::Formula { parts, format } => {
            if !valid_page_formula(parts, symbols) {
                return Err("Invalid Word page formula".into());
            }
            for part in parts {
                if let FieldRun::Text(t) = part {
                    instr(xml, t);
                } else {
                    write_run(symbols, xml, part, depth + 1, story)?;
                }
            }
            let mut suffix = String::new();
            write_format(&mut suffix, format.as_ref())?;
            instr(xml, &suffix);
        }
        FieldRun::If(condition) => {
            instr(xml, "IF");
            argument(
                symbols,
                xml,
                &condition.left.runs,
                condition.left.quoted,
                depth + 1,
                story,
            )?;
            let op = OPS.iter().find(|(_, op)| *op == condition.op).unwrap().0;
            instr(xml, &format!(" {op}"));
            argument(
                symbols,
                xml,
                &condition.right.runs,
                condition.right.quoted,
                depth + 1,
                story,
            )?;
            argument(symbols, xml, &condition.yes, true, depth + 1, story)?;
            argument(symbols, xml, &condition.no, true, depth + 1, story)?;
        }
    }
    if let Story::Body { result_run: result } = story
        && depth == 0
    {
        write!(
            xml,
            r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>{result}"#
        )
        .unwrap();
    } else if !props.is_empty() {
        write!(
            xml,
            r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r>{props}</w:r>"#
        )
        .unwrap();
    }
    xml.push_str(r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#);
    Ok(())
}

pub(super) fn running_xml(
    header: bool,
    part: &RunningText,
    symbols: FieldSymbols,
) -> Result<String, String> {
    let tag = if header { "hdr" } else { "ftr" };
    let mut xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:{tag} xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">"#
    );
    if part.paragraphs.is_empty() {
        xml.push_str("<w:p/>");
    }
    for p in &part.paragraphs {
        let properties = paragraph_properties_xml(
            p.alignment(usize::from(!header)),
            p.spacing(),
            Some(&p.format),
        );
        write!(xml, "<w:p><w:pPr>{properties}</w:pPr>").unwrap();
        for span in &p.runs {
            let mut props = String::new();
            if let Some(style) = &span.style {
                props.push_str("<w:rPr>");
                styles::write_faces(&mut props, &style.typography);
                if style.strike {
                    props.push_str("<w:strike/>");
                }
                if let Some(color) = &style.color {
                    if !valid_hex_color(color) {
                        return Err("Invalid running text color".into());
                    }
                    write!(props, r#"<w:color w:val="{color}"/>"#).unwrap();
                }
                let t = &style.typography;
                if [t.size, t.complex_size]
                    .into_iter()
                    .flatten()
                    .any(|n| !(1.0..=819.).contains(&n))
                {
                    return Err("Invalid running text size".into());
                }
                styles::write_sizes(&mut props, t);
                if style.underline {
                    props.push_str(r#"<w:u w:val="single"/>"#);
                }
                styles::flag(&mut props, "rtl", style.rtl);
                styles::flag(&mut props, "cs", style.complex_script);
                props.push_str(&styles::language_xml(t));
                props.push_str("</w:rPr>");
            }
            write_run(
                symbols,
                &mut xml,
                &span.value,
                0,
                Story::Running { properties: &props },
            )?;
        }
        xml.push_str("</w:p>");
    }
    write!(xml, "</w:{tag}>").unwrap();
    Ok(xml)
}

pub(super) fn inline_xml(
    field: &FieldRun,
    symbols: FieldSymbols,
    result: &str,
) -> Result<String, String> {
    if !field.supported_in_body() {
        return Err("Unsupported inline field".into());
    }
    let complex = match field {
        FieldRun::If(_) => true,
        FieldRun::Formula { parts, .. } => !matches!(parts.as_slice(), [FieldRun::Text(_)]),
        _ => false,
    };
    if complex {
        let mut xml = String::new();
        write_run(
            symbols,
            &mut xml,
            field,
            0,
            Story::Body { result_run: result },
        )?;
        return Ok(xml);
    }
    let code = escape_xml(&simple_code(field, symbols)?);
    Ok(format!(
        r#"<w:fldSimple w:instr=" {code} " w:dirty="true">{result}</w:fldSimple>"#
    ))
}

fn simple_code(field: &FieldRun, symbols: FieldSymbols) -> Result<String, String> {
    let (mut code, format) = match field {
        FieldRun::Field { kind, format } => (
            match kind {
                PageField::Page => "PAGE",
                PageField::NumPages => "NUMPAGES",
                PageField::SectionPages => "SECTIONPAGES",
            }
            .to_owned(),
            format.as_ref(),
        ),
        FieldRun::Formula { parts, format } => {
            let [FieldRun::Text(code)] = parts.as_slice() else {
                return Err("Expected a simple formula".into());
            };
            if !valid_page_formula(parts, symbols) {
                return Err("Invalid formula field".into());
            }
            (code.trim().to_owned(), format.as_ref())
        }
        FieldRun::Sequence {
            name,
            action,
            hidden,
            format,
        } => {
            if !sequence_name(name) {
                return Err("Invalid sequence name".into());
            }
            let mut code = format!("SEQ {name}");
            match action {
                SequenceAction::Bookmark(target) => {
                    if !bookmark_name(target) {
                        return Err("Invalid SEQ bookmark name".into());
                    }
                    write!(code, " {target}").unwrap()
                }
                // Explicit next also keeps an unformatted SEQ live in
                // readers that treat a bare identifier as cached text.
                SequenceAction::Next => code.push_str(r" \n"),
                SequenceAction::Repeat => code.push_str(r" \c"),
                SequenceAction::Restart(n) => write!(code, r" \r {n}").unwrap(),
                SequenceAction::AfterHeading(n @ 1..=9) => write!(code, r" \s {n}").unwrap(),
                _ => return Err("Invalid SEQ heading level".into()),
            }
            if *hidden {
                code.push_str(r" \h");
            }
            (code, format.as_ref())
        }
        FieldRun::Reference {
            name,
            position,
            number,
        } if bookmark_name(name) => {
            let mut code = format!("REF {name}");
            if let Some(number) = number {
                code.push_str(match number.context {
                    ReferenceContext::Current => r" \n",
                    ReferenceContext::Relative => r" \r",
                    ReferenceContext::Full => r" \w",
                });
                if number.trim {
                    code.push_str(r" \t");
                }
            }
            if *position {
                code.push_str(r" \p");
            }
            (code, None)
        }
        _ => return Err("Expected a simple field".into()),
    };
    write_format(&mut code, format)?;
    Ok(code)
}

fn sequence(code: &str) -> Option<FieldRun> {
    let code = code.trim();
    let (kind, tail) = code.split_once(char::is_whitespace)?;
    if !kind.eq_ignore_ascii_case("SEQ") {
        return None;
    }
    let (name, rest) = argument_token(tail)?;
    if !sequence_name(name) {
        return None;
    }
    let mut flags = SequenceFlags::default();
    let mut rest = rest.trim_start();
    if !rest.is_empty() && !rest.starts_with('\\') {
        let (target, tail) = argument_token(rest)?;
        if !bookmark_name(target) {
            return None;
        }
        flags.action = Some(SequenceAction::Bookmark(target.to_owned()));
        rest = tail;
    }
    let format = parse_switches(rest, Some(&mut flags))?;
    Some(FieldRun::Sequence {
        name: name.into(),
        action: flags.action.unwrap_or(SequenceAction::Next),
        hidden: flags.hidden,
        format,
    })
}

// A field spans sibling runs. Consume its cache only after recognizing the
// complete instruction. Unknown fields retain their visible result.
#[derive(Default)]
pub(super) struct BodyField {
    pub(super) used_cache: bool,
    stack: Vec<Frame>,
    pub(super) unsupported_nested: bool,
    pending: Option<FieldRun>,
    symbols: FieldSymbols,
    pub(super) unsupported_fields: std::collections::BTreeSet<&'static str>,
    suppress: bool,
}

impl BodyField {
    pub(super) fn new(symbols: FieldSymbols) -> Self {
        Self {
            symbols,
            ..Self::default()
        }
    }

    pub(super) fn simple(&mut self, tag: &BytesStart) -> Result<(), String> {
        self.begin()?;
        self.instruction(&attr_val(tag, b"instr").unwrap_or_default());
        self.separate();
        Ok(())
    }

    pub(super) fn begin(&mut self) -> Result<(), String> {
        if self.stack.len() >= MAX_DEPTH {
            return Err("Word body fields nested too deeply".into());
        }
        self.stack.push(Frame::default());
        Ok(())
    }

    pub(super) fn instruction(&mut self, code: &str) {
        if let Some(top) = self.stack.last_mut()
            && !top.cached
        {
            push_text(&mut top.parts, code);
        }
    }

    pub(super) fn separate(&mut self) {
        let outer = self.stack.len() == 1;
        let Some(top) = self.stack.last_mut() else {
            return;
        };
        if top.cached {
            return;
        }
        if outer {
            let frame = std::mem::take(top);
            let nested =
                frame.invalid || frame.parts.iter().any(|r| !matches!(r, FieldRun::Text(_)));
            let op = match frame.parts.first() {
                Some(FieldRun::Text(t)) => t.split_whitespace().next().and_then(|op| {
                    ["REF", "SEQ"]
                        .into_iter()
                        .find(|name| op.eq_ignore_ascii_case(name))
                }),
                _ => None,
            };
            self.pending = frame.parse(self.symbols);
            self.suppress = self.pending.is_some();
            self.used_cache |= !self.suppress;
            if !self.suppress
                && let Some(name) = op
            {
                self.unsupported_fields.insert(name);
            }
            self.unsupported_nested |= !self.suppress && nested;
        }
        top.cached = true;
    }

    pub(super) fn in_result(&self) -> bool {
        // A child's cached result belongs to the instruction, never to
        // the paragraph, even if the parent must fall back to its cache.
        self.suppress || self.stack.first().is_some_and(|outer| !outer.cached)
    }

    pub(super) fn unclosed(&self) -> bool {
        self.suppress || self.stack.len() > 1
    }

    pub(super) fn emit(
        &mut self,
        pieces: &mut Vec<TextRun>,
        props: &RunProperties,
        theme: &DocumentFonts,
    ) {
        if self.stack.len() == 1
            && let Some(field) = self.pending.take()
        {
            // Resolve the same font as a digit, but store only the object.
            props.append_text(pieces, &mut String::from("0"), theme);
            let run = pieces.last_mut().unwrap();
            run.text = OBJECT.into();
            run.field = Some(Box::new(field));
        }
    }

    pub(super) fn end(
        &mut self,
        pieces: &mut Vec<TextRun>,
        props: &RunProperties,
        theme: &DocumentFonts,
    ) {
        if self.stack.len() == 1 {
            self.separate();
            self.emit(pieces, props, theme);
            self.suppress = false;
        }
        if let Some(frame) = self.stack.pop()
            && let Some(parent) = self.stack.last_mut()
            && !parent.cached
            && !parent.invalid
        {
            if let Some(run) = frame.parse(self.symbols) {
                parent.parts.push(run);
            } else {
                parent.invalid = true;
            }
        }
    }
}

fn page_field(code: &str) -> Option<FieldRun> {
    let code = code.trim();
    let (name, rest) = code.split_at(
        code.find([' ', '\t', '\n', '\r', '\\'])
            .unwrap_or(code.len()),
    );
    let kind = match name.to_ascii_uppercase().as_str() {
        "REF" => {
            let (name, mut tail) = argument_token(rest)?;
            let mut position = false;
            let mut context = None;
            let mut trim = false;
            while let Some(s) = tail.trim_start().strip_prefix('\\') {
                let (switch, rest) = argument_token(s)?;
                tail = rest;
                match switch.to_ascii_lowercase().as_str() {
                    "p" if !position => position = true,
                    "t" if !trim => trim = true,
                    "n" if context.is_none() => context = Some(ReferenceContext::Current),
                    "r" if context.is_none() => context = Some(ReferenceContext::Relative),
                    "w" if context.is_none() => context = Some(ReferenceContext::Full),
                    "*" => {
                        let (format, rest) = argument_token(tail)?;
                        if !matches!(
                            format.to_ascii_uppercase().as_str(),
                            "MERGEFORMAT" | "CHARFORMAT"
                        ) {
                            return None;
                        }
                        tail = rest;
                    }
                    _ => return None,
                }
            }
            return (bookmark_name(name) && tail.trim().is_empty() && (!trim || context.is_some()))
                .then(|| FieldRun::Reference {
                    name: name.to_owned(),
                    position,
                    number: context.map(|context| ReferenceNumber { context, trim }),
                });
        }
        "PAGE" => PageField::Page,
        "NUMPAGES" => PageField::NumPages,
        "SECTIONPAGES" => PageField::SectionPages,
        _ => return None,
    };
    Some(FieldRun::Field {
        kind,
        format: switches(rest)?,
    })
}

#[derive(Default)]
struct SequenceFlags {
    action: Option<SequenceAction>,
    hidden: bool,
}

fn argument_token(args: &str) -> Option<(&str, &str)> {
    let args = args.trim_start();
    if let Some(quoted) = args.strip_prefix('"') {
        quoted.split_once('"')
    } else {
        Some(
            args.split_at(
                args.find(|c: char| c.is_whitespace() || c == '\\')
                    .unwrap_or(args.len()),
            ),
        )
    }
}

fn switches(rest: &str) -> Option<Option<PageFormat>> {
    parse_switches(rest, None)
}

fn parse_switches(
    mut rest: &str,
    mut sequence: Option<&mut SequenceFlags>,
) -> Option<Option<PageFormat>> {
    let mut format = None;
    while let Some(switch) = rest.trim_start().strip_prefix('\\') {
        let (marker, args) = switch.split_at_checked(1)?;
        if let Some(flags) = sequence.as_deref_mut()
            && !matches!(marker, "#" | "*")
        {
            rest = args;
            let action = match marker.to_ascii_lowercase().as_str() {
                "h" => {
                    flags.hidden = true;
                    continue;
                }
                "c" => SequenceAction::Repeat,
                "n" => SequenceAction::Next,
                "r" | "s" => {
                    let (n, tail) = argument_token(args)?;
                    rest = tail;
                    if marker.eq_ignore_ascii_case("r") {
                        SequenceAction::Restart(n.parse().ok()?)
                    } else {
                        let level = n.parse().ok()?;
                        if !(1..=9).contains(&level) {
                            return None;
                        }
                        SequenceAction::AfterHeading(level)
                    }
                }
                _ => return None,
            };
            if flags.action.replace(action).is_some() {
                return None;
            }
            continue;
        }
        let argument;
        (argument, rest) = argument_token(args)?;
        match marker {
            "#" => format = Some(PageFormat::Picture(argument.to_owned())),
            "*" if argument.eq_ignore_ascii_case("MERGEFORMAT")
                || argument.eq_ignore_ascii_case("CHARFORMAT") => {}
            "*" if !argument.is_empty() && argument.chars().all(|c| c.is_alphanumeric()) => {
                format.get_or_insert_with(|| PageFormat::General(argument.to_owned()));
            }
            _ => return None,
        }
    }
    rest.trim().is_empty().then_some(format)
}

fn push_text(runs: &mut Vec<FieldRun>, text: &str) {
    if let Some(FieldRun::Text(t)) = runs.last_mut() {
        t.push_str(text);
    } else if !text.is_empty() {
        runs.push(FieldRun::Text(text.to_owned()));
    }
}

fn word(token: &PageOperand) -> Option<&str> {
    match token.runs.as_slice() {
        [FieldRun::Text(s)] if !token.quoted => Some(s),
        _ => None,
    }
}

// Nested fields are already tokens. In particular a quote or an operator
// inside a nested field result must never change the surrounding expression.
fn condition(parts: Vec<FieldRun>, symbols: FieldSymbols) -> Option<FieldRun> {
    let mut tokens = Vec::new();
    let mut arg = PageOperand::default();
    let mut pending = String::new();
    let mut quoted = false;
    let finish = |tokens: &mut Vec<PageOperand>, arg: &mut PageOperand, pending: &mut String| {
        if !pending.is_empty() {
            arg.runs.push(FieldRun::Text(std::mem::take(pending)));
        }
        if arg.quoted || !arg.runs.is_empty() {
            tokens.push(std::mem::take(arg));
        }
    };
    for part in parts {
        let FieldRun::Text(s) = part else {
            if !pending.is_empty() {
                arg.runs.push(FieldRun::Text(std::mem::take(&mut pending)));
            }
            arg.runs.push(part);
            continue;
        };
        let mut chars = s.chars().peekable();
        while let Some(c) = chars.next() {
            if tokens.len() > 7 {
                return None;
            }
            match c {
                '"' => {
                    finish(&mut tokens, &mut arg, &mut pending);
                    quoted = !quoted;
                    arg.quoted = quoted;
                }
                '\\' if quoted && matches!(chars.peek(), Some('"' | '\\')) => {
                    pending.push(chars.next()?)
                }
                _ if quoted => pending.push(c),
                _ if c.is_whitespace() => finish(&mut tokens, &mut arg, &mut pending),
                '=' | '<' | '>' if tokens.len() <= 2 => {
                    finish(&mut tokens, &mut arg, &mut pending);
                    pending.push(c);
                    if matches!(chars.peek(), Some('>' | '=')) {
                        pending.push(chars.next()?);
                    }
                    finish(&mut tokens, &mut arg, &mut pending);
                }
                _ => pending.push(c),
            }
        }
    }
    if quoted {
        return None;
    }
    finish(&mut tokens, &mut arg, &mut pending);
    if let [.., flag, value] = tokens.as_slice()
        && word(flag) == Some(r"\*")
        && word(value).is_some_and(|s| {
            s.eq_ignore_ascii_case("MERGEFORMAT") || s.eq_ignore_ascii_case("CHARFORMAT")
        })
    {
        tokens.truncate(tokens.len() - 2);
    }
    if !(5..=6).contains(&tokens.len()) || !word(&tokens[0])?.eq_ignore_ascii_case("IF") {
        return None;
    }
    let mut args = tokens.into_iter().skip(1);
    let left = args.next()?;
    let symbol = args.next()?;
    let symbol = word(&symbol)?;
    let op = OPS.iter().find(|(s, _)| *s == symbol)?.1;
    let right = args.next()?;
    for value in [&left, &right] {
        if !value.quoted && !unquoted(symbols, &value.runs) {
            return None;
        }
    }
    Some(FieldRun::If(Box::new(PageCondition {
        left,
        op,
        right,
        yes: args.next()?.runs,
        no: args.next().unwrap_or_default().runs,
    })))
}

#[derive(Default)]
struct Frame {
    parts: Vec<FieldRun>,
    cached: bool,
    invalid: bool,
}
impl Frame {
    fn parse(mut self, symbols: FieldSymbols) -> Option<FieldRun> {
        if self.invalid {
            return None;
        }
        if let [FieldRun::Text(s)] = self.parts.as_slice()
            && let Some(field) = page_field(s).or_else(|| sequence(s))
        {
            return Some(field);
        }
        if matches!(self.parts.first(), Some(FieldRun::Text(t)) if t.trim_start().starts_with('='))
        {
            let mut format = None;
            if let Some(FieldRun::Text(t)) = self.parts.last_mut()
                && let Some(idx) = t.find('\\')
            {
                format = switches(&t[idx..])?;
                t.truncate(t[..idx].trim_end().len());
                if t.is_empty() {
                    self.parts.pop();
                }
            }
            return valid_page_formula(&self.parts, symbols).then_some(FieldRun::Formula {
                parts: self.parts,
                format,
            });
        }
        condition(self.parts, symbols)
    }
}

fn weight(runs: &[FieldRun]) -> usize {
    let mut bytes = std::mem::size_of_val(runs);
    for run in runs {
        bytes += match run {
            FieldRun::Text(s) | FieldRun::Reference { name: s, .. } => s.len(),
            FieldRun::Sequence {
                name,
                action,
                format,
                ..
            } => {
                let target = if let SequenceAction::Bookmark(s) = action {
                    s.len()
                } else {
                    0
                };
                name.len() + target + format.as_ref().map_or(0, |f| f.pattern().len())
            }
            FieldRun::Field { format, .. } => format.as_ref().map_or(0, |fmt| fmt.pattern().len()),
            FieldRun::Formula { parts, format } => {
                weight(parts) + format.as_ref().map_or(0, |fmt| fmt.pattern().len())
            }
            FieldRun::If(c) => {
                std::mem::size_of::<PageCondition>()
                    + weight(&c.left.runs)
                    + weight(&c.right.runs)
                    + weight(&c.yes)
                    + weight(&c.no)
            }
        };
    }
    bytes
}

pub(super) fn read(
    xml: &str,
    path: &str,
    styles: &ImportStyles,
    symbols: FieldSymbols,
    mut warn: impl FnMut(Diagnostic),
) -> Result<(RunningText, usize), Diagnostic> {
    let resolve = |props: &RunProperties| {
        let style = RunningStyle {
            typography: props.typography.clone(),
            rtl: props.rtl,
            complex_script: props.complex_script,
            underline: props.underline.unwrap_or(false),
            strike: props.strikethrough.unwrap_or(false),
            color: props.color.as_ref().filter(|s| valid_hex_color(s)).cloned(),
        };
        (style != RunningStyle::default()).then(|| Box::new(style))
    };
    let mut result = RunningText::default();
    let mut paragraph = RunningParagraph::default();
    let mut base = RunProperties::default();
    let mut style = None;
    let mut field_style = None;
    let invalid =
        |msg: String| Diagnostic::new(Category::Approximation, path, "running paragraph", msg);
    let mut reader = Reader::from_str(xml);
    let mut stack = Vec::<Frame>::new();
    let mut start = 0;
    let limit = || {
        Diagnostic::new(
            Category::ResourceLimit,
            path,
            "fldChar",
            "Word page fields nested too deeply",
        )
    };
    let mut report = |index: usize, message: &str| {
        warn(Diagnostic::new(
            Category::Approximation,
            path,
            format!("running text run {}", index + 1),
            message,
        ))
    };
    loop {
        let event = match reader.read_event() {
            Ok(Event::End(e)) if e.local_name().as_ref() == b"p" => {
                if !stack.is_empty() {
                    report(
                        start,
                        "Unclosed running field. Only its cached result is retained.",
                    );
                    stack.clear();
                }
                result.paragraphs.push(std::mem::take(&mut paragraph));
                continue;
            }
            Ok(event @ (Event::Start(_) | Event::Empty(_))) => event,
            Ok(Event::Eof) | Err(_) => break,
            _ => continue,
        };
        let (tag, open) = match event {
            Event::Start(e) => (e, true),
            Event::Empty(e) => (e, false),
            _ => unreachable!(),
        };
        let in_cache = stack.iter().any(|frame| frame.cached);
        let field = match tag.local_name().as_ref() {
            b"p" | b"pPr" => {
                let props = if open && tag.local_name().as_ref() == b"pPr" {
                    parse_p_pr(&mut reader).map_err(invalid)?
                } else {
                    ParagraphProperties::default()
                };
                let resolved = styles.paragraph(&props);
                let props = resolved.paragraph;
                base = resolved.run;
                // Running paragraphs are inline in their part, without body
                // block IDs. Persist resolved properties, including inherited tabs.
                let mut format = props.format(Uuid::nil());
                format.style_id = None;
                format.direction = format.direction.map(|d| ParagraphDirection {
                    rtl: d.rtl,
                    inherited: false,
                });
                if format.start_indent_chars.is_none() {
                    format.start_indent_pt.get_or_insert(0.);
                }
                format.alignment.get_or_insert(Alignment::Left);
                format.spacing = Some(props.spacing());
                paragraph.format = format;
                if !open && tag.local_name().as_ref() == b"p" {
                    result.paragraphs.push(std::mem::take(&mut paragraph));
                }
                continue;
            }
            b"r" => {
                style = resolve(&base);
                continue;
            }
            b"rPr" if open => {
                let props =
                    read_run_properties(&mut reader, &styles.theme, None).map_err(invalid)?;
                style = resolve(&styles.run(&base, &props));
                if stack.len() == 1 && in_cache && paragraph.runs.len() == start {
                    field_style = style.clone();
                }
                continue;
            }
            b"fldChar" => match attr_val(&tag, b"fldCharType").as_deref() {
                Some("begin") => {
                    if stack.len() >= MAX_DEPTH {
                        return Err(limit());
                    }
                    if stack.is_empty() {
                        start = paragraph.runs.len();
                        field_style = style.clone();
                    }
                    stack.push(Frame::default());
                    continue;
                }
                Some("separate") => {
                    if let Some(frame) = stack.last_mut() {
                        frame.cached = true;
                    }
                    continue;
                }
                Some("end") => {
                    let Some(frame) = stack.pop() else { continue };
                    if stack.iter().any(|f| f.cached) {
                        continue;
                    }
                    frame
                }
                _ => continue,
            },
            b"fldSimple" if !in_cache => {
                if stack.len() >= MAX_DEPTH {
                    return Err(limit());
                }
                if stack.is_empty() {
                    start = paragraph.runs.len();
                    field_style = style.clone();
                }
                let code = attr_val(&tag, b"instr").unwrap_or_default();
                Frame {
                    parts: vec![FieldRun::Text(code)],
                    ..Default::default()
                }
            }
            b"instrText" if open && !in_cache => {
                if let Some(frame) = stack.last_mut()
                    && let Ok(t) = read_text_content(&mut reader, b"instrText")
                {
                    push_text(&mut frame.parts, &t);
                }
                continue;
            }
            name @ (b"tab" | b"br" | b"cr") => {
                if stack.first().is_none_or(|f| f.cached) {
                    paragraph.runs.push(RunningSpan {
                        value: FieldRun::Text(if name == b"tab" { "\t" } else { "\n" }.into()),
                        style: style.clone(),
                    });
                }
                continue;
            }
            name @ (b"t" | b"delText") if open => {
                // Only an outer result may be needed as a static fallback.
                if let Ok(t) = read_text_content(&mut reader, name)
                    && stack.first().is_none_or(|f| f.cached)
                {
                    paragraph.runs.push(RunningSpan {
                        value: FieldRun::Text(t),
                        style: style.clone(),
                    });
                }
                continue;
            }
            _ => continue,
        };
        let Some(run) = field.parse(symbols).filter(|run| !run.writes_sequence()) else {
            if let Some(parent) = stack.last_mut() {
                parent.invalid = true;
            } else {
                report(
                    start,
                    "Unsupported running field. Only its cached result is retained.",
                );
            }
            continue;
        };
        if open && tag.local_name().as_ref() == b"fldSimple" {
            // A simple field carries its formatting in the first result run.
            let range = reader
                .read_to_end(tag.name())
                .map_err(|e| invalid(e.to_string()))?;
            if stack.is_empty() {
                field_style = resolve(&base);
                let mut cache = Reader::from_str(&xml[range.start as usize..range.end as usize]);
                loop {
                    match cache.read_event() {
                        Ok(Event::Start(e)) if e.local_name().as_ref() == b"rPr" => {
                            let props = read_run_properties(&mut cache, &styles.theme, None)
                                .map_err(invalid)?;
                            field_style = resolve(&styles.run(&base, &props));
                            break;
                        }
                        Ok(Event::End(e)) if e.local_name().as_ref() == b"r" => break,
                        Ok(Event::Eof) | Err(_) => break,
                        _ => {}
                    }
                }
            }
        }
        if let FieldRun::Field {
            format: Some(fmt), ..
        }
        | FieldRun::Sequence {
            format: Some(fmt), ..
        }
        | FieldRun::Formula {
            format: Some(fmt), ..
        } = &run
            && !fmt.supported_picture(symbols)
        {
            report(
                start,
                "Unsupported page field format retained for export. Preview uses decimal digits.",
            );
        }
        if let Some(parent) = stack.last_mut() {
            parent.parts.push(run);
        } else {
            paragraph.runs.truncate(start);
            paragraph.runs.push(RunningSpan {
                value: run,
                style: field_style.take(),
            });
        }
    }
    if !stack.is_empty() {
        report(
            start,
            "Unclosed running field. Only its cached result is retained.",
        );
    }
    if !paragraph.runs.is_empty() {
        result.paragraphs.push(paragraph);
    }
    let bytes = result
        .paragraphs
        .iter()
        .map(|p| {
            std::mem::size_of::<RunningParagraph>()
                + p.format
                    .tabs
                    .iter()
                    .map(|t| {
                        std::mem::size_of::<TabStop>()
                            + t.kind.len()
                            + t.leader.as_ref().map_or(0, String::len)
                    })
                    .sum::<usize>()
                + p.runs
                    .iter()
                    .map(|r| {
                        weight(std::slice::from_ref(&r.value))
                            + std::mem::size_of::<Option<Box<RunningStyle>>>()
                            + r.style.as_ref().map_or(0, |s| {
                                std::mem::size_of::<RunningStyle>()
                                    + s.typography.heap_bytes()
                                    + s.color.as_ref().map_or(0, String::len)
                            })
                    })
                    .sum::<usize>()
        })
        .sum();
    Ok((result, bytes))
}
#[cfg(test)]
mod field_tests {
    use super::*;
    use syntra_doc_engine::writer::PageCounters;
    fn counters(
        page: u64,
        total: usize,
        section: usize,
        page_format: Option<&str>,
    ) -> PageCounters<'_> {
        PageCounters {
            page,
            total,
            section,
            page_format,
            ..Default::default()
        }
    }
    fn running_text(xml: &str) -> RunningText {
        read(
            xml,
            "header.xml",
            &ImportStyles::default(),
            Default::default(),
            |_| {},
        )
        .unwrap()
        .0
    }

    #[test]
    fn running_paragraphs_keep_separate_styles_and_field_results() {
        let source = r#"<w:hdr><w:p><w:pPr><w:spacing w:after="80"/><w:jc w:val="right"/></w:pPr>
            <w:r><w:rPr><w:b/><w:color w:val="184F80"/><w:sz w:val="26"/></w:rPr><w:t>Blue</w:t></w:r>
            <w:fldSimple w:instr="PAGE"><w:r><w:rPr><w:i/></w:rPr><w:t>999</w:t></w:r></w:fldSimple></w:p>
            <w:p/><w:p><w:pPr><w:spacing w:before="60"/><w:jc w:val="center"/></w:pPr>
            <w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>NUMPAGES</w:instrText></w:r>
            <w:r><w:fldChar w:fldCharType="separate"/></w:r>
            <w:r><w:rPr><w:u w:val="single"/><w:strike/></w:rPr><w:t>998</w:t></w:r>
            <w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:t> total</w:t></w:r></w:p></w:hdr>"#;
        let part = running_text(source);
        assert_eq!(part.render(counters(3, 7, 4, None)), "Blue3\n\n7 total");
        assert_eq!(part.paragraphs.len(), 3);
        let first = &part.paragraphs[0];
        assert_eq!(first.spacing().after, 4.);
        assert_eq!(first.format.alignment, Some(Alignment::Right));
        let blue = first.runs[0].style.as_ref().unwrap();
        assert_eq!(blue.typography.metrics(false), (true, false, Some(13.)));
        assert_eq!(blue.color.as_deref(), Some("184F80"));
        assert_eq!(
            first.runs[1].style.as_ref().unwrap().typography.italic,
            Some(true)
        );
        let last = &part.paragraphs[2];
        assert_eq!(last.spacing().before, 3.);
        let count = last.runs[0].style.as_ref().unwrap();
        assert!(count.underline && count.strike);
        assert!(last.runs[1].style.is_none());
        let xml = running_xml(true, &part, Default::default()).unwrap();
        assert!(!xml.contains("99"));
        assert_eq!(running_text(&xml), part);
    }

    #[test]
    fn running_fonts_follow_fields_graphemes_theme_and_rtl_on_reopen() {
        let mut styles = ImportStyles::default();
        let mut scheme = syntra_doc_engine::writer::FontScheme::default();
        scheme.major.insert("Hans".into(), "SimSun".into());
        styles.theme = DocumentFonts::new(scheme, Default::default());
        let source = r#"<w:hdr><w:p><w:pPr><w:tabs><w:tab w:val="bar" w:pos="840"/></w:tabs></w:pPr>
            <w:r><w:rPr><w:rFonts w:ascii="Latin" w:hAnsi="High" w:eastAsiaTheme="majorEastAsia"/></w:rPr><w:t>A&#x301;Ω文</w:t></w:r>
            <w:fldSimple w:instr="PAGE \# &quot;'第'00&quot;"><w:r><w:rPr><w:rFonts w:ascii="Digits" w:eastAsiaTheme="majorEastAsia"/></w:rPr><w:t>999</w:t></w:r></w:fldSimple>
            <w:r><w:rPr><w:rFonts w:ascii="Latin" w:cs="Complex"/><w:iCs/><w:szCs w:val="27"/><w:rtl/></w:rPr><w:t>אב</w:t></w:r>
            </w:p></w:hdr>"#;
        let parse = |xml| {
            read(xml, "header.xml", &styles, Default::default(), |d| {
                panic!("{d:?}")
            })
            .unwrap()
            .0
        };
        let part = parse(source);
        let saved = running_xml(true, &part, Default::default()).unwrap();
        assert!(saved.contains("majorEastAsia") && !saved.contains("999"));
        let reopened = parse(&saved);
        assert_eq!(part, reopened);
        let line = &reopened.paragraphs[0];
        assert_eq!(line.format.tabs[0].kind, "bar");
        let spans = line.spans(&styles.theme, counters(7, 9, 9, None));
        let expected = [
            ("A\u{301}", "Latin"),
            ("Ω", "High"),
            ("文", "SimSun"),
            ("第", "SimSun"),
            ("07", "Digits"),
            ("אב", "Complex"),
        ];
        assert_eq!(spans.len(), expected.len(), "{spans:?}");
        for ((text, css), (label, face)) in spans.iter().zip(expected) {
            assert_eq!(text, label);
            assert!(css.contains(&format!("font-family:'{face}'")), "{css}");
        }
        let bidi = &spans.last().unwrap().1;
        assert!(
            bidi.contains("italic") && bidi.contains("13.5pt") && bidi.contains("direction:rtl")
        );
    }

    #[test]
    fn running_layout_keeps_tabs_breaks_line_rules_and_logical_indents() {
        let xml = r#"<w:hdr>
            <w:p><w:pPr><w:tabs><w:tab w:val="decimal" w:pos="1800" w:leader="dot"/></w:tabs>
                <w:bidi/><w:spacing w:line="320" w:lineRule="exact"/>
                <w:ind w:start="360" w:end="240" w:hanging="120"/></w:pPr>
                <w:r><w:t>Left</w:t><w:tab/><w:t>10.4</w:t><w:br/><w:t>Tail</w:t></w:r></w:p>
            <w:p><w:pPr><w:spacing w:line="280" w:lineRule="atLeast"/>
                <w:ind w:firstLine="180"/></w:pPr><w:r><w:t>Next</w:t></w:r></w:p>
            <w:p><w:pPr><w:spacing w:line="360" w:lineRule="auto"/>
                <w:ind w:firstLineChars="150"/></w:pPr><w:r><w:t>Auto</w:t></w:r></w:p>
            </w:hdr>"#;
        let text = running_text(xml);
        assert_eq!(
            text.render(counters(1, 1, 1, None)),
            "Left\t10.4\nTail\nNext\nAuto"
        );
        let [first, second, third] = text.paragraphs.as_slice() else {
            panic!()
        };
        assert!(first.format.direction.unwrap().rtl);
        assert_eq!(first.format.start_indent_pt, Some(18.));
        assert_eq!(first.format.end_indent_pt, Some(12.));
        assert_eq!(first.format.first_line_indent_pt, Some(-6.));
        assert_eq!(first.format.line_height_pt, Some(16.));
        assert!(!first.format.line_height_at_least);
        assert_eq!(first.format.tabs[0].position, 1800);
        assert_eq!(first.format.tabs[0].leader.as_deref(), Some("dot"));
        assert_eq!(second.format.first_line_indent_pt, Some(9.));
        assert!(second.format.line_height_at_least);
        assert_eq!(second.format.line_height_pt, Some(14.));
        assert_eq!(third.format.first_line_indent_chars, Some(1.5));
        assert_eq!(third.spacing().line_height, 1.5);
        let saved = running_xml(true, &text, Default::default()).unwrap();
        assert!(saved.contains("<w:tab/>") && saved.contains("<w:br/>"));
        assert_eq!(running_text(&saved), text);
    }

    #[test]
    fn page_arithmetic_controls_branches_and_preserves_integer_format() {
        let xml = r#"<w:hdr><w:p><w:pPr><w:jc w:val="left"/></w:pPr>
            <w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>IF </w:instrText></w:r>
            <w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>=MOD(</w:instrText></w:r>
            <w:fldSimple w:instr="PAGE"/><w:r><w:instrText>,2)</w:instrText></w:r>
            <w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>991</w:t></w:r>
            <w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:instrText> = 1 "odd" "even"</w:instrText></w:r>
            <w:r><w:fldChar w:fldCharType="end"/></w:r>
            <w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>=</w:instrText></w:r>
            <w:fldSimple w:instr="NUMPAGES"/><w:r><w:instrText>-</w:instrText></w:r>
            <w:fldSimple w:instr="PAGE"/><w:r><w:instrText> \# 00</w:instrText></w:r>
            <w:r><w:fldChar w:fldCharType="end"/></w:r></w:p></w:hdr>"#;
        let line = running_text(xml);
        assert_eq!(line.render(counters(1, 5, 2, None)), "odd04");
        assert_eq!(line.render(counters(4, 4, 2, None)), "even00");
        let saved = running_xml(true, &line, Default::default()).unwrap();
        assert!(!saved.contains("991"));
        assert_eq!(running_text(&saved), line);

        let logical = running_text(
            &xml.replace("=MOD(", "=AND(TRUE,MOD(")
                .replace(",2)", ",2)&lt;&gt;0)"),
        );
        assert_eq!(logical.render(counters(1, 5, 2, None)), "odd04");
        assert_eq!(logical.render(counters(4, 4, 2, None)), "even00");
        assert_eq!(
            running_text(&running_xml(true, &logical, Default::default()).unwrap()),
            logical
        );
    }

    #[test]
    fn broken_arithmetic_is_not_a_matching_if_operand() {
        let xml = r#"<w:hdr><w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r>
            <w:r><w:instrText>IF </w:instrText></w:r><w:fldSimple w:instr="=1/0"/>
            <w:r><w:instrText> &lt;&gt; 3 "bad" "also bad"</w:instrText></w:r>
            <w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>stored</w:t></w:r>
            <w:r><w:fldChar w:fldCharType="end"/></w:r></w:p></w:hdr>"#;
        assert_eq!(
            running_text(xml).render(counters(1, 5, 2, None)),
            "!Calculation Error"
        );
        let mut warnings = Vec::new();
        let (line, _) = read(
            &xml.replace("=1/0", "=ABS(ABOVE)"),
            "word/header1.xml",
            &ImportStyles::default(),
            Default::default(),
            |w| warnings.push(w),
        )
        .unwrap();
        assert_eq!(line.render(counters(1, 5, 2, None)), "stored");
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].location, "running text run 1");
    }
    #[test]
    fn conditional_fields_keep_branches_and_skip_all_caches() {
        let xml = r#"<w:hdr><w:p><w:pPr><w:jc w:val="left"/></w:pPr>
            <w:r><w:t>[</w:t></w:r>
            <w:r><w:fldChar w:fldCharType="begin"/></w:r>
            <w:r><w:instrText>I</w:instrText></w:r><w:r><w:instrText>F </w:instrText></w:r>
            <w:fldSimple w:instr="PAGE \* Arabic"><w:r><w:t>997</w:t></w:r></w:fldSimple>
            <w:r><w:instrText>&lt;=2 "A &amp; \"B\" </w:instrText></w:r>
            <w:fldSimple w:instr="NUMPAGES \# 00"/>
            <w:r><w:instrText>" "</w:instrText></w:r>
            <w:r><w:fldChar w:fldCharType="begin"/></w:r>
            <w:r><w:instrText>IF "</w:instrText></w:r>
            <w:fldSimple w:instr="PAGE \* ROMAN"/>
            <w:r><w:instrText>" = "I?" "Tail"</w:instrText></w:r>
            <w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>996</w:t></w:r>
            <w:r><w:fldChar w:fldCharType="end"/></w:r>
            <w:r><w:instrText>" \* MERGEFORMAT</w:instrText></w:r>
            <w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>995</w:t></w:r>
            <w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:t>]</w:t></w:r>
            </w:p></w:hdr>"#;
        let line = running_text(xml);
        assert_eq!(
            line.render(counters(2, 9, 3, Some("upperRoman"))),
            r#"[A & "B" 09]"#
        );
        assert_eq!(line.render(counters(4, 9, 3, None)), "[Tail]");
        assert_eq!(line.render(counters(5, 9, 3, None)), "[]");
        let saved = running_xml(true, &line, Default::default()).unwrap();
        assert!(!saved.contains("99"));
        assert_eq!(running_text(&saved), line);
    }

    #[test]
    fn unsupported_child_falls_back_once_and_depth_is_bounded() {
        let xml = r#"<w:hdr><w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r>
            <w:r><w:instrText>IF </w:instrText></w:r>
            <w:r><w:fldChar w:fldCharType="begin"/></w:r>
            <w:r><w:instrText>REF missing \f</w:instrText></w:r>
            <w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>child</w:t></w:r>
            <w:r><w:fldChar w:fldCharType="end"/></w:r>
            <w:r><w:instrText> = 0 "bad" "also bad"</w:instrText></w:r>
            <w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>stored</w:t></w:r>
            <w:r><w:fldChar w:fldCharType="end"/></w:r>
            <w:fldSimple w:instr="PAGE"/></w:p></w:hdr>"#;
        let mut losses = Vec::new();
        let (line, _) = read(
            xml,
            "word/header1.xml",
            &ImportStyles::default(),
            Default::default(),
            |d| losses.push(d),
        )
        .unwrap();
        assert_eq!(line.render(counters(1, 1, 1, None)), "stored1");
        assert_eq!(losses.len(), 1);
        assert_eq!(losses[0].part, "word/header1.xml");
        let too_deep = r#"<w:fldChar w:fldCharType="begin"/>"#.repeat(MAX_DEPTH + 1);
        assert_eq!(
            read(
                &too_deep,
                "word/header1.xml",
                &ImportStyles::default(),
                Default::default(),
                |_| {}
            )
            .unwrap_err()
            .category,
            Category::ResourceLimit
        );
    }
    #[test]
    fn simple_and_split_pictures_survive_round_trip() {
        let xml = r#"<w:hdr><w:p><w:pPr><w:jc w:val="left"/></w:pPr>
            <w:fldSimple w:instr=" PAGE\#&quot;'A&amp;B '000&quot; \* MERGEFORMAT "><w:r><w:t>999</w:t></w:r></w:fldSimple>
            <w:r><w:fldChar w:fldCharType="begin"/></w:r>
            <w:r><w:instrText>NUMPAGES \* CHARFORMAT \# "' &lt; </w:instrText></w:r>
            <w:r><w:instrText>'00.00"</w:instrText></w:r>
            <w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>998</w:t></w:r>
            <w:r><w:fldChar w:fldCharType="end"/></w:r>
            <w:fldSimple w:instr=" SECTIONPAGES \# 00 "/>
            </w:p></w:hdr>"#;
        let line = running_text(xml);
        assert_eq!(
            line.render(counters(3, 17, 2, Some("upperRoman"))),
            "A&B 003 < 17.0002"
        );
        let exported = running_xml(true, &line, Default::default()).unwrap();
        assert!(exported.contains("A&amp;B"));
        assert!(!exported.contains("99"));
        assert_eq!(running_text(&exported), line);
    }

    #[test]
    fn running_sequences_read_only_the_selected_body_writes_through_this_physical_page() {
        use syntra_doc_engine::writer::SequenceState;
        let header = running_text(
            r#"<w:hdr><w:p><w:fldSimple w:instr="SEQ chapter \c \* ROMAN"><w:r><w:rPr><w:b/></w:rPr><w:t>999</w:t></w:r></w:fldSimple>
            <w:r><w:t>/</w:t></w:r><w:fldSimple w:instr="PAGE \# &quot;00 `Chapter`&quot;"/></w:p></w:hdr>"#,
        );
        let roundtrip = running_text(&running_xml(true, &header, Default::default()).unwrap());
        assert_eq!(roundtrip, header);
        assert!(header.plain().is_none());
        let mut state = SequenceState::for_layout(true);
        let count = |physical| PageCounters {
            physical,
            ..counters(1, 8, 2, None)
        };
        for (page, code, expected) in [
            (2, r"SEQ Chapter \r 8", "8"),
            (2, r"SEQ Chapter \n \h", ""),
            (4, r"SEQ Other \r 33", "33"),
            (6, r"SEQ Chapter \r 4", "4"),
        ] {
            assert_eq!(
                state.render(&sequence(code).unwrap(), count(page)).unwrap(),
                expected
            );
        }
        for (page, expected) in [
            (1, "!Undefined sequence/01 !Undefined sequence"),
            (2, "IX/01 9"),
            (5, "IX/01 9"),
            (6, "IV/01 4"),
            (3, "IX/01 9"),
        ] {
            let counters = PageCounters {
                sequences: state.index(),
                ..count(page)
            };
            assert_eq!(header.render(counters), expected);
            let spans = header.paragraphs[0].spans(&Default::default(), counters);
            assert_eq!(
                spans.into_iter().map(|(s, _)| s).collect::<String>(),
                expected
            );
        }
        assert_eq!(
            state
                .render(&sequence("SEQ Chapter").unwrap(), count(7))
                .unwrap(),
            "5"
        );
        let mut invalid = header;
        invalid.paragraphs[0].runs[0].value = sequence(r"SEQ Chapter \r 6").unwrap();
        assert!(running_xml(true, &invalid, Default::default()).is_err());
    }

    #[test]
    fn unknown_picture_retains_instruction_and_uses_decimal_preview() {
        let line = running_text(
            r#"<w:ftr><w:p><w:fldSimple w:instr="PAGE \# &quot;00 `bad name`&quot;"/></w:p></w:ftr>"#,
        );
        let mut doc = WriterDocument::default();
        doc.add_paragraph("Text");
        doc.professional.first_section.footer = Some(line);
        let reopened = docx_to_writer(&writer_to_docx(&doc).unwrap()).unwrap();
        let warnings = &reopened.metadata.import_diagnostics;
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].part.starts_with("word/footer"));
        assert_eq!(warnings[0].location, "running text run 1");
        let line = reopened.professional.first_section.footer.unwrap();
        assert_eq!(line.render(counters(7, 10, 3, Some("upperRoman"))), "7");
        assert!(
            matches!(&line.paragraphs[0].runs[0].value,FieldRun::Field{kind: PageField::Page,format: Some(PageFormat::Picture(s))} if s=="00 `bad name`")
        );
        assert_eq!(
            running_text(&running_xml(false, &line, Default::default()).unwrap()),
            line
        );
    }
}
