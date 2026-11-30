use super::{header, month, number_cell, Comparison, WorkerSheet};
use calamine::{Data, DataType, Range};
use module_esocial::model::Decimal;
use platform_core::identifier::IdentifierKind;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum Kind {
    Totals,
    ByRubric,
    Percentage,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Self::Totals => "Totais",
            Self::ByRubric => "Totais por rubrica",
            Self::Percentage => "Percentual",
        }
    }
}

pub(super) fn kind(name: &str) -> Option<Kind> {
    match name {
        "totais" => Some(Kind::Totals),
        "totais por rubrica" => Some(Kind::ByRubric),
        _ if name.starts_with("percentual") => Some(Kind::Percentage),
        _ => None,
    }
}

#[derive(Default)]
pub(super) struct Summaries {
    values: BTreeMap<(Kind, Subject, String, String), (usize, usize, Decimal)>,
    sheets: BTreeSet<Kind>,
    notes: Vec<String>,
    pub(super) formulas: Vec<String>,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Subject {
    Company,
    RubricSubtotal,
    Worker(String),
}

fn metric(kind: Kind, cell: &Data) -> Option<String> {
    let label = header(cell);
    let field = match kind {
        Kind::Totals | Kind::ByRubric => match label.as_str() {
            "valor total"
            | "total periodo"
            | "total geral"
            | "total"
            | "total considerado"
            | "valor considerado"
            | "valor total considerado" => "considered value",
            "horas consideradas" | "total de horas" | "horas totais" | "horas" => {
                "considered hours"
            }
            "divisor mensal" | "divisor" => "monthly divisor",
            "media mensal do valor" | "media mensal" | "media mensal valor" => "average value",
            "media mensal de horas" | "media mensal h" => "average hours",
            _ if kind == Kind::Totals => return month(cell),
            _ => return None,
        },
        Kind::Percentage => match label.as_str() {
            "base" | "valor base" | "valor total" | "total periodo" | "total considerado"
            | "valor considerado" => "percentage base",
            "percentual" | "aliquota" => "rate",
            "adicional"
            | "valor adicional"
            | "valor do percentual"
            | "acrescimo"
            | "valor acrescimo" => "additional amount",
            "total com adicional"
            | "total + percentual"
            | "valor final"
            | "total final"
            | "total" => "total with additional",
            _ => return None,
        },
    };
    Some(field.into())
}

fn wide_metric(cell: &Data) -> Option<&'static str> {
    let label = header(cell);
    if label.contains("horas") || label.contains("quantidade") {
        Some("considered hours")
    } else if label.contains("valor") {
        Some("considered value")
    } else {
        None
    }
}

fn wide_code(cell: &Data, codes: &BTreeSet<&str>) -> Option<String> {
    let text = cell.as_string()?;
    let token = text
        .trim()
        .split(|c: char| c.is_whitespace() || matches!(c, '-' | ':' | '('))
        .next()?;
    codes.contains(token).then(|| token.into())
}

pub(super) fn read(
    kind: Kind,
    sheet: usize,
    offset: usize,
    range: &Range<Data>,
    formula_range: Option<&Range<String>>,
    workers: &BTreeMap<String, WorkerSheet>,
    summaries: &mut Summaries,
) -> anyhow::Result<()> {
    let codes: BTreeSet<_> = workers
        .values()
        .flat_map(|worker| worker.rows.keys().map(|(_, code)| code.as_str()))
        .collect();
    let Some((heading, labels, mut fields)) =
        range.rows().take(25).enumerate().find_map(|(index, row)| {
            let labels = row.iter().map(header).collect::<Vec<_>>();
            if !labels.iter().any(|label| {
                matches!(
                    label.as_str(),
                    "trabalhador" | "nome" | "cpf" | "funcionario" | "empregado"
                )
            }) {
                return None;
            }
            let fields = row
                .iter()
                .enumerate()
                .filter_map(|(col, cell)| metric(kind, cell).map(|field| (col, field)))
                .collect::<Vec<_>>();
            let has_codes =
                kind == Kind::ByRubric && row.iter().any(|cell| wide_code(cell, &codes).is_some());
            (!fields.is_empty() || has_codes).then_some((index, labels, fields))
        })
    else {
        summaries.notes.push(format!(
            "Sheet {sheet} ({}) has an unrecognized consolidated layout",
            kind.label()
        ));
        return Ok(());
    };
    summaries.sheets.insert(kind);
    let person_col = labels
        .iter()
        .position(|label| {
            matches!(
                label.as_str(),
                "trabalhador" | "nome" | "funcionario" | "empregado"
            )
        })
        .unwrap_or(0);
    let cpf_col = labels.iter().position(|label| label == "cpf");
    let rubric_col = labels.iter().position(|label| {
        matches!(
            label.as_str(),
            "codigo" | "cod rubrica" | "codigo da rubrica" | "rubrica"
        )
    });
    let wide = kind == Kind::ByRubric && rubric_col.is_none();
    let mut headings = heading + 1;
    let mut wide_fields = BTreeMap::new();
    if wide {
        let band = range.rows().nth(heading).unwrap_or_default();
        let subheaders = range.rows().nth(heading + 1).unwrap_or_default();
        let second_band = subheaders.iter().any(|cell| wide_metric(cell).is_some())
            && subheaders
                .get(person_col)
                .is_none_or(|cell| header(cell).is_empty());
        let group_band = heading.checked_sub(1).and_then(|row| range.rows().nth(row));
        let mut previous = None;
        let mut group = None;
        let mut defaulted = false;
        for (column, cell) in band.iter().enumerate() {
            if let Some(metric) = group_band
                .and_then(|row| row.get(column))
                .and_then(wide_metric)
            {
                group = Some(metric);
            }
            let next = wide_code(cell, &codes);
            if next.is_some() {
                previous = next.clone();
            }
            let secondary = if second_band {
                subheaders.get(column).and_then(wide_metric)
            } else {
                None
            };
            // Carry a rubric into an adjacent metric column only when this
            // column has no header of its own. Period totals have their own key.
            let id = next.or_else(|| {
                matches!(cell, Data::Empty)
                    .then(|| secondary.and(previous.clone()))
                    .flatten()
            });
            if let Some(id) = id {
                let metric = group
                    .or(secondary)
                    .or_else(|| wide_metric(cell))
                    .unwrap_or_else(|| {
                        defaulted = true;
                        "considered value"
                    });
                fields.retain(|(col, _)| *col != column);
                fields.push((column, metric.into()));
                wide_fields.insert(column, id);
            }
        }
        if second_band {
            headings += 1;
        }
        if defaulted {
            summaries.notes.push(format!("Original rubric summary sheet {sheet} compares columns labeled only by rubric code as monetary values"));
        }
        if wide_fields.is_empty() {
            summaries.notes.push(format!(
                "Sheet {sheet} has no recognized rubric identity columns"
            ));
            return Ok(());
        }
    }
    let left = range.start().map_or(0, |(_, col)| col);
    for (index, row) in range.rows().enumerate().skip(headings) {
        let location = offset + index + 1;
        let name = row.get(person_col).map(header).unwrap_or_default();
        let subject = if name.starts_with("subtotal") {
            Some(Subject::RubricSubtotal)
        } else if name == "total" || name.starts_with("total ") {
            Some(Subject::Company)
        } else {
            cpf_col
                .and_then(|column| row.get(column))
                .and_then(Data::as_string)
                .and_then(|cpf| IdentifierKind::Cpf.normalize(&cpf))
                .or_else(|| {
                    if name.is_empty() {
                        return None;
                    }
                    let mut matching = workers
                        .iter()
                        .filter(|(_, worker)| header(&Data::String(worker.name.clone())) == name);
                    let first = matching.next()?;
                    matching.next().is_none().then_some(first.0.clone())
                })
                .map(Subject::Worker)
        };
        let rubric = rubric_col
            .and_then(|column| row.get(column))
            .and_then(Data::as_string)
            .unwrap_or_default();
        for (column, field) in &fields {
            let Some(cell) = row.get(*column) else {
                continue;
            };
            // Percentage sheets sometimes display notes beneath the table.
            let Some(subject) = subject.as_ref() else {
                if cell.as_f64().is_some() {
                    summaries.notes.push(format!(
                        "Sheet {sheet}, row {location} has an unidentified consolidated row"
                    ));
                    break;
                }
                continue;
            };
            let Some(value) = number_cell(cell, sheet, location)? else {
                continue;
            };
            if field != "monthly divisor"
                && formula_range.is_some_and(|formulas| {
                    formulas
                        .get_value(((location - 1) as u32, left + *column as u32))
                        .is_none_or(String::is_empty)
                })
            {
                summaries.formulas.push(format!(
                    "Generated {} sheet {sheet}, row {location} · {field} formula missing",
                    kind.label()
                ));
            }
            let column_rubric = wide_fields.get(column).unwrap_or(&rubric);
            let subject = if wide && !column_rubric.is_empty() && *subject == Subject::Company {
                Subject::RubricSubtotal
            } else {
                subject.clone()
            };
            let key = (kind, subject, column_rubric.clone(), field.clone());
            if kind == Kind::ByRubric {
                // The reference summarizes by code. A generated workbook can
                // show multiple effective tables for that code without overlap.
                summaries
                    .values
                    .entry(key)
                    .and_modify(|(_, _, current)| *current += value)
                    .or_insert((sheet, location, value));
            } else {
                anyhow::ensure!(
                    summaries
                        .values
                        .insert(key, (sheet, location, value))
                        .is_none(),
                    "Duplicate consolidated metric on sheet {sheet}, row {location}"
                );
            }
        }
    }
    Ok(())
}

pub(super) fn compare(
    expected: &Summaries,
    actual: &Summaries,
    workers: &BTreeMap<String, WorkerSheet>,
    result: &mut Comparison,
) {
    result.representation.extend(expected.notes.iter().cloned());
    result.representation.extend(actual.notes.iter().cloned());
    for kind in [Kind::Totals, Kind::ByRubric, Kind::Percentage] {
        if !expected.sheets.contains(&kind) {
            result.representation.push(format!(
                "Original {} layout unavailable for cell comparison",
                kind.label()
            ));
        }
        if !actual.sheets.contains(&kind) {
            result.differences.push(format!(
                "Exported {} sheet or expected headers missing",
                kind.label()
            ));
        }
    }
    result.differences.extend(actual.formulas.iter().cloned());
    for kind in [Kind::Totals, Kind::ByRubric, Kind::Percentage] {
        let counts = |book: &Summaries| book.values.keys().filter(|key| key.0 == kind).count();
        result.representation.push(format!(
            "{} · {} original numeric cells checked · {} metrics available in export",
            kind.label(),
            counts(expected),
            counts(actual)
        ));
    }
    let mut rubric_totals = BTreeMap::<_, Decimal>::new();
    for ((kind, subject, code, metric), (_, _, amount)) in &actual.values {
        if *kind == Kind::ByRubric && !code.is_empty() {
            if let Subject::Worker(_) = subject {
                *rubric_totals.entry((subject, metric)).or_default() += amount;
            }
        }
    }
    for (key, (sheet, row, expected)) in &expected.values {
        let location = format!("Original {} sheet {sheet}, row {row}", key.0.label());
        let record = actual.values.get(key);
        let location = record.map_or_else(
            || location.clone(),
            |(sheet, row, _)| format!("{location} · exported sheet {sheet}, row {row}"),
        );
        let mut value = record.map(|(_, _, value)| *value);
        if value.is_none() {
            if key.0 == Kind::ByRubric && key.2.is_empty() {
                // The original has a wide per-worker total. The export uses
                // one line per worker and rubric, so sum its corresponding cells.
                value = rubric_totals.get(&(&key.1, &key.3)).copied();
            } else if key.0 == Kind::Totals
                && module_esocial::business::is_month(&key.3)
                && expected.is_zero()
                && matches!(&key.1, Subject::Worker(cpf)
                    if workers.get(cpf).is_some_and(|worker|worker.missing_month(&key.3)))
            {
                result.representation.push(format!(
                    "{location} · {} · reference zero, export marks missing source remuneration",
                    key.3
                ));
                continue;
            }
        }
        result.spreadsheet_metric(&location, &key.3, *expected, value);
    }
}

#[test]
fn compares_a_wide_rubric_summary_with_the_export_layout() -> anyhow::Result<()> {
    let mut workers = BTreeMap::new();
    let cpf = "01234567890".to_string();
    let mut worker = WorkerSheet::default();
    worker
        .rows
        .insert(("2026-01".into(), "42".into()), (2, Default::default()));
    workers.insert(cpf, worker);
    let mut wide = Range::new((0, 0), (2, 2));
    for (coord, value) in [
        ((0, 0), Data::String("Trabalhador".into())),
        ((0, 1), Data::String("42 - Horas extras".into())),
        ((1, 1), Data::String("Horas".into())),
        ((1, 2), Data::String("Valor (R$)".into())),
        ((2, 0), Data::String("Total geral".into())),
        ((2, 1), Data::Int(3)),
        ((2, 2), Data::Int(23)),
    ] {
        wide.set_value(coord, value);
    }
    let mut result = Summaries::default();
    read(Kind::ByRubric, 3, 0, &wide, None, &workers, &mut result)?;
    let cell = |field: &str| {
        result
            .values
            .get(&(
                Kind::ByRubric,
                Subject::RubricSubtotal,
                "42".into(),
                field.into(),
            ))
            .map(|row| row.2)
    };
    assert_eq!(cell("considered value"), Some(23.into()));
    assert_eq!(cell("considered hours"), Some(3.into()));
    Ok(())
}

#[test]
fn separates_repeated_rubrics_into_explicit_value_and_hours_groups() -> anyhow::Result<()> {
    let mut worker = WorkerSheet::default();
    worker
        .rows
        .insert(("2026-01".into(), "42".into()), (1, Default::default()));
    let workers = BTreeMap::from([("01234567890".to_owned(), worker)]);
    let mut range = Range::new((0, 0), (3, 4));
    for (coordinate, cell) in [
        ((0, 1), Data::String("Valor (R$)".into())),
        ((0, 3), Data::String("Horas".into())),
        ((1, 0), Data::String("Funcionário".into())),
        ((1, 1), Data::Int(42)),
        ((1, 2), Data::String("Total período (R$)".into())),
        ((1, 3), Data::Int(42)),
        ((1, 4), Data::String("Total de horas".into())),
        ((2, 1), Data::String("Horas extras".into())),
        ((2, 3), Data::String("Horas extras".into())),
        ((3, 0), Data::String("TOTAL GERAL".into())),
        ((3, 1), Data::Int(23)),
        ((3, 2), Data::Int(23)),
        ((3, 3), Data::Int(3)),
        ((3, 4), Data::Int(3)),
    ] {
        range.set_value(coordinate, cell);
    }
    let mut result = Summaries::default();
    read(Kind::ByRubric, 3, 0, &range, None, &workers, &mut result)?;
    for (subject, rubric) in [(Subject::Company, ""), (Subject::RubricSubtotal, "42")] {
        for (metric, value) in [("considered value", 23), ("considered hours", 3)] {
            assert_eq!(
                result
                    .values
                    .get(&(
                        Kind::ByRubric,
                        subject.clone(),
                        rubric.into(),
                        metric.into()
                    ))
                    .map(|record| record.2),
                Some(value.into())
            );
        }
    }
    Ok(())
}

#[test]
fn a_blank_month_is_only_equivalent_to_a_reference_zero_with_source_coverage() {
    let monthly_metric = (
        Kind::Totals,
        Subject::Worker("01234567890".into()),
        String::new(),
        "2026-01".into(),
    );
    let recognized = BTreeSet::from([Kind::Totals, Kind::ByRubric, Kind::Percentage]);
    let expected = Summaries {
        sheets: recognized.clone(),
        values: BTreeMap::from([(monthly_metric, (1, 2, Decimal::ZERO))]),
        ..Summaries::default()
    };
    let actual = Summaries {
        sheets: recognized,
        ..Summaries::default()
    };
    let mut comparison = Comparison::default();
    compare(&expected, &actual, &BTreeMap::new(), &mut comparison);
    assert_eq!(comparison.differences.len(), 1);

    let mut worker = WorkerSheet::default();
    worker.coverage.insert(
        ("2026-01".into(), "42".into()),
        BTreeSet::from(["Antes da admissão".into()]),
    );
    let mut comparison = Comparison::default();
    compare(
        &expected,
        &actual,
        &BTreeMap::from([("01234567890".into(), worker)]),
        &mut comparison,
    );
    assert!(comparison.differences.is_empty());
}
