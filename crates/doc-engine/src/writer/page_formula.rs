//! Resolve names against Writer bookmarks and the containing table.
//! Keep nested fields as single numeric tokens. Their displayed text can
//! never introduce operators, references or more field instructions.
use super::{
    FieldRun, FieldSymbols,
    table_references::{Selection, address},
};
use std::iter::Peekable;
use std::str::Chars;

pub fn valid_page_formula(parts: &[FieldRun], symbols: FieldSymbols) -> bool {
    calculate(parts, symbols, |_| Numbers::One(1.)).is_some()
}

pub(super) enum Operand<'a> {
    Field(&'a FieldRun),
    Name(&'a str),
    Qualified(&'a str, &'a str),
    Cells(Selection),
}

pub(super) enum Numbers {
    One(f64),
    List(Vec<f64>),
}

impl Numbers {
    fn scalar(self) -> Option<f64> {
        match self {
            Self::One(n) => Some(n),
            Self::List(_) => None,
        }
    }
}

pub(super) fn calculate(
    parts: &[FieldRun],
    symbols: FieldSymbols,
    mut value: impl FnMut(Operand) -> Numbers,
) -> Option<f64> {
    let mut expression = String::new();
    let mut values = Vec::new();
    for part in parts {
        match part {
            FieldRun::Text(s) => {
                if expression.len() + s.len() > 1024 || s.contains('@') {
                    return None;
                }
                expression.push_str(s);
            }
            _ => {
                if values.len() >= 64 || expression.len() == 1024 {
                    return None;
                }
                values.push(value(Operand::Field(part)).scalar()?);
                expression.push('@');
            }
        }
    }
    let mut parser = Parser {
        symbols,
        chars: expression
            .trim_start()
            .strip_prefix('=')?
            .chars()
            .peekable(),
        values: values.into_iter(),
        reference: &mut value,
    };
    let answer = parser.expr(0, 0)?;
    (parser.peek().is_none() && parser.values.next().is_none()).then_some(answer)
}

struct Parser<'a> {
    symbols: FieldSymbols,
    chars: Peekable<Chars<'a>>,
    values: std::vec::IntoIter<f64>,
    reference: &'a mut dyn FnMut(Operand) -> Numbers,
}

impl Parser<'_> {
    fn peek(&mut self) -> Option<char> {
        while self.chars.next_if(|c| c.is_ascii_whitespace()).is_some() {}
        self.chars.peek().copied()
    }
    fn take(&mut self, c: char) -> bool {
        self.peek() == Some(c) && self.chars.next().is_some()
    }

    fn identifier(&mut self) -> String {
        let mut name = String::new();
        while let Some(c) = self.chars.next_if(|c| c.is_alphanumeric() || *c == '_') {
            name.push(c.to_ascii_uppercase());
        }
        name
    }

    fn selection(&mut self) -> Option<Selection> {
        let mut rest = self.chars.clone();
        let mut token = String::new();
        while let Some(c) = rest.next_if(|&c| c != ')' && !self.symbols.argument(c)) {
            if c == '(' {
                return None;
            }
            token.push(c);
        }
        let selection = Selection::parse(&token)?;
        self.chars = rest;
        Some(selection)
    }

    fn arguments(&mut self, name: &str, depth: u8) -> Option<Vec<f64>> {
        let list = matches!(
            name,
            "SUM" | "PRODUCT" | "COUNT" | "AVERAGE" | "MAX" | "MIN"
        );
        let mut args = Vec::new();
        loop {
            // Only a complete list argument can be a range. An ordinary
            // arithmetic expression still goes through the precedence parser.
            if list && let Some(selection) = self.selection() {
                match (self.reference)(Operand::Cells(selection)) {
                    Numbers::One(n) => args.push(n),
                    Numbers::List(values) => args.extend(values),
                }
            } else {
                args.push(self.expr(0, depth + 1)?);
            }
            if self.take(')') {
                return Some(args);
            }
            if !self.symbols.argument(self.peek()?) {
                return None;
            }
            self.chars.next();
        }
    }

    fn expr(&mut self, min: u8, depth: u8) -> Option<f64> {
        if depth > 24 {
            return None;
        }
        let first = self.peek()?;
        let mut value = match first {
            '@' => {
                self.chars.next();
                self.values.next()?
            }
            '(' => {
                self.chars.next();
                let n = self.expr(0, depth + 1)?;
                self.take(')').then_some(n)?
            }
            '-' | '+' => {
                self.chars.next();
                let n = self.expr(4, depth + 1)?;
                if first == '-' { -n } else { n }
            }
            c if c.is_ascii_digit() || c == self.symbols.radix() => {
                let mut s = String::new();
                while let Some(c) = self.chars.next_if(|&c| {
                    c.is_ascii_digit()
                        || c == self.symbols.radix()
                        || (self.symbols.grouping(c) && !self.symbols.argument(c))
                }) {
                    s.push(c);
                }
                self.symbols.parse(&s)?
            }
            c if c.is_alphabetic() || c == '_' => {
                let name = self.identifier();
                match name.as_str() {
                    "TRUE" => 1.,
                    "FALSE" => 0.,
                    // Directional ranges are not scalar bookmark names.
                    "ABOVE" | "BELOW" | "LEFT" | "RIGHT" => return None,
                    _ if self.peek() != Some('(') && super::bookmark_name(&name) => {
                        if self.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
                            let cell = self.identifier();
                            address(&cell)?;
                            (self.reference)(Operand::Qualified(&name, &cell)).scalar()?
                        } else {
                            (self.reference)(Operand::Name(&name)).scalar()?
                        }
                    }
                    _ => {
                        if !self.take('(') {
                            return None;
                        }
                        let args = self.arguments(&name, depth)?;
                        function(&name, &args)?
                    }
                }
            }
            _ => return None,
        };
        while let Some(op) = self.peek() {
            let precedence = match op {
                '+' | '-' => 1,
                '*' | '/' => 2,
                '^' => 3,
                '%' => 4,
                _ => break,
            };
            if precedence < min {
                break;
            }
            self.chars.next();
            if op == '%' {
                value /= 100.;
                continue;
            }
            let rhs = self.expr(precedence + u8::from(op != '^'), depth + 1)?;
            // Even NaN^0 and 1^NaN can yield finite results in IEEE 754.
            if !value.is_finite() || !rhs.is_finite() {
                value = f64::NAN;
                continue;
            }
            value = match op {
                '+' => value + rhs,
                '-' => value - rhs,
                '*' => value * rhs,
                '/' => value / rhs,
                '^' => value.powf(rhs),
                _ => unreachable!(),
            };
            if !value.is_finite() {
                value = f64::NAN;
            }
        }
        // Comparisons bind less tightly than arithmetic. A second
        // comparison must be parenthesized to make the operands clear.
        if min == 0 {
            let compare: fn(f64, f64) -> bool = match self.peek() {
                Some('<') => {
                    self.chars.next();
                    if self.take('=') {
                        |a, b| a <= b
                    } else if self.take('>') {
                        |a, b| a != b
                    } else {
                        |a, b| a < b
                    }
                }
                Some('>') => {
                    self.chars.next();
                    if self.take('=') {
                        |a, b| a >= b
                    } else {
                        |a, b| a > b
                    }
                }
                Some('=') => {
                    self.chars.next();
                    |a, b| a == b
                }
                _ => return Some(value),
            };
            let rhs = self.expr(1, depth + 1)?;
            return Some(if value.is_finite() && rhs.is_finite() {
                f64::from(compare(value, rhs))
            } else {
                f64::NAN
            });
        }
        Some(value)
    }
}

fn function(name: &str, args: &[f64]) -> Option<f64> {
    let n = match (name, args) {
        ("DEFINED", [n]) => return Some(f64::from(n.is_finite())),
        ("AND", [x, y]) => f64::from(*x != 0. && *y != 0.),
        ("OR", [x, y]) => f64::from(*x != 0. || *y != 0.),
        ("NOT", [n]) => f64::from(*n == 0.),
        ("SIGN", [n]) => {
            if *n == 0. {
                0.
            } else {
                n.signum()
            }
        }
        ("ABS", [n]) => n.abs(),
        ("INT", [n]) => n.trunc(),
        ("MOD", [n, d]) => n % d,
        ("ROUND", [n, d]) => {
            if d.fract() != 0. || d.abs() > 15. {
                return Some(f64::NAN);
            }
            let scale = 10f64.powi(*d as i32);
            (n * scale).round() / scale
        }
        ("SUM", []) => 0.,
        ("SUM", _) => args.iter().sum(),
        ("PRODUCT", _) => args.iter().product(),
        ("AVERAGE", _) => args.iter().sum::<f64>() / args.len() as f64,
        ("MIN", _) => args.iter().copied().reduce(f64::min)?,
        ("MAX", _) => args.iter().copied().reduce(f64::max)?,
        ("COUNT", _) => args.len() as f64,
        _ => return None,
    };
    Some(if args.iter().all(|n| n.is_finite()) && n.is_finite() {
        n
    } else {
        f64::NAN
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_arithmetic_has_bounded_syntax_and_numeric_operands() {
        for (expr, n) in [
            ("=2+3*4", 14.),
            ("=(2+3)*4", 20.),
            ("=-2+3^2", 7.),
            ("=mod(15;4)", 3.),
            ("=int(3/2)", 1.),
            ("=ROUND(7/3,1)", 2.3),
            ("=SUM(1,-2,ABS(-3),PRODUCT(2,3))", 8.),
            ("=min(4,8)+max(2,5)+AVERAGE(1,3)+COUNT(7,6)", 13.),
            ("=25%*12", 3.),
            ("=AND(1+2>=9/3;NOT(3<>3))", 1.),
            ("=OR(2<1, 3>4)", 0.),
            ("=TRUE+FALSE+(1=1)+(2<=2)", 3.),
            ("=SIGN(-2)+SIGN(0)", -1.),
            ("=DEFINED(1/0)+DEFINED(3)", 1.),
            ("=DEFINED((1/0)^0)+DEFINED(1^(0/0))", 0.),
            ("=DEFINED(1/0<>0)", 0.),
        ] {
            assert_eq!(
                calculate(
                    &[FieldRun::Text(expr.into())],
                    FieldSymbols::default(),
                    |_| unreachable!()
                ),
                Some(n),
                "{expr}"
            );
        }
        for expr in [
            "=ABS(LEFT)",
            "=LEFT+1",
            "=MAX(BELOW+1)",
            "=SUM(ABOVE:4)",
            "=SUM(A1:)",
            "=MIN(A1:1)",
            "=A1:",
            "=PAGE()",
            "=1+",
            "=MOD(3)",
            "=1 2",
            "=1@2",
            "=1.2.3",
            "=1)",
            "=4/(",
            "=1<2<3",
            "=1==1",
            "=NOT()",
        ] {
            assert!(!valid_page_formula(
                &[FieldRun::Text(expr.into())],
                FieldSymbols::default()
            ));
        }
        assert!(!valid_page_formula(
            &[FieldRun::Text(format!("={}1", "-".repeat(100)))],
            FieldSymbols::default()
        ));
        assert!(
            calculate(
                &[FieldRun::Text("=1/0".into())],
                FieldSymbols::default(),
                |_| unreachable!()
            )
            .unwrap()
            .is_nan()
        );
    }
}
