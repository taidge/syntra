//! Defined names keep their source expressions. Only coordinate leaves own
//! cells. Name references use the declaring scope and resolve at read time.
use super::*;

const MAX_AREAS: usize = 64;
const MAX_DEPTH: usize = 32;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NamedRange {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope_sheet_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub invalid_reference: bool,
    #[serde(flatten)]
    pub reference: NamedReference,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NamedArea {
    pub sheet_id: Uuid,
    #[serde(flatten)]
    pub range: MergedRange,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum NamedReference {
    Expression { shape: Box<NameShape> },
    Area(NamedArea),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum NameShape {
    Name {
        owner: Option<Uuid>,
        key: String,
    },
    Union(Vec<NamedReference>),
    Span(NamedReference, NamedReference),
    Function {
        function: ReferenceFunction,
        source: NamedReference,
        parameters: Vec<ReferenceArgument>,
    },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub enum ReferenceFunction {
    Offset,
    Index,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReferenceRead {
    Cell,
    Count,
    CountA,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ReferenceArgument {
    Omitted,
    Fixed(i32),
    Read {
        area: NamedReference,
        kind: ReferenceRead,
        adjustment: i32,
    },
}

impl ReferenceArgument {
    fn parse(expr: &Expr, area: impl Fn(&Expr) -> Option<NamedReference>) -> Option<Self> {
        if let Some(n) = integer(expr) {
            return Some(Self::Fixed(n));
        }
        let (source, adjustment) = match expr {
            Expr::BinaryOp(a, BinOp::Add, b) => match integer(b) {
                Some(n) => (a.as_ref(), n),
                None => (b.as_ref(), integer(a)?),
            },
            Expr::BinaryOp(a, BinOp::Sub, b) => (a.as_ref(), integer(b)?.checked_neg()?),
            _ => (expr, 0),
        };
        let (source, kind) = match source {
            Expr::CellRef(_) | Expr::Name(..) => (source, ReferenceRead::Cell),
            Expr::FunctionCall(f, refs) if refs.len() == 1 => (
                &refs[0],
                match f {
                    Builtin::Count => ReferenceRead::Count,
                    Builtin::CountA => ReferenceRead::CountA,
                    _ => return None,
                },
            ),
            _ => return None,
        };
        Some(Self::Read {
            area: area(source)?,
            kind,
            adjustment,
        })
    }
}

impl MergedRange {
    /// The caller charges the entire range before we access any cells.
    pub(super) fn read_argument<T: std::borrow::Borrow<CellValue>>(
        &self,
        kind: ReferenceRead,
        mut cell: impl FnMut(u32, u32) -> Option<T>,
    ) -> Result<i32, String> {
        if kind == ReferenceRead::Cell {
            return match cell(self.start.row, self.start.col)
                .as_ref()
                .map(|v| v.borrow())
            {
                None | Some(CellValue::Empty) => Ok(0),
                Some(CellValue::Number(n))
                    if n.fract() == 0. && *n >= i32::MIN as f64 && *n <= i32::MAX as f64 =>
                {
                    Ok(*n as i32)
                }
                _ => Err("Reference argument requires an integer cell".into()),
            };
        }
        let mut n = 0i32;
        for r in self.start.row..=self.end.row {
            for c in self.start.col..=self.end.col {
                if let Some(value) = cell(r, c) {
                    n += i32::from(match value.borrow() {
                        CellValue::Number(_) => true,
                        CellValue::Empty => false,
                        _ => kind == ReferenceRead::CountA,
                    });
                }
            }
        }
        Ok(n)
    }
    pub(super) fn size(&self) -> Result<usize, String> {
        if self.end.row >= CellRef::WORKSHEET_ROWS
            || self.end.col >= CellRef::WORKSHEET_COLUMNS
            || self.start.row > self.end.row
            || self.start.col > self.end.col
        {
            return Err("Invalid reference coordinates".into());
        }
        ((self.end.row - self.start.row + 1) as usize)
            .checked_mul((self.end.col - self.start.col + 1) as usize)
            .ok_or_else(|| "Reference expansion budget exceeded".into())
    }
}

fn integer(expr: &Expr) -> Option<i32> {
    let n = match expr {
        Expr::Number(n) => *n,
        Expr::UnaryMinus(inner) => match **inner {
            Expr::Number(n) => -n,
            _ => return None,
        },
        _ => return None,
    };
    (n.fract() == 0. && n >= i32::MIN as f64 && n <= i32::MAX as f64).then_some(n as i32)
}

struct DefinitionParser<'a> {
    sheets: &'a [Sheet],
    input: Parser,
}

impl DefinitionParser<'_> {
    fn sheet(&self, name: &str) -> Option<Uuid> {
        if name.contains(['[', ']']) {
            return None;
        }
        self.sheets
            .iter()
            .find(|s| s.name.eq_ignore_ascii_case(name))
            .map(|s| s.id)
    }

    fn operand(&self, expr: &Expr) -> Option<NamedReference> {
        let (a, b) = match expr {
            Expr::Name(owner, key) => {
                return Some(
                    NameShape::Name {
                        owner: match owner {
                            Some(s) => Some(self.sheet(s)?),
                            None => None,
                        },
                        key: key.clone(),
                    }
                    .into(),
                );
            }
            Expr::CellRef(a) => (a, a),
            Expr::Range(a, b) => (a, b),
            _ => return None,
        };
        let sheet_id = self.sheet(a.sheet.as_deref()?)?;
        if let Some(last) = &b.sheet
            && self.sheet(last)? != sheet_id
        {
            return None;
        }
        Some(NamedReference::Area(NamedArea {
            sheet_id,
            range: MergedRange {
                start: a.cell.clone(),
                end: b.cell.clone(),
            },
        }))
    }

    fn union(&mut self, depth: usize) -> Option<NamedReference> {
        let first = self.span(depth)?;
        if self.input.peek() != Some(&Token::Comma) {
            return Some(first);
        }
        let mut areas = vec![first];
        while self.input.peek() == Some(&Token::Comma) {
            if areas.len() >= MAX_AREAS {
                return None;
            }
            self.input.advance();
            areas.push(self.span(depth)?);
        }
        Some(NameShape::Union(areas).into())
    }

    fn span(&mut self, depth: usize) -> Option<NamedReference> {
        let a = self.primary(depth)?;
        if self.input.peek() != Some(&Token::Colon) {
            return Some(a);
        }
        self.input.advance();
        Some(NameShape::Span(a, self.primary(depth)?).into())
    }

    fn primary(&mut self, depth: usize) -> Option<NamedReference> {
        if depth >= MAX_DEPTH {
            return None;
        }
        match &self.input.tokens[self.input.pos..] {
            [Token::LParen, ..] => {
                self.input.advance();
                let r = self.union(depth + 1)?;
                self.input.expect(&Token::RParen).ok()?;
                Some(r)
            }
            [Token::Ident(f), Token::LParen, ..] => {
                let function = match f.as_str() {
                    "OFFSET" => ReferenceFunction::Offset,
                    "INDEX" => ReferenceFunction::Index,
                    _ => return None,
                };
                self.input.advance();
                self.input.advance();
                let source = self.span(depth + 1)?;
                let mut parameters = vec![];
                while self.input.peek() == Some(&Token::Comma) {
                    if parameters.len() == 4 {
                        return None;
                    }
                    self.input.advance();
                    parameters.push(
                        if matches!(self.input.peek(), Some(Token::Comma | Token::RParen)) {
                            ReferenceArgument::Omitted
                        } else {
                            let expr = self.input.parse_expr().ok()?;
                            ReferenceArgument::parse(&expr, |e| self.operand(e))?
                        },
                    );
                }
                self.input.expect(&Token::RParen).ok()?;
                Some(
                    NameShape::Function {
                        function,
                        source,
                        parameters,
                    }
                    .into(),
                )
            }
            [Token::SheetName(_), Token::CellReference(_), ..] => {
                let a = self.input.parse_reference().ok()?;
                // A literal rectangle contracts during deletion. Dynamic span
                // endpoints instead track their own references independently.
                if matches!(
                    &self.input.tokens[self.input.pos..],
                    [Token::Colon, Token::CellReference(_), ..]
                        | [
                            Token::Colon,
                            Token::SheetName(_),
                            Token::CellReference(_),
                            ..
                        ]
                ) {
                    self.input.advance();
                    let b = self.input.parse_reference().ok()?;
                    self.operand(&Expr::Range(a, b))
                } else {
                    self.operand(&Expr::CellRef(a))
                }
            }
            [Token::Ident(_), ..] | [Token::SheetName(_), Token::Ident(_), ..] => {
                let expr = self.input.parse_primary().ok()?;
                self.operand(&expr)
            }
            _ => None,
        }
    }
}

impl From<NameShape> for NamedReference {
    fn from(shape: NameShape) -> Self {
        Self::Expression {
            shape: Box::new(shape),
        }
    }
}

impl NamedReference {
    pub fn area(&self) -> Option<&NamedArea> {
        match self {
            Self::Area(area) => Some(area),
            _ => None,
        }
    }

    pub fn area_mut(&mut self) -> Option<&mut NamedArea> {
        match self {
            Self::Area(area) => Some(area),
            _ => None,
        }
    }

    fn check(&self, depth: usize, sheet: &mut impl FnMut(Uuid)) -> Result<Option<Uuid>, String> {
        if depth > MAX_DEPTH {
            return Err("Defined name nesting limit".into());
        }
        let Self::Expression { shape } = self else {
            let area = self.area().unwrap();
            area.range.size()?;
            sheet(area.sheet_id);
            return Ok(Some(area.sheet_id));
        };
        let child = |r: &Self, sheet: &mut _| r.check(depth + 1, sheet);
        match shape.as_ref() {
            NameShape::Name { owner, key } => {
                if key.is_empty()
                    || !key
                        .chars()
                        .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.'))
                {
                    return Err("Invalid nested name".into());
                }
                if let Some(id) = owner {
                    sheet(*id);
                }
                Ok(None)
            }
            NameShape::Union(areas) => {
                if !(2..=MAX_AREAS).contains(&areas.len()) {
                    return Err("Invalid defined name area count".into());
                }
                let first = child(&areas[0], sheet)?;
                let mut common = first;
                for area in &areas[1..] {
                    if child(area, sheet)? != first {
                        common = None;
                    }
                }
                Ok(common)
            }
            NameShape::Span(a, b) => {
                let (left, right) = (child(a, sheet)?, child(b, sheet)?);
                if left.is_some() && right.is_some() && left != right {
                    return Err("Range spans worksheets".into());
                }
                Ok(left.or(right))
            }
            NameShape::Function {
                function,
                source,
                parameters,
            } => {
                use ReferenceArgument::{Fixed, Omitted, Read};
                let target = child(source, sheet)?;
                let direct = match source {
                    Self::Expression { shape } => match shape.as_ref() {
                        NameShape::Union(areas) => Some(areas),
                        _ => None,
                    },
                    _ => None,
                };
                match function {
                    ReferenceFunction::Index => {
                        if let Some(areas) = direct
                            && target.is_none()
                            && areas.iter().all(|a| a.area().is_some())
                        {
                            return Err("INDEX areas must share a worksheet".into());
                        }
                        let count = if source.area().is_some() {
                            Some(1)
                        } else {
                            direct.map(Vec::len)
                        };
                        if !(1..=3).contains(&parameters.len())
                            || parameters.iter().take(2).all(|p| matches!(p, Omitted))
                            || parameters.iter().any(|p| matches!(p,Fixed(n) if *n<0))
                            || matches!(parameters.get(2),Some(Fixed(n)) if *n==0||count.is_some_and(|len| *n as usize>len))
                        {
                            return Err("Invalid INDEX arguments".into());
                        }
                    }
                    ReferenceFunction::Offset => {
                        if direct.is_some()
                            || !(2..=4).contains(&parameters.len())
                            || parameters[..2].iter().any(|p| matches!(p, Omitted))
                            || parameters[2..]
                                .iter()
                                .any(|p| matches!(p,Fixed(n) if *n<=0))
                        {
                            return Err("Invalid OFFSET arguments".into());
                        }
                    }
                }
                for p in parameters {
                    if let Read { area, kind, .. } = p {
                        child(area, sheet)?;
                        if *kind == ReferenceRead::Cell
                            && let Some(a) = area.area()
                            && a.range.size()? != 1
                        {
                            return Err("Expected a single parameter cell".into());
                        }
                    }
                }
                Ok(target)
            }
        }
    }

    fn edit(&mut self, visit: &mut impl FnMut(&mut Uuid, Option<&mut MergedRange>)) {
        match self {
            Self::Area(a) => visit(&mut a.sheet_id, Some(&mut a.range)),
            Self::Expression { shape } => match shape.as_mut() {
                NameShape::Name { owner, .. } => {
                    if let Some(id) = owner {
                        visit(id, None)
                    }
                }
                NameShape::Union(parts) => parts.iter_mut().for_each(|p| p.edit(visit)),
                NameShape::Span(left, right) => {
                    left.edit(visit);
                    right.edit(visit);
                }
                NameShape::Function {
                    source, parameters, ..
                } => {
                    source.edit(visit);
                    for param in parameters {
                        if let ReferenceArgument::Read { area, .. } = param {
                            area.edit(visit);
                        }
                    }
                }
            },
        }
    }

    fn text<'a>(&self, sheet: &impl Fn(Uuid) -> Option<&'a str>) -> Result<String, String> {
        use std::fmt::Write;
        let prefix = |id| {
            sheet(id)
                .map(|s| format!("'{}'!", s.replace('\'', "''")))
                .ok_or("Missing defined name target")
        };
        let Self::Expression { shape } = self else {
            let a = self.area().unwrap();
            let mut text = prefix(a.sheet_id)?;
            text.push_str(&a.range.start.to_a1_with_anchors(true, true));
            if a.range.start != a.range.end {
                text.push(':');
                text.push_str(&a.range.end.to_a1_with_anchors(true, true));
            }
            return Ok(text);
        };
        Ok(match shape.as_ref() {
            NameShape::Name { owner, key } => match owner {
                None => key.clone(),
                Some(id) => format!("{}{key}", prefix(*id)?),
            },
            NameShape::Union(parts) => parts
                .iter()
                .map(|r| r.text(sheet))
                .collect::<Result<Vec<_>, _>>()?
                .join(","),
            NameShape::Span(a, b) => format!("{}:{}", a.text(sheet)?, b.text(sheet)?),
            NameShape::Function {
                function,
                source,
                parameters,
            } => {
                let mut text = match function {
                    ReferenceFunction::Offset => String::from("OFFSET("),
                    ReferenceFunction::Index => String::from("INDEX("),
                };
                let arg = source.text(sheet)?;
                if matches!(source,Self::Expression{shape} if matches!(shape.as_ref(),NameShape::Union(_)))
                {
                    write!(text, "({arg})").unwrap();
                } else {
                    text.push_str(&arg);
                }
                for p in parameters {
                    text.push(',');
                    match p {
                        ReferenceArgument::Omitted => (),
                        ReferenceArgument::Fixed(n) => write!(text, "{n}").unwrap(),
                        ReferenceArgument::Read {
                            area,
                            kind,
                            adjustment,
                        } => {
                            let arg = area.text(sheet)?;
                            match kind {
                                ReferenceRead::Cell => text.push_str(&arg),
                                ReferenceRead::Count => write!(text, "COUNT({arg})").unwrap(),
                                ReferenceRead::CountA => write!(text, "COUNTA({arg})").unwrap(),
                            }
                            if *adjustment != 0 {
                                write!(text, "{adjustment:+}").unwrap();
                            }
                        }
                    }
                }
                text.push(')');
                text
            }
        })
    }
}

impl NamedRange {
    pub fn rectangle(
        name: impl Into<String>,
        sheet_id: Uuid,
        start: CellRef,
        end: CellRef,
    ) -> Self {
        Self {
            name: name.into(),
            scope_sheet_id: None,
            invalid_reference: false,
            reference: NamedReference::Area(NamedArea {
                sheet_id,
                range: MergedRange { start, end },
            }),
        }
    }

    pub fn parse(name: &str, formula: &str, sheets: &[Sheet]) -> Option<Self> {
        let mut parser = DefinitionParser {
            sheets,
            input: formula_parser(formula_body(formula)).ok()?,
        };
        let reference = parser.union(0)?;
        if parser.input.peek().is_some() {
            return None;
        }
        let result = Self {
            name: name.to_owned(),
            scope_sheet_id: None,
            invalid_reference: false,
            reference,
        };
        result.validate().ok()?;
        Some(result)
    }

    pub fn validate(&self) -> Result<(), String> {
        self.reference.check(0, &mut |_| ()).map(|_| ())
    }

    pub fn chart_eligible(&self) -> bool {
        fn linear(r: &NamedReference) -> bool {
            match r {
                NamedReference::Area(a) => {
                    a.range.start.row == a.range.end.row || a.range.start.col == a.range.end.col
                }
                NamedReference::Expression { shape } => match shape.as_ref() {
                    NameShape::Union(parts) => parts.iter().all(linear),
                    _ => true,
                },
            }
        }
        linear(&self.reference)
    }

    pub fn target_sheets(&self) -> impl Iterator<Item = Uuid> {
        let mut ids = vec![];
        let _ = self.reference.check(0, &mut |id| ids.push(id));
        ids.into_iter()
    }

    pub(super) fn remap_sheet(&mut self, from: Uuid, to: Uuid) {
        self.reference.edit(&mut |id, _| {
            if *id == from {
                *id = to
            }
        });
    }

    pub(super) fn apply_axis_edit(&mut self, sheet: Uuid, edit: AxisEdit) {
        if self.invalid_reference {
            return;
        }
        self.reference.edit(&mut |id, range| {
            if *id == sheet
                && let Some(r) = range
            {
                if let Some((a, b)) = edit.range(&r.start, &r.end) {
                    r.start = a;
                    r.end = b;
                } else {
                    self.invalid_reference = true;
                }
            }
        });
    }

    pub fn definition<'a>(
        &self,
        sheet: impl Fn(Uuid) -> Option<&'a str>,
    ) -> Result<String, String> {
        if self.invalid_reference {
            let prefix = self
                .reference
                .area()
                .and_then(|a| sheet(a.sheet_id))
                .map(|s| format!("'{}'!", s.replace('\'', "''")))
                .unwrap_or_default();
            return Ok(format!("{prefix}#REF!"));
        }
        self.validate()?;
        self.reference.text(&sheet)
    }

    pub(super) fn areas(
        &self,
        lookup: impl Fn(Option<Uuid>, &str) -> Option<NamedRange>,
        mut read: impl FnMut(&NamedArea, ReferenceRead) -> Result<i32, String>,
    ) -> Result<std::vec::IntoIter<NamedArea>, String> {
        let mut resolver = Resolver {
            lookup: &lookup,
            read: &mut read,
            active: vec![],
            remaining: 512,
        };
        Ok(resolver.named(self, 0)?.into_iter())
    }
}

// Bounds are shared across the entire graph. A depth guard alone does not
// prevent exponential work from a short chain of branching aliases.
struct Resolver<'a> {
    lookup: &'a dyn Fn(Option<Uuid>, &str) -> Option<NamedRange>,
    read: &'a mut dyn FnMut(&NamedArea, ReferenceRead) -> Result<i32, String>,
    active: Vec<(Option<Uuid>, String)>,
    remaining: usize,
}

fn single(mut areas: Vec<NamedArea>) -> Result<NamedArea, String> {
    if areas.len() != 1 {
        return Err("Expected a single rectangular reference".into());
    }
    Ok(areas.pop().unwrap())
}

impl Resolver<'_> {
    fn named(&mut self, range: &NamedRange, depth: usize) -> Result<Vec<NamedArea>, String> {
        if range.invalid_reference {
            return Err("Invalid defined name reference".into());
        }
        let id = (range.scope_sheet_id, range.name.to_lowercase());
        if self.active.contains(&id) {
            return Err("Circular defined name".into());
        }
        range.validate()?;
        self.active.push(id);
        let result = self.resolve(&range.reference, range.scope_sheet_id, depth);
        self.active.pop();
        result
    }

    fn resolve(
        &mut self,
        r: &NamedReference,
        scope: Option<Uuid>,
        depth: usize,
    ) -> Result<Vec<NamedArea>, String> {
        if depth > MAX_DEPTH || self.remaining == 0 {
            return Err("Defined name expansion budget exceeded".into());
        }
        self.remaining -= 1;
        let NamedReference::Expression { shape } = r else {
            return Ok(vec![r.area().unwrap().clone()]);
        };
        match shape.as_ref() {
            NameShape::Name { owner, key } => {
                let target = (self.lookup)(owner.or(scope), key)
                    .or_else(|| {
                        if owner.is_none() && scope.is_some() {
                            (self.lookup)(None, key)
                        } else {
                            None
                        }
                    })
                    .ok_or_else(|| format!("Missing defined name {key}"))?;
                self.named(&target, depth + 1)
            }
            NameShape::Union(parts) => {
                let mut result = vec![];
                for part in parts {
                    result.extend(self.resolve(part, scope, depth + 1)?);
                    if result.len() > MAX_AREAS {
                        return Err("Defined name area budget exceeded".into());
                    }
                }
                Ok(result)
            }
            NameShape::Span(left, right) => {
                let mut a = single(self.resolve(left, scope, depth + 1)?)?;
                let b = single(self.resolve(right, scope, depth + 1)?)?;
                if a.sheet_id != b.sheet_id {
                    return Err("Range spans worksheets".into());
                }
                a.range.start.row = a.range.start.row.min(b.range.start.row);
                a.range.start.col = a.range.start.col.min(b.range.start.col);
                a.range.end.row = a.range.end.row.max(b.range.end.row);
                a.range.end.col = a.range.end.col.max(b.range.end.col);
                Ok(vec![a])
            }
            NameShape::Function {
                function,
                source,
                parameters,
            } => {
                let mut sources = self.resolve(source, scope, depth + 1)?;
                let mut argument = |idx: usize, default: i32| match parameters.get(idx) {
                    None | Some(ReferenceArgument::Omitted) => Ok::<i32, String>(default),
                    Some(ReferenceArgument::Fixed(n)) => Ok(*n),
                    Some(ReferenceArgument::Read {
                        area,
                        kind,
                        adjustment,
                    }) => {
                        let areas = self.resolve(area, scope, depth + 1)?;
                        if *kind == ReferenceRead::Cell
                            && (areas.len() != 1 || areas[0].range.size()? != 1)
                        {
                            return Err("Expected a single parameter cell".into());
                        }
                        let mut n = *adjustment;
                        for a in areas {
                            n = n
                                .checked_add((self.read)(&a, *kind)?)
                                .ok_or("Reference argument overflow")?;
                        }
                        Ok(n)
                    }
                };
                let mut selected = match function {
                    ReferenceFunction::Index => {
                        if sources.iter().any(|a| a.sheet_id != sources[0].sheet_id) {
                            return Err("INDEX areas must share a worksheet".into());
                        }
                        let i = argument(2, 1)?;
                        if i <= 0 || i as usize > sources.len() {
                            return Err("INDEX outside source".into());
                        }
                        sources.swap_remove(i as usize - 1)
                    }
                    ReferenceFunction::Offset => single(sources)?,
                };
                let base = &mut selected.range;
                match function {
                    ReferenceFunction::Index => {
                        let outside = "INDEX outside source";
                        // Zero preserves an entire axis. A single coordinate
                        // on a horizontal vector selects a column.
                        let a = argument(0, 0)?;
                        let (row, col) = if parameters.len() == 1 && base.start.row == base.end.row
                        {
                            (1, a)
                        } else {
                            (a, argument(1, 0)?)
                        };
                        let select = |start: &mut u32, end: &mut u32, index: i32| {
                            let n = u32::try_from(index).map_err(|_| outside)?;
                            if n > 0 {
                                if n > *end - *start + 1 {
                                    return Err(outside);
                                }
                                *start += n - 1;
                                *end = *start;
                            }
                            Ok(())
                        };
                        select(&mut base.start.row, &mut base.end.row, row)?;
                        select(&mut base.start.col, &mut base.end.col, col)?;
                    }
                    ReferenceFunction::Offset => {
                        let outside = "OFFSET outside worksheet";
                        let coordinate = |start: u32, shift: i32, size: i32| {
                            let n = u32::try_from(size).map_err(|_| outside)?;
                            let a = start.checked_add_signed(shift).ok_or(outside)?;
                            Ok::<_, String>((
                                a,
                                a.checked_add(n.checked_sub(1).ok_or(outside)?)
                                    .ok_or(outside)?,
                            ))
                        };
                        let rows = argument(0, 0)?;
                        let cols = argument(1, 0)?;
                        let h = argument(2, (base.end.row - base.start.row + 1) as i32)?;
                        let w = argument(3, (base.end.col - base.start.col + 1) as i32)?;
                        (base.start.row, base.end.row) = coordinate(base.start.row, rows, h)?;
                        (base.start.col, base.end.col) = coordinate(base.start.col, cols, w)?;
                        base.size()?;
                    }
                }
                Ok(vec![selected])
            }
        }
    }
}
