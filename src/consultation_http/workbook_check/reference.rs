//! Exact structure of the fixed reference workbook.
//!
//! The reference is a frozen fixture, so each cell is compared with the position
//! and the formula text it must have. Its figures then pass the same stored,
//! fresh and changed-input checks as a generated workbook.
//!
//! Aggregation policy: the reference has one row per rubric code and no table.
//! It is compared with the sum of the reviewed source tables of that code.
use super::{
    findings::Findings,
    layout::Layout,
    model::{Key, Measure, Model, Raw, Subject, Unit, UNITS},
    package::{cell_name, column_name, At, Book, Cell, Stored},
    spec::Spec,
};
use anyhow::{ensure, Context, Result};
use chrono::{Datelike, Days, NaiveDate};
use module_esocial::model::Decimal;
use platform_core::identifier::IdentifierKind;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

const FIRST_ROW: u32 = 6;
const RUBRIC_ROW: u32 = 4;

enum Expect {
    Text(String),
    /// Text that must mention every listed fragment.
    Mentions(Vec<String>),
    Optional(String),
    Number(Decimal),
    /// A formula with exact text whose result is text.
    Label(String, String),
    Formula(String, Measure),
    Input,
}

struct Sheet {
    index: usize,
    name: String,
    cpf: String,
    heading: String,
    matriculas: String,
}

impl Sheet {
    fn quoted(&self) -> String {
        format!("'{}'", self.name.replace('\'', "''"))
    }
}

struct Checker<'a> {
    spec: &'a Spec,
    model: &'a Model,
    book: &'a Book,
    layout: Layout,
    findings: &'a mut Findings,
    expected: BTreeMap<At, Expect>,
    descriptions: BTreeMap<String, String>,
    last_row: u32,
}

pub(super) fn validate(spec: &Spec, source: &Model, bytes: &[u8]) -> Result<Findings> {
    let mut findings = Findings::default();
    let exceptions = &spec.reference;
    let digest = format!("{:x}", Sha256::digest(bytes));
    findings.equal(
        "Reviewed reference file SHA-256",
        &exceptions.sha256,
        &digest,
    );
    let model = source.by_code()?;
    let book = Book::read(bytes)?;
    let count = book.sheets.len();
    let rate = (spec.query.rate * Decimal::ONE_HUNDRED).normalize();
    let percentage = format!("Percentual {}%", rate.to_string().replace('.', ","));
    ensure!(count > 5, "Reference has no worker worksheets");
    for (index, name) in [
        (0, "Leia-me"),
        (1, "Rubricas"),
        (count - 3, "Totais"),
        (count - 2, "Totais por rubrica"),
        (count - 1, percentage.as_str()),
    ] {
        ensure!(
            book.sheets[index].name == name,
            "Required reference worksheet {} is missing",
            index + 1
        );
    }
    let mut checker = Checker {
        spec,
        model: &model,
        book: &book,
        layout: Layout::default(),
        findings: &mut findings,
        expected: BTreeMap::new(),
        descriptions: spec
            .rubrics
            .iter()
            .map(|rubric| (rubric.code.clone(), rubric.description.clone()))
            .collect(),
        last_row: FIRST_ROW + (model.periods.len() * model.keys.len()) as u32 - 1,
    };
    let mut workers = Vec::new();
    let mut seen = BTreeSet::new();
    for index in 2..count - 3 {
        let sheet = checker
            .identify(index)
            .with_context(|| format!("Reference worker worksheet {} is unreadable", index + 1))?;
        if !seen.insert(sheet.cpf.clone()) {
            checker
                .findings
                .fail(format!("sheet {} · duplicate worker", index + 1));
        }
        workers.push(sheet);
    }
    for cpf in model.workers.keys() {
        if !seen.contains(cpf) {
            checker.findings.fail("Reference worker is missing");
        }
    }
    let labels = checker.matriculas(&workers);
    checker.readme(0)?;
    checker.rubrics(1, &workers);
    for sheet in &workers {
        checker.worker(sheet)?;
    }
    checker.totals(count - 3, &workers)?;
    checker.by_rubric(count - 2, &workers);
    checker.percentage(count - 1, &workers);
    checker.compare_cells();
    let layout = checker.layout;

    layout.compare_structure(
        &book,
        &model,
        layout.measures.keys().cloned().collect(),
        &mut findings,
    );
    let mut absent = 0;
    let mut unknown = 0;
    layout.compare_inputs(
        &book,
        &model,
        |_, raw: &Raw, blank| {
            if blank {
                return Some("reference quantity is blank");
            }
            absent += usize::from(!raw.present);
            unknown += usize::from(raw.present && raw.quantity.is_none());
            None
        },
        &mut findings,
    );
    layout.compare_formulas(&book, &model, &mut findings)?;
    let empty_months = model
        .workers
        .values()
        .map(|worker| model.periods.len() - worker.events.len())
        .sum::<usize>();
    let noise = findings.input_noise;
    // Declared exceptions must match exactly, so a new one cannot slip in and a
    // stale one cannot linger.
    for (name, declared, found) in [
        (
            "zero-filled absent rows",
            exceptions.zero_filled_absent_rows,
            absent,
        ),
        (
            "zero-filled missing quantities",
            exceptions.zero_filled_missing_quantities,
            unknown,
        ),
        (
            "zero-filled worker months",
            exceptions.zero_filled_worker_months,
            empty_months,
        ),
        (
            "inputs with binary residue",
            exceptions.binary_noise_inputs,
            noise,
        ),
        (
            "matrícula labels",
            exceptions.matricula_labels.len(),
            labels,
        ),
    ] {
        findings.equal(&format!("Reviewed exception · {name}"), &declared, &found);
    }
    Ok(findings)
}

fn serial(period: &str) -> Result<Decimal> {
    let date = NaiveDate::parse_from_str(&format!("{period}-01"), "%Y-%m-%d")?;
    let epoch = NaiveDate::from_ymd_opt(1899, 12, 30).context("invalid epoch")?;
    let days = date.signed_duration_since(epoch).num_days();
    debug_assert_eq!(
        epoch
            .checked_add_days(Days::new(days as u64))
            .map(|date| date.day()),
        Some(1)
    );
    Ok(days.into())
}

fn month_label(period: &str) -> String {
    format!("{}/{}", &period[5..], &period[..4])
}

impl Checker<'_> {
    fn at(&self, sheet: usize, row: u32, col: u32) -> At {
        At { sheet, row, col }
    }

    fn put(&mut self, sheet: usize, row: u32, col: u32, expect: Expect) {
        let at = self.at(sheet, row, col);
        if let Expect::Formula(_, measure) = &expect {
            self.layout
                .measure(self.book, at, measure.clone(), self.findings);
        }
        self.layout.claim(at);
        self.expected.insert(at, expect);
    }

    fn texts(&mut self, sheet: usize, row: u32, labels: &[&str]) {
        for (col, label) in labels.iter().enumerate() {
            self.put(sheet, row, col as u32, Expect::Text((*label).to_owned()));
        }
    }

    fn period_label(&self) -> String {
        let query = &self.spec.query;
        format!(
            "{} a {}",
            month_label(&query.first),
            month_label(&query.last)
        )
    }

    fn identify(&self, index: usize) -> Result<Sheet> {
        let read = |row| self.book.text(index, row, 1).unwrap_or_default().to_owned();
        let cpf = IdentifierKind::Cpf
            .normalize(&read(2))
            .context("missing worker CPF")?;
        Ok(Sheet {
            index,
            name: self.book.sheets[index].name.clone(),
            cpf,
            heading: read(1),
            matriculas: read(3),
        })
    }

    /// Matrícula labels must equal the source, except for reviewed sheets.
    fn matriculas(&mut self, workers: &[Sheet]) -> usize {
        let mut used = 0;
        for sheet in workers {
            let listed: BTreeSet<_> = sheet
                .matriculas
                .split(',')
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
                .collect();
            let Some(worker) = self.model.workers.get(&sheet.cpf) else {
                self.findings
                    .fail(format!("sheet {} · unexpected worker", sheet.index + 1));
                continue;
            };
            if listed == worker.matriculas {
                continue;
            }
            let reviewed = self.spec.reference.matricula_labels.iter().any(|label| {
                label.sheet == sheet.index + 1
                    && label.listed == listed
                    && label.source == worker.matriculas
            });
            if reviewed {
                used += 1;
            } else {
                self.findings.fail(format!(
                    "sheet {} · matrículas differ from the source",
                    sheet.index + 1
                ));
            }
        }
        used
    }

    fn readme(&mut self, sheet: usize) -> Result<()> {
        let label = self.period_label();
        let codes = self.model.keys.iter().map(|key| key.code.clone()).collect();
        let mut required = BTreeMap::from([("Período", vec![label.clone()])]);
        required.insert("Rubricas incluídas", codes);
        let rows: BTreeSet<u32> = self.book.sheets[sheet]
            .cells
            .keys()
            .map(|(row, _)| *row)
            .collect();
        for row in rows {
            let heading = self.book.text(sheet, row, 0).unwrap_or_default().to_owned();
            let fragments = if row == 0 {
                self.put(sheet, row, 0, Expect::Mentions(vec![label.clone()]));
                continue;
            } else {
                required.remove(heading.as_str()).unwrap_or_default()
            };
            self.put(sheet, row, 0, Expect::Mentions(Vec::new()));
            self.put(sheet, row, 1, Expect::Mentions(fragments));
        }
        for missing in required.keys() {
            self.findings
                .fail(format!("Reference Leia-me · missing {missing}"));
        }
        Ok(())
    }

    fn rubrics(&mut self, sheet: usize, workers: &[Sheet]) {
        self.put(sheet, 0, 0, Expect::Text("Rubricas consideradas".into()));
        self.put(sheet, 1, 0, Expect::Mentions(Vec::new()));
        self.texts(
            sheet,
            3,
            &[
                "Cód.",
                "Descrição (conforme a folha)",
                "Incluir no valor (1/0)",
                "Conta horas (1/0)",
                "Evidência / observação",
                "Total no período (R$)",
            ],
        );
        let keys = self.model.keys.clone();
        for (index, key) in keys.iter().enumerate() {
            let row = RUBRIC_ROW + index as u32;
            self.put(sheet, row, 0, code(key));
            let description = self.descriptions[&key.code].clone();
            self.put(sheet, row, 1, Expect::Text(description));
            for (col, unit) in [(2, Unit::Value), (3, Unit::Hours)] {
                let at = self.at(sheet, row, col);
                self.layout
                    .switch(self.book, at, key.clone(), unit, self.findings);
                self.expected.insert(at, Expect::Input);
            }
            self.put(sheet, row, 4, Expect::Mentions(Vec::new()));
            let formula = workers
                .iter()
                .map(|worker| self.sum_ifs(worker, 'E', 'B', &format!("$A{}", row + 1)))
                .collect::<Vec<_>>()
                .join("+");
            let measure = Measure::RawRubric(key.clone());
            self.put(sheet, row, 5, Expect::Formula(formula, measure));
        }
        let note = RUBRIC_ROW + keys.len() as u32 + 1;
        self.put(sheet, note, 0, Expect::Mentions(Vec::new()));
    }

    fn sum_ifs(&self, worker: &Sheet, amounts: char, range: char, wanted: &str) -> String {
        let (sheet, first, last) = (worker.quoted(), FIRST_ROW + 1, self.last_row + 1);
        format!(
            "SUMIFS({sheet}!${amounts}${first}:${amounts}${last},\
             {sheet}!${range}${first}:${range}${last},{wanted})"
        )
    }

    fn lookup(&self, col: char, wanted: &str) -> String {
        let first = RUBRIC_ROW + 1;
        let last = RUBRIC_ROW + self.model.keys.len() as u32;
        format!(
            "INDEX(Rubricas!${col}${first}:${col}${last},\
             MATCH({wanted},Rubricas!$A${first}:$A${last},0))"
        )
    }

    fn worker(&mut self, worker: &Sheet) -> Result<()> {
        let sheet = worker.index;
        let title = format!("Horas extras e reflexos – {}", self.period_label());
        self.put(sheet, 0, 0, Expect::Text(title));
        for (row, label, value) in [
            (1, "Funcionário", &worker.heading),
            (2, "CPF", &formatted(&worker.cpf)),
            (3, "Matrícula", &worker.matriculas),
        ] {
            self.put(sheet, row, 0, Expect::Text(label.into()));
            self.put(sheet, row, 1, Expect::Optional(value.clone()));
        }
        self.texts(
            sheet,
            FIRST_ROW - 1,
            &[
                "Competência",
                "Cód. rubrica",
                "Descrição",
                "Horas",
                "Valor (R$)",
                "Incluir (1/0)",
                "Conta horas (1/0)",
                "Valor considerado (R$)",
                "Horas consideradas",
            ],
        );
        let cpf = &worker.cpf;
        let mut row = FIRST_ROW;
        for period in &self.model.periods.clone() {
            for key in &self.model.keys.clone() {
                let n = row + 1;
                let id = (cpf.clone(), period.clone(), key.clone());
                self.put(sheet, row, 0, Expect::Number(serial(period)?));
                self.put(sheet, row, 1, code(key));
                let description = self.descriptions[&key.code].clone();
                let formula = self.lookup('B', &format!("B{n}"));
                self.put(sheet, row, 2, Expect::Label(formula, description));
                for (col, unit) in [(3, Unit::Hours), (4, Unit::Value)] {
                    let at = self.at(sheet, row, col);
                    self.layout
                        .input(self.book, at, id.clone(), unit, self.findings);
                    self.expected.insert(at, Expect::Input);
                }
                for (col, source, unit) in [(5, 'C', Unit::Value), (6, 'D', Unit::Hours)] {
                    let measure = Measure::Switch(cpf.clone(), period.clone(), key.clone(), unit);
                    let formula = self.lookup(source, &format!("B{n}"));
                    self.put(sheet, row, col, Expect::Formula(formula, measure));
                }
                for (col, formula, unit) in [
                    (7, format!("E{n}*F{n}"), Unit::Value),
                    (8, format!("D{n}*G{n}"), Unit::Hours),
                ] {
                    let measure =
                        Measure::Considered(cpf.clone(), period.clone(), key.clone(), unit);
                    self.put(sheet, row, col, Expect::Formula(formula, measure));
                }
                row += 1;
            }
        }
        self.put(sheet, row, 0, Expect::Text("Total do período".into()));
        for (col, measure) in [
            (3, Measure::RawTotal(cpf.clone(), Unit::Hours)),
            (4, Measure::RawTotal(cpf.clone(), Unit::Value)),
            (7, Measure::WorkerTotal(cpf.clone(), Unit::Value)),
            (8, Measure::WorkerTotal(cpf.clone(), Unit::Hours)),
        ] {
            let name = column_name(col);
            let formula = format!("SUM({name}{}:{name}{row})", FIRST_ROW + 1);
            self.put(sheet, row, col, Expect::Formula(formula, measure));
        }
        self.put(sheet, row + 2, 0, Expect::Mentions(Vec::new()));
        Ok(())
    }

    fn identity(&mut self, sheet: usize, row: u32, worker: &Sheet) {
        let name = if worker.heading.starts_with("(sem nome") {
            "(sem nome)".to_owned()
        } else {
            worker.heading.clone()
        };
        self.put(sheet, row, 0, Expect::Text(name));
        self.put(sheet, row, 1, Expect::Text(formatted(&worker.cpf)));
        self.put(sheet, row, 2, Expect::Optional(worker.matriculas.clone()));
    }

    fn title(&mut self, sheet: usize) {
        let label = self.period_label();
        self.put(sheet, 0, 0, Expect::Mentions(vec![label]));
        self.put(sheet, 1, 0, Expect::Mentions(Vec::new()));
    }

    fn sum_down(&mut self, sheet: usize, col: u32, first: u32, row: u32, measure: Measure) {
        let name = column_name(col);
        let formula = format!("SUM({name}{}:{name}{row})", first + 1);
        self.put(sheet, row, col, Expect::Formula(formula, measure));
    }

    fn totals(&mut self, sheet: usize, workers: &[Sheet]) -> Result<()> {
        self.title(sheet);
        self.texts(sheet, 3, &["Funcionário", "CPF", "Matrícula"]);
        let periods = self.model.periods.clone();
        let value_col = 3 + periods.len() as u32;
        for (index, period) in periods.iter().enumerate() {
            self.put(sheet, 3, 3 + index as u32, Expect::Number(serial(period)?));
        }
        for (col, label) in [
            (value_col, "Total período (R$)"),
            (value_col + 1, "Total de horas"),
        ] {
            self.put(sheet, 3, col, Expect::Text(label.into()));
        }
        let first = 4;
        for (index, worker) in workers.iter().enumerate() {
            let row = first + index as u32;
            let subject = Subject::Worker(worker.cpf.clone());
            self.identity(sheet, row, worker);
            for (index, period) in periods.iter().enumerate() {
                let col = 3 + index as u32;
                let wanted = format!("{}$4", column_name(col));
                let formula = self.sum_ifs(worker, 'H', 'A', &wanted);
                let measure = Measure::Month(subject.clone(), period.clone());
                self.put(sheet, row, col, Expect::Formula(formula, measure));
            }
            let formula = format!("SUM(D{n}:{}{n})", column_name(value_col - 1), n = row + 1);
            let measure = Measure::Total(subject.clone(), Unit::Value);
            self.put(sheet, row, value_col, Expect::Formula(formula, measure));
            let formula = format!("{}!I{}", worker.quoted(), self.last_row + 2);
            let measure = Measure::Total(subject, Unit::Hours);
            self.put(sheet, row, value_col + 1, Expect::Formula(formula, measure));
        }
        let row = first + workers.len() as u32;
        self.put(sheet, row, 0, Expect::Text("TOTAL GERAL".into()));
        for (index, period) in periods.iter().enumerate() {
            let measure = Measure::Month(Subject::Company, period.clone());
            self.sum_down(sheet, 3 + index as u32, first, row, measure);
        }
        for (index, unit) in UNITS.into_iter().enumerate() {
            let measure = Measure::Total(Subject::Company, unit);
            self.sum_down(sheet, value_col + index as u32, first, row, measure);
        }
        Ok(())
    }

    fn by_rubric(&mut self, sheet: usize, workers: &[Sheet]) {
        self.title(sheet);
        let keys = self.model.keys.clone();
        let hours: Vec<_> = keys
            .iter()
            .filter(|key| self.model.switches[*key].1)
            .cloned()
            .collect();
        self.layout.hour_columns = Some(hours.clone());
        let value_total = 3 + keys.len() as u32;
        let hours_total = value_total + 1 + hours.len() as u32;
        self.put(sheet, 2, 3, Expect::Text("Valor (R$)".into()));
        self.put(sheet, 2, value_total + 1, Expect::Text("Horas".into()));
        self.texts(sheet, 3, &["Funcionário", "CPF", "Matrícula"]);
        for (col, top, below) in [
            (value_total, "Total período (R$)", "Soma das rubricas"),
            (hours_total, "Total de horas", "Soma das horas"),
        ] {
            self.put(sheet, 3, col, Expect::Text(top.into()));
            self.put(sheet, 4, col, Expect::Text(below.into()));
        }
        // (first column, rubrics, amount column of the worker sheet, total column, unit)
        let blocks = [
            (3, keys, 'H', value_total, Unit::Value),
            (value_total + 1, hours, 'I', hours_total, Unit::Hours),
        ];
        let first = 5;
        let last = first + workers.len() as u32;
        self.put(sheet, last, 0, Expect::Text("TOTAL GERAL".into()));
        for (index, worker) in workers.iter().enumerate() {
            self.identity(sheet, first + index as u32, worker);
        }
        for (start, rubrics, amounts, total, unit) in blocks {
            for (index, key) in rubrics.iter().enumerate() {
                let col = start + index as u32;
                let wanted = format!("{}$4", column_name(col));
                self.put(sheet, 3, col, code(key));
                let description = self.descriptions[&key.code].clone();
                let formula = self.lookup('B', &wanted);
                self.put(sheet, 4, col, Expect::Label(formula, description));
                for (index, worker) in workers.iter().enumerate() {
                    let formula = self.sum_ifs(worker, amounts, 'B', &wanted);
                    let subject = Subject::Worker(worker.cpf.clone());
                    let measure = Measure::Rubric(subject, key.clone(), unit);
                    let row = first + index as u32;
                    self.put(sheet, row, col, Expect::Formula(formula, measure));
                }
                let measure = Measure::Rubric(Subject::Company, key.clone(), unit);
                self.sum_down(sheet, col, first, last, measure);
            }
            for (index, worker) in workers.iter().enumerate() {
                let row = first + index as u32;
                let formula = format!(
                    "SUM({}:{})",
                    cell_name(row, start),
                    cell_name(row, total - 1)
                );
                let subject = Subject::Worker(worker.cpf.clone());
                let measure = Measure::RubricTotal(subject, unit);
                self.put(sheet, row, total, Expect::Formula(formula, measure));
            }
            let measure = Measure::RubricTotal(Subject::Company, unit);
            self.sum_down(sheet, total, first, last, measure);
        }
    }

    fn percentage(&mut self, sheet: usize, workers: &[Sheet]) {
        self.title(sheet);
        let label = "Percentual aplicado (altere aqui)";
        self.put(sheet, 2, 0, Expect::Text(label.into()));
        let rate = self.at(sheet, 2, 1);
        self.layout.claim(rate);
        self.layout.rate = Some(rate);
        self.expected.insert(rate, Expect::Input);
        self.texts(
            sheet,
            4,
            &[
                "Funcionário",
                "CPF",
                "Matrícula",
                "Total período (R$)",
                "Valor do percentual (R$)",
                "Total + percentual (R$)",
            ],
        );
        let first = 5;
        let value = column_name(3 + self.model.periods.len() as u32);
        let columns: [(u32, fn(Subject) -> Measure); 3] = [
            (3, Measure::Base),
            (4, Measure::Additional),
            (5, Measure::Final),
        ];
        for (index, worker) in workers.iter().enumerate() {
            let row = first + index as u32;
            let n = row + 1;
            self.identity(sheet, row, worker);
            let formulas = [
                format!("Totais!{value}{}", index + 5),
                format!("D{n}*$B$3"),
                format!("D{n}+E{n}"),
            ];
            for ((col, measure), formula) in columns.into_iter().zip(formulas) {
                let measure = measure(Subject::Worker(worker.cpf.clone()));
                self.put(sheet, row, col, Expect::Formula(formula, measure));
            }
        }
        let last = first + workers.len() as u32;
        self.put(sheet, last, 0, Expect::Text("TOTAL GERAL".into()));
        for (col, measure) in columns {
            self.sum_down(sheet, col, first, last, measure(Subject::Company));
        }
    }

    fn compare_cells(&mut self) {
        let blank = Cell::default();
        for (&at, expect) in &self.expected {
            let cell = self.book.cell(at).unwrap_or(&blank);
            let place = self.book.place(at);
            let formula = cell.formula.as_deref();
            let text = match &cell.stored {
                Stored::Text(text) => Some(text.as_str()),
                _ => None,
            };
            let ok = match expect {
                Expect::Text(expected) => formula.is_none() && text == Some(expected),
                Expect::Optional(expected) => {
                    formula.is_none() && text.unwrap_or_default() == expected
                }
                Expect::Mentions(fragments) => {
                    // Free-text cells are optional unless a fragment is required.
                    formula.is_none()
                        && (cell.stored == Stored::Blank || text.is_some())
                        && fragments
                            .iter()
                            .all(|part| mentions(text.unwrap_or_default(), part))
                }
                Expect::Number(expected) => {
                    formula.is_none() && cell.stored == Stored::Number(*expected)
                }
                Expect::Label(expected, result) => {
                    formula == Some(expected) && text == Some(result)
                }
                Expect::Formula(expected, _) => formula == Some(expected),
                // Compared with the source by the shared layout checks.
                Expect::Input => true,
            };
            if !ok {
                self.findings.fail(match expect {
                    Expect::Formula(..) | Expect::Label(..) => {
                        format!("{place} · reference formula differs from the fixed structure")
                    }
                    _ => format!("{place} · reference cell differs from the fixed structure"),
                });
            }
        }
    }
}

/// Whole-token search, so code 42 is not found inside 142.
fn mentions(text: &str, part: &str) -> bool {
    text.match_indices(part).any(|(start, _)| {
        let edge = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
        edge(text[..start].chars().next_back()) && edge(text[start + part.len()..].chars().next())
    })
}

fn code(key: &Key) -> Expect {
    // The reference stores numeric rubric codes as numbers.
    match Decimal::from_str_exact(&key.code) {
        Ok(number) => Expect::Number(number),
        Err(_) => Expect::Text(key.code.clone()),
    }
}

fn formatted(cpf: &str) -> String {
    format!("{}.{}.{}-{}", &cpf[..3], &cpf[3..6], &cpf[6..9], &cpf[9..])
}
