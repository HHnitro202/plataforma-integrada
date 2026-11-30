//! A small formula engine. It never reads a stored formula result, so every
//! value comes from typed cells. Unsupported syntax is an error.
use super::package::{At, Book, Stored};
use anyhow::{bail, ensure, Context, Result};
use module_esocial::model::Decimal;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Value {
    Blank,
    Number(Decimal),
    Text(String),
    Bool(bool),
}

#[derive(Clone, Debug)]
enum Expr {
    Value(Value),
    Cell(At),
    Range(usize, (u32, u32), (u32, u32)),
    Negate(Box<Expr>),
    Binary(&'static str, Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
}

/// Evaluates a workbook with some typed cells replaced.
pub(super) struct Engine<'a> {
    book: &'a Book,
    inputs: HashMap<At, Decimal>,
    parsed: HashMap<At, Expr>,
    done: HashMap<At, Value>,
    active: HashSet<At>,
}

impl<'a> Engine<'a> {
    pub fn new(book: &'a Book) -> Self {
        Self {
            book,
            inputs: HashMap::new(),
            parsed: HashMap::new(),
            done: HashMap::new(),
            active: HashSet::new(),
        }
    }

    /// Discard calculated values and replace typed cells for the next evaluation.
    pub fn replace(&mut self, inputs: HashMap<At, Decimal>) {
        self.inputs = inputs;
        self.done.clear();
        self.active.clear();
    }

    pub fn number(&mut self, at: At) -> Result<Decimal> {
        match self.value(at)? {
            Value::Number(value) => Ok(value),
            Value::Blank => Ok(Decimal::ZERO),
            _ => bail!("formula result is not numeric"),
        }
    }

    pub fn value(&mut self, at: At) -> Result<Value> {
        if let Some(value) = self.inputs.get(&at) {
            return Ok(Value::Number(*value));
        }
        let book = self.book;
        let Some(cell) = book.cell(at) else {
            return Ok(Value::Blank);
        };
        let Some(text) = &cell.formula else {
            return Ok(match &cell.stored {
                Stored::Blank => Value::Blank,
                Stored::Number(value) => Value::Number(*value),
                Stored::Text(text) => Value::Text(text.clone()),
                Stored::Other(_) => bail!("unsupported typed cell"),
            });
        };
        if let Some(value) = self.done.get(&at) {
            return Ok(value.clone());
        }
        ensure!(self.active.insert(at), "circular formula");
        ensure!(self.active.len() < 256, "formula chain is too deep");
        let expr = match self.parsed.get(&at) {
            Some(expr) => expr.clone(),
            None => {
                let expr = parse(book, at.sheet, text)?;
                self.parsed.insert(at, expr.clone());
                expr
            }
        };
        let value = self.eval(&expr)?;
        self.active.remove(&at);
        self.done.insert(at, value.clone());
        Ok(value)
    }

    fn eval(&mut self, expr: &Expr) -> Result<Value> {
        Ok(match expr {
            Expr::Value(value) => value.clone(),
            Expr::Cell(at) => self.value(*at)?,
            Expr::Range(..) => bail!("range outside a function"),
            Expr::Negate(inner) => Value::Number(-self.operand(inner)?),
            Expr::Binary(op, left, right) => {
                if matches!(*op, "=" | "<>" | "<" | ">" | "<=" | ">=") {
                    let (left, right) = (self.eval(left)?, self.eval(right)?);
                    return Ok(Value::Bool(compare(op, &left, &right)?));
                }
                let (left, right) = (self.operand(left)?, self.operand(right)?);
                Value::Number(
                    match *op {
                        "+" => left.checked_add(right),
                        "-" => left.checked_sub(right),
                        "*" => left.checked_mul(right),
                        _ => left.checked_div(right),
                    }
                    .context("arithmetic error")?,
                )
            }
            Expr::Call(name, args) => self.call(name, args)?,
        })
    }

    fn operand(&mut self, expr: &Expr) -> Result<Decimal> {
        match self.eval(expr)? {
            Value::Number(value) => Ok(value),
            Value::Blank => Ok(Decimal::ZERO),
            Value::Bool(value) => Ok(Decimal::from(u8::from(value))),
            Value::Text(_) => bail!("text used as a number"),
        }
    }

    fn cells(&mut self, expr: &Expr) -> Result<Vec<Value>> {
        match *expr {
            Expr::Range(sheet, (row1, col1), (row2, col2)) => {
                ensure!(
                    u64::from(row2 - row1 + 1) * u64::from(col2 - col1 + 1) <= 100_000,
                    "range is too large"
                );
                (row1..=row2)
                    .flat_map(|row| (col1..=col2).map(move |col| At { sheet, row, col }))
                    .map(|at| self.value(at))
                    .collect()
            }
            Expr::Cell(at) => Ok(vec![self.value(at)?]),
            _ => bail!("expected a cell range"),
        }
    }

    fn call(&mut self, name: &str, args: &[Expr]) -> Result<Value> {
        let sum = |values: Vec<Decimal>| {
            values
                .into_iter()
                .try_fold(Decimal::ZERO, |sum, value| sum.checked_add(value))
                .context("sum overflow")
        };
        Ok(match (name, args) {
            ("SUM", args) if !args.is_empty() => {
                let mut values = Vec::new();
                for arg in args {
                    if matches!(arg, Expr::Range(..) | Expr::Cell(_)) {
                        // Excel skips text and blanks in referenced cells.
                        values.extend(self.cells(arg)?.into_iter().filter_map(number));
                    } else {
                        values.push(self.operand(arg)?);
                    }
                }
                Value::Number(sum(values)?)
            }
            ("PRODUCT", args) if !args.is_empty() => {
                let mut result = Decimal::ONE;
                for arg in args {
                    result = result
                        .checked_mul(self.operand(arg)?)
                        .context("product overflow")?;
                }
                Value::Number(result)
            }
            ("SUMPRODUCT", [left, right]) => {
                let (left, right) = (self.cells(left)?, self.cells(right)?);
                ensure!(left.len() == right.len(), "ranges differ in size");
                let mut values = Vec::new();
                for (left, right) in left.into_iter().zip(right) {
                    let (left, right) = (number(left), number(right));
                    values.push(
                        left.unwrap_or_default()
                            .checked_mul(right.unwrap_or_default())
                            .context("product overflow")?,
                    );
                }
                Value::Number(sum(values)?)
            }
            ("SUMIF", [range, wanted, amounts]) => self.sum_if(amounts, &[(range, wanted)])?,
            ("SUMIFS", [amounts, conditions @ ..])
                if !conditions.is_empty() && conditions.len() % 2 == 0 =>
            {
                let conditions: Vec<_> = conditions
                    .chunks(2)
                    .map(|pair| (&pair[0], &pair[1]))
                    .collect();
                self.sum_if(amounts, &conditions)?
            }
            ("MATCH", [wanted, range, mode]) => {
                ensure!(
                    self.operand(mode)? == Decimal::ZERO,
                    "only exact MATCH is supported"
                );
                let wanted = self.eval(wanted)?;
                let position = self
                    .cells(range)?
                    .iter()
                    .position(|value| same(value, &wanted))
                    .context("MATCH found nothing")?;
                Value::Number(Decimal::from(position + 1))
            }
            ("INDEX", [range, position]) => {
                let values = self.cells(range)?;
                let position: usize = self.operand(position)?.try_into()?;
                values
                    .get(position.checked_sub(1).context("INDEX starts at one")?)
                    .cloned()
                    .context("INDEX outside its range")?
            }
            ("IF", [condition, yes, no]) => match self.eval(condition)? {
                Value::Bool(true) => self.eval(yes)?,
                Value::Bool(false) => self.eval(no)?,
                Value::Number(value) if value.is_zero() => self.eval(no)?,
                Value::Number(_) => self.eval(yes)?,
                _ => bail!("unsupported IF condition"),
            },
            _ => bail!("unsupported function {name} with {} arguments", args.len()),
        })
    }

    fn sum_if(&mut self, amounts: &Expr, conditions: &[(&Expr, &Expr)]) -> Result<Value> {
        let amounts = self.cells(amounts)?;
        let mut keep = vec![true; amounts.len()];
        for (range, wanted) in conditions {
            let wanted = self.eval(wanted)?;
            ensure!(
                !matches!(&wanted, Value::Text(text) if text.starts_with(['<', '>', '=']) || text.contains(['*', '?', '~'])),
                "unsupported criterion"
            );
            let values = self.cells(range)?;
            ensure!(values.len() == keep.len(), "ranges differ in size");
            for (keep, value) in keep.iter_mut().zip(&values) {
                *keep &= same(value, &wanted);
            }
        }
        let mut sum = Decimal::ZERO;
        for (value, keep) in amounts.into_iter().zip(keep) {
            if let (true, Some(value)) = (keep, number(value)) {
                sum = sum.checked_add(value).context("sum overflow")?;
            }
        }
        Ok(Value::Number(sum))
    }
}

fn number(value: Value) -> Option<Decimal> {
    match value {
        Value::Number(value) => Some(value),
        _ => None,
    }
}

fn same(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Number(left), Value::Number(right)) => left == right,
        (Value::Text(left), Value::Text(right)) => left.to_lowercase() == right.to_lowercase(),
        (Value::Bool(left), Value::Bool(right)) => left == right,
        _ => false,
    }
}

fn compare(op: &str, left: &Value, right: &Value) -> Result<bool> {
    if matches!(op, "=" | "<>") {
        return Ok(same(left, right) == (op == "="));
    }
    let (Value::Number(left), Value::Number(right)) = (left, right) else {
        bail!("ordering needs numbers");
    };
    Ok(match op {
        "<" => left < right,
        ">" => left > right,
        "<=" => left <= right,
        _ => left >= right,
    })
}

struct Parser<'a> {
    book: &'a Book,
    sheet: usize,
    text: &'a [u8],
    at: usize,
    depth: usize,
}

fn parse(book: &Book, sheet: usize, text: &str) -> Result<Expr> {
    let text = text.strip_prefix('=').unwrap_or(text);
    let mut parser = Parser {
        book,
        sheet,
        text: text.as_bytes(),
        at: 0,
        depth: 0,
    };
    let expr = parser.comparison()?;
    parser.space();
    ensure!(parser.at == parser.text.len(), "unsupported formula syntax");
    Ok(expr)
}

impl Parser<'_> {
    fn space(&mut self) {
        while self.text.get(self.at) == Some(&b' ') {
            self.at += 1;
        }
    }

    fn take(&mut self, token: &str) -> bool {
        self.space();
        let found = self.text[self.at..].starts_with(token.as_bytes());
        if found {
            self.at += token.len();
        }
        found
    }

    fn binary(
        &mut self,
        operators: &[&'static str],
        next: fn(&mut Self) -> Result<Expr>,
    ) -> Result<Expr> {
        let mut left = next(self)?;
        while let Some(op) = operators.iter().copied().find(|op| self.take(op)) {
            left = Expr::Binary(op, Box::new(left), Box::new(next(self)?));
        }
        Ok(left)
    }

    fn comparison(&mut self) -> Result<Expr> {
        self.depth += 1;
        ensure!(self.depth < 64, "formula is nested too deeply");
        let expr = self.binary(&["<>", "<=", ">=", "=", "<", ">"], Self::sum);
        self.depth -= 1;
        expr
    }

    fn sum(&mut self) -> Result<Expr> {
        self.binary(&["+", "-"], Self::product)
    }

    fn product(&mut self) -> Result<Expr> {
        self.binary(&["*", "/"], Self::unary)
    }

    fn unary(&mut self) -> Result<Expr> {
        if self.take("-") {
            return Ok(Expr::Negate(Box::new(self.unary()?)));
        }
        if self.take("+") {
            return self.unary();
        }
        self.primary()
    }

    fn word(&mut self, accept: fn(u8) -> bool) -> String {
        let start = self.at;
        while self.text.get(self.at).is_some_and(|byte| accept(*byte)) {
            self.at += 1;
        }
        String::from_utf8_lossy(&self.text[start..self.at]).into_owned()
    }

    fn quoted(&mut self, quote: u8) -> Result<String> {
        let mut out = Vec::new();
        loop {
            let byte = *self.text.get(self.at).context("unterminated text")?;
            self.at += 1;
            if byte != quote {
                out.push(byte);
            } else if self.text.get(self.at) == Some(&quote) {
                out.push(quote);
                self.at += 1;
            } else {
                return Ok(String::from_utf8(out)?);
            }
        }
    }

    fn primary(&mut self) -> Result<Expr> {
        self.space();
        match self.text.get(self.at).copied().context("empty operand")? {
            b'(' => {
                self.at += 1;
                let inner = self.comparison()?;
                ensure!(self.take(")"), "unbalanced parentheses");
                Ok(inner)
            }
            b'"' => {
                self.at += 1;
                Ok(Expr::Value(Value::Text(self.quoted(b'"')?)))
            }
            b'\'' => {
                self.at += 1;
                let name = self.quoted(b'\'')?;
                ensure!(self.take("!"), "worksheet reference without a cell");
                let sheet = self.book.find(&name).context("unknown worksheet")?;
                self.reference(sheet)
            }
            b'0'..=b'9' | b'.' => {
                let text = self.word(|byte| byte.is_ascii_digit() || byte == b'.');
                Ok(Expr::Value(Value::Number(Decimal::from_str_exact(&text)?)))
            }
            _ => {
                let start = self.at;
                let word = self.word(|byte| {
                    byte.is_ascii_alphanumeric()
                        || matches!(byte, b'$' | b'_' | b'.')
                        || byte >= 128
                });
                ensure!(!word.is_empty(), "unsupported formula syntax");
                if self.take("!") {
                    let sheet = self.book.find(&word).context("unknown worksheet")?;
                    self.reference(sheet)
                } else if self.take("(") {
                    let mut args = Vec::new();
                    if !self.take(")") {
                        loop {
                            args.push(self.comparison()?);
                            if self.take(")") {
                                break;
                            }
                            ensure!(self.take(","), "unbalanced arguments");
                        }
                    }
                    Ok(Expr::Call(word.to_uppercase(), args))
                } else {
                    self.at = start;
                    self.reference(self.sheet)
                }
            }
        }
    }

    fn coordinate(&mut self) -> Result<(u32, u32)> {
        let word = self.word(|byte| byte.is_ascii_alphanumeric() || byte == b'$');
        let word = word.replace('$', "").to_uppercase();
        let split = word
            .find(|c: char| c.is_ascii_digit())
            .context("not a cell reference")?;
        let (letters, digits) = word.split_at(split);
        ensure!((1..=3).contains(&letters.len()), "not a cell reference");
        let col = letters
            .bytes()
            .fold(0_u32, |sum, byte| sum * 26 + u32::from(byte - b'A') + 1);
        let row: u32 = digits.parse().context("not a cell reference")?;
        ensure!((1..=1_048_576).contains(&row), "row outside the worksheet");
        Ok((row - 1, col - 1))
    }

    fn reference(&mut self, sheet: usize) -> Result<Expr> {
        let first = self.coordinate()?;
        if self.take(":") {
            let last = self.coordinate()?;
            ensure!(
                first.0 <= last.0 && first.1 <= last.1,
                "reversed cell range"
            );
            return Ok(Expr::Range(sheet, first, last));
        }
        let (row, col) = first;
        Ok(Expr::Cell(At { sheet, row, col }))
    }
}

#[cfg(test)]
mod tests {
    use super::{super::package::*, *};
    use std::collections::BTreeMap;

    fn book(cells: &[(&str, &str)]) -> Book {
        let mut sheet = Sheet {
            name: "Plan 1".into(),
            cells: BTreeMap::new(),
        };
        for (name, text) in cells {
            let letters = name.find(|c: char| c.is_ascii_digit()).unwrap();
            let col = u32::from(name.as_bytes()[0] - b'A');
            let row: u32 = name[letters..].parse().unwrap();
            let cell = match text.strip_prefix('=') {
                // A deliberately wrong stored result must never be read.
                Some(formula) => Cell {
                    stored: Stored::Number(Decimal::from(-777)),
                    formula: Some(formula.into()),
                },
                None => Cell {
                    stored: text
                        .parse()
                        .map_or_else(|_| Stored::Text((*text).into()), Stored::Number),
                    formula: None,
                },
            };
            sheet.cells.insert((row - 1, col), cell);
        }
        Book {
            sheets: vec![sheet],
        }
    }

    #[test]
    fn evaluates_afresh_and_ignores_stored_results() {
        let book = book(&[
            ("A1", "2"),
            ("A2", "3.5"),
            ("A3", "texto"),
            ("B1", "=A1*A2"),
            ("B2", "=SUM(A1:A4)+SUM(A1,'Plan 1'!$A$2)"),
            ("B3", "=SUMIFS(A1:A2,A1:A2,A2)"),
            ("B4", "=INDEX($A$1:$A$3,MATCH(A2,$A$1:$A$3,0))"),
            ("B5", "=-(A1-5)/4+IF(A1<>2,1,0)"),
            ("B6", "=B1+B2"),
            ("B7", "=SUMPRODUCT(A1:A2,A1:A2)"),
        ]);
        let mut engine = Engine::new(&book);
        for (row, expected) in [
            (0, "7"),
            (1, "11"),
            (2, "3.5"),
            (3, "3.5"),
            (4, "0.75"),
            (5, "18"),
            (6, "16.25"),
        ] {
            let at = At {
                sheet: 0,
                row,
                col: 1,
            };
            let expected = Decimal::from_str_exact(expected).unwrap();
            assert_eq!(engine.number(at).unwrap(), expected, "B{}", row + 1);
        }
        let first = At {
            sheet: 0,
            row: 0,
            col: 0,
        };
        engine.replace(HashMap::from([(first, Decimal::TEN)]));
        let product = At {
            sheet: 0,
            row: 0,
            col: 1,
        };
        assert_eq!(engine.number(product).unwrap(), Decimal::from(35));
    }

    #[test]
    fn rejects_cycles_and_anything_it_does_not_understand() {
        for formula in [
            "=B1",
            "=OFFSET(A1,1,0)",
            "=A1&A2",
            "=A1%",
            "=SUM(A1:A2",
            "=Ausente!A1",
            "=MATCH(A1,A1:A2,1)",
            "=A1/0",
        ] {
            let book = book(&[("A1", "2"), ("A2", "3"), ("B1", formula)]);
            let at = At {
                sheet: 0,
                row: 0,
                col: 1,
            };
            assert!(Engine::new(&book).number(at).is_err(), "{formula}");
        }
    }
}
